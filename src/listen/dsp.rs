//! Small, allocation-light signal helpers for the listener: downmixing,
//! 48 → 16 kHz decimation, a history ring with absolute positions, and
//! cut-point snapping. All pure and unit-tested.

/// Capture / history rate.
pub const RATE: u32 = 48_000;
/// Speech-to-text and VAD rate.
pub const STT_RATE: u32 = 16_000;
/// Samples at [`RATE`] per millisecond.
pub const PER_MS: u64 = (RATE / 1000) as u64;

/// Average interleaved stereo i16 into mono.
pub fn downmix_stereo(stereo: &[i16], out: &mut Vec<i16>) {
    out.extend(stereo.as_chunks::<2>().0.iter().map(|[l, r]| ((*l as i32 + *r as i32) / 2) as i16));
}

const TAPS: usize = 63;

/// Windowed-sinc low-pass for 3:1 decimation (cut-off 7.2 kHz at 48 kHz,
/// Blackman window), normalised to unity gain at DC.
fn decimation_taps() -> [f32; TAPS] {
    let fc = 7_200.0 / RATE as f64;
    let mid = (TAPS - 1) as f64 / 2.0;
    let mut taps = [0f32; TAPS];
    let mut sum = 0.0;
    for (i, t) in taps.iter_mut().enumerate() {
        let n = i as f64 - mid;
        let sinc = if n == 0.0 { 2.0 * fc } else { (2.0 * std::f64::consts::PI * fc * n).sin() / (std::f64::consts::PI * n) };
        let x = 2.0 * std::f64::consts::PI * i as f64 / (TAPS - 1) as f64;
        let window = 0.42 - 0.5 * x.cos() + 0.08 * (2.0 * x).cos();
        let v = sinc * window;
        *t = v as f32;
        sum += v;
    }
    for t in &mut taps {
        *t /= sum as f32;
    }
    taps
}

/// Streaming 48 kHz → 16 kHz decimator. Output sample `k` corresponds to
/// input sample `3k - GROUP_DELAY`.
pub struct Decimator {
    taps: [f32; TAPS],
    ring: [f32; TAPS],
    pos: usize,
    phase: u8,
}

impl Decimator {
    /// Input samples between an input and its filtered output.
    pub const GROUP_DELAY: u64 = (TAPS as u64 - 1) / 2;

    pub fn new() -> Self {
        Self { taps: decimation_taps(), ring: [0.0; TAPS], pos: 0, phase: 0 }
    }

    /// Filter mono 48 kHz samples, appending 16 kHz samples in [-1, 1].
    pub fn process(&mut self, input: &[i16], out: &mut Vec<f32>) {
        for &x in input {
            self.ring[self.pos] = x as f32 / 32_768.0;
            self.pos = (self.pos + 1) % TAPS;
            if self.phase == 0 {
                // ring[pos] is now the oldest sample.
                let mut acc = 0.0;
                for (i, t) in self.taps.iter().enumerate() {
                    acc += t * self.ring[(self.pos + i) % TAPS];
                }
                out.push(acc);
            }
            self.phase = (self.phase + 1) % 3;
        }
    }
}

impl Default for Decimator {
    fn default() -> Self {
        Self::new()
    }
}

/// The last `capacity` mono samples, addressed by absolute position (the
/// number of samples ever pushed before them).
pub struct History {
    buf: Vec<i16>,
    total: u64,
}

impl History {
    pub fn new(capacity: usize) -> Self {
        Self { buf: vec![0; capacity.max(1)], total: 0 }
    }

    pub fn push(&mut self, samples: &[i16]) {
        let cap = self.buf.len();
        for &s in samples {
            self.buf[(self.total % cap as u64) as usize] = s;
            self.total += 1;
        }
    }

    /// Absolute position one past the newest sample.
    pub fn end(&self) -> u64 {
        self.total
    }

    /// Absolute position of the oldest sample still held.
    pub fn start(&self) -> u64 {
        self.total.saturating_sub(self.buf.len() as u64)
    }

    /// Samples in `[from, to)`, clamped to what is still held. `None` if
    /// nothing of the range is left.
    pub fn copy(&self, from: u64, to: u64) -> Option<Vec<i16>> {
        let (from, to) = (from.max(self.start()), to.min(self.end()));
        if from >= to {
            return None;
        }
        let cap = self.buf.len() as u64;
        Some((from..to).map(|p| self.buf[(p % cap) as usize]).collect())
    }
}

/// Position in `samples` near `pos` (within `radius`) at the centre of the
/// quietest 10 ms window, stepping 1 ms. Used to move cut points off words.
pub fn snap_to_quiet(samples: &[i16], pos: usize, radius: usize) -> usize {
    let win = PER_MS as usize * 10;
    let half = win / 2;
    if samples.len() < win {
        return pos.min(samples.len());
    }
    let lo = pos.saturating_sub(radius).max(half);
    let hi = (pos + radius).min(samples.len() - half);
    if lo > hi {
        return pos.min(samples.len());
    }
    let energy = |c: usize| -> u64 { samples[c - half..c + half].iter().map(|&s| (s as i64 * s as i64) as u64).sum() };
    let mut best = (u64::MAX, pos.clamp(lo, hi));
    let mut c = lo;
    while c <= hi {
        let e = energy(c);
        // Prefer the candidate closest to `pos` on ties.
        if e < best.0 || (e == best.0 && c.abs_diff(pos) < best.1.abs_diff(pos)) {
            best = (e, c);
        }
        c += PER_MS as usize;
    }
    best.1
}

/// Linear fade-in and fade-out over `ms` milliseconds each.
pub fn fade_edges(samples: &mut [i16], ms: u64) {
    let n = ((PER_MS * ms) as usize).min(samples.len() / 2);
    if n == 0 {
        return;
    }
    let len = samples.len();
    for i in 0..n {
        let g = i as f32 / n as f32;
        samples[i] = (samples[i] as f32 * g) as i16;
        samples[len - 1 - i] = (samples[len - 1 - i] as f32 * g) as i16;
    }
}

/// Mono i16 at 48 kHz → the mixer's interleaved stereo f32.
pub fn mono_to_clip(samples: &[i16]) -> crate::audio::mixer::ClipPcm {
    let mut out = Vec::with_capacity(samples.len() * 2);
    for &s in samples {
        let v = s as f32 / 32_768.0;
        out.push(v);
        out.push(v);
    }
    crate::audio::mixer::ClipPcm::from_interleaved_stereo(out)
}

/// RMS level of mono samples, 0.0–1.0.
pub fn rms(samples: &[i16]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum: f64 = samples.iter().map(|&s| (s as f64 / 32_768.0).powi(2)).sum();
    (sum / samples.len() as f64).sqrt() as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(freq: f32, ms: u64, amp: f32) -> Vec<i16> {
        (0..PER_MS * ms).map(|i| ((i as f32 * freq * std::f32::consts::TAU / RATE as f32).sin() * amp * 32_000.0) as i16).collect()
    }

    fn out_rms(x: &[f32]) -> f32 {
        let tail = &x[x.len() / 4..];
        (tail.iter().map(|v| v * v).sum::<f32>() / tail.len() as f32).sqrt()
    }

    #[test]
    fn downmix_averages_channels() {
        let mut out = vec![];
        downmix_stereo(&[100, 300, -200, 200, 7], &mut out);
        assert_eq!(out, vec![200, 0]);
    }

    #[test]
    fn decimator_passes_speech_band_and_rejects_aliases() {
        let mut d = Decimator::new();
        let mut out = vec![];
        let input = sine(1_000.0, 200, 0.5);
        // Feed in odd-sized chunks to exercise streaming.
        for chunk in input.chunks(97) {
            d.process(chunk, &mut out);
        }
        assert_eq!(out.len(), input.len() / 3);
        let pass = out_rms(&out);
        assert!((pass - 0.5 * 32_000.0 / 32_768.0 / 2f32.sqrt()).abs() < 0.02, "1 kHz rms {pass}");

        let mut d = Decimator::new();
        let mut alias = vec![];
        d.process(&sine(12_000.0, 200, 0.5), &mut alias);
        let stop = out_rms(&alias);
        assert!(20.0 * (stop / pass).log10() < -40.0, "12 kHz only {stop} vs {pass}");
    }

    #[test]
    fn history_keeps_the_newest_samples_by_absolute_position() {
        let mut h = History::new(10);
        h.push(&(0..25).collect::<Vec<i16>>());
        assert_eq!((h.start(), h.end()), (15, 25));
        assert_eq!(h.copy(20, 23), Some(vec![20, 21, 22]));
        assert_eq!(h.copy(10, 17), Some(vec![15, 16]), "clamped to what's held");
        assert_eq!(h.copy(0, 12), None);
        assert_eq!(h.copy(24, 40), Some(vec![24]));
    }

    #[test]
    fn snap_moves_cuts_into_the_nearby_gap() {
        // loud 0–100 ms, silent 100–130 ms, loud 130–300 ms.
        let mut s = sine(300.0, 300, 0.8);
        for v in &mut s[(PER_MS * 100) as usize..(PER_MS * 130) as usize] {
            *v = 0;
        }
        // Any 10 ms window fully inside the 30 ms gap is silent; the one
        // closest to the requested position wins.
        let snapped = snap_to_quiet(&s, (PER_MS * 95) as usize, (PER_MS * 60) as usize);
        assert_eq!(snapped, (PER_MS * 105) as usize);
        let snapped = snap_to_quiet(&s, (PER_MS * 140) as usize, (PER_MS * 60) as usize);
        assert_eq!(snapped, (PER_MS * 125) as usize);
        // Out-of-range positions are clamped, never panic.
        assert!(snap_to_quiet(&s, s.len() + 500, 100) <= s.len());
        assert_eq!(snap_to_quiet(&s[..100], 50, 30), 50);
    }

    #[test]
    fn fades_start_and_end_at_silence() {
        let mut s = vec![10_000i16; 4_800];
        fade_edges(&mut s, 8);
        assert_eq!(s[0], 0);
        assert_eq!(*s.last().unwrap(), 0);
        assert_eq!(s[2_400], 10_000);
        let clip = mono_to_clip(&s);
        assert_eq!(clip.frames(), 4_800);
        assert_eq!(clip.duration_ms(), 100);
        assert!((rms(&[16_384, -16_384]) - 0.5).abs() < 1e-3);
    }
}

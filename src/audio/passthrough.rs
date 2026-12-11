//! Mic passthrough helpers: channel conversion, a light resampler for mics
//! that don't run at 48 kHz, and drift control for the ring buffer between
//! the mic capture clock and the CABLE output clock. All pure and
//! allocation-free so they can run inside audio callbacks.

pub type Frame = (f32, f32);

/// Convert one interleaved input buffer to stereo frames.
pub fn frames_to_stereo(input: &[f32], channels: usize, mut emit: impl FnMut(Frame)) {
    match channels {
        0 => {}
        1 => input.iter().for_each(|&s| emit((s, s))),
        n => input.chunks_exact(n).for_each(|f| emit((f[0], f[1]))),
    }
}

/// Linear-interpolating resampler. Good enough for voice; clips use rubato.
pub struct LinearResampler {
    /// Input frames consumed per output frame.
    step: f64,
    frac: f64,
    prev: Option<Frame>,
}

impl LinearResampler {
    pub fn new(in_rate: u32, out_rate: u32) -> Self {
        Self { step: in_rate as f64 / out_rate as f64, frac: 0.0, prev: None }
    }

    pub fn is_identity(&self) -> bool {
        self.step == 1.0
    }

    pub fn push(&mut self, frame: Frame, mut emit: impl FnMut(Frame)) {
        let Some(prev) = self.prev else {
            self.prev = Some(frame);
            return;
        };
        while self.frac < 1.0 {
            let t = self.frac as f32;
            emit((prev.0 + (frame.0 - prev.0) * t, prev.1 + (frame.1 - prev.1) * t));
            self.frac += self.step;
        }
        self.frac -= 1.0;
        self.prev = Some(frame);
    }
}

/// Keeps the passthrough ring buffer near a target fill level.
///
/// The mic and the CABLE output run on different clocks, so the buffer slowly
/// fills or drains. A smoothed fill estimate (which ignores callback jitter)
/// decides when to drop or duplicate a single frame.
pub struct DriftControl {
    target: usize,
    tolerance: usize,
    primed: bool,
    smoothed: f64,
}

impl DriftControl {
    /// `target` and `tolerance` are in frames.
    pub fn new(target: usize, tolerance: usize) -> Self {
        Self { target, tolerance, primed: false, smoothed: target as f64 }
    }

    pub fn reset(&mut self) {
        self.primed = false;
        self.smoothed = self.target as f64;
    }

    pub fn is_primed(&self) -> bool {
        self.primed
    }

    /// Produce exactly `needed` output frames via `out`, pulling from `pop`.
    /// `available` is how many frames `pop` can currently supply.
    /// Returns the number of frames that had to be filled with silence.
    pub fn read(&mut self, available: usize, needed: usize, pop: &mut dyn FnMut() -> Option<Frame>, out: &mut dyn FnMut(Frame)) -> usize {
        if !self.primed {
            if available < self.target + needed {
                (0..needed).for_each(|_| out((0.0, 0.0)));
                return needed;
            }
            self.primed = true;
            self.smoothed = (available - needed) as f64;
        }

        if available < needed {
            // Underrun: play what we have, then wait to re-prime.
            let mut got = 0;
            while got < needed {
                match pop() {
                    Some(f) => {
                        out(f);
                        got += 1;
                    }
                    None => break,
                }
            }
            (got..needed).for_each(|_| out((0.0, 0.0)));
            self.primed = false;
            return needed - got;
        }

        let remaining = (available - needed) as f64;
        self.smoothed += (remaining - self.smoothed) * 0.05;
        let too_full = self.smoothed > (self.target + self.tolerance) as f64;
        let too_empty = self.smoothed + (self.tolerance as f64) < self.target as f64;

        if too_full && available > needed {
            // Drop one frame.
            pop();
            self.smoothed -= 1.0;
        }
        let mut last = (0.0, 0.0);
        let take = if too_empty && needed >= 2 {
            self.smoothed += 1.0;
            needed - 1
        } else {
            needed
        };
        for _ in 0..take {
            last = pop().unwrap_or(last);
            out(last);
        }
        if take < needed {
            out(last); // duplicate one frame
        }
        0
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use super::*;

    #[test]
    fn channel_conversion() {
        let mut got = Vec::new();
        frames_to_stereo(&[0.1, 0.2], 1, |f| got.push(f));
        assert_eq!(got, vec![(0.1, 0.1), (0.2, 0.2)]);
        got.clear();
        frames_to_stereo(&[0.1, 0.2, 0.9, 0.3, 0.4, 0.9], 3, |f| got.push(f));
        assert_eq!(got, vec![(0.1, 0.2), (0.3, 0.4)]);
    }

    #[test]
    fn identity_resampler_passes_frames_with_one_frame_latency() {
        let mut r = LinearResampler::new(48_000, 48_000);
        assert!(r.is_identity());
        let mut got = Vec::new();
        for i in 0..5 {
            r.push((i as f32, -(i as f32)), |f| got.push(f));
        }
        assert_eq!(got, vec![(0.0, -0.0), (1.0, -1.0), (2.0, -2.0), (3.0, -3.0)]);
    }

    #[test]
    fn upsampling_16k_to_48k_triples_frames_and_interpolates() {
        let mut r = LinearResampler::new(16_000, 48_000);
        let mut got = Vec::new();
        for i in 0..101 {
            r.push((i as f32, 0.0), |f| got.push(f));
        }
        assert!((299..=301).contains(&got.len()), "{}", got.len());
        assert!((got[1].0 - 1.0 / 3.0).abs() < 1e-5);
        assert!(got.windows(2).all(|w| w[1].0 > w[0].0));
    }

    #[test]
    fn downsampling_ratio_is_right_over_time() {
        let mut r = LinearResampler::new(44_100, 48_000);
        let mut n = 0usize;
        for _ in 0..44_101 {
            r.push((0.0, 0.0), |_| n += 1);
        }
        assert!((47_995..=48_005).contains(&n), "{n}");
    }

    fn run(dc: &mut DriftControl, q: &mut VecDeque<Frame>, needed: usize) -> (Vec<Frame>, usize) {
        let mut out = Vec::new();
        let available = q.len();
        let silence = dc.read(available, needed, &mut || q.pop_front(), &mut |f| out.push(f));
        assert_eq!(out.len(), needed);
        (out, silence)
    }

    #[test]
    fn outputs_silence_until_primed() {
        let mut dc = DriftControl::new(960, 240);
        let mut q: VecDeque<Frame> = (0..500).map(|_| (1.0, 1.0)).collect();
        let (out, silence) = run(&mut dc, &mut q, 480);
        assert_eq!(silence, 480);
        assert!(out.iter().all(|f| *f == (0.0, 0.0)));
        assert_eq!(q.len(), 500, "nothing consumed while priming");
        q.extend((0..1000).map(|_| (1.0, 1.0)));
        let (out, silence) = run(&mut dc, &mut q, 480);
        assert_eq!(silence, 0);
        assert!(out.iter().all(|f| *f == (1.0, 1.0)));
        assert!(dc.is_primed());
    }

    #[test]
    fn underrun_plays_what_is_left_then_reprimes() {
        let mut dc = DriftControl::new(10, 2);
        let mut q: VecDeque<Frame> = (0..20).map(|i| (i as f32, 0.0)).collect();
        run(&mut dc, &mut q, 8); // primes and consumes 8
        q.truncate(3);
        let (out, silence) = run(&mut dc, &mut q, 8);
        assert_eq!(silence, 5);
        assert_eq!(out[0].0, 8.0);
        assert!(!dc.is_primed());
    }

    /// Simulate a mic clock running `ppm` parts-per-million off the output
    /// clock, with callback jitter, for ~10 minutes of 10 ms callbacks.
    fn simulate(ppm: f64) -> (usize, usize, usize) {
        let mut dc = DriftControl::new(960, 240);
        let mut q: VecDeque<Frame> = VecDeque::new();
        let mut produced_acc = 0.0f64;
        let (mut min_fill, mut max_fill, mut underruns) = (usize::MAX, 0usize, 0usize);
        for i in 0..60_000u64 {
            // Mic delivers in bursts (jitter): 0, 1 or 2 callbacks' worth.
            produced_acc += 480.0 * (1.0 + ppm / 1e6);
            if i % 3 != 1 {
                let n = produced_acc.floor() as usize;
                produced_acc -= n as f64;
                q.extend((0..n).map(|_| (0.5, 0.5)));
            }
            let silence = dc.read(q.len(), 480, &mut || q.pop_front(), &mut |_| {});
            if i > 100 {
                if silence > 0 {
                    underruns += 1;
                }
                min_fill = min_fill.min(q.len());
                max_fill = max_fill.max(q.len());
            }
        }
        (min_fill, max_fill, underruns)
    }

    #[test]
    fn drift_is_corrected_without_underruns() {
        for ppm in [-500.0, -50.0, 0.0, 50.0, 500.0] {
            let (min_fill, max_fill, underruns) = simulate(ppm);
            assert_eq!(underruns, 0, "ppm {ppm}");
            assert!(max_fill < 960 + 240 + 1500, "ppm {ppm}: max {max_fill}");
            assert!(min_fill + 1500 > 960 - 240, "ppm {ppm}: min {min_fill}");
        }
    }
}

//! Real-time clip mixer. Pure, and allocation-free on the render path:
//! voices live in a pre-reserved `Vec`, and finished clip buffers are handed
//! to a `retire` callback (which forwards them to a non-real-time thread) so
//! nothing is freed inside an audio callback.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

/// Internal engine sample rate. Every clip is decoded to this rate.
pub const SAMPLE_RATE: u32 = 48_000;
pub const MAX_VOICES: usize = 8;
/// 10 ms fade used when a clip is stopped early, to avoid clicks.
pub const FADE_FRAMES: u32 = SAMPLE_RATE / 100;

/// Decoded clip audio: interleaved stereo `f32` at [`SAMPLE_RATE`].
#[derive(Debug, Default)]
pub struct ClipPcm {
    samples: Vec<f32>,
}

impl ClipPcm {
    pub fn from_interleaved_stereo(mut samples: Vec<f32>) -> Self {
        if samples.len() % 2 == 1 {
            samples.push(0.0);
        }
        Self { samples }
    }

    pub fn frames(&self) -> usize {
        self.samples.len() / 2
    }

    pub fn samples(&self) -> &[f32] {
        &self.samples
    }

    pub fn duration_ms(&self) -> u64 {
        self.frames() as u64 * 1000 / SAMPLE_RATE as u64
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlaybackMode {
    /// A new clip fades out whatever is playing.
    #[default]
    StopPrevious,
    /// Clips overlap, up to [`MAX_VOICES`].
    Overlap,
}

pub enum MixCommand {
    Play {
        pcm: Arc<ClipPcm>,
        gain: f32,
        /// Fade out existing voices first ([`PlaybackMode::StopPrevious`]).
        exclusive: bool,
    },
    StopAll,
}

struct Voice {
    pcm: Arc<ClipPcm>,
    pos: usize,
    gain: f32,
    fade_left: Option<u32>,
}

impl Voice {
    fn finished(&self) -> bool {
        self.pos >= self.pcm.frames() || self.fade_left == Some(0)
    }
}

pub struct Mixer {
    voices: Vec<Voice>,
}

impl Default for Mixer {
    fn default() -> Self {
        Self::new()
    }
}

impl Mixer {
    pub fn new() -> Self {
        Self { voices: Vec::with_capacity(MAX_VOICES) }
    }

    pub fn active_voices(&self) -> usize {
        self.voices.len()
    }

    pub fn apply(&mut self, cmd: MixCommand, retire: &mut dyn FnMut(Arc<ClipPcm>)) {
        match cmd {
            MixCommand::Play { pcm, gain, exclusive } => {
                if exclusive {
                    self.fade_all();
                }
                if self.voices.len() >= MAX_VOICES {
                    // Steal a voice that is already fading, else the oldest.
                    let idx = self.voices.iter().position(|v| v.fade_left.is_some()).unwrap_or(0);
                    retire(self.voices.remove(idx).pcm);
                }
                self.voices.push(Voice { pcm, pos: 0, gain, fade_left: None });
            }
            MixCommand::StopAll => self.fade_all(),
        }
    }

    fn fade_all(&mut self) {
        for v in &mut self.voices {
            if v.fade_left.is_none() {
                v.fade_left = Some(FADE_FRAMES);
            }
        }
    }

    /// Mix all voices *into* `out` (interleaved, `channels` per frame),
    /// scaled by `master`. Existing contents of `out` are kept (e.g. mic).
    pub fn render_add(&mut self, out: &mut [f32], channels: usize, master: f32, retire: &mut dyn FnMut(Arc<ClipPcm>)) {
        if channels == 0 {
            return;
        }
        let frames = out.len() / channels;
        for v in &mut self.voices {
            let samples = v.pcm.samples();
            let total = v.pcm.frames();
            for frame in out.chunks_exact_mut(channels).take(frames) {
                if v.pos >= total {
                    break;
                }
                let mut g = v.gain * master;
                if let Some(left) = v.fade_left.as_mut() {
                    if *left == 0 {
                        break;
                    }
                    g *= *left as f32 / FADE_FRAMES as f32;
                    *left -= 1;
                }
                let l = samples[v.pos * 2] * g;
                let r = samples[v.pos * 2 + 1] * g;
                if channels == 1 {
                    frame[0] += 0.5 * (l + r);
                } else {
                    frame[0] += l;
                    frame[1] += r;
                }
                v.pos += 1;
            }
        }
        let mut i = 0;
        while i < self.voices.len() {
            if self.voices[i].finished() {
                retire(self.voices.remove(i).pcm);
            } else {
                i += 1;
            }
        }
    }
}

/// Soft knee above `THRESHOLD`, asymptotically approaching ±1.0.
pub fn soft_clip(x: f32) -> f32 {
    const THRESHOLD: f32 = 0.8;
    let a = x.abs();
    if a <= THRESHOLD {
        return x;
    }
    let headroom = 1.0 - THRESHOLD;
    let shaped = THRESHOLD + headroom * ((a - THRESHOLD) / headroom).tanh();
    shaped.copysign(x)
}

pub fn apply_limiter(buf: &mut [f32]) {
    for s in buf {
        *s = soft_clip(*s);
    }
}

/// Peak absolute sample value (for level meters).
pub fn peak(buf: &[f32]) -> f32 {
    buf.iter().fold(0.0f32, |m, s| m.max(s.abs()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clip(frames: usize, value: f32) -> Arc<ClipPcm> {
        Arc::new(ClipPcm::from_interleaved_stereo(vec![value; frames * 2]))
    }

    fn play(m: &mut Mixer, pcm: Arc<ClipPcm>, gain: f32, exclusive: bool, retired: &mut Vec<Arc<ClipPcm>>) {
        m.apply(MixCommand::Play { pcm, gain, exclusive }, &mut |p| retired.push(p));
    }

    #[test]
    fn renders_a_clip_then_retires_it() {
        let mut m = Mixer::new();
        let mut retired = Vec::new();
        play(&mut m, clip(4, 0.5), 1.0, false, &mut retired);
        let mut out = vec![0.0; 8 * 2];
        m.render_add(&mut out, 2, 1.0, &mut |p| retired.push(p));
        assert_eq!(&out[..8], &[0.5; 8]);
        assert_eq!(&out[8..], &[0.0; 8]);
        assert_eq!(m.active_voices(), 0);
        assert_eq!(retired.len(), 1);
    }

    #[test]
    fn continues_across_buffers() {
        let mut m = Mixer::new();
        let mut retired = Vec::new();
        play(&mut m, clip(6, 0.25), 1.0, false, &mut retired);
        let mut out = vec![0.0; 4 * 2];
        m.render_add(&mut out, 2, 1.0, &mut |p| retired.push(p));
        assert_eq!(m.active_voices(), 1);
        let mut out = vec![0.0; 4 * 2];
        m.render_add(&mut out, 2, 1.0, &mut |p| retired.push(p));
        assert_eq!(&out[..4], &[0.25; 4]);
        assert_eq!(&out[4..], &[0.0; 4]);
        assert_eq!(retired.len(), 1);
    }

    #[test]
    fn gain_and_master_scale_and_add_onto_existing_signal() {
        let mut m = Mixer::new();
        let mut retired = Vec::new();
        play(&mut m, clip(2, 1.0), 0.5, false, &mut retired);
        let mut out = vec![0.1; 2 * 2]; // e.g. mic already in the buffer
        m.render_add(&mut out, 2, 0.5, &mut |p| retired.push(p));
        for s in out {
            assert!((s - 0.35).abs() < 1e-6, "{s}");
        }
    }

    #[test]
    fn mono_output_downmixes_and_extra_channels_stay_silent() {
        let pcm = Arc::new(ClipPcm::from_interleaved_stereo(vec![1.0, 0.0, 1.0, 0.0]));
        let mut m = Mixer::new();
        let mut retired = Vec::new();
        play(&mut m, pcm.clone(), 1.0, false, &mut retired);
        let mut mono = vec![0.0; 2];
        m.render_add(&mut mono, 1, 1.0, &mut |p| retired.push(p));
        assert_eq!(mono, vec![0.5, 0.5]);

        play(&mut m, pcm, 1.0, false, &mut retired);
        let mut quad = vec![0.0; 2 * 4];
        m.render_add(&mut quad, 4, 1.0, &mut |p| retired.push(p));
        assert_eq!(quad, vec![1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0]);
    }

    #[test]
    fn stop_all_fades_out_then_retires() {
        let mut m = Mixer::new();
        let mut retired = Vec::new();
        play(&mut m, clip(48_000, 1.0), 1.0, false, &mut retired);
        m.apply(MixCommand::StopAll, &mut |p| retired.push(p));
        let frames = FADE_FRAMES as usize + 10;
        let mut out = vec![0.0; frames * 2];
        m.render_add(&mut out, 2, 1.0, &mut |p| retired.push(p));
        assert!((out[0] - 1.0).abs() < 1e-6);
        let left: Vec<f32> = out.iter().step_by(2).copied().collect();
        assert!(left.windows(2).all(|w| w[1] <= w[0]), "fade must not rise");
        assert_eq!(&left[FADE_FRAMES as usize..], &[0.0; 10]);
        assert_eq!(m.active_voices(), 0);
        assert_eq!(retired.len(), 1);
    }

    #[test]
    fn exclusive_play_fades_previous_voice_overlap_keeps_it() {
        let mut retired = Vec::new();

        let mut m = Mixer::new();
        play(&mut m, clip(48_000, 0.5), 1.0, false, &mut retired);
        play(&mut m, clip(48_000, 0.25), 1.0, true, &mut retired);
        let mut out = vec![0.0; (FADE_FRAMES as usize + 1) * 2];
        m.render_add(&mut out, 2, 1.0, &mut |p| retired.push(p));
        assert_eq!(m.active_voices(), 1);
        assert!((out[out.len() - 1] - 0.25).abs() < 1e-6);

        let mut m = Mixer::new();
        play(&mut m, clip(100, 0.5), 1.0, false, &mut retired);
        play(&mut m, clip(100, 0.25), 1.0, false, &mut retired);
        let mut out = vec![0.0; 2];
        m.render_add(&mut out, 2, 1.0, &mut |p| retired.push(p));
        assert!((out[0] - 0.75).abs() < 1e-6);
        assert_eq!(m.active_voices(), 2);
    }

    #[test]
    fn steals_oldest_voice_when_full() {
        let mut m = Mixer::new();
        let mut retired = Vec::new();
        for _ in 0..MAX_VOICES + 1 {
            play(&mut m, clip(100, 0.1), 1.0, false, &mut retired);
        }
        assert_eq!(m.active_voices(), MAX_VOICES);
        assert_eq!(retired.len(), 1);
    }

    #[test]
    fn soft_clip_is_transparent_below_threshold_and_bounded_above() {
        assert_eq!(soft_clip(0.5), 0.5);
        assert_eq!(soft_clip(-0.8), -0.8);
        assert!(soft_clip(1.5) < 1.0 && soft_clip(1.5) > 0.8);
        assert!(soft_clip(10.0) <= 1.0);
        assert_eq!(soft_clip(-1.5), -soft_clip(1.5));
        let xs: Vec<f32> = (0..300).map(|i| i as f32 / 100.0).collect();
        assert!(xs.windows(2).all(|w| soft_clip(w[1]) >= soft_clip(w[0])));
    }

    #[test]
    fn peak_finds_largest_magnitude() {
        assert_eq!(peak(&[0.1, -0.7, 0.3]), 0.7);
        assert_eq!(peak(&[]), 0.0);
    }
}

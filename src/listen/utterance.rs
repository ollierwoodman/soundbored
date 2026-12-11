//! Turns a 16 kHz stream into utterances (stretches of speech) using a
//! per-frame speech probability. The classifier is a trait so tests can
//! script it; in the app it's the earshot neural VAD.

/// VAD frame: 16 ms at 16 kHz.
pub const FRAME: usize = 256;
/// Milliseconds per frame.
pub const FRAME_MS: u64 = 16;

pub trait FrameClassifier {
    /// Probability (0–1) that this [`FRAME`]-sample frame contains speech.
    fn speech_prob(&mut self, frame: &[f32]) -> f32;
    fn reset(&mut self) {}
}

impl FrameClassifier for earshot::Detector {
    fn speech_prob(&mut self, frame: &[f32]) -> f32 {
        self.predict_f32(frame)
    }

    fn reset(&mut self) {
        earshot::Detector::reset(self);
    }
}

#[derive(Clone, Copy, Debug)]
pub struct VadConfig {
    /// Probability that starts speech (after `start_frames` in a row).
    pub start: f32,
    /// Probability that keeps speech going.
    pub keep: f32,
    pub start_frames: u32,
    /// Audio kept before the first speech frame.
    pub preroll_ms: u64,
    /// Silence that ends an utterance.
    pub hangover_ms: u64,
    /// Utterances with less speech than this are dropped.
    pub min_speech_ms: u64,
    /// Longer stretches are cut at the least speech-like frame near the end.
    pub max_ms: u64,
}

impl Default for VadConfig {
    fn default() -> Self {
        Self { start: 0.6, keep: 0.35, start_frames: 3, preroll_ms: 250, hangover_ms: 450, min_speech_ms: 200, max_ms: 20_000 }
    }
}

/// A stretch of speech, in absolute 16 kHz sample positions. `start`
/// includes the pre-roll; `speech_start` is where speech was detected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Utterance {
    pub start: u64,
    pub speech_start: u64,
    pub end: u64,
}

impl Utterance {
    pub fn len_ms(&self) -> u64 {
        (self.end - self.start) * 1000 / crate::listen::dsp::STT_RATE as u64
    }
}

enum State {
    Silent { run: u32, run_start: u64 },
    Speech { start: u64, speech_start: u64, last_speech_end: u64, speech_frames: u32 },
}

pub struct UtteranceTracker<C> {
    classifier: C,
    cfg: VadConfig,
    pending: Vec<f32>,
    /// Absolute position of the next frame's first sample.
    pos: u64,
    state: State,
    /// (frame start, probability) for the current utterance, for forced cuts.
    probs: Vec<(u64, f32)>,
}

fn ms_to_samples(ms: u64) -> u64 {
    ms * crate::listen::dsp::STT_RATE as u64 / 1000
}

impl<C: FrameClassifier> UtteranceTracker<C> {
    pub fn new(classifier: C, cfg: VadConfig) -> Self {
        Self {
            classifier,
            cfg,
            pending: Vec::with_capacity(FRAME),
            pos: 0,
            state: State::Silent { run: 0, run_start: 0 },
            probs: Vec::new(),
        }
    }

    /// True while inside an utterance (for the UI's "speaking" dot).
    pub fn is_speaking(&self) -> bool {
        matches!(self.state, State::Speech { .. })
    }

    /// Feed 16 kHz samples; finished utterances are appended to `out`.
    pub fn push(&mut self, samples: &[f32], out: &mut Vec<Utterance>) {
        let mut rest = samples;
        while !rest.is_empty() {
            let take = (FRAME - self.pending.len()).min(rest.len());
            self.pending.extend_from_slice(&rest[..take]);
            rest = &rest[take..];
            if self.pending.len() == FRAME {
                let p = self.classifier.speech_prob(&self.pending);
                self.pending.clear();
                self.on_frame(p, out);
                self.pos += FRAME as u64;
            }
        }
    }

    /// End any utterance in progress (e.g. the app stopped playing audio).
    pub fn flush(&mut self, out: &mut Vec<Utterance>) {
        if let State::Speech { start, speech_start, last_speech_end, speech_frames } = self.state {
            self.emit(start, speech_start, last_speech_end, speech_frames, out);
        }
        self.state = State::Silent { run: 0, run_start: self.pos };
        self.probs.clear();
        self.classifier.reset();
    }

    fn on_frame(&mut self, p: f32, out: &mut Vec<Utterance>) {
        let frame_start = self.pos;
        let frame_end = self.pos + FRAME as u64;
        match self.state {
            State::Silent { run, run_start } => {
                if p >= self.cfg.start {
                    let run_start = if run == 0 { frame_start } else { run_start };
                    let run = run + 1;
                    if run >= self.cfg.start_frames {
                        let start = run_start.saturating_sub(ms_to_samples(self.cfg.preroll_ms));
                        self.probs.clear();
                        self.state = State::Speech { start, speech_start: run_start, last_speech_end: frame_end, speech_frames: run };
                    } else {
                        self.state = State::Silent { run, run_start };
                    }
                } else {
                    self.state = State::Silent { run: 0, run_start: 0 };
                }
            }
            State::Speech { start, speech_start, mut last_speech_end, mut speech_frames } => {
                self.probs.push((frame_start, p));
                if p >= self.cfg.keep {
                    last_speech_end = frame_end;
                    speech_frames += 1;
                }
                if frame_end - last_speech_end >= ms_to_samples(self.cfg.hangover_ms) {
                    self.emit(start, speech_start, last_speech_end, speech_frames, out);
                    self.state = State::Silent { run: 0, run_start: 0 };
                    self.probs.clear();
                } else if frame_end - start >= ms_to_samples(self.cfg.max_ms) {
                    // Too long: cut at the least speech-like frame in the last 2 s.
                    let window = frame_end.saturating_sub(ms_to_samples(2_000));
                    let cut = self
                        .probs
                        .iter()
                        .filter(|(at, _)| *at >= window && *at > speech_start)
                        .min_by(|a, b| a.1.total_cmp(&b.1))
                        .map(|(at, _)| *at)
                        .unwrap_or(frame_end);
                    self.emit(start, speech_start, cut, speech_frames, out);
                    self.probs.retain(|(at, _)| *at >= cut);
                    let frames_after = self.probs.iter().filter(|(_, q)| *q >= self.cfg.keep).count() as u32;
                    self.state = State::Speech {
                        start: cut,
                        speech_start: cut,
                        last_speech_end: last_speech_end.max(cut),
                        speech_frames: frames_after,
                    };
                } else {
                    self.state = State::Speech { start, speech_start, last_speech_end, speech_frames };
                }
            }
        }
    }

    fn emit(&self, start: u64, speech_start: u64, end: u64, speech_frames: u32, out: &mut Vec<Utterance>) {
        if speech_frames as u64 * FRAME_MS >= self.cfg.min_speech_ms && end > start {
            out.push(Utterance { start, speech_start, end });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reads each frame's first sample as its speech probability.
    struct Scripted;
    impl FrameClassifier for Scripted {
        fn speech_prob(&mut self, frame: &[f32]) -> f32 {
            frame[0]
        }
    }

    /// Frames with these probabilities, each `ms` long (rounded to frames).
    fn audio(parts: &[(f32, u64)]) -> Vec<f32> {
        let mut v = vec![];
        for &(p, ms) in parts {
            let frames = ms / FRAME_MS;
            v.extend(std::iter::repeat_n(p, frames as usize * FRAME));
        }
        v
    }

    fn run(parts: &[(f32, u64)], cfg: VadConfig) -> Vec<Utterance> {
        let mut t = UtteranceTracker::new(Scripted, cfg);
        let mut out = vec![];
        let a = audio(parts);
        for chunk in a.chunks(1000) {
            t.push(chunk, &mut out);
        }
        out
    }

    fn ms(samples: u64) -> u64 {
        samples * 1000 / 16_000
    }

    #[test]
    fn finds_speech_with_preroll_and_hangover() {
        let u = run(&[(0.0, 1_008), (0.9, 800), (0.0, 1_008)], VadConfig::default());
        assert_eq!(u.len(), 1);
        let u = u[0];
        assert_eq!(ms(u.speech_start), 1_008);
        assert_eq!(ms(u.start), 1_008 - 250);
        assert_eq!(ms(u.end), 1_808);
    }

    #[test]
    fn short_dips_stay_in_one_utterance_long_pauses_split() {
        let u = run(&[(0.9, 640), (0.1, 320), (0.9, 640), (0.0, 1_008)], VadConfig::default());
        assert_eq!(u.len(), 1, "320 ms dip is under the 450 ms hang-over");
        let u = run(&[(0.9, 640), (0.1, 800), (0.9, 640), (0.0, 1_008)], VadConfig::default());
        assert_eq!(u.len(), 2);
        // In-between probabilities keep speech going once started.
        let u = run(&[(0.9, 320), (0.4, 800), (0.0, 1_008)], VadConfig::default());
        assert_eq!(u.len(), 1);
        assert_eq!(ms(u[0].end - u[0].speech_start), 1_120);
    }

    #[test]
    fn blips_and_too_little_speech_are_ignored() {
        // Two loud frames never reach start_frames = 3.
        assert!(run(&[(0.9, 32), (0.0, 1_008), (0.9, 32), (0.0, 1_008)], VadConfig::default()).is_empty());
        // 3 frames start speech, but 48 ms < 200 ms of speech.
        assert!(run(&[(0.9, 48), (0.0, 1_008)], VadConfig::default()).is_empty());
    }

    #[test]
    fn long_speech_is_cut_at_the_least_speechy_frame() {
        let cfg = VadConfig { max_ms: 4_000, ..Default::default() };
        let u = run(&[(0.9, 2_400), (0.5, 16), (0.9, 2_400), (0.0, 1_008)], cfg);
        assert_eq!(u.len(), 2, "{u:?}");
        assert_eq!(ms(u[0].end), 2_400, "cut at the 0.5 frame");
        assert_eq!(u[1].start, u[0].end);
        assert_eq!(ms(u[1].end), 4_816);
    }

    #[test]
    fn flush_finishes_an_open_utterance() {
        let mut t = UtteranceTracker::new(Scripted, VadConfig::default());
        let mut out = vec![];
        t.push(&audio(&[(0.9, 640)]), &mut out);
        assert!(out.is_empty() && t.is_speaking());
        t.flush(&mut out);
        assert_eq!(out.len(), 1);
        assert!(!t.is_speaking());
    }
}

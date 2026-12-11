//! Loudness normalisation so meme clips land at a similar volume.

use ebur128::{EbuR128, Mode};

use super::mixer::{ClipPcm, SAMPLE_RATE};

/// Target integrated loudness. Voice chat sits around here.
pub const TARGET_LUFS: f64 = -16.0;
const MAX_BOOST_DB: f64 = 12.0;
const MAX_CUT_DB: f64 = -24.0;
/// Keep sample peaks at or below this after gain (the limiter catches the rest).
const PEAK_CEILING_DBFS: f64 = -0.5;

/// Gain (dB) that brings `pcm` to [`TARGET_LUFS`], or `None` if the clip is
/// too short/quiet to measure.
pub fn normalization_gain_db(pcm: &ClipPcm) -> Option<f32> {
    let mut meter = EbuR128::new(2, SAMPLE_RATE, Mode::I | Mode::SAMPLE_PEAK).ok()?;
    meter.add_frames_f32(pcm.samples()).ok()?;
    let lufs = meter.loudness_global().ok()?;
    if !lufs.is_finite() {
        return None;
    }
    let peak = meter.sample_peak(0).ok()?.max(meter.sample_peak(1).ok()?);
    let mut gain = (TARGET_LUFS - lufs).clamp(MAX_CUT_DB, MAX_BOOST_DB);
    if peak > 0.0 {
        let peak_db = 20.0 * peak.log10();
        gain = gain.min(PEAK_CEILING_DBFS - peak_db).max(MAX_CUT_DB);
    }
    Some(gain as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(amp: f32, secs: f32) -> ClipPcm {
        let n = (SAMPLE_RATE as f32 * secs) as usize;
        ClipPcm::from_interleaved_stereo(
            (0..n)
                .flat_map(|i| {
                    let v = (i as f32 * 1000.0 * std::f32::consts::TAU / SAMPLE_RATE as f32).sin() * amp;
                    [v, v]
                })
                .collect(),
        )
    }

    #[test]
    fn loud_clips_are_cut_and_quiet_clips_boosted() {
        let loud = normalization_gain_db(&sine(0.9, 2.0)).unwrap();
        let quiet = normalization_gain_db(&sine(0.05, 2.0)).unwrap();
        assert!(loud < 0.0, "{loud}");
        assert!(quiet > 0.0, "{quiet}");
        // Boost is limited by the peak ceiling: 0.05 * gain <= ~0.94.
        assert!(0.05 * 10f32.powf(quiet / 20.0) <= 0.95);
    }

    #[test]
    fn silence_and_tiny_clips_are_not_measured() {
        assert_eq!(normalization_gain_db(&sine(0.0, 2.0)), None);
        assert_eq!(normalization_gain_db(&sine(0.5, 0.1)), None);
    }
}

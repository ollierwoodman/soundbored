//! Offline, high-quality resampling of whole clips (rubato FFT resampler).

use anyhow::anyhow;
use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Fft, FixedSync, Resampler};

/// Resample interleaved audio from `from` Hz to `to` Hz.
pub fn resample_interleaved(samples: &[f32], channels: usize, from: u32, to: u32) -> anyhow::Result<Vec<f32>> {
    if from == to || samples.is_empty() {
        return Ok(samples.to_vec());
    }
    let frames = samples.len() / channels;
    let mut resampler =
        Fft::<f32>::new(from as usize, to as usize, 1024, channels, FixedSync::Input).map_err(|e| anyhow!("creating resampler: {e}"))?;
    let input = InterleavedSlice::new(samples, channels, frames).map_err(|e| anyhow!("resampler input: {e}"))?;
    let output = resampler.process_all(&input, frames, None).map_err(|e| anyhow!("resampling: {e}"))?;
    Ok(output.take_data())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_length_by_the_rate_ratio_and_keeps_level() {
        let input: Vec<f32> = (0..44_100)
            .flat_map(|i| {
                let v = (i as f32 * 440.0 * std::f32::consts::TAU / 44_100.0).sin() * 0.5;
                [v, v]
            })
            .collect();
        let out = resample_interleaved(&input, 2, 44_100, 48_000).unwrap();
        let frames = out.len() / 2;
        assert!((frames as i64 - 48_000).abs() <= 2, "{frames}");
        let peak = out[2000..out.len() - 2000].iter().fold(0f32, |m, s| m.max(s.abs()));
        assert!((0.47..0.53).contains(&peak), "{peak}");
    }

    #[test]
    fn same_rate_is_a_copy() {
        assert_eq!(resample_interleaved(&[0.1, 0.2], 2, 48_000, 48_000).unwrap(), vec![0.1, 0.2]);
    }
}

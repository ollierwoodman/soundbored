//! Voice isolation: remove game sounds (gunfire, music, footsteps) from
//! speech before it's transcribed and cut, using DeepFilterNet 3 via the
//! official `deep-filter` command-line tool.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, bail};

use super::dsp::RATE;

pub trait Denoiser: Send {
    /// Clean mono 16-bit 48 kHz speech. The result has the same length.
    fn clean(&mut self, mono48k: &[i16]) -> anyhow::Result<Vec<i16>>;
}

/// Pad with silence or truncate to exactly `len` samples.
pub fn fit_length(mut v: Vec<i16>, len: usize) -> Vec<i16> {
    v.resize(len, 0);
    v
}

/// Runs `deep-filter.exe` on a temporary WAV per utterance.
pub struct DeepFilterTool {
    exe: PathBuf,
    work: PathBuf,
}

impl DeepFilterTool {
    pub fn new(exe: &Path, work_dir: &Path) -> anyhow::Result<Self> {
        if !exe.exists() {
            bail!("DeepFilterNet isn't installed");
        }
        std::fs::create_dir_all(work_dir.join("out")).context("creating the isolation work folder")?;
        Ok(Self { exe: exe.to_path_buf(), work: work_dir.to_path_buf() })
    }
}

/// Write mono 16-bit 48 kHz samples as a WAV file.
pub fn write_mono_wav(path: &Path, samples: &[i16]) -> anyhow::Result<()> {
    let spec = hound::WavSpec { channels: 1, sample_rate: RATE, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
    let mut w = hound::WavWriter::create(path, spec)?;
    for &s in samples {
        w.write_sample(s)?;
    }
    w.finalize()?;
    Ok(())
}

/// Read a mono (or first-channel) WAV of any common sample format as i16.
pub fn read_wav_i16(path: &Path) -> anyhow::Result<Vec<i16>> {
    let r = hound::WavReader::open(path).with_context(|| format!("opening {}", path.display()))?;
    let spec = r.spec();
    let ch = spec.channels.max(1) as usize;
    let all: Vec<i16> = match spec.sample_format {
        hound::SampleFormat::Float => {
            r.into_samples::<f32>().map(|s| s.map(|v| (v.clamp(-1.0, 1.0) * 32_767.0) as i16)).collect::<Result<_, _>>()?
        }
        hound::SampleFormat::Int if spec.bits_per_sample <= 16 => r.into_samples::<i16>().collect::<Result<_, _>>()?,
        hound::SampleFormat::Int => {
            let shift = spec.bits_per_sample.saturating_sub(16);
            r.into_samples::<i32>().map(|s| s.map(|v| (v >> shift) as i16)).collect::<Result<_, _>>()?
        }
    };
    Ok(all.into_iter().step_by(ch).collect())
}

impl Denoiser for DeepFilterTool {
    fn clean(&mut self, mono48k: &[i16]) -> anyhow::Result<Vec<i16>> {
        let input = self.work.join("utterance.wav");
        let output = self.work.join("out").join("utterance.wav");
        let _ = std::fs::remove_file(&output);
        write_mono_wav(&input, mono48k)?;
        let mut cmd = Command::new(&self.exe);
        cmd.arg("-D").arg("-o").arg(self.work.join("out")).arg(&input);
        cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;
            cmd.creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS);
        }
        let mut child = cmd.spawn().context("starting deep-filter")?;
        crate::platform::kill_with_parent(&child);
        let started = Instant::now();
        let status = loop {
            if let Some(s) = child.try_wait()? {
                break s;
            }
            if started.elapsed() > Duration::from_secs(30) {
                let _ = child.kill();
                bail!("deep-filter took too long");
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        if !status.success() {
            bail!("deep-filter failed ({status})");
        }
        let cleaned = read_wav_i16(&output)?;
        let _ = std::fs::remove_file(&input);
        let _ = std::fs::remove_file(&output);
        Ok(fit_length(cleaned, mono48k.len()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_round_trip_and_length_fitting() {
        let dir = std::env::temp_dir().join(format!("soundbored-isolate-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("x.wav");
        write_mono_wav(&path, &[1, -2, 300]).unwrap();
        assert_eq!(read_wav_i16(&path).unwrap(), vec![1, -2, 300]);
        // Float stereo (what other tools may write) reads as the first channel.
        let spec = hound::WavSpec { channels: 2, sample_rate: RATE, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
        let mut w = hound::WavWriter::create(&path, spec).unwrap();
        for v in [0.5f32, 0.0, -1.0, 0.0] {
            w.write_sample(v).unwrap();
        }
        w.finalize().unwrap();
        assert_eq!(read_wav_i16(&path).unwrap(), vec![16_383, -32_767]);
        assert_eq!(fit_length(vec![1, 2, 3], 5), vec![1, 2, 3, 0, 0]);
        assert_eq!(fit_length(vec![1, 2, 3], 2), vec![1, 2]);
        assert!(DeepFilterTool::new(&dir.join("missing.exe"), &dir).is_err());
    }
}

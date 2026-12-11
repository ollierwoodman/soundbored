//! Whisper speech models for player clips: which file each setting uses,
//! and a resumable-safe streaming download (with a mirror fallback for
//! networks where huggingface.co is blocked).

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use anyhow::{Context, bail};

use super::http;
use crate::config::{PlayerClipsConfig, SttModel};

/// Tried in order.
const MODEL_HOSTS: [&str; 2] =
    ["https://huggingface.co/ggerganov/whisper.cpp/resolve/main/", "https://hf-mirror.com/ggerganov/whisper.cpp/resolve/main/"];

/// Biggest model file we'll download.
const MAX_MODEL_BYTES: u64 = 1024 * 1024 * 1024;

pub struct ModelInfo {
    pub file: &'static str,
    pub label: &'static str,
    pub size_mb: u32,
}

pub fn info(model: SttModel) -> Option<ModelInfo> {
    Some(match model {
        SttModel::Fast => ModelInfo { file: "ggml-tiny.en-q5_1.bin", label: "Fast (tiny.en)", size_mb: 32 },
        SttModel::Balanced => ModelInfo { file: "ggml-base.en-q5_1.bin", label: "Balanced (base.en)", size_mb: 60 },
        SttModel::Accurate => ModelInfo { file: "ggml-small.en-q5_1.bin", label: "Accurate (small.en)", size_mb: 190 },
        SttModel::Custom => return None,
    })
}

/// The model file the settings point at (it may not exist yet).
pub fn model_path(models_dir: &Path, cfg: &PlayerClipsConfig) -> Option<PathBuf> {
    match info(cfg.model) {
        Some(i) => Some(models_dir.join(i.file)),
        None => cfg.custom_model.clone(),
    }
}

/// Stream `url` into `dest` via a `.part` file, reporting progress.
fn download_to_file(url: &str, dest: &Path, progress: &AtomicU32) -> anyhow::Result<()> {
    progress.store(0f32.to_bits(), Ordering::Relaxed);
    let mut resp = http::agent()
        .get(url)
        .config()
        .timeout_global(None)
        .timeout_recv_body(Some(std::time::Duration::from_secs(60)))
        .build()
        .call()
        .with_context(|| format!("downloading {url}"))?;
    let total: Option<u64> = resp.headers().get("content-length").and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok());
    let part = dest.with_extension("part");
    let mut file = std::fs::File::create(&part).with_context(|| format!("creating {}", part.display()))?;
    let mut reader = resp.body_mut().with_config().limit(MAX_MODEL_BYTES).reader();
    let mut chunk = vec![0u8; 256 * 1024];
    let mut done: u64 = 0;
    loop {
        let n = reader.read(&mut chunk).context("download interrupted")?;
        if n == 0 {
            break;
        }
        file.write_all(&chunk[..n])?;
        done += n as u64;
        if let Some(t) = total.filter(|&t| t > 0) {
            progress.store((done as f32 / t as f32).min(1.0).to_bits(), Ordering::Relaxed);
        }
    }
    file.flush()?;
    drop(file);
    if total.is_some_and(|t| t != done) || done < 1024 * 1024 {
        let _ = std::fs::remove_file(&part);
        bail!("the download from {url} was incomplete ({done} bytes)");
    }
    std::fs::rename(&part, dest).with_context(|| format!("saving {}", dest.display()))?;
    progress.store(1f32.to_bits(), Ordering::Relaxed);
    Ok(())
}

/// Download a model into `models_dir`, trying each host in turn.
pub fn download(model: SttModel, models_dir: &Path, progress: &AtomicU32) -> anyhow::Result<PathBuf> {
    let info = info(model).context("a custom model can't be downloaded")?;
    std::fs::create_dir_all(models_dir)?;
    let dest = models_dir.join(info.file);
    let mut errors = vec![];
    for host in MODEL_HOSTS {
        match download_to_file(&format!("{host}{}", info.file), &dest, progress) {
            Ok(()) => return Ok(dest),
            Err(e) => {
                tracing::warn!("model download failed: {e:#}");
                errors.push(format!("{e:#}"));
            }
        }
    }
    bail!("couldn't download the speech model: {}", errors.join("; "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_map_to_model_files() {
        let mut cfg = PlayerClipsConfig::default();
        let dir = Path::new("m");
        assert_eq!(model_path(dir, &cfg), Some(dir.join("ggml-base.en-q5_1.bin")));
        cfg.model = SttModel::Fast;
        assert_eq!(model_path(dir, &cfg), Some(dir.join("ggml-tiny.en-q5_1.bin")));
        cfg.model = SttModel::Custom;
        assert_eq!(model_path(dir, &cfg), None);
        cfg.custom_model = Some("x/my.bin".into());
        assert_eq!(model_path(dir, &cfg), Some(PathBuf::from("x/my.bin")));
        // Every built-in model has a DTW preset for word timing.
        for m in [SttModel::Fast, SttModel::Balanced, SttModel::Accurate] {
            let file = info(m).unwrap().file;
            assert!(crate::listen::stt::dtw_preset(Path::new(file)).is_some(), "{file}");
        }
    }
}

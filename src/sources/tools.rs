//! On-demand download of external tools: `yt-dlp` and `deno` (YouTube now
//! requires a JavaScript runtime) for web clips, and whisper.cpp's server
//! plus DeepFilterNet for player clips.

use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use anyhow::{Context, bail};

use super::http;
use crate::config::write_atomic;

#[cfg(windows)]
const YTDLP_URL: &str = "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp.exe";
#[cfg(windows)]
const DENO_URL: &str = "https://github.com/denoland/deno/releases/latest/download/deno-x86_64-pc-windows-msvc.zip";
#[cfg(windows)]
const EXE: &str = ".exe";

#[cfg(not(windows))]
const YTDLP_URL: &str = "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp";
#[cfg(not(windows))]
const DENO_URL: &str = "https://github.com/denoland/deno/releases/latest/download/deno-x86_64-unknown-linux-gnu.zip";
#[cfg(not(windows))]
const EXE: &str = "";

/// whisper.cpp ships Windows binaries only on its nightly ("bNNNN") releases,
/// so a known-good one is pinned. Bump this to update.
#[cfg(windows)]
const WHISPER_URL: &str = "https://github.com/ggml-org/whisper.cpp/releases/download/b5907/whisper-bin-x64.zip";
#[cfg(not(windows))]
const WHISPER_URL: &str = "https://github.com/ggml-org/whisper.cpp/releases/download/b5907/whisper-bin-ubuntu-x64.tar.gz";
#[cfg(windows)]
const DEEP_FILTER_URL: &str =
    "https://github.com/Rikorose/DeepFilterNet/releases/download/v0.5.6/deep-filter-0.5.6-x86_64-pc-windows-msvc.exe";
#[cfg(not(windows))]
const DEEP_FILTER_URL: &str =
    "https://github.com/Rikorose/DeepFilterNet/releases/download/v0.5.6/deep-filter-0.5.6-x86_64-unknown-linux-musl";

const MAX_TOOL_BYTES: u64 = 200 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct ToolPaths {
    pub dir: PathBuf,
    pub ytdlp: PathBuf,
    pub deno: PathBuf,
    pub whisper_dir: PathBuf,
    pub whisper_server: PathBuf,
    pub deep_filter: PathBuf,
}

impl ToolPaths {
    pub fn new(dir: &Path) -> ToolPaths {
        let whisper_dir = dir.join("whisper");
        ToolPaths {
            dir: dir.to_path_buf(),
            ytdlp: dir.join(format!("yt-dlp{EXE}")),
            deno: dir.join(format!("deno{EXE}")),
            whisper_server: whisper_dir.join(format!("whisper-server{EXE}")),
            whisper_dir,
            deep_filter: dir.join(format!("deep-filter{EXE}")),
        }
    }

    /// yt-dlp and deno are both present.
    pub fn ready(&self) -> bool {
        self.ytdlp.exists() && self.deno.exists()
    }

    pub fn whisper_ready(&self) -> bool {
        self.whisper_server.exists() && (!cfg!(windows) || self.whisper_dir.join("whisper.dll").exists())
    }

    pub fn deep_filter_ready(&self) -> bool {
        self.deep_filter.exists()
    }
}

/// Files of the whisper.cpp release we need: the server, its libraries and
/// the per-CPU ggml back-ends it picks from at run time.
pub fn is_whisper_file(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower == format!("whisper-server{EXE}") || lower == "whisper.dll" || (lower.starts_with("ggml") && lower.ends_with(".dll"))
}

/// Download and unpack whisper-server into `paths.whisper_dir`.
#[cfg(windows)]
pub fn install_whisper(paths: &ToolPaths, progress: &AtomicU32) -> anyhow::Result<()> {
    let zip_bytes = fetch_with_progress(WHISPER_URL, progress)?;
    let files = extract_matching(&zip_bytes, is_whisper_file)?;
    if !files.iter().any(|(n, _)| n.eq_ignore_ascii_case("whisper-server.exe")) {
        bail!("the whisper.cpp download didn't contain whisper-server.exe");
    }
    std::fs::create_dir_all(&paths.whisper_dir)?;
    for (name, bytes) in files {
        write_atomic(&paths.whisper_dir.join(&name), &bytes).with_context(|| format!("saving {name}"))?;
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn install_whisper(_paths: &ToolPaths, _progress: &AtomicU32) -> anyhow::Result<()> {
    let _ = WHISPER_URL;
    bail!("player clips aren't supported on this OS yet")
}

pub fn install_deep_filter(paths: &ToolPaths, progress: &AtomicU32) -> anyhow::Result<()> {
    let bytes = fetch_with_progress(DEEP_FILTER_URL, progress)?;
    write_atomic(&paths.deep_filter, &bytes).context("saving deep-filter")?;
    make_executable(&paths.deep_filter)?;
    Ok(())
}

/// The Microsoft C++ runtime DLLs whisper-server needs, if any are missing.
pub fn missing_vc_runtime() -> Vec<&'static str> {
    #[cfg(windows)]
    {
        let system = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        ["vcruntime140.dll", "vcruntime140_1.dll", "msvcp140.dll", "vcomp140.dll"]
            .into_iter()
            .filter(|dll| !system.join("System32").join(dll).exists())
            .collect()
    }
    #[cfg(not(windows))]
    Vec::new()
}

/// Where to get the C++ runtime from.
pub const VC_REDIST_URL: &str = "https://aka.ms/vs/17/release/vc_redist.x64.exe";

/// Download `url` fully, reporting progress (f32 bits, 0.0–1.0).
fn fetch_with_progress(url: &str, progress: &AtomicU32) -> anyhow::Result<Vec<u8>> {
    progress.store(0f32.to_bits(), Ordering::Relaxed);
    let mut resp = http::agent().get(url).call().with_context(|| format!("downloading {url}"))?;
    let total: Option<u64> = resp.headers().get("content-length").and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok());
    let mut reader = resp.body_mut().with_config().limit(MAX_TOOL_BYTES).reader();
    let mut buf = Vec::with_capacity(total.unwrap_or(1 << 20) as usize);
    let mut chunk = [0u8; 64 * 1024];
    loop {
        let n = reader.read(&mut chunk).context("download interrupted")?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(t) = total.filter(|&t| t > 0) {
            progress.store((buf.len() as f32 / t as f32).min(1.0).to_bits(), Ordering::Relaxed);
        }
    }
    progress.store(1f32.to_bits(), Ordering::Relaxed);
    Ok(buf)
}

#[cfg(unix)]
fn make_executable(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
}
#[cfg(not(unix))]
fn make_executable(_: &Path) -> std::io::Result<()> {
    Ok(())
}

pub fn install_ytdlp(paths: &ToolPaths, progress: &AtomicU32) -> anyhow::Result<()> {
    let bytes = fetch_with_progress(YTDLP_URL, progress)?;
    write_atomic(&paths.ytdlp, &bytes).context("saving yt-dlp")?;
    make_executable(&paths.ytdlp)?;
    Ok(())
}

pub fn install_deno(paths: &ToolPaths, progress: &AtomicU32) -> anyhow::Result<()> {
    let zip_bytes = fetch_with_progress(DENO_URL, progress)?;
    let exe = extract_single(&zip_bytes, &format!("deno{EXE}"))?;
    write_atomic(&paths.deno, &exe).context("saving deno")?;
    make_executable(&paths.deno)?;
    Ok(())
}

/// Every file whose base name satisfies `keep`, as (base name, bytes).
fn extract_matching(zip_bytes: &[u8], keep: impl Fn(&str) -> bool) -> anyhow::Result<Vec<(String, Vec<u8>)>> {
    let mut archive = zip::ZipArchive::new(Cursor::new(zip_bytes)).context("reading zip")?;
    let mut out = vec![];
    for i in 0..archive.len() {
        let mut file = archive.by_index(i)?;
        let full = file.name()?.to_string();
        let base = full.rsplit('/').next().unwrap_or_default().to_string();
        if !base.is_empty() && keep(&base) {
            let mut bytes = Vec::with_capacity(file.size() as usize);
            file.read_to_end(&mut bytes)?;
            out.push((base, bytes));
        }
    }
    Ok(out)
}

/// Pull one file (by base name) out of a zip archive held in memory.
fn extract_single(zip_bytes: &[u8], name: &str) -> anyhow::Result<Vec<u8>> {
    let mut archive = zip::ZipArchive::new(Cursor::new(zip_bytes)).context("reading zip")?;
    for i in 0..archive.len() {
        let mut file = archive.by_index(i)?;
        let full = file.name()?.to_string();
        let base = full.rsplit('/').next().unwrap_or_default();
        if base == name {
            let mut out = Vec::with_capacity(file.size() as usize);
            file.read_to_end(&mut out)?;
            return Ok(out);
        }
    }
    bail!("{name} not found in the downloaded archive")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_only_the_whisper_files_we_need() {
        assert!(is_whisper_file(&format!("whisper-server{EXE}")));
        if cfg!(windows) {
            for keep in ["whisper.dll", "ggml.dll", "ggml-base.dll", "ggml-cpu-haswell.dll", "GGML-CPU-X64.DLL"] {
                assert!(is_whisper_file(keep), "{keep}");
            }
        }
        for skip in ["whisper-cli.exe", "llama.dll", "SDL2.dll", "parakeet.dll", "ggml-base.lib", "main.exe"] {
            assert!(!is_whisper_file(skip), "{skip}");
        }
    }

    #[test]
    fn extracts_matching_files_from_a_zip() {
        let mut buf = Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut buf);
            let opts = zip::write::SimpleFileOptions::default();
            for (name, data) in
                [("Release/whisper-server.exe", b"exe".as_slice()), ("Release/llama.dll", b"no"), ("Release/ggml.dll", b"g")]
            {
                zw.start_file(name, opts).unwrap();
                std::io::Write::write_all(&mut zw, data).unwrap();
            }
            zw.finish().unwrap();
        }
        let files = extract_matching(buf.get_ref(), |n| n != "llama.dll").unwrap();
        let names: Vec<&str> = files.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, vec!["whisper-server.exe", "ggml.dll"]);
        assert_eq!(files[0].1, b"exe");
    }
}

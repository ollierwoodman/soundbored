//! yt-dlp integration: search YouTube, and pull audio from YouTube, TikTok,
//! X, Reddit and the many other sites yt-dlp supports.
//!
//! We only ask for AAC-in-MP4 audio, which symphonia can decode, so no
//! ffmpeg is needed. Opus/WebM-only or HLS-only media is reported as
//! unsupported.

use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, bail};
use serde_json::Value;

use super::tools::ToolPaths;

/// AAC-LC first (itag 140), then any m4a, then a muxed mp4 with AAC audio.
pub const FORMAT_CHAIN: &str = "ba[acodec^=mp4a.40.2]/ba[ext=m4a]/b[ext=mp4][acodec^=mp4a]";

#[derive(Clone, Debug, PartialEq)]
pub struct VideoResult {
    pub id: String,
    pub title: String,
    pub url: String,
    pub duration_s: Option<f64>,
    pub channel: Option<String>,
}

/// Parse `yt-dlp "ytsearchN:query" --flat-playlist -J` output.
pub fn parse_search_json(json: &str) -> anyhow::Result<Vec<VideoResult>> {
    let root: Value = serde_json::from_str(json).context("yt-dlp returned invalid JSON")?;
    let entries = root.get("entries").and_then(Value::as_array).context("yt-dlp search output has no entries")?;
    let str_of = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
    Ok(entries
        .iter()
        .filter_map(|e| {
            let id = str_of(e, "id")?;
            let url =
                str_of(e, "url").or_else(|| str_of(e, "webpage_url")).unwrap_or_else(|| format!("https://www.youtube.com/watch?v={id}"));
            Some(VideoResult {
                title: str_of(e, "title").unwrap_or_else(|| id.clone()),
                duration_s: e.get("duration").and_then(Value::as_f64),
                channel: str_of(e, "channel").or_else(|| str_of(e, "uploader")),
                id,
                url,
            })
        })
        .collect())
}

/// Turn yt-dlp's stderr into a short, user-facing error.
pub fn explain_error(stderr: &str) -> String {
    let lower = stderr.to_lowercase();
    if lower.contains("requested format is not available") || lower.contains("no video formats found") {
        return "This media has no AAC audio stream that soundbored can decode yet (it may be Opus/WebM or HLS only).".into();
    }
    if lower.contains("sign in to confirm") || lower.contains("confirm you're not a bot") {
        return "YouTube asked for a sign-in/bot check. Try again later or update yt-dlp in Settings.".into();
    }
    if lower.contains("unsupported url") {
        return "yt-dlp doesn't support this link.".into();
    }
    if lower.contains("file is larger than max-filesize") {
        return "That media is too large (over 200 MB).".into();
    }
    stderr.lines().rev().find(|l| l.contains("ERROR")).unwrap_or("yt-dlp failed").trim().to_string()
}

/// Parse a "[sb] 42.5%" progress line into 0.0–1.0.
fn parse_progress(line: &str) -> Option<f32> {
    let rest = line.trim().strip_prefix("[sb]")?.trim().trim_end_matches('%');
    rest.parse::<f32>().ok().map(|p| (p / 100.0).clamp(0.0, 1.0))
}

pub struct Downloaded {
    pub path: PathBuf,
    pub title: String,
}

pub struct YtDlp {
    tools: ToolPaths,
}

impl YtDlp {
    pub fn new(tools: ToolPaths) -> anyhow::Result<YtDlp> {
        if !tools.ytdlp.exists() {
            bail!("yt-dlp is not installed yet (Settings → Tools)");
        }
        Ok(YtDlp { tools })
    }

    fn command(&self) -> Command {
        let mut cmd = Command::new(&self.tools.ytdlp);
        // Put our tools folder first on PATH so yt-dlp finds deno.exe.
        let mut paths = vec![self.tools.dir.clone()];
        if let Some(existing) = std::env::var_os("PATH") {
            paths.extend(std::env::split_paths(&existing));
        }
        if let Ok(joined) = std::env::join_paths(paths) {
            cmd.env("PATH", joined);
        }
        cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        cmd
    }

    pub fn version(&self) -> Option<String> {
        let out = self.command().arg("--version").output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
    }

    /// Self-update (`yt-dlp -U`). Returns yt-dlp's summary line.
    pub fn update(&self) -> anyhow::Result<String> {
        let out = self.command().arg("-U").output().context("running yt-dlp -U")?;
        let text = String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
        if !out.status.success() {
            bail!(explain_error(&text));
        }
        Ok(text.lines().last().unwrap_or("Updated").trim().to_string())
    }

    pub fn search(&self, query: &str, count: u32) -> anyhow::Result<Vec<VideoResult>> {
        let out = self
            .command()
            .arg(format!("ytsearch{}:{}", count.clamp(1, 30), query))
            .args(["--flat-playlist", "-J", "--no-warnings"])
            .output()
            .context("running yt-dlp")?;
        if !out.status.success() {
            bail!(explain_error(&String::from_utf8_lossy(&out.stderr)));
        }
        parse_search_json(&String::from_utf8_lossy(&out.stdout))
    }

    /// Download the best decodable audio for `url` into `out_dir`.
    /// `progress` receives f32 bits (0.0–1.0); set `cancel` to abort.
    pub fn download_audio(&self, url: &str, out_dir: &Path, progress: &AtomicU32, cancel: &AtomicBool) -> anyhow::Result<Downloaded> {
        std::fs::create_dir_all(out_dir)?;
        let template = out_dir.join("%(id)s.%(ext)s");
        let mut child = self
            .command()
            .args(["-f", FORMAT_CHAIN, "--no-playlist", "--max-filesize", "200M"])
            .arg("-o")
            .arg(&template)
            .args([
                "--print",
                "after_move:[file]%(filepath)s",
                "--print",
                "after_move:[title]%(title)s",
                "--progress",
                "--newline",
                "--progress-template",
                "download:[sb]%(progress._percent_str)s",
                "--no-warnings",
                "--",
                url,
            ])
            .spawn()
            .context("starting yt-dlp")?;

        let lines = Arc::new(Mutex::new(Vec::<String>::new()));
        let pct = Arc::new(AtomicU32::new(0f32.to_bits()));
        let spawn_reader = |pipe: Box<dyn Read + Send>| {
            let lines = Arc::clone(&lines);
            let pct = Arc::clone(&pct);
            std::thread::spawn(move || {
                for line in BufReader::new(pipe).lines().map_while(Result::ok) {
                    if let Some(p) = parse_progress(&line) {
                        pct.store(p.to_bits(), Ordering::Relaxed);
                    } else if let Ok(mut l) = lines.lock() {
                        l.push(line);
                    }
                }
            })
        };
        let readers = [
            spawn_reader(Box::new(child.stdout.take().context("no stdout")?)),
            spawn_reader(Box::new(child.stderr.take().context("no stderr")?)),
        ];

        let status = loop {
            progress.store(pct.load(Ordering::Relaxed), Ordering::Relaxed);
            if cancel.load(Ordering::Relaxed) {
                let _ = child.kill();
                let _ = child.wait();
                bail!("cancelled");
            }
            if let Some(status) = child.try_wait()? {
                break status;
            }
            std::thread::sleep(Duration::from_millis(100));
        };
        for r in readers {
            let _ = r.join();
        }
        let lines = lines.lock().map(|l| l.clone()).unwrap_or_default();
        let all = lines.join("\n");
        if !status.success() {
            bail!(explain_error(&all));
        }
        let path = lines
            .iter()
            .rev()
            .find_map(|l| l.strip_prefix("[file]"))
            .map(PathBuf::from)
            .filter(|p| p.exists())
            .context("yt-dlp finished but no file was produced")?;
        let title = lines.iter().rev().find_map(|l| l.strip_prefix("[title]")).unwrap_or("Downloaded clip").to_string();
        progress.store(1f32.to_bits(), Ordering::Relaxed);
        Ok(Downloaded { path, title })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = include_str!("../../tests/fixtures/ytdlp_search.json");

    #[test]
    fn parses_flat_search_results() {
        let results = parse_search_json(FIXTURE).unwrap();
        assert_eq!(results.len(), 3);
        assert_eq!(results[0].id, "2ZIpFytCSVc");
        assert_eq!(results[0].title, "Bruh Sound Effect #2");
        assert_eq!(results[0].url, "https://www.youtube.com/watch?v=2ZIpFytCSVc");
        assert_eq!(results[0].duration_s, Some(1.0));
        assert_eq!(results[0].channel.as_deref(), Some("Sound Effects"));
        // Missing url/duration/channel fall back sensibly.
        assert_eq!(results[2].url, "https://www.youtube.com/watch?v=abc123def45");
        assert_eq!(results[2].duration_s, None);
        assert_eq!(results[2].channel.as_deref(), Some("Uploader Only"));
    }

    #[test]
    fn rejects_garbage() {
        assert!(parse_search_json("not json").is_err());
        assert!(parse_search_json("{}").is_err());
    }

    #[test]
    fn progress_and_errors() {
        assert_eq!(parse_progress("[sb]  42.5%"), Some(0.425));
        assert_eq!(parse_progress("[sb]100.0%"), Some(1.0));
        assert_eq!(parse_progress("[download] 5%"), None);
        assert!(explain_error("ERROR: [youtube] x: Requested format is not available").contains("AAC"));
        assert_eq!(explain_error("blah\nERROR: something odd\n"), "ERROR: something odd");
    }
}

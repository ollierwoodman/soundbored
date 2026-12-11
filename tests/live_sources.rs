//! Live network checks for the clip sources. Ignored by default because they
//! hit real websites (and the yt-dlp test downloads ~65 MB of tools):
//!
//! ```text
//! SOUNDBORED_TEST_TOOLS=<dir> cargo test --test live_sources -- --ignored --nocapture
//! ```

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32};

use soundbored::audio::decode;
use soundbored::sources::myinstants::{self, SearchPage};
use soundbored::sources::tools::{self, ToolPaths};
use soundbored::sources::ytdlp::YtDlp;

fn work_dir() -> PathBuf {
    std::env::var_os("SOUNDBORED_TEST_TOOLS").map(PathBuf::from).unwrap_or_else(|| std::env::temp_dir().join("soundbored-live-tools"))
}

#[test]
#[ignore = "hits myinstants.com"]
fn myinstants_search_and_decode() {
    let SearchPage::Results(results) = myinstants::search("vine boom", 1).unwrap() else {
        panic!("expected results");
    };
    assert!(!results.is_empty());
    let bytes = soundbored::sources::http::download(&results[0].audio_url, 25 << 20).unwrap();
    let d = decode::decode_bytes(bytes, Some("mp3")).unwrap();
    assert!(d.frames() > 1000);
    assert_eq!(myinstants::search("zzqqxxyyzzkk", 1).unwrap(), SearchPage::End);
}

#[test]
#[ignore = "downloads yt-dlp + deno and hits YouTube"]
fn ytdlp_search_download_and_decode() {
    let dir = work_dir();
    let tools = ToolPaths::new(&dir.join("tools"));
    std::fs::create_dir_all(&tools.dir).unwrap();
    let progress = AtomicU32::new(0);
    if !tools.ytdlp.exists() {
        tools::install_ytdlp(&tools, &progress).unwrap();
    }
    if !tools.deno.exists() {
        tools::install_deno(&tools, &progress).unwrap();
    }
    let y = YtDlp::new(tools).unwrap();
    println!("yt-dlp {}", y.version().expect("yt-dlp --version"));

    let results = y.search("me at the zoo", 3).unwrap();
    println!("search: {:?}", results.iter().map(|r| &r.title).collect::<Vec<_>>());
    assert!(!results.is_empty());

    let cancel = AtomicBool::new(false);
    let got = y.download_audio("https://www.youtube.com/watch?v=jNQXAC9IVRw", &dir.join("dl"), &progress, &cancel).unwrap();
    println!("downloaded {} -> {}", got.title, got.path.display());
    let scan = decode::scan_file(&got.path).unwrap();
    println!("duration {} ms", scan.duration_ms);
    assert!((15_000..25_000).contains(&scan.duration_ms));
    let (pcm, _) = decode::load_clip(&got.path, 1_000, Some(4_000)).unwrap();
    assert!((pcm.duration_ms() as i64 - 3_000).abs() < 50);
}

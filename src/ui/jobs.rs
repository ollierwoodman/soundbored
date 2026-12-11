//! Background work for the UI: clip decoding, web searches, downloads and
//! tool installs. Results come back over a channel and wake the UI.

use eframe::egui;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32};

use crossbeam_channel::{Receiver, Sender};

use crate::audio::decode::{self, Scan};
use crate::audio::loudness;
use crate::audio::mixer::ClipPcm;
use crate::input::keys::Slot;
use crate::library::{ClipId, ClipSource};
use crate::sources::myinstants::SearchPage;
use crate::sources::ytdlp::{Downloaded, VideoResult};

/// Identifies the exact audio a cached clip was decoded from.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct LoadKey {
    pub file: String,
    pub trim_start_ms: u64,
    pub trim_end_ms: Option<u64>,
}

pub struct LoadedClip {
    pub pcm: Arc<ClipPcm>,
    pub duration_ms: Option<u64>,
    pub loudness_db: Option<f32>,
}

/// The file a trim editor works on.
#[derive(Clone, Debug)]
pub struct TrimSource {
    pub path: PathBuf,
    /// Delete the file when the editor closes (temporary downloads).
    pub temporary: bool,
    pub scan: Arc<Scan>,
}

/// Where a trim editor's result should go.
#[derive(Clone, Debug)]
pub enum TrimTarget {
    Existing(ClipId),
    New { name: String, source: ClipSource, url: Option<String>, bind: Option<Slot> },
}

pub enum JobResult {
    ClipLoaded {
        id: ClipId,
        key: LoadKey,
        result: Result<LoadedClip, String>,
    },
    MyInstantsSearch {
        query: String,
        page: u32,
        result: Result<SearchPage, String>,
    },
    YtSearch {
        result: Result<Vec<VideoResult>, String>,
    },
    Preview {
        url: String,
        result: Result<Arc<ClipPcm>, String>,
    },
    /// Bytes fetched for a direct import (MyInstants).
    Fetched {
        url: String,
        name: String,
        bind: Option<Slot>,
        result: Result<Vec<u8>, String>,
    },
    /// Audio scanned and ready for the trim editor.
    ForTrim {
        target: TrimTarget,
        result: Result<TrimSource, String>,
    },
    TrimPreview(Result<Arc<ClipPcm>, String>),
    /// Peak level heard on "CABLE Output" during the wizard's test sound.
    CableProbe(Result<f32, String>),
    ToolsInstalled(Result<(), String>),
    ToolsUpdated(Result<String, String>),
    /// whisper-server, the speech model and DeepFilterNet are downloaded.
    ClipsSetup(Result<(), String>),
    /// A newer release, if any. `manual`: started with "Check now".
    UpdateChecked {
        manual: bool,
        result: Result<Option<crate::update::Release>, String>,
    },
    /// The new exe is in place (not yet running).
    UpdateInstalled(Result<(), String>),
}

/// Shared progress/cancel flags for a long download.
#[derive(Clone, Default)]
pub struct Progress {
    pub fraction: Arc<AtomicU32>,
    pub cancel: Arc<AtomicBool>,
}

impl Progress {
    pub fn get(&self) -> f32 {
        f32::from_bits(self.fraction.load(std::sync::atomic::Ordering::Relaxed))
    }
}

pub struct Jobs {
    tx: Sender<JobResult>,
    pub rx: Receiver<JobResult>,
    loader: Sender<(ClipId, LoadKey, PathBuf)>,
    ctx: egui::Context,
}

impl Jobs {
    pub fn new(ctx: egui::Context) -> Jobs {
        let (tx, rx) = crossbeam_channel::unbounded();
        let (loader, load_rx) = crossbeam_channel::unbounded::<(ClipId, LoadKey, PathBuf)>();
        // One loader thread keeps startup decoding from spawning dozens of threads.
        let loader_tx = tx.clone();
        let loader_ctx = ctx.clone();
        std::thread::Builder::new()
            .name("clip-loader".into())
            .spawn(move || {
                for (id, key, path) in load_rx {
                    let result = decode::load_clip(&path, key.trim_start_ms, key.trim_end_ms)
                        .map(|(pcm, duration_ms)| LoadedClip {
                            loudness_db: loudness::normalization_gain_db(&pcm),
                            pcm: Arc::new(pcm),
                            duration_ms,
                        })
                        .map_err(|e| format!("{e:#}"));
                    if loader_tx.send(JobResult::ClipLoaded { id, key, result }).is_err() {
                        break;
                    }
                    loader_ctx.request_repaint();
                }
            })
            .expect("spawning loader thread");
        Jobs { tx, rx, loader, ctx }
    }

    pub fn load_clip(&self, id: ClipId, key: LoadKey, path: PathBuf) {
        let _ = self.loader.send((id, key, path));
    }

    /// Run `work` on a new thread and deliver its result to the UI.
    pub fn spawn(&self, work: impl FnOnce() -> JobResult + Send + 'static) {
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let result = work();
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }
}

/// Helper: map any error into a display string.
pub fn err_string<T>(r: anyhow::Result<T>) -> Result<T, String> {
    r.map_err(|e| format!("{e:#}"))
}

pub fn decode_for_preview(bytes: Vec<u8>, ext: Option<&str>) -> anyhow::Result<Arc<ClipPcm>> {
    let decoded = decode::decode_bytes(bytes, ext)?;
    Ok(Arc::new(decode::prepare_clip(&decoded, 0, None)?))
}

pub fn scan_download(d: &Downloaded) -> anyhow::Result<TrimSource> {
    match decode::scan_file(&d.path) {
        Ok(scan) => Ok(TrimSource { path: d.path.clone(), temporary: true, scan: Arc::new(scan) }),
        Err(e) => {
            let _ = std::fs::remove_file(&d.path);
            Err(e)
        }
    }
}

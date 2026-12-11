//! Player clips: listen to voice chat, transcribe it locally, and cut what
//! other players say into sound bites for the feed.
//!
//! Threads:
//! - one capture thread per app playing sound ([`capture`]);
//! - the listener thread: per-app history + VAD → utterances, the feed,
//!   the overlay;
//! - the STT worker: voice isolation → whisper-server → bites.

pub mod apps;
pub mod capture;
pub mod dsp;
pub mod feed;
pub mod isolate;
pub mod segment;
pub mod stt;
pub mod utterance;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use arc_swap::ArcSwap;
use crossbeam_channel::{Receiver, Sender};

use crate::config::PlayerClipsConfig;
use crate::hud::OverlayView;
use crate::sources::tools::ToolPaths;
use dsp::{Decimator, History, PER_MS};
use feed::{Bite, FeedStore};
use segment::SegmentConfig;
use stt::{ServerConfig, Transcriber, WhisperServer};
use utterance::{Utterance, UtteranceTracker, VadConfig};

/// Seconds of audio kept per app (bites are cut from this).
const HISTORY_SECONDS: usize = 60;
/// Most bites in the feed.
const FEED_CAP: usize = 50;
/// Rows on the overlay.
const OVERLAY_ROWS: usize = 4;
/// How long a save confirmation stays on the overlay.
const NOTICE_MS: u64 = 4_000;
/// How often the list of apps playing sound is refreshed.
const APP_POLL: Duration = Duration::from_secs(3);
/// A channel whose app stopped playing sound is closed after this long.
const IDLE_CLOSE: Duration = Duration::from_secs(30);

#[derive(Clone, Debug, PartialEq)]
pub enum ListenStatus {
    Off,
    /// Turned on, but whisper-server or the model is missing.
    NeedsSetup,
    Starting,
    Listening,
    Paused,
    Error(String),
}

impl ListenStatus {
    pub fn label(&self) -> String {
        match self {
            ListenStatus::Off => "Off".into(),
            ListenStatus::NeedsSetup => "Needs the speech model".into(),
            ListenStatus::Starting => "Starting…".into(),
            ListenStatus::Listening => "Listening".into(),
            ListenStatus::Paused => "Paused".into(),
            ListenStatus::Error(e) => format!("Error: {e}"),
        }
    }
}

/// An app playing sound right now (as of the last poll).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppState {
    pub exe: String,
    /// Its audio is being captured.
    pub listening: bool,
    /// Someone is talking in it right now.
    pub speaking: bool,
}

/// State other threads read without locking.
pub struct ListenerShared {
    /// Newest first.
    pub feed: ArcSwap<Vec<Arc<Bite>>>,
    pub status: ArcSwap<ListenStatus>,
    pub apps: ArcSwap<Vec<AppState>>,
}

/// Everything the listener needs from the user's settings.
#[derive(Clone, Debug)]
pub struct ListenSettings {
    pub rules: PlayerClipsConfig,
    pub paused: bool,
    pub tools: ToolPaths,
    pub model: Option<PathBuf>,
    /// Scratch folder for voice isolation.
    pub work_dir: PathBuf,
    pub server_log: Option<PathBuf>,
    /// Overlay hint ("Ctrl+Alt+S, Tab to save") and HUD look.
    pub overlay_hint: String,
    pub hud_scale: f32,
    pub hud_text_scale: f32,
    pub hud_opacity: f32,
}

impl ListenSettings {
    fn active(&self) -> bool {
        self.rules.enabled && !self.paused
    }

    fn server_config(&self) -> Option<ServerConfig> {
        let model = self.model.clone()?;
        if !self.tools.whisper_ready() || !model.exists() {
            return None;
        }
        Some(ServerConfig {
            exe: self.tools.whisper_server.clone(),
            dtw: stt::dtw_preset(&model),
            model,
            threads: self.rules.threads,
            log_file: self.server_log.clone(),
        })
    }
}

enum Command {
    Configure(Box<ListenSettings>),
    Dismiss(u64),
    Clear,
    Notice(String),
    Shutdown,
}

/// Shows/hides the overlay (`None` hides it).
pub type OverlaySink = Arc<dyn Fn(Option<Arc<OverlayView>>) + Send + Sync>;
/// Wakes the UI.
pub type Repaint = Arc<dyn Fn() + Send + Sync>;

pub struct Listener {
    handle: ListenerHandle,
    join: Option<JoinHandle<()>>,
}

/// Cheap, cloneable access to a running listener.
#[derive(Clone)]
pub struct ListenerHandle {
    tx: Sender<Command>,
    pub shared: Arc<ListenerShared>,
}

impl ListenerHandle {
    pub fn configure(&self, settings: ListenSettings) {
        let _ = self.tx.send(Command::Configure(Box::new(settings)));
    }

    pub fn dismiss(&self, id: u64) {
        let _ = self.tx.send(Command::Dismiss(id));
    }

    pub fn clear(&self) {
        let _ = self.tx.send(Command::Clear);
    }

    /// Show a short confirmation on the overlay.
    pub fn notice(&self, text: String) {
        let _ = self.tx.send(Command::Notice(text));
    }

    pub fn status(&self) -> ListenStatus {
        (**self.shared.status.load()).clone()
    }

    /// The current feed, newest first.
    pub fn feed(&self) -> Arc<Vec<Arc<Bite>>> {
        self.shared.feed.load_full()
    }
}

impl Listener {
    pub fn start(overlay: OverlaySink, repaint: Repaint) -> Listener {
        let (tx, rx) = crossbeam_channel::unbounded();
        let shared = Arc::new(ListenerShared {
            feed: ArcSwap::from_pointee(Vec::new()),
            status: ArcSwap::from_pointee(ListenStatus::Off),
            apps: ArcSwap::from_pointee(Vec::new()),
        });
        let shared2 = Arc::clone(&shared);
        let join =
            std::thread::Builder::new().name("listener".into()).spawn(move || ListenerThread::new(shared2, overlay, repaint).run(rx)).ok();
        Listener { handle: ListenerHandle { tx, shared }, join }
    }

    /// A listener with no thread: it never captures anything. UI tests
    /// use it (and can fill `shared.feed` themselves).
    pub fn detached() -> Listener {
        let (tx, _rx) = crossbeam_channel::unbounded();
        let shared = Arc::new(ListenerShared {
            feed: ArcSwap::from_pointee(Vec::new()),
            status: ArcSwap::from_pointee(ListenStatus::Off),
            apps: ArcSwap::from_pointee(Vec::new()),
        });
        Listener { handle: ListenerHandle { tx, shared }, join: None }
    }

    pub fn handle(&self) -> ListenerHandle {
        self.handle.clone()
    }
}

impl std::ops::Deref for Listener {
    type Target = ListenerHandle;
    fn deref(&self) -> &ListenerHandle {
        &self.handle
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        let _ = self.handle.tx.send(Command::Shutdown);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

/// One app being listened to.
struct Channel {
    app: AudioAppKey,
    capture: capture::Capture,
    history: History,
    decimator: Decimator,
    tracker: UtteranceTracker<earshot::Detector>,
    isolate: bool,
    last_sound: Instant,
    scratch16: Vec<f32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct AudioAppKey {
    pid: u32,
    exe: String,
}

/// A finished utterance on its way to speech-to-text.
struct Job {
    app: String,
    isolate: bool,
    /// Mono 48 kHz from the utterance start (incl. pre-roll) to "now".
    audio: Vec<i16>,
    speech_start_ms: u32,
    speech_end_ms: u32,
}

/// A bite cut by the STT worker.
struct NewBite {
    text: String,
    app: String,
    pcm: Vec<i16>,
}

struct ListenerThread {
    shared: Arc<ListenerShared>,
    overlay: OverlaySink,
    repaint: Repaint,
    settings: Option<ListenSettings>,
    channels: Vec<Channel>,
    feed: FeedStore,
    next_id: AtomicU64,
    clock: Instant,
    worker: Option<Worker>,
    last_poll: Option<Instant>,
    /// Apps playing sound at the last poll.
    playing: Vec<capture::AudioApp>,
    notice: Option<(String, u64)>,
    last_overlay: Option<Arc<OverlayView>>,
}

struct Worker {
    jobs: Sender<Job>,
    results: Receiver<NewBite>,
    join: JoinHandle<()>,
}

impl ListenerThread {
    fn new(shared: Arc<ListenerShared>, overlay: OverlaySink, repaint: Repaint) -> Self {
        Self {
            shared,
            overlay,
            repaint,
            settings: None,
            channels: Vec::new(),
            feed: FeedStore::new(FEED_CAP, 10 * 60_000),
            next_id: AtomicU64::new(1),
            clock: Instant::now(),
            worker: None,
            last_poll: None,
            playing: Vec::new(),
            notice: None,
            last_overlay: None,
        }
    }

    fn now_ms(&self) -> u64 {
        self.clock.elapsed().as_millis() as u64
    }

    fn set_status(&self, status: ListenStatus) {
        if **self.shared.status.load() != status {
            self.shared.status.store(Arc::new(status));
            (self.repaint)();
        }
    }

    fn run(mut self, rx: Receiver<Command>) {
        let mut last_tick = Instant::now();
        loop {
            match rx.recv_timeout(Duration::from_millis(20)) {
                Ok(Command::Shutdown) | Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
                Ok(Command::Configure(s)) => self.configure(*s),
                Ok(Command::Dismiss(id)) => {
                    if self.feed.dismiss(id) {
                        self.publish_feed();
                    }
                }
                Ok(Command::Clear) => {
                    self.feed.clear();
                    self.publish_feed();
                }
                Ok(Command::Notice(text)) => {
                    self.notice = Some((text, self.now_ms()));
                    self.update_overlay();
                }
                Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
            }
            self.pump_audio();
            self.collect_bites();
            if last_tick.elapsed() >= Duration::from_millis(250) {
                last_tick = Instant::now();
                self.housekeeping();
            }
        }
        // Don't wait for an in-flight transcription on exit: closing the job
        // channel ends the worker, and the job object kills whisper-server
        // when soundbored exits anyway.
        self.channels.clear();
        if let Some(w) = self.worker.take() {
            drop(w.jobs);
        }
        (self.overlay)(None);
    }

    fn configure(&mut self, settings: ListenSettings) {
        let was_active = self.settings.as_ref().is_some_and(ListenSettings::active);
        let old_server = self.settings.as_ref().and_then(ListenSettings::server_config);
        let new_server = settings.server_config();
        let keep_ms = settings.rules.keep_minutes.clamp(1, 120) * 60_000;
        self.feed.set_limits(FEED_CAP, keep_ms);
        let enabled = settings.rules.enabled;
        let active = settings.active();
        self.settings = Some(settings);

        if !enabled {
            self.stop_listening();
            self.feed.clear();
            self.publish_feed();
            self.set_status(ListenStatus::Off);
            return;
        }
        if !active {
            self.stop_listening();
            self.set_status(ListenStatus::Paused);
            return;
        }
        let Some(server) = new_server.clone() else {
            self.stop_listening();
            self.set_status(ListenStatus::NeedsSetup);
            return;
        };
        if !was_active || old_server != new_server || self.worker.is_none() {
            self.stop_worker();
            self.start_worker(server);
        }
        // Apply listen/isolate changes to open channels.
        let rules = self.settings.as_ref().map(|s| s.rules.clone()).unwrap_or_default();
        self.channels.retain(|c| apps::rule_for(&rules, &c.app.exe).listen);
        for c in &mut self.channels {
            c.isolate = apps::rule_for(&rules, &c.app.exe).isolate;
        }
        self.last_poll = None;
    }

    fn start_worker(&mut self, server: ServerConfig) {
        let (jobs_tx, jobs_rx) = crossbeam_channel::bounded::<Job>(16);
        let (res_tx, res_rx) = crossbeam_channel::unbounded::<NewBite>();
        let shared = Arc::clone(&self.shared);
        let repaint = Arc::clone(&self.repaint);
        let settings = self.settings.clone().expect("configured");
        self.set_status(ListenStatus::Starting);
        let join = std::thread::Builder::new()
            .name("stt".into())
            .spawn(move || stt_worker(server, settings, jobs_rx, res_tx, shared, repaint))
            .expect("spawning the speech-to-text thread");
        self.worker = Some(Worker { jobs: jobs_tx, results: res_rx, join });
    }

    fn stop_worker(&mut self) {
        if let Some(w) = self.worker.take() {
            drop(w.jobs);
            let _ = w.join.join();
        }
    }

    fn stop_listening(&mut self) {
        self.channels.clear();
        self.stop_worker();
        self.playing.clear();
        self.shared.apps.store(Arc::new(Vec::new()));
    }

    /// Open channels for apps that started playing sound; close idle ones.
    fn refresh_channels(&mut self) {
        let Some(settings) = &self.settings else { return };
        let rules = settings.rules.clone();
        let playing = match capture::audio_apps() {
            Ok(a) => a,
            Err(e) => {
                tracing::debug!("listing audio apps failed: {e:#}");
                return;
            }
        };
        self.playing = playing.clone();
        let now = Instant::now();
        for c in &mut self.channels {
            if playing.iter().any(|a| a.pid == c.app.pid) {
                c.last_sound = now;
            }
        }
        self.channels.retain(|c| !c.capture.failed() && now.duration_since(c.last_sound) < IDLE_CLOSE);
        for app in playing {
            let rule = apps::rule_for(&rules, &app.exe);
            if !rule.listen || self.channels.iter().any(|c| c.app.pid == app.pid) {
                continue;
            }
            match capture::start_capture(app.pid) {
                Ok(capture) => {
                    tracing::info!("listening to {}", app.exe);
                    self.channels.push(Channel {
                        app: AudioAppKey { pid: app.pid, exe: app.exe.clone() },
                        capture,
                        history: History::new(HISTORY_SECONDS * dsp::RATE as usize),
                        decimator: Decimator::new(),
                        tracker: UtteranceTracker::new(earshot::Detector::default(), VadConfig::default()),
                        isolate: rule.isolate,
                        last_sound: now,
                        scratch16: Vec::new(),
                    });
                }
                Err(e) => tracing::warn!("can't capture {}: {e:#}", app.exe),
            }
        }
    }

    /// Feed captured audio through each channel's VAD; queue utterances.
    fn pump_audio(&mut self) {
        let Some(worker) = &self.worker else {
            // Not listening: drop whatever was captured.
            for c in &self.channels {
                while c.capture.rx.try_recv().is_ok() {}
            }
            return;
        };
        for c in &mut self.channels {
            let mut utterances: Vec<Utterance> = vec![];
            while let Ok(chunk) = c.capture.rx.try_recv() {
                c.history.push(&chunk);
                c.scratch16.clear();
                c.decimator.process(&chunk, &mut c.scratch16);
                c.tracker.push(&c.scratch16, &mut utterances);
            }
            for u in utterances {
                let start48 = u.start * 3;
                let Some(audio) = c.history.copy(start48, c.history.end()) else { continue };
                let job = Job {
                    app: apps::pretty_name(&c.app.exe),
                    isolate: c.isolate,
                    speech_start_ms: ((u.speech_start - u.start) * 1000 / dsp::STT_RATE as u64) as u32,
                    speech_end_ms: ((u.end - u.start) * 1000 / dsp::STT_RATE as u64) as u32,
                    audio,
                };
                if worker.jobs.try_send(job).is_err() {
                    tracing::debug!("speech-to-text is behind; dropped an utterance");
                }
            }
        }
    }

    fn collect_bites(&mut self) {
        let Some(worker) = &self.worker else { return };
        let mut added = false;
        while let Ok(b) = worker.results.try_recv() {
            let bite = Bite {
                id: self.next_id.fetch_add(1, Ordering::Relaxed),
                text: b.text,
                app: b.app,
                pcm: Arc::from(b.pcm),
                heard_ms: self.now_ms(),
                heard_at: Instant::now(),
            };
            added |= self.feed.push(bite);
        }
        if added {
            self.publish_feed();
        }
    }

    fn publish_feed(&mut self) {
        self.shared.feed.store(Arc::new(self.feed.items().to_vec()));
        self.update_overlay();
        (self.repaint)();
    }

    fn housekeeping(&mut self) {
        let active = self.settings.as_ref().is_some_and(ListenSettings::active) && self.worker.is_some();
        if active && self.last_poll.is_none_or(|t| t.elapsed() >= APP_POLL) {
            self.last_poll = Some(Instant::now());
            self.refresh_channels();
        }
        if self.feed.expire(self.now_ms()) {
            self.publish_feed();
        } else {
            self.update_overlay();
        }
        let mut apps: Vec<AppState> = vec![];
        for app in &self.playing {
            let channel = self.channels.iter().find(|c| c.app.pid == app.pid);
            let speaking = channel.is_some_and(|c| c.tracker.is_speaking());
            match apps.iter_mut().find(|a| a.exe == app.exe) {
                Some(a) => {
                    a.listening |= channel.is_some();
                    a.speaking |= speaking;
                }
                None => apps.push(AppState { exe: app.exe.clone(), listening: channel.is_some(), speaking }),
            }
        }
        if **self.shared.apps.load() != apps {
            self.shared.apps.store(Arc::new(apps));
            (self.repaint)();
        }
    }

    fn update_overlay(&mut self) {
        let now = self.now_ms();
        let view = self.settings.as_ref().and_then(|s| {
            if !s.rules.enabled || !s.rules.overlay {
                return None;
            }
            let fresh_ms = s.rules.overlay_seconds.clamp(3, 120) * 1000;
            let items: Vec<(String, String)> = self
                .feed
                .items()
                .iter()
                .filter(|b| now.saturating_sub(b.heard_ms) < fresh_ms)
                .take(OVERLAY_ROWS)
                .map(|b| (b.text.clone(), b.app.clone()))
                .collect();
            let notice = self.notice.as_ref().filter(|(_, at)| now.saturating_sub(*at) < NOTICE_MS).map(|(t, _)| t.clone());
            if items.is_empty() && notice.is_none() {
                return None;
            }
            Some(Arc::new(OverlayView {
                items,
                hint: s.overlay_hint.clone(),
                notice,
                position: s.rules.overlay_position,
                scale: s.hud_scale,
                text_scale: s.hud_text_scale,
                opacity: s.hud_opacity,
            }))
        });
        if view != self.last_overlay {
            self.last_overlay = view.clone();
            (self.overlay)(view);
        }
    }
}

/// Speech-to-text worker: owns whisper-server and the voice isolator.
fn stt_worker(
    server_cfg: ServerConfig,
    settings: ListenSettings,
    jobs: Receiver<Job>,
    results: Sender<NewBite>,
    shared: Arc<ListenerShared>,
    repaint: Repaint,
) {
    let set_status = |s: ListenStatus| {
        if **shared.status.load() != s {
            shared.status.store(Arc::new(s));
            repaint();
        }
    };
    let seg = SegmentConfig { max_ms: settings.rules.max_bite_ms.clamp(1_000, 15_000) as u32, ..Default::default() };
    let mut denoiser: Option<Box<dyn isolate::Denoiser>> = None;
    let mut warned_isolation = false;
    let backoff = [2u64, 10, 60];
    let mut failures = 0usize;
    'outer: loop {
        set_status(ListenStatus::Starting);
        let mut server = match WhisperServer::start(&server_cfg) {
            Ok(s) => {
                failures = 0;
                set_status(ListenStatus::Listening);
                s
            }
            Err(e) => {
                tracing::error!("whisper-server failed to start: {e:#}");
                let Some(&wait) = backoff.get(failures) else {
                    set_status(ListenStatus::Error(format!("{e:#}")));
                    // Wait for the listener to stop us, dropping work meanwhile.
                    while jobs.recv().is_ok() {}
                    return;
                };
                failures += 1;
                set_status(ListenStatus::Error(format!("{e:#} — retrying in {wait} s")));
                let until = Instant::now() + Duration::from_secs(wait);
                while Instant::now() < until {
                    match jobs.recv_timeout(Duration::from_millis(200)) {
                        Err(crossbeam_channel::RecvTimeoutError::Disconnected) => return,
                        _ => continue,
                    }
                }
                continue 'outer;
            }
        };
        loop {
            let Ok(first) = jobs.recv() else { return };
            let mut batch = vec![first];
            while let Ok(j) = jobs.try_recv() {
                batch.push(j);
            }
            // Voice isolation (game sounds out) before transcription.
            for job in &mut batch {
                if !job.isolate {
                    continue;
                }
                if denoiser.is_none() && settings.tools.deep_filter_ready() {
                    match isolate::DeepFilterTool::new(&settings.tools.deep_filter, &settings.work_dir) {
                        Ok(d) => denoiser = Some(Box::new(d)),
                        Err(e) => tracing::warn!("voice isolation unavailable: {e:#}"),
                    }
                }
                match denoiser.as_mut() {
                    Some(d) => match d.clean(&job.audio) {
                        Ok(clean) => job.audio = clean,
                        Err(e) => tracing::warn!("voice isolation failed: {e:#}"),
                    },
                    None if !warned_isolation => {
                        warned_isolation = true;
                        tracing::warn!("voice isolation requested but DeepFilterNet isn't installed");
                    }
                    None => {}
                }
            }
            let pcm16: Vec<Vec<f32>> = batch
                .iter()
                .map(|j| {
                    let mut out = Vec::with_capacity(j.audio.len() / 3 + 1);
                    Decimator::new().process(&j.audio, &mut out);
                    out
                })
                .collect();
            let mut i = 0;
            while i < batch.len() {
                let refs: Vec<&[f32]> = pcm16[i..].iter().map(Vec::as_slice).collect();
                let (packed, n) = stt::pack(&refs, stt::PACK_MAX_MS);
                match server.transcribe(&packed.audio) {
                    Ok(segments) => {
                        for (k, t) in stt::unpack(&segments, &packed).into_iter().enumerate() {
                            for bite in cut_bites(&batch[i + k], &t, &seg) {
                                let _ = results.send(bite);
                            }
                        }
                    }
                    Err(e) => {
                        tracing::warn!("transcription failed: {e:#}");
                        if !server.alive() {
                            failures += 1;
                            continue 'outer;
                        }
                    }
                }
                i += n;
            }
        }
    }
}

/// The whole pipeline over a recording (mono 48 kHz): VAD → optional voice
/// isolation → speech-to-text → bites, as (text, mono 48 kHz audio). Used
/// by the end-to-end tests; the live listener does the same incrementally.
pub fn offline_bites(
    audio48: &[i16],
    stt: &mut dyn Transcriber,
    mut denoiser: Option<&mut dyn isolate::Denoiser>,
    max_bite_ms: u32,
) -> anyhow::Result<Vec<(String, Vec<i16>)>> {
    let mut history = History::new(audio48.len() + 1);
    history.push(audio48);
    let mut pcm16 = Vec::with_capacity(audio48.len() / 3 + 16_000);
    Decimator::new().process(audio48, &mut pcm16);
    // Trailing silence so the last utterance ends.
    pcm16.extend(std::iter::repeat_n(0.0, dsp::STT_RATE as usize));
    let mut tracker = UtteranceTracker::new(earshot::Detector::default(), VadConfig::default());
    let mut utterances = vec![];
    tracker.push(&pcm16, &mut utterances);
    tracker.flush(&mut utterances);
    let seg = SegmentConfig { max_ms: max_bite_ms, ..Default::default() };
    let mut out = vec![];
    for u in utterances {
        let end = (u.end * 3 + 450 * PER_MS).min(history.end());
        let Some(mut audio) = history.copy(u.start * 3, end) else { continue };
        if let Some(d) = denoiser.as_deref_mut() {
            audio = d.clean(&audio)?;
        }
        let mut a16 = Vec::with_capacity(audio.len() / 3 + 1);
        Decimator::new().process(&audio, &mut a16);
        let segments = stt.transcribe(&a16)?;
        let t = stt::transcript_between(&segments, 0, u32::MAX);
        let job = Job {
            app: String::new(),
            isolate: false,
            audio,
            speech_start_ms: ((u.speech_start - u.start) * 1000 / dsp::STT_RATE as u64) as u32,
            speech_end_ms: ((u.end - u.start) * 1000 / dsp::STT_RATE as u64) as u32,
        };
        out.extend(cut_bites(&job, &t, &seg).into_iter().map(|b| (b.text, b.pcm)));
    }
    Ok(out)
}

/// Turn one transcribed utterance into bites of audio.
fn cut_bites(job: &Job, t: &segment::Transcript, cfg: &SegmentConfig) -> Vec<NewBite> {
    if !segment::accept(t) {
        return vec![];
    }
    let spans = segment::bites(t, job.speech_start_ms, job.speech_end_ms, cfg);
    let radius = (PER_MS * 60) as usize;
    spans
        .into_iter()
        .filter_map(|span| {
            let to_samples = |ms: u32| (ms as u64 * PER_MS) as usize;
            let s = dsp::snap_to_quiet(&job.audio, to_samples(span.start_ms), radius).min(job.audio.len());
            let e = dsp::snap_to_quiet(&job.audio, to_samples(span.end_ms), radius).min(job.audio.len());
            if e <= s || ((e - s) as u64) < cfg.min_ms as u64 * PER_MS {
                return None;
            }
            let mut pcm = job.audio[s..e].to_vec();
            dsp::fade_edges(&mut pcm, 8);
            Some(NewBite { text: span.text, app: job.app.clone(), pcm })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use segment::{Transcript, Word};

    #[test]
    fn cuts_bites_out_of_job_audio() {
        // 2 s of "speech" (a tone) from 250 ms to 1.25 s, then silence.
        let mut audio = vec![0i16; 2 * 48_000];
        for (i, s) in audio.iter_mut().enumerate().take(60_000).skip(12_000) {
            *s = ((i as f32 * 0.05).sin() * 8_000.0) as i16;
        }
        let job = Job { app: "Discord".into(), isolate: false, audio, speech_start_ms: 250, speech_end_ms: 1_250 };
        let t = Transcript {
            words: vec![
                Word { text: "No".into(), start_ms: 260, end_ms: 600, p: 0.9 },
                Word { text: "way!".into(), start_ms: 640, end_ms: 1_240, p: 0.9 },
            ],
            no_speech: 0.0,
            avg_logprob: -0.2,
        };
        let bites = cut_bites(&job, &t, &SegmentConfig::default());
        assert_eq!(bites.len(), 1);
        let b = &bites[0];
        assert_eq!(b.text, "No way!");
        assert_eq!(b.app, "Discord");
        // ~130 ms → ~1450 ms, snapped into the quiet edges.
        let ms = b.pcm.len() as u64 / PER_MS;
        assert!((1_200..=1_450).contains(&ms), "{ms} ms");
        assert_eq!(b.pcm[0], 0, "faded in");

        let mut silent = t.clone();
        silent.no_speech = 0.9;
        silent.words.iter_mut().for_each(|w| w.p = 0.3);
        assert!(cut_bites(&job, &silent, &SegmentConfig::default()).is_empty());
    }
}

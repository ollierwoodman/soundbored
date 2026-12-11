//! Starts and owns everything that keeps running while the window is hidden:
//! the audio engine, the keyboard hook and the HUD. The UI publishes a
//! [`Snapshot`] whenever the board/config changes; the hook thread reads it
//! lock-free when a hotkey fires.

use std::path::PathBuf;
use std::sync::Arc;

use arc_swap::ArcSwap;
use crossbeam_channel::{Receiver, Sender};

use crate::audio::engine::{AudioEngine, EngineCommand};
use crate::audio::mixer::ClipPcm;
use crate::config::{AudioConfig, Config};
use crate::hud::model::SEARCH_ROWS;
use crate::hud::{FeedItem, FeedView, HudContent, SearchItem, SearchView};
use crate::input::chord::{Action, MachineConfig};
use crate::input::keys::{KeyCode, SLOT_COUNT, Slot};
use crate::listen::feed::{Bite, FeedSession};
use crate::listen::{ListenSettings, ListenStatus, Listener, ListenerHandle, OverlaySink};
use crate::ptt::{PttConfig, PttShared};

/// What a slot plays.
#[derive(Clone)]
pub struct SlotPlay {
    pub pcm: Arc<ClipPcm>,
    pub gain: f32,
}

/// A library clip as HUD search sees it.
#[derive(Clone, Debug)]
pub struct SearchEntry {
    pub name: String,
    pub name_lower: String,
    /// Lowercase tag names.
    pub tags_lower: Vec<String>,
    pub added: u64,
    /// Label of the key it's bound to, if any.
    pub key: Option<String>,
    /// Colour of its primary tag, if it has one.
    pub color: Option<[u8; 3]>,
    pub path: PathBuf,
    pub trim_start_ms: u64,
    pub trim_end_ms: Option<u64>,
    /// Linear playback gain (user gain, plus loudness normalisation if known).
    pub gain: f32,
    /// Normalisation is on but this clip hasn't been measured yet.
    pub measure_loudness: bool,
    /// Already decoded (bound clips); others decode on demand.
    pub pcm: Option<Arc<ClipPcm>>,
}

/// Everything the hotkey path needs, swapped atomically by the UI.
pub struct Snapshot {
    pub slots: Vec<Option<SlotPlay>>,
    pub hud: Arc<HudContent>,
    pub library: Vec<SearchEntry>,
    pub exclusive: bool,
    pub fullscreen_cue: bool,
}

impl Default for Snapshot {
    fn default() -> Self {
        Self {
            slots: vec![None; SLOT_COUNT],
            hud: Arc::new(HudContent::default()),
            library: Vec::new(),
            exclusive: true,
            fullscreen_cue: true,
        }
    }
}

/// HUD search state, owned by the hotkey thread's action handler.
#[derive(Default)]
struct SearchSession {
    query: String,
    results: Vec<usize>,
    selected: usize,
}

impl SearchSession {
    fn refresh(&mut self, snap: &Snapshot) {
        let candidates: Vec<crate::search::Candidate> =
            snap.library.iter().map(|e| crate::search::Candidate { name: &e.name_lower, tags: &e.tags_lower, added: e.added }).collect();
        self.results = crate::search::rank(&candidates, &self.query, SEARCH_ROWS);
        self.selected = 0;
    }

    fn step(&mut self, delta: i8) {
        if self.results.is_empty() {
            return;
        }
        let last = self.results.len() as i64 - 1;
        self.selected = (self.selected as i64 + delta as i64).clamp(0, last) as usize;
    }

    fn view(&self, snap: &Snapshot) -> Arc<SearchView> {
        Arc::new(SearchView {
            query: self.query.clone(),
            items: self
                .results
                .iter()
                .filter_map(|&i| snap.library.get(i))
                .map(|e| SearchItem { name: e.name.clone(), key: e.key.clone(), color: e.color })
                .collect(),
            selected: self.selected,
            library_empty: snap.library.is_empty(),
            position: snap.hud.position,
            scale: snap.hud.scale,
            text_scale: snap.hud.text_scale,
            opacity: snap.hud.opacity,
        })
    }

    fn current<'a>(&self, snap: &'a Snapshot) -> Option<&'a SearchEntry> {
        self.results.get(self.selected).and_then(|&i| snap.library.get(i))
    }
}

/// Play a library clip into voice chat, decoding it first if needed.
fn play_entry(engine: &Sender<EngineCommand>, entry: &SearchEntry, exclusive: bool) {
    if let Some(pcm) = &entry.pcm {
        let _ = engine.send(EngineCommand::Play { pcm: Arc::clone(pcm), gain: entry.gain, exclusive });
        return;
    }
    let (engine, entry) = (engine.clone(), entry.clone());
    std::thread::spawn(move || match crate::audio::decode::load_clip(&entry.path, entry.trim_start_ms, entry.trim_end_ms) {
        Ok((pcm, _)) => {
            let mut gain = entry.gain;
            if entry.measure_loudness
                && let Some(db) = crate::audio::loudness::normalization_gain_db(&pcm)
            {
                gain *= crate::library::db_to_linear(db);
            }
            let _ = engine.send(EngineCommand::Play { pcm: Arc::new(pcm), gain, exclusive });
        }
        Err(e) => tracing::warn!("couldn't play “{}” from search: {e:#}", entry.name),
    });
}

/// What the HUD feed view says when there are no bites to show.
pub fn empty_feed_text(status: &ListenStatus) -> String {
    match status {
        ListenStatus::Off => "Player clips are off — turn them on in soundbored's Settings.".into(),
        ListenStatus::NeedsSetup => "Finish setting up player clips in soundbored's Settings.".into(),
        ListenStatus::Starting => "Starting speech-to-text…".into(),
        ListenStatus::Listening => "Nothing yet — bites appear here when someone talks.".into(),
        ListenStatus::Paused => "Listening is paused.".into(),
        ListenStatus::Error(e) => format!("Player clips stopped: {e}"),
    }
}

/// The HUD feed view for the current selection.
fn feed_view(session: &mut FeedSession, items: &[Arc<Bite>], snap: &Snapshot, status: &ListenStatus) -> Arc<FeedView> {
    let (list, selected) = session.visible(items);
    Arc::new(FeedView {
        items: list
            .iter()
            .map(|b| FeedItem {
                text: b.text.clone(),
                app: b.app.clone(),
                duration_ms: b.duration_ms(),
                age_s: b.heard_at.elapsed().as_secs(),
            })
            .collect(),
        selected,
        empty_text: empty_feed_text(status),
        position: snap.hud.position,
        scale: snap.hud.scale,
        text_scale: snap.hud.text_scale,
        opacity: snap.hud.opacity,
    })
}

/// Events for the UI thread.
#[derive(Clone, Debug)]
pub enum CoreEvent {
    Played(Slot),
    Recorded(Vec<KeyCode>),
    /// Keys heard so far while recording a chord.
    RecordProgress(Vec<KeyCode>),
    RecordCancelled,
    /// Recording started but no key press reached the hook.
    RecordTimedOut,
    /// Save a player-clip bite to the library (and bind it to `slot`).
    SaveBite {
        bite: Arc<Bite>,
        slot: Option<Slot>,
    },
    /// The HUD opened (the setup wizard's "try your hotkey" step listens for it).
    HudOpened,
}

/// Which parts of the core to start. The app starts everything; UI tests
/// start nothing that touches the system (no keyboard hook, no HUD window,
/// no audio devices), so they can run while soundbored itself is running.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CoreOptions {
    pub hotkeys: bool,
    pub hud: bool,
    pub audio: bool,
}

impl CoreOptions {
    pub const FULL: CoreOptions = CoreOptions { hotkeys: true, hud: true, audio: true };
    pub const HEADLESS: CoreOptions = CoreOptions { hotkeys: false, hud: false, audio: false };
}

pub struct Core {
    pub engine: AudioEngine,
    snapshot: Arc<ArcSwap<Snapshot>>,
    pub events: Receiver<CoreEvent>,
    events_tx: Sender<CoreEvent>,
    /// Set if the global hotkey could not be installed.
    pub hotkey_error: Option<String>,
    pub listener: Listener,
    #[cfg(windows)]
    hook: Option<crate::input::hook_win::KeyboardHook>,
    #[cfg(windows)]
    hud: Option<crate::hud::win32::Hud>,
}

impl Core {
    /// `repaint` wakes the UI (e.g. `egui::Context::request_repaint`).
    pub fn start(config: &Config, repaint: Arc<dyn Fn() + Send + Sync>) -> Core {
        Core::start_with(config, repaint, CoreOptions::FULL)
    }

    pub fn start_with(config: &Config, repaint: Arc<dyn Fn() + Send + Sync>, options: CoreOptions) -> Core {
        let ptt = Arc::new(PttShared::default());
        let engine = if options.audio {
            AudioEngine::start(config.audio.clone(), config.push_to_talk.clone(), Arc::clone(&ptt), Arc::new(crate::platform::inject_ptt))
        } else {
            AudioEngine::detached()
        };
        let snapshot = Arc::new(ArcSwap::from_pointee(Snapshot::default()));
        let (events_tx, events) = crossbeam_channel::unbounded();
        #[cfg(windows)]
        let hud = if options.hud {
            match crate::hud::win32::Hud::start() {
                Ok(h) => Some(h),
                Err(e) => {
                    tracing::error!("HUD unavailable: {e:#}");
                    None
                }
            }
        } else {
            None
        };
        #[cfg(windows)]
        let overlay: OverlaySink = match hud.as_ref().map(crate::hud::win32::Hud::sender) {
            Some(sender) => Arc::new(move |view| sender.overlay(view)),
            None => Arc::new(|_| {}),
        };
        #[cfg(not(windows))]
        let overlay: OverlaySink = Arc::new(|_| {});
        // The listener captures other apps' audio: off in headless mode.
        let listener = if options.audio { Listener::start(overlay, Arc::clone(&repaint)) } else { Listener::detached() };
        let mut core = Core {
            engine,
            snapshot,
            events,
            events_tx,
            hotkey_error: None,
            listener,
            #[cfg(windows)]
            hook: None,
            #[cfg(windows)]
            hud,
        };
        if options.hotkeys {
            core.start_hotkeys(config.machine_config(), config.push_to_talk.watched_key(), ptt, repaint);
        }
        core
    }

    #[cfg(windows)]
    fn start_hotkeys(
        &mut self,
        machine: MachineConfig,
        ptt_key: Option<KeyCode>,
        ptt: Arc<PttShared>,
        repaint: Arc<dyn Fn() + Send + Sync>,
    ) {
        use crate::hud::win32::Hud;
        use crate::input::hook_win::KeyboardHook;

        let hud_sender = self.hud.as_ref().map(Hud::sender);
        let listener = self.listener.handle();
        let mut feed = FeedSession::default();
        let snapshot = Arc::clone(&self.snapshot);
        let engine = self.engine.sender();
        let events = self.events_tx.clone();
        let cue = Arc::new(crate::audio::engine::cue_tone());
        let mut search = SearchSession::default();
        let on_action = move |action: Action| {
            let snap = snapshot.load();
            match action {
                Action::SearchStart => {
                    search.query.clear();
                    search.refresh(&snap);
                    if let Some(h) = &hud_sender {
                        h.search(search.view(&snap));
                    }
                }
                Action::SearchQuery(q) => {
                    search.query = q.as_string();
                    search.refresh(&snap);
                    if let Some(h) = &hud_sender {
                        h.search(search.view(&snap));
                    }
                }
                Action::SearchMove(delta) => {
                    search.step(delta);
                    if let Some(h) = &hud_sender {
                        h.search(search.view(&snap));
                    }
                }
                Action::SearchConfirm => {
                    if let Some(entry) = search.current(&snap) {
                        play_entry(&engine, entry, snap.exclusive);
                    }
                }
                Action::FeedOpen | Action::FeedMove(_) => {
                    let items = listener.feed();
                    match action {
                        Action::FeedOpen => feed.open(&items),
                        Action::FeedMove(delta) => feed.step(delta),
                        _ => {}
                    }
                    if let Some(h) = &hud_sender {
                        h.feed(feed_view(&mut feed, &items, &snap, &listener.status()));
                    }
                }
                Action::FeedPreview => {
                    if let Some(bite) = feed.current(&listener.feed()) {
                        let _ =
                            engine.send(EngineCommand::Preview { pcm: Arc::new(crate::listen::dsp::mono_to_clip(&bite.pcm)), gain: 1.0 });
                    }
                }
                Action::FeedDismiss => {
                    let items = listener.feed();
                    if let Some(bite) = feed.current(&items) {
                        listener.dismiss(bite.id);
                        // Show the list without it now; the listener catches up.
                        let rest: Vec<Arc<Bite>> = items.iter().filter(|b| b.id != bite.id).cloned().collect();
                        if let Some(h) = &hud_sender {
                            h.feed(feed_view(&mut feed, &rest, &snap, &listener.status()));
                        }
                    }
                }
                Action::FeedSave(slot) => {
                    if let Some(bite) = feed.current(&listener.feed()) {
                        let _ = events.send(CoreEvent::SaveBite { bite, slot });
                        repaint();
                    }
                }
                Action::Armed => {
                    if snap.fullscreen_cue && crate::platform::exclusive_fullscreen_active() {
                        let _ = engine.send(EngineCommand::Preview { pcm: Arc::clone(&cue), gain: 1.0 });
                    }
                }
                Action::ShowHud => {
                    if let Some(h) = &hud_sender {
                        h.show(Arc::clone(&snap.hud));
                    }
                    let _ = events.send(CoreEvent::HudOpened);
                    repaint();
                }
                Action::Disarmed => {
                    if let Some(h) = &hud_sender {
                        h.hide();
                    }
                }
                Action::Play(slot) => {
                    if let Some(Some(p)) = snap.slots.get(slot.index()) {
                        let _ = engine.send(EngineCommand::Play { pcm: Arc::clone(&p.pcm), gain: p.gain, exclusive: snap.exclusive });
                    }
                    let _ = events.send(CoreEvent::Played(slot));
                    repaint();
                }
                Action::StopAll => {
                    let _ = engine.send(EngineCommand::StopAll);
                }
                Action::Recorded(keys) => {
                    let _ = events.send(CoreEvent::Recorded(keys.to_vec()));
                    repaint();
                }
                Action::RecordProgress(keys) => {
                    let _ = events.send(CoreEvent::RecordProgress(keys.to_vec()));
                    repaint();
                }
                Action::RecordCancelled => {
                    let _ = events.send(CoreEvent::RecordCancelled);
                    repaint();
                }
                Action::RecordTimedOut => {
                    let _ = events.send(CoreEvent::RecordTimedOut);
                    repaint();
                }
            }
        };
        match KeyboardHook::start(machine, ptt_key, ptt, on_action) {
            Ok(hook) => self.hook = Some(hook),
            Err(e) => {
                tracing::error!("global hotkeys unavailable: {e:#}");
                self.hotkey_error = Some(format!("{e:#}"));
            }
        }
    }

    #[cfg(not(windows))]
    fn start_hotkeys(
        &mut self,
        _machine: MachineConfig,
        _ptt_key: Option<KeyCode>,
        _ptt: Arc<PttShared>,
        _repaint: Arc<dyn Fn() + Send + Sync>,
    ) {
        self.hotkey_error = Some("Global hotkeys are not implemented on this OS yet.".into());
    }

    /// Publish new bindings/settings to the hotkey path.
    pub fn publish(&self, snapshot: Snapshot, machine: MachineConfig) {
        self.snapshot.store(Arc::new(snapshot));
        #[cfg(windows)]
        if let Some(hook) = &self.hook {
            hook.send(crate::input::hook_win::HookCommand::SetConfig(machine));
        }
        #[cfg(not(windows))]
        let _ = machine;
    }

    pub fn configure_audio(&self, cfg: AudioConfig) {
        self.engine.send(EngineCommand::Configure(cfg));
    }

    pub fn configure_ptt(&self, cfg: PttConfig) {
        #[cfg(windows)]
        if let Some(hook) = &self.hook {
            hook.send(crate::input::hook_win::HookCommand::SetPttKey(cfg.watched_key()));
        }
        self.engine.send(EngineCommand::SetPushToTalk(cfg));
    }

    /// Play a slot exactly as the hotkey would (used by the Board tab).
    pub fn play_slot(&self, slot: Slot) {
        let snap = self.snapshot.load();
        if let Some(Some(p)) = snap.slots.get(slot.index()) {
            self.engine.send(EngineCommand::Play { pcm: Arc::clone(&p.pcm), gain: p.gain, exclusive: snap.exclusive });
        }
    }

    pub fn preview(&self, pcm: Arc<ClipPcm>, gain: f32) {
        self.engine.send(EngineCommand::Preview { pcm, gain });
    }

    /// Show the key grid for a few seconds with the current settings.
    pub fn preview_hud(&self) {
        #[cfg(windows)]
        if let Some(hud) = &self.hud {
            hud.sender().preview(Arc::clone(&self.snapshot.load().hud));
        }
    }

    pub fn stop_all(&self) {
        self.engine.send(EngineCommand::StopAll);
    }

    pub fn configure_listener(&self, settings: ListenSettings) {
        self.listener.configure(settings);
    }

    pub fn listener(&self) -> &ListenerHandle {
        &self.listener
    }

    /// Hear a player-clip bite on the monitor only.
    pub fn preview_bite(&self, bite: &Bite) {
        self.preview(Arc::new(crate::listen::dsp::mono_to_clip(&bite.pcm)), 1.0);
    }

    /// Capture the next chord, or a single key (push-to-talk).
    pub fn start_recording(&self, mode: crate::input::chord::RecordMode) {
        #[cfg(windows)]
        if let Some(hook) = &self.hook {
            hook.send(crate::input::hook_win::HookCommand::StartRecording(mode));
        }
        #[cfg(not(windows))]
        let _ = mode;
    }

    pub fn cancel_recording(&self) {
        #[cfg(windows)]
        if let Some(hook) = &self.hook {
            hook.send(crate::input::hook_win::HookCommand::CancelRecording);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn entry(name: &str, added: u64, key: Option<&str>) -> SearchEntry {
        SearchEntry {
            name: name.into(),
            name_lower: name.to_lowercase(),
            tags_lower: vec![],
            added,
            key: key.map(Into::into),
            color: None,
            path: PathBuf::new(),
            trim_start_ms: 0,
            trim_end_ms: None,
            gain: 1.0,
            measure_loudness: false,
            pcm: None,
        }
    }

    #[test]
    fn search_session_ranks_moves_and_picks() {
        let snap = Snapshot {
            library: vec![entry("Vine Boom", 1, None), entry("BRUH", 2, Some("1")), entry("Boom headshot", 3, None)],
            ..Default::default()
        };
        let mut s = SearchSession::default();
        s.refresh(&snap);
        assert_eq!(s.results, vec![2, 1, 0], "empty query lists newest first");

        s.query = "boom".into();
        s.refresh(&snap);
        assert_eq!(s.results, vec![2, 0]);
        s.step(5);
        assert_eq!(s.selected, 1, "clamped to the last result");
        s.step(-3);
        assert_eq!(s.selected, 0);
        assert_eq!(s.current(&snap).unwrap().name, "Boom headshot");

        s.query = "bruh".into();
        s.refresh(&snap);
        let view = s.view(&snap);
        assert_eq!(view.items.len(), 1);
        assert_eq!(view.items[0].key.as_deref(), Some("1"));
        assert!(!view.library_empty);

        s.query = "nothing here".into();
        s.refresh(&snap);
        assert!(s.current(&snap).is_none());
        s.step(1); // no panic on empty results
    }

    fn bite(id: u64, text: &str) -> Arc<Bite> {
        Arc::new(Bite {
            id,
            text: text.into(),
            app: "Discord".into(),
            pcm: Arc::from(vec![0i16; 48 * 1_500]),
            heard_ms: 0,
            heard_at: std::time::Instant::now(),
        })
    }

    #[test]
    fn feed_view_lists_bites_and_explains_empty_states() {
        let snap = Snapshot::default();
        let items = vec![bite(2, "no way"), bite(1, "bruh")];
        let mut s = FeedSession::default();
        s.open(&items);
        s.step(1);
        let v = feed_view(&mut s, &items, &snap, &ListenStatus::Listening);
        assert_eq!(v.items.len(), 2);
        assert_eq!((v.selected, v.items[1].text.as_str()), (1, "bruh"));
        assert_eq!(v.items[0].duration_ms, 1_500);
        assert_eq!(v.items[0].app, "Discord");
        let v = feed_view(&mut s, &[], &snap, &ListenStatus::Off);
        assert!(v.items.is_empty() && v.empty_text.contains("off"));
        assert!(empty_feed_text(&ListenStatus::Listening).contains("Nothing yet"));
    }

    #[test]
    fn unloaded_clips_are_decoded_then_played() {
        let path = crate::audio::decode::tests::sine_wav("search_play.wav", 44_100, 1, 0.5, 0.5);
        let mut e = entry("tone", 0, None);
        e.path = path;
        e.gain = 0.5;
        let (tx, rx) = crossbeam_channel::unbounded();
        play_entry(&tx, &e, true);
        match rx.recv_timeout(Duration::from_secs(5)).expect("a play command") {
            EngineCommand::Play { pcm, gain, exclusive } => {
                assert!((pcm.duration_ms() as i64 - 500).abs() < 20);
                assert_eq!((gain, exclusive), (0.5, true));
            }
            _ => panic!("expected Play"),
        }
    }
}

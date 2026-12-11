//! Application state and the frame loop.

use eframe::egui;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::{Ui, ViewportCommand};

use super::board::BoardState;
use super::discover::BrowseState;
use super::feed::FeedState;
use super::jobs::{JobResult, Jobs, LoadKey, TrimSource, TrimTarget};
use super::library::LibraryState;
use super::onboarding::Onboarding;
use super::settings::SettingsState;
use super::shell::ShellState;
use super::theme;
use super::tray::{Tray, TrayMsg};
use super::trim::TrimEditor;
use super::undo::{DeletedClip, Undo, UndoAction};
use super::updates::UpdateState;
use crate::audio::mixer::{ClipPcm, PlaybackMode};
use crate::config::{Config, Page, Paths};
use crate::core::{Core, CoreEvent, CoreOptions, SearchEntry, SlotPlay, Snapshot};
use crate::hud::{HudCell, HudContent};
use crate::input::keys::{SLOT_COUNT, Slot, chord_label};
use crate::library::{Clip, ClipId, ClipSource, Library};
use crate::platform;

pub struct SoundboredApp {
    pub(super) paths: Paths,
    pub(super) config: Config,
    saved_config: Config,
    config_dirty_since: Option<Instant>,
    pub(super) library: Library,
    saved_library: Library,
    pub(super) core: Core,
    pub(super) jobs: Jobs,
    /// Decoded clips by id, with the key they were decoded for.
    pub(super) cache: HashMap<ClipId, (LoadKey, Arc<ClipPcm>)>,
    loading: HashMap<ClipId, LoadKey>,
    pub(super) load_errors: HashMap<ClipId, String>,
    pending_preview: Option<ClipId>,
    pub(super) tab: Page,
    pub(super) slot_labels: Vec<String>,
    pub(super) board: BoardState,
    pub(super) lib: LibraryState,
    pub(super) browse: BrowseState,
    pub(super) settings: SettingsState,
    pub(super) feed: FeedState,
    pub(super) trim: Option<TrimEditor>,
    pub(super) shell: ShellState,
    pub(super) onboarding: Onboarding,
    pub(super) undo: Undo,
    pub(super) updates: UpdateState,
    pub(super) tray: Option<Tray>,
    pub(super) played: Option<(Slot, Instant)>,
    quitting: bool,
    pub(super) hotkey_block_hint: bool,
    /// (default output is the cable, default input is the cable)
    pub(super) cable_defaults: (bool, bool),
    last_poll: Instant,
    last_device_poll: Option<Instant>,
    /// False in UI tests: no tray, no registry writes, no device or window polling.
    pub(super) system: bool,
    pub(super) ctx: egui::Context,
    /// Set when another launch asked us to show the window.
    activate: Arc<std::sync::atomic::AtomicBool>,
}

impl SoundboredApp {
    pub fn new(cc: &eframe::CreationContext<'_>, paths: Paths, config: Config, library: Library) -> SoundboredApp {
        SoundboredApp::with_context(cc.egui_ctx.clone(), paths, config, library, CoreOptions::FULL)
    }

    /// Build the app on an existing context. With [`CoreOptions::HEADLESS`]
    /// nothing outside the window is touched (used by the UI tests).
    pub fn with_context(ctx: egui::Context, paths: Paths, config: Config, library: Library, options: CoreOptions) -> SoundboredApp {
        let system = options != CoreOptions::HEADLESS;
        let last_page = config.ui.last_page;
        theme::install(&ctx, theme::Mode::default());
        let repaint_ctx = ctx.clone();
        let core = Core::start_with(&config, Arc::new(move || repaint_ctx.request_repaint()), options);
        let tray = if system {
            match Tray::new(ctx.clone(), config.hotkeys.enabled) {
                Ok(t) => Some(t),
                Err(e) => {
                    tracing::warn!("tray icon unavailable: {e:#}");
                    None
                }
            }
        } else {
            None
        };
        let mut app = SoundboredApp {
            jobs: Jobs::new(ctx.clone()),
            saved_config: config.clone(),
            saved_library: library.clone(),
            paths,
            config,
            config_dirty_since: None,
            library,
            core,
            cache: HashMap::new(),
            loading: HashMap::new(),
            load_errors: HashMap::new(),
            pending_preview: None,
            tab: last_page,
            slot_labels: Slot::all().map(|s| platform::slot_label(s.key())).collect(),
            board: BoardState::default(),
            lib: LibraryState::default(),
            browse: BrowseState::default(),
            settings: SettingsState::default(),
            feed: FeedState::default(),
            trim: None,
            shell: ShellState::default(),
            onboarding: Onboarding::default(),
            undo: Undo::default(),
            updates: UpdateState::default(),
            tray,
            played: None,
            quitting: false,
            hotkey_block_hint: false,
            cable_defaults: (false, false),
            last_poll: Instant::now(),
            last_device_poll: None,
            system,
            ctx,
            activate: Arc::default(),
        };
        if let Some(e) = app.core.hotkey_error.clone() {
            app.toast_err(format!("Global hotkeys are unavailable: {e}"));
        }
        // Keep "Start with Windows" in step with the setting, and pointing at
        // this exe (a portable folder may have moved since it was set).
        let wants = app.config.general.start_with_windows;
        if system
            && (wants != platform::autostart_enabled() || (wants && !platform::autostart_points_here()))
            && let Err(e) = platform::set_autostart(wants)
        {
            tracing::warn!("autostart: {e:#}");
        }
        if system && let Ok(exe) = std::env::current_exe() {
            // Left behind by an update (or a dev rebuild).
            crate::update::cleanup_old(&exe);
        }
        if system {
            // A second launch asks this one to come forward.
            let flag = std::sync::Arc::clone(&app.activate);
            let c = app.ctx.clone();
            platform::watch_activation(&app.paths.instance_key(), move || {
                flag.store(true, std::sync::atomic::Ordering::Relaxed);
                c.request_repaint();
            });
        }
        if app.library.clips.is_empty() {
            app.tab = Page::Discover;
        }
        // Undo doesn't survive a restart: empty the trash.
        Library::purge_trash(&app.paths.trash_dir());
        app.ensure_loaded();
        app.publish();
        app.sync_listener(true);
        app
    }

    /// The settings (for tests).
    pub fn config(&self) -> &Config {
        &self.config
    }

    /// The selected Board key (for tests).
    pub fn selected_key(&self) -> Option<crate::input::keys::Slot> {
        self.board.selected
    }

    /// The page on screen (for tests).
    pub fn page(&self) -> Page {
        self.tab
    }

    /// Number of clips in the library (for tests).
    pub fn library_len(&self) -> usize {
        self.library.clips.len()
    }

    // ----- clips ----------------------------------------------------------

    pub(super) fn load_key(clip: &Clip) -> LoadKey {
        LoadKey { file: clip.file.clone(), trim_start_ms: clip.trim_start_ms, trim_end_ms: clip.trim_end_ms }
    }

    fn cached_pcm(&self, clip: &Clip) -> Option<Arc<ClipPcm>> {
        self.cache.get(&clip.id).filter(|(k, _)| *k == Self::load_key(clip)).map(|(_, p)| Arc::clone(p))
    }

    pub(super) fn request_load(&mut self, clip: &Clip) {
        let key = Self::load_key(clip);
        let cached = self.cache.get(&clip.id).is_some_and(|(k, _)| *k == key);
        if cached || self.loading.get(&clip.id) == Some(&key) {
            return;
        }
        self.loading.insert(clip.id.clone(), key.clone());
        self.jobs.load_clip(clip.id.clone(), key, clip.path(&self.paths.clips_dir));
    }

    /// Decode every bound clip that isn't cached for its current trim.
    fn ensure_loaded(&mut self) {
        let bound: Vec<Clip> = self.config.board.iter().filter_map(|(_, id)| self.library.get(id).cloned()).collect();
        for clip in &bound {
            self.request_load(clip);
        }
    }

    pub(super) fn is_loading(&self, id: &str) -> bool {
        self.loading.contains_key(id)
    }

    /// Play a library clip on the headphones only.
    pub(super) fn preview_clip(&mut self, id: &str) {
        let Some(clip) = self.library.get(id).cloned() else { return };
        match self.cached_pcm(&clip) {
            Some(pcm) => self.core.preview(pcm, clip.linear_gain(self.config.audio.normalize_loudness)),
            None => {
                self.pending_preview = Some(clip.id.clone());
                self.request_load(&clip);
            }
        }
    }

    pub(super) fn bind(&mut self, slot: Slot, id: Option<ClipId>) {
        self.config.board.set(slot, id);
    }

    /// Delete clips at once (their files go to the trash) and offer Undo.
    pub(super) fn delete_clips(&mut self, ids: &[ClipId]) {
        let trash = self.paths.trash_dir();
        let mut deleted = Vec::new();
        for id in ids {
            let slots = self.config.board.slots_for(id);
            self.config.board.unbind_clip(id);
            if let Some((index, clip)) = self.library.remove_to_trash(id, &self.paths.clips_dir, &trash) {
                deleted.push(DeletedClip { clip, index, slots });
            }
            self.cache.remove(id.as_str());
        }
        let text = match deleted.as_slice() {
            [] => return,
            [one] => format!("Deleted “{}”", one.clip.name),
            many => format!("Deleted {} clips", many.len()),
        };
        self.toast_undo(text, UndoAction::Clips(deleted));
    }

    pub(super) fn delete_clip(&mut self, id: &str) {
        self.delete_clips(&[id.to_owned()]);
    }

    pub(super) fn import_files(&mut self, paths: Vec<std::path::PathBuf>) {
        let mut added = 0;
        for path in paths {
            match self.library.add_file(&self.paths.clips_dir, &path) {
                Ok(id) => {
                    added += 1;
                    if let Some(clip) = self.library.get(&id).cloned() {
                        self.request_load(&clip);
                    }
                }
                Err(e) => self.toast_err(format!("{}: {e:#}", path.display())),
            }
        }
        if added > 0 {
            self.toast(format!("Imported {added} clip(s)"));
        }
    }

    /// Open the trim editor for a library clip (decodes in the background).
    pub(super) fn open_trim(&mut self, id: &str) {
        let Some(clip) = self.library.get(id) else { return };
        let path = clip.path(&self.paths.clips_dir);
        let target = TrimTarget::Existing(clip.id.clone());
        self.jobs.spawn(move || JobResult::ForTrim {
            target,
            result: crate::audio::decode::scan_file(&path)
                .map(|scan| TrimSource { path, temporary: false, scan: Arc::new(scan) })
                .map_err(|e| format!("{e:#}")),
        });
    }

    // ----- publishing -----------------------------------------------------

    /// Push bindings + settings to the hotkey path and HUD.
    fn publish(&mut self) {
        let normalize = self.config.audio.normalize_loudness;
        let mut slots: Vec<Option<SlotPlay>> = vec![None; SLOT_COUNT];
        for slot in Slot::all() {
            let clip = self.config.board.get(slot).and_then(|id| self.library.get(id));
            if let Some(c) = clip
                && let Some(pcm) = self.cached_pcm(c)
            {
                slots[slot.index()] = Some(SlotPlay { pcm, gain: c.linear_gain(normalize) });
            }
        }
        let hud = self.hud_content();
        let library = self
            .library
            .clips
            .iter()
            .map(|c| SearchEntry {
                name: c.name.clone(),
                name_lower: c.name.to_lowercase(),
                tags_lower: self.library.clip_tag_names(c).iter().map(|t| t.to_lowercase()).collect(),
                added: c.added_unix,
                key: self.config.board.slots_for(&c.id).first().map(|s| self.slot_labels[s.index()].clone()),
                color: self.library.primary_tag(c).map(|t| t.color),
                path: c.path(&self.paths.clips_dir),
                trim_start_ms: c.trim_start_ms,
                trim_end_ms: c.trim_end_ms,
                gain: c.linear_gain(normalize),
                measure_loudness: normalize && c.loudness_gain_db.is_none(),
                pcm: self.cached_pcm(c),
            })
            .collect();
        let mut machine = self.config.machine_config();
        machine.bound = std::array::from_fn(|i| slots[i].is_some());
        self.core.publish(
            Snapshot {
                slots,
                hud,
                library,
                exclusive: self.config.audio.playback_mode == PlaybackMode::StopPrevious,
                fullscreen_cue: self.config.hud.fullscreen_cue,
            },
            machine,
        );
    }

    /// What the HUD shows: every key with its clip name and tag colour.
    pub(super) fn hud_content(&self) -> Arc<HudContent> {
        let cells = Slot::all()
            .map(|slot| {
                let clip = self.config.board.get(slot).and_then(|id| self.library.get(id));
                HudCell {
                    key: self.slot_labels[slot.index()].clone(),
                    name: clip.map(|c| c.name.clone()),
                    color: clip.and_then(|c| self.library.primary_tag(c)).map(|t| t.color),
                }
            })
            .collect();
        Arc::new(HudContent {
            chord: chord_label(&self.config.hotkeys.trigger),
            cells,
            position: self.config.hud.position,
            scale: self.config.hud.scale,
            text_scale: self.config.hud.text_scale,
            opacity: self.config.hud.opacity,
            feed: self.config.player_clips.enabled,
        })
    }

    /// Persist and propagate any config/library edits made this frame.
    fn sync_changes(&mut self) {
        let mut republish = false;
        if self.config != self.saved_config {
            if self.config.audio != self.saved_config.audio {
                self.core.configure_audio(self.config.audio.clone());
            }
            if self.config.push_to_talk != self.saved_config.push_to_talk {
                self.core.configure_ptt(self.config.push_to_talk.clone());
            }
            if self.system
                && self.config.general.start_with_windows != self.saved_config.general.start_with_windows
                && let Err(e) = platform::set_autostart(self.config.general.start_with_windows)
            {
                self.toast_err(format!("Couldn't change “Start with Windows”: {e:#}"));
            }
            if let Some(tray) = &self.tray {
                tray.set_hotkeys_checked(self.config.hotkeys.enabled);
            }
            self.saved_config = self.config.clone();
            self.sync_listener(false);
            self.config_dirty_since.get_or_insert_with(Instant::now);
            republish = true;
        }
        if self.library != self.saved_library {
            if let Err(e) = self.library.save(&self.paths.library_file) {
                self.toast_err(format!("Couldn't save the library: {e:#}"));
            }
            self.saved_library = self.library.clone();
            republish = true;
        }
        // Debounce config writes (sliders change it every frame).
        if self.config_dirty_since.is_some_and(|t| t.elapsed() > Duration::from_millis(400)) {
            self.save_config();
        }
        if republish {
            self.ensure_loaded();
            self.publish();
        }
    }

    pub(super) fn save_config(&mut self) {
        self.config_dirty_since = None;
        if let Err(e) = self.config.save(&self.paths.config_file) {
            self.toast_err(format!("Couldn't save settings: {e:#}"));
        }
    }

    // ----- background results ---------------------------------------------

    fn drain_core_events(&mut self) {
        while let Ok(ev) = self.core.events.try_recv() {
            match ev {
                CoreEvent::Played(slot) => self.played = Some((slot, Instant::now())),
                CoreEvent::Recorded(keys) => self.on_chord_recorded(keys),
                CoreEvent::RecordProgress(keys) => self.settings.heard = keys,
                CoreEvent::RecordCancelled => {
                    // Esc in the recorder: close the dialog, focus back on Change….
                    self.settings.recording = None;
                    self.settings.recorder = None;
                    if let Some(id) = self.settings.return_focus.take() {
                        super::widgets::focus_next_frame(&self.ctx, id);
                    }
                }
                CoreEvent::SaveBite { bite, slot } => self.save_bite(&bite, slot),
                CoreEvent::RecordTimedOut => self.on_record_timed_out(),
                CoreEvent::HudOpened => self.onboarding.hud_opened = true,
            }
        }
    }

    fn drain_jobs(&mut self) {
        while let Ok(job) = self.jobs.rx.try_recv() {
            match job {
                JobResult::ClipLoaded { id, key, result } => self.on_clip_loaded(id, key, result),
                JobResult::ForTrim { target, result } => match result {
                    Ok(source) => {
                        let existing = match &target {
                            TrimTarget::Existing(id) => self.library.get(id).cloned(),
                            TrimTarget::New { .. } => None,
                        };
                        self.browse.download = None;
                        if let Some(old) = self.trim.take() {
                            old.discard();
                        }
                        self.trim = Some(TrimEditor::new(target, source, existing.as_ref()));
                    }
                    Err(e) => {
                        self.browse.download = None;
                        self.toast_err(e);
                    }
                },
                JobResult::ClipsSetup(result) => self.on_clips_setup(result),
                JobResult::UpdateChecked { manual, result } => self.on_update_checked(manual, result),
                JobResult::UpdateInstalled(result) => self.on_update_installed(result),
                JobResult::CableProbe(result) => self.on_cable_probe(result),
                JobResult::TrimPreview(result) => {
                    if let Some(t) = self.trim.as_mut() {
                        t.previewing = false;
                    }
                    match result {
                        Ok(pcm) => self.core.preview(pcm, 1.0),
                        Err(e) => self.toast_err(format!("Preview failed: {e}")),
                    }
                }
                other => self.on_browse_job(other),
            }
        }
    }

    fn on_clip_loaded(&mut self, id: ClipId, key: LoadKey, result: Result<super::jobs::LoadedClip, String>) {
        if self.loading.get(&id) == Some(&key) {
            self.loading.remove(&id);
        }
        match result {
            Ok(loaded) => {
                self.load_errors.remove(&id);
                if let Some(clip) = self.library.get_mut(&id)
                    && Self::load_key(clip) == key
                {
                    if let Some(d) = loaded.duration_ms
                        && clip.duration_ms != d
                    {
                        clip.duration_ms = d;
                    }
                    if clip.loudness_gain_db != loaded.loudness_db {
                        clip.loudness_gain_db = loaded.loudness_db;
                    }
                }
                self.cache.insert(id.clone(), (key, Arc::clone(&loaded.pcm)));
                if self.pending_preview.as_deref() == Some(id.as_str()) {
                    self.pending_preview = None;
                    self.preview_clip(&id);
                }
                self.publish();
            }
            Err(e) => {
                let name = self.library.get(&id).map(|c| c.name.clone()).unwrap_or_default();
                self.toast_err(format!("Couldn't load “{name}”: {e}"));
                self.load_errors.insert(id, e);
            }
        }
    }

    // ----- window / tray --------------------------------------------------

    fn show_window(&self, ctx: &egui::Context) {
        ctx.send_viewport_cmd(ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(ViewportCommand::Focus);
    }

    fn handle_tray(&mut self, ctx: &egui::Context) {
        let Some(tray) = &self.tray else { return };
        let msgs: Vec<TrayMsg> = tray.rx.try_iter().collect();
        for msg in msgs {
            match msg {
                TrayMsg::Show => self.show_window(ctx),
                TrayMsg::OpenSettings => {
                    self.go(Page::Settings);
                    self.show_window(ctx);
                }
                TrayMsg::ToggleHotkeys => self.config.hotkeys.enabled = !self.config.hotkeys.enabled,
                TrayMsg::ToggleListening => self.toggle_listening_paused(),
                TrayMsg::StopAll => self.core.stop_all(),
                TrayMsg::Quit => self.quit(ctx),
            }
        }
    }

    pub(super) fn quit(&mut self, ctx: &egui::Context) {
        self.quitting = true;
        ctx.send_viewport_cmd(ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(ViewportCommand::Close);
    }

    fn handle_close(&mut self, ctx: &egui::Context) {
        let close_requested = ctx.input(|i| i.viewport().close_requested());
        if close_requested && !self.quitting && self.config.general.close_to_tray && self.tray.is_some() {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            if self.config.ui.tray_notice_shown {
                ctx.send_viewport_cmd(ViewportCommand::Visible(false));
            } else {
                // First time: explain where it went (the dialog hides the window).
                self.shell.tray_notice = true;
            }
        }
    }

    // ----- frame ----------------------------------------------------------

    pub(super) fn restart_as_admin(&mut self) {
        match platform::relaunch_as_admin() {
            Ok(()) => {
                self.save_config();
                std::process::exit(0);
            }
            Err(e) => self.toast_err(format!("{e:#}")),
        }
    }

    fn handle_dropped_files(&mut self, ctx: &egui::Context) {
        let dropped: Vec<std::path::PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        if !dropped.is_empty() {
            self.import_files(dropped);
            self.go(Page::Library);
        }
    }

    pub(super) fn web_clip_added(&mut self, id: ClipId, bind: Option<Slot>) {
        if let Some(slot) = bind {
            self.bind(slot, Some(id.clone()));
        }
        if let Some(clip) = self.library.get(&id).cloned() {
            self.request_load(&clip);
            let where_ = bind.map(|s| format!(" and bound to {}", self.slot_labels[s.index()])).unwrap_or_default();
            self.toast(format!("Added “{}”{where_}", clip.name));
        }
    }

    pub(super) fn add_web_bytes(&mut self, bytes: &[u8], url: String, name: String, source: ClipSource, bind: Option<Slot>) {
        let ext =
            url.rsplit('/').next().and_then(|f| f.rsplit_once('.')).map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_else(|| "mp3".into());
        match self.library.add_bytes(&self.paths.clips_dir, bytes, &ext, &name, source, Some(url)) {
            Ok(id) => self.web_clip_added(id, bind),
            Err(e) => self.toast_err(format!("Couldn't add “{name}”: {e:#}")),
        }
    }
}

pub(super) fn open_sound_settings() {
    #[cfg(windows)]
    let _ = std::process::Command::new("explorer").arg("ms-settings:sound").spawn();
}

impl eframe::App for SoundboredApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.drain_core_events();
        self.drain_jobs();
        self.handle_tray(ctx);
        if self.activate.swap(false, std::sync::atomic::Ordering::Relaxed) {
            self.show_window(ctx);
        }
        self.handle_close(ctx);
        self.poll_updates();
        self.sync_changes();
        if self.system && self.last_poll.elapsed() > Duration::from_millis(1500) {
            self.last_poll = Instant::now();
            self.hotkey_block_hint = platform::foreground_blocks_hotkeys();
        }
        if self.system && self.last_device_poll.is_none_or(|t| t.elapsed() > Duration::from_secs(5)) {
            self.last_device_poll = Some(Instant::now());
            self.cable_defaults = crate::audio::devices::defaults_are_cable();
        }
        self.handle_shortcuts(ctx);
        self.track_window(ctx);
        self.track_appearance(ctx);
        self.update_tray_tooltip();
        if self.config_dirty_since.is_some() {
            ctx.request_repaint_after(Duration::from_millis(450));
        }
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if self.settings.recording.is_some() {
            // Keys pressed while recording a shortcut belong to the recorder
            // (it hears them via Raw Input): don't let Space/Enter click
            // buttons or typing land in text boxes.
            ctx.input_mut(|i| {
                i.events
                    .retain(|e| !matches!(e, egui::Event::Key { .. } | egui::Event::Text(_) | egui::Event::Paste(_) | egui::Event::Ime(_)))
            });
        }
        self.handle_dropped_files(&ctx);
        if self.in_setup() {
            self.setup_wizard(ui);
        } else {
            self.sidebar(ui);
            let p = theme::pal(&ctx);
            egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(theme::c(p.page)).inner_margin(egui::Margin { left: 24, right: 24, top: 20, bottom: 16 }))
                .show(ui, |ui| {
                    self.callouts(ui);
                    match self.tab {
                        Page::Board => self.board_tab(ui),
                        Page::Library => self.library_tab(ui),
                        Page::Discover => self.discover_tab(ui),
                        Page::PlayerClips => {
                            self.feed_tab(ui);
                            self.mark_bites_seen();
                            // Keep "12s ago" labels fresh.
                            ctx.request_repaint_after(Duration::from_secs(1));
                        }
                        Page::Settings => self.settings_tab(ui),
                    }
                });
        }
        self.trim_modal(&ctx);
        self.shortcut_sheet(&ctx);
        self.clips_notice(&ctx);
        self.tray_notice(&ctx);
        self.draw_toasts(&ctx);
        theme::paint_focus_ring(&ctx);
        if let Some((_, t)) = self.played
            && t.elapsed() < Duration::from_millis(700)
        {
            ctx.request_repaint_after(Duration::from_millis(50));
        }
        // Poll the elevation hint while visible.
        ctx.request_repaint_after(Duration::from_millis(1500));
    }
}

impl Drop for SoundboredApp {
    fn drop(&mut self) {
        if self.config_dirty_since.is_some() || self.config != self.saved_config {
            let _ = self.config.save(&self.paths.config_file);
        }
        if self.library != self.saved_library {
            let _ = self.library.save(&self.paths.library_file);
        }
    }
}

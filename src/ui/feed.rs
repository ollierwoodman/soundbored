//! Player clips in the main window: the Feed tab, the Settings section, the
//! one-time setup download, and saving bites to the library.

use eframe::egui;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use egui::{RichText, Ui};

use super::app::SoundboredApp;
use super::jobs::{JobResult, Progress, err_string};
use super::shell::chord_keys;
use super::theme::{self, c, icon, pal};
use super::widgets::{self, Button, Tone};
use crate::input::keys::{Slot, chord_label};
use crate::library::{Clip, ClipId, ClipSource, clean_name, new_clip_id, unix_now};
use crate::listen::feed::Bite;
use crate::listen::{ListenSettings, ListenStatus, apps};
use crate::sources::models;
use crate::sources::tools::{self, ToolPaths};

#[derive(Default)]
pub struct FeedState {
    /// Listening paused from the Feed tab or tray (not saved).
    pub paused: bool,
    pub setup: Option<Progress>,
    pub setup_step: Arc<Mutex<String>>,
    pub setup_error: Option<String>,
    /// The one-time privacy notice is open (and what opened it, and when).
    pub notice_open: bool,
    pub notice_from: Option<egui::Id>,
    pub notice_at: u64,
    pub key_picker: super::pickers::KeyPicker,
    pub key_for: Option<Arc<Bite>>,
    /// Bites already saved this session → their clip.
    pub saved: HashMap<u64, ClipId>,
    /// Last settings sent to the listener (to avoid resending).
    last_sent: Option<String>,
}

fn short(text: &str, max: usize) -> String {
    if text.chars().count() <= max { text.to_string() } else { format!("{}…", text.chars().take(max - 1).collect::<String>()) }
}

impl SoundboredApp {
    // ----- listener plumbing ------------------------------------------------

    pub(super) fn listen_settings(&self) -> ListenSettings {
        ListenSettings {
            rules: self.config.player_clips.clone(),
            paused: self.feed.paused,
            tools: ToolPaths::new(&self.paths.tools_dir),
            model: models::model_path(&self.paths.models_dir, &self.config.player_clips),
            work_dir: self.paths.cache_dir.join("isolate"),
            server_log: Some(self.paths.logs_dir.join("whisper-server.log")),
            overlay_hint: format!("{}, Tab to save", chord_label(&self.config.hotkeys.trigger)),
            hud_scale: self.config.hud.scale,
            hud_text_scale: self.config.hud.text_scale,
            hud_opacity: self.config.hud.opacity,
        }
    }

    /// Send the listener its settings if they changed (or `force`).
    pub(super) fn sync_listener(&mut self, force: bool) {
        let settings = self.listen_settings();
        let key = format!("{settings:?}");
        if force || self.feed.last_sent.as_deref() != Some(key.as_str()) {
            self.feed.last_sent = Some(key);
            self.core.configure_listener(settings);
        }
        if let Some(tray) = &self.tray {
            tray.set_listening(self.config.player_clips.enabled, !self.feed.paused);
        }
    }

    pub(super) fn toggle_listening_paused(&mut self) {
        self.feed.paused = !self.feed.paused;
        self.sync_listener(false);
    }

    pub(super) fn setup_complete(&self) -> bool {
        let tools = ToolPaths::new(&self.paths.tools_dir);
        let model_ok = models::model_path(&self.paths.models_dir, &self.config.player_clips).is_some_and(|p| p.exists());
        tools.whisper_ready() && tools.deep_filter_ready() && model_ok
    }

    /// Download whatever player clips still need.
    pub(super) fn start_clips_setup(&mut self) {
        if self.feed.setup.is_some() {
            return;
        }
        let progress = Progress::default();
        let step = Arc::new(Mutex::new(String::new()));
        self.feed.setup = Some(progress.clone());
        self.feed.setup_step = Arc::clone(&step);
        self.feed.setup_error = None;
        let tools = ToolPaths::new(&self.paths.tools_dir);
        let models_dir = self.paths.models_dir.clone();
        let model = self.config.player_clips.model;
        let set_step = move |s: String| {
            if let Ok(mut g) = step.lock() {
                *g = s;
            }
        };
        self.jobs.spawn(move || {
            let result = (|| {
                if !tools.whisper_ready() {
                    set_step("Downloading speech-to-text (whisper.cpp, 9 MB)…".into());
                    tools::install_whisper(&tools, &progress.fraction)?;
                }
                if let Some(info) = models::info(model)
                    && !models_dir.join(info.file).exists()
                {
                    set_step(format!("Downloading the {} speech model ({} MB)…", info.label, info.size_mb));
                    models::download(model, &models_dir, &progress.fraction)?;
                }
                if !tools.deep_filter_ready() {
                    set_step("Downloading voice isolation (DeepFilterNet, 27 MB)…".into());
                    tools::install_deep_filter(&tools, &progress.fraction)?;
                }
                anyhow::Ok(())
            })();
            JobResult::ClipsSetup(err_string(result))
        });
    }

    pub(super) fn on_clips_setup(&mut self, result: Result<(), String>) {
        self.feed.setup = None;
        match result {
            Ok(()) => {
                self.toast("Player clips are ready — listening for voice chat.");
                self.sync_listener(true);
            }
            Err(e) => {
                self.toast_err(format!("Player clips setup failed: {e}"));
                self.feed.setup_error = Some(e);
            }
        }
    }

    // ----- saving -----------------------------------------------------------

    /// Save a bite to the library (tagged), optionally binding it to `slot`.
    pub(super) fn save_bite(&mut self, bite: &Bite, slot: Option<Slot>) {
        let id = match self.feed.saved.get(&bite.id).filter(|id| self.library.get(id).is_some()) {
            Some(id) => id.clone(),
            None => match self.write_bite(bite) {
                Ok(id) => id,
                Err(e) => {
                    self.toast_err(format!("Couldn't save the clip: {e:#}"));
                    return;
                }
            },
        };
        self.feed.saved.insert(bite.id, id.clone());
        let name = short(&bite.text, 32);
        let notice = match slot {
            Some(slot) => {
                let previous = self
                    .config
                    .board
                    .get(slot)
                    .filter(|old| **old != id)
                    .and_then(|old| self.library.get(old))
                    .map(|c| format!(" (was “{}”)", short(&c.name, 24)))
                    .unwrap_or_default();
                self.bind(slot, Some(id));
                format!("✓ “{name}” → {}{previous}", self.slot_labels[slot.index()])
            }
            None => format!("✓ Saved “{name}”"),
        };
        self.core.listener().notice(notice.clone());
        self.toast(notice);
    }

    fn write_bite(&mut self, bite: &Bite) -> anyhow::Result<ClipId> {
        std::fs::create_dir_all(&self.paths.clips_dir)?;
        let id = new_clip_id();
        let file = format!("{id}.wav");
        crate::listen::isolate::write_mono_wav(&self.paths.clips_dir.join(&file), &bite.pcm)?;
        let tag = Some(self.config.player_clips.save_tag.trim()).filter(|t| !t.is_empty()).and_then(|t| self.library.ensure_tag(t));
        self.library.clips.push(Clip {
            id: id.clone(),
            name: clean_name(&bite.text),
            file,
            source: ClipSource::VoiceChat,
            source_url: None,
            duration_ms: bite.duration_ms(),
            trim_start_ms: 0,
            trim_end_ms: None,
            gain_db: 0.0,
            loudness_gain_db: None,
            added_unix: unix_now(),
            tags: tag.into_iter().collect(),
            transcript: Some(bite.text.clone()),
        });
        Ok(id)
    }

    // ----- Feed tab ---------------------------------------------------------

    /// Turn player clips on and fill the feed with these clips, without
    /// listening to anything (UI tests).
    #[doc(hidden)]
    pub fn test_feed(&mut self, bites: &[(&str, &str)]) {
        self.config.player_clips.enabled = true;
        self.config.player_clips.notice_accepted = true;
        let now = std::time::Instant::now();
        let items: Vec<Arc<Bite>> = bites
            .iter()
            .enumerate()
            .map(|(i, (text, app))| {
                Arc::new(Bite {
                    id: 100 + i as u64,
                    text: (*text).to_owned(),
                    app: (*app).to_owned(),
                    pcm: Arc::from(vec![0i16; 48 * (900 + 300 * i)]),
                    heard_ms: 0,
                    heard_at: now - std::time::Duration::from_secs(12 + 40 * i as u64),
                })
            })
            .collect();
        let shared = &self.core.listener().shared;
        shared.feed.store(Arc::new(items));
        shared.status.store(Arc::new(ListenStatus::Listening));
        shared.apps.store(Arc::new(vec![
            crate::listen::AppState { exe: "discord.exe".into(), listening: true, speaking: true },
            crate::listen::AppState { exe: "cs2.exe".into(), listening: true, speaking: false },
        ]));
    }

    pub(super) fn feed_tab(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let p = pal(&ctx);
        let listener = self.core.listener().clone();
        let status = listener.status();
        let enabled = self.config.player_clips.enabled;
        let mut pause = false;
        let mut clear = false;
        let mut settings = false;
        widgets::page_header(ui, "Player clips", None, |ui| {
            settings = Button::new("Settings").icon(icon::GEAR_SIX).ghost().show(ui).clicked();
            if enabled {
                clear = Button::new("Clear").name("Clear heard clips").icon(icon::BROOM).show(ui).clicked();
                let (label, glyph) = if self.feed.paused { ("Resume", icon::PLAY) } else { ("Pause", icon::PAUSE) };
                pause = Button::new(label).icon(glyph).show(ui).clicked();
            }
        });
        if pause {
            self.toggle_listening_paused();
        }
        if clear {
            listener.clear();
        }
        if settings {
            self.settings.page = super::settings::SettingsPage::PlayerClips;
            self.go(crate::config::Page::Settings);
        }
        ui.add_space(10.0);

        if !enabled {
            self.clips_intro(ui);
            return;
        }

        // Status and what's being listened to.
        let tone = match &status {
            ListenStatus::Listening => Tone::Ok,
            ListenStatus::Error(_) => Tone::Bad,
            ListenStatus::Off => Tone::Neutral,
            _ => Tone::Warn,
        };
        let apps = listener.shared.apps.load_full();
        let listening: Vec<&crate::listen::AppState> = apps.iter().filter(|a| a.listening).collect();
        ui.horizontal_wrapped(|ui| {
            widgets::pill(ui, &status.label(), tone);
            widgets::live_region(ui, "clips_status", &format!("Player clips: {}", status.label()), false);
            ui.add_space(8.0);
            ui.label(widgets::secondary(ui, "Hearing:").size(theme::SMALL));
            if listening.is_empty() {
                ui.label(widgets::dim(ui, "nothing is playing sound yet").size(theme::SMALL));
            }
            for a in listening {
                let name = apps::pretty_name(&a.exe);
                let (t, what) = if a.speaking { (Tone::Ok, "speaking now") } else { (Tone::Neutral, "quiet") };
                widgets::status_mark(ui, t, &format!("{name}: {what}"));
                ui.label(RichText::new(&name).size(theme::SMALL).color(c(p.text))).on_hover_text(&a.exe);
            }
        });
        self.setup_status(ui);
        ui.horizontal_wrapped(|ui| {
            ui.label(widgets::dim(ui, "In game:").size(theme::SMALL));
            widgets::chord(ui, &chord_keys(&self.config.hotkeys.trigger));
            ui.label(widgets::dim(ui, "then").size(theme::SMALL));
            widgets::keycap(ui, "Tab");
            ui.label(widgets::dim(ui, "· pick with ↑ ↓ · press any board key to save it there").size(theme::SMALL));
        });
        ui.add_space(8.0);

        let bites = listener.feed();
        let count = format!("{} clips heard", bites.len());
        widgets::live_region(ui, "clips_log", &count, false);
        if bites.is_empty() {
            ui.add_space(30.0);
            ui.vertical_centered(|ui| ui.label(widgets::secondary(ui, "Nothing yet. Clips appear here a moment after someone talks.")));
            return;
        }
        let mut save: Option<(Arc<Bite>, Option<Slot>)> = None;
        let mut dismiss = None;
        let mut pick_key: Option<(Arc<Bite>, egui::Rect, egui::Id)> = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for bite in bites.iter() {
                let quote = short(&bite.text, 40);
                widgets::card(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        if Button::icon_only(icon::PLAY, format!("Hear “{quote}”")).tooltip("Hear it (headphones only)").show(ui).clicked()
                        {
                            self.core.preview_bite(bite);
                        }
                        ui.vertical(|ui| {
                            ui.label(RichText::new(format!("“{}”", bite.text)).size(15.0).color(c(p.text)));
                            ui.label(
                                widgets::dim(
                                    ui,
                                    format!(
                                        "{} · {} · {}",
                                        bite.app,
                                        theme::fmt_duration(bite.duration_ms()),
                                        crate::hud::model::age_label(bite.heard_at.elapsed().as_secs())
                                    ),
                                )
                                .size(theme::SMALL),
                            );
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if Button::icon_only(icon::X, format!("Dismiss “{quote}”")).show(ui).clicked() {
                                dismiss = Some(bite.id);
                            }
                            let saved = self.feed.saved.get(&bite.id).filter(|id| self.library.get(id).is_some()).cloned();
                            match saved {
                                Some(id) => {
                                    let keys: Vec<String> =
                                        self.config.board.slots_for(&id).iter().map(|s| self.slot_labels[s.index()].clone()).collect();
                                    let text = if keys.is_empty() { "Saved".to_owned() } else { format!("Saved · on {}", keys.join(" ")) };
                                    ui.label(RichText::new(text).color(c(p.ok)).size(theme::SMALL));
                                    widgets::status_mark(ui, Tone::Ok, "Saved");
                                }
                                None => {
                                    let k =
                                        Button::new("Save to key…").icon(icon::KEYBOARD).name(format!("Save to key: “{quote}”")).show(ui);
                                    widgets::claim_pending_focus(&k);
                                    ui.ctx().accesskit_node_builder(k.id, |n| n.set_has_popup(egui::accesskit::HasPopup::Dialog));
                                    if k.clicked() {
                                        pick_key = Some((Arc::clone(bite), k.rect, k.id));
                                    }
                                    if Button::new("Save").icon(icon::PLUS).name(format!("Save “{quote}”")).show(ui).clicked() {
                                        save = Some((Arc::clone(bite), None));
                                    }
                                }
                            }
                        });
                    });
                });
                ui.add_space(6.0);
            }
        });
        if let Some(id) = dismiss {
            listener.dismiss(id);
        }
        if let Some((bite, rect, from)) = pick_key {
            self.feed.key_picker.open(rect, from, ctx.cumulative_frame_nr(), self.config.board.first_free());
            self.feed.key_for = Some(bite);
        }
        if let Some(bite) = self.feed.key_for.clone() {
            let labels = self.slot_labels.clone();
            let owner = |s: Slot| self.config.board.get(s).and_then(|id| self.library.get(id)).map(|c| c.name.clone());
            let title = format!("Save “{}” to a key", short(&bite.text, 32));
            if let Some(slot) = self.feed.key_picker.show(&ctx, &title, &labels, owner) {
                save = Some((bite, Some(slot)));
            }
            if !self.feed.key_picker.open {
                self.feed.key_for = None;
            }
        }
        if let Some((bite, slot)) = save {
            self.save_bite(&bite, slot);
        }
    }

    /// What player clips are, before they're turned on.
    fn clips_intro(&mut self, ui: &mut Ui) {
        let p = pal(ui.ctx());
        widgets::card(ui, |ui| {
            ui.set_width(ui.available_width().min(640.0));
            ui.label(RichText::new(icon::MICROPHONE).size(30.0).color(c(p.accent)));
            let h = ui.label(widgets::strong("Turn what other players say into sound bites", theme::TITLE));
            h.widget_info(|| {
                egui::WidgetInfo::labeled(egui::accesskit::Role::Heading, true, "Turn what other players say into sound bites")
            });
            ui.add_space(6.0);
            for (glyph, text) in [
                (icon::EAR, "Listens to voice chat and games on this PC, one app at a time."),
                (icon::SHIELD_CHECK, "Speech is transcribed on this PC. Nothing is uploaded, and clips disappear unless you save them."),
                (icon::KEYBOARD, "In game, open the HUD, press Tab and then any key to save a clip there."),
            ] {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(glyph).color(c(p.accent)).size(16.0));
                    ui.add(egui::Label::new(widgets::secondary(ui, text)).wrap());
                });
            }
            ui.add_space(4.0);
            ui.add(
                egui::Label::new(
                    widgets::dim(
                        ui,
                        "Recording people may need their consent where you live. It needs a one-time download of about 100 MB.",
                    )
                    .size(theme::SMALL),
                )
                .wrap(),
            );
            ui.add_space(8.0);
            let b = Button::new("Turn on…").primary().show(ui);
            widgets::claim_pending_focus(&b);
            ui.ctx().accesskit_node_builder(b.id, |n| n.set_has_popup(egui::accesskit::HasPopup::Dialog));
            if b.clicked() {
                self.feed.notice_open = true;
                self.feed.notice_from = Some(b.id);
                self.feed.notice_at = ui.ctx().cumulative_frame_nr();
            }
        });
    }

    pub(super) fn setup_status(&mut self, ui: &mut Ui) {
        if let Some(prog) = &self.feed.setup {
            let step = self.feed.setup_step.lock().map(|s| s.clone()).unwrap_or_default();
            let frac = prog.get();
            widgets::card(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(widgets::strong("Getting player clips ready", theme::BODY));
                ui.label(widgets::secondary(ui, &step).size(theme::SMALL));
                widgets::progress(ui, frac, ui.available_width(), &step);
                widgets::live_region(ui, "clips_setup", &step, false);
            });
            ui.add_space(8.0);
            return;
        }
        if !self.setup_complete() {
            if widgets::callout(ui, Tone::Warn, "Player clips need a one-time download (about 100 MB).", Some("Download now")) {
                self.start_clips_setup();
            }
            ui.add_space(6.0);
        }
        if let Some(e) = self.feed.setup_error.clone() {
            widgets::callout(ui, Tone::Bad, &format!("The last setup attempt failed: {e}"), None);
            ui.add_space(6.0);
        }
        let missing = tools::missing_vc_runtime();
        if !missing.is_empty() {
            if widgets::callout(
                ui,
                Tone::Bad,
                &format!("Speech-to-text needs the Microsoft C++ runtime ({} missing).", missing.join(", ")),
                Some("Get it from Microsoft"),
            ) {
                ui.ctx().open_url(egui::OpenUrl::new_tab(tools::VC_REDIST_URL));
            }
            ui.add_space(6.0);
        }
    }

    /// The one-time privacy/consent notice shown before turning on.
    pub(super) fn clips_notice(&mut self, ctx: &egui::Context) {
        if !self.feed.notice_open {
            return;
        }
        let p = pal(ctx);
        let first = ctx.cumulative_frame_nr() <= self.feed.notice_at + 1;
        let mut accept = false;
        let mut cancel = false;
        let modal = egui::Modal::new(egui::Id::unique("clips_notice"))
            .frame(
                egui::Frame::new()
                    .fill(c(p.popover))
                    .stroke(egui::Stroke::new(1.0, c(p.border_strong)))
                    .corner_radius(theme::RADIUS_DIALOG)
                    .inner_margin(20),
            )
            .show(ctx, |ui| {
                ui.set_width(440.0);
                let h = ui.label(widgets::strong("Turn on player clips?", theme::TITLE));
                h.widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::Heading, true, "Turn on player clips?"));
                ui.add_space(4.0);
                ui.add(egui::Label::new(widgets::secondary(ui, "soundbored will listen to the sound of the apps on this PC (voice chat, games), transcribe speech on this PC, and cut it into short clips.")).wrap());
                ui.add_space(6.0);
                for line in [
                    "Nothing is sent anywhere: speech-to-text runs on this PC.",
                    "Clips stay in memory and disappear after a few minutes unless you save them.",
                    "Recording people may need their consent where you live. Be considerate.",
                    "It needs a one-time download of about 100 MB.",
                ] {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(icon::CHECK).color(c(p.ok)));
                        ui.label(line);
                    });
                }
                ui.add_space(12.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    accept = Button::new("I understand, turn on").primary().show(ui).clicked();
                    let c2 = Button::new("Cancel").show(ui);
                    if first {
                        c2.request_focus();
                    }
                    cancel = c2.clicked();
                });
            });
        if !first && modal.should_close() {
            cancel = true;
        }
        if accept {
            self.feed.notice_open = false;
            self.config.player_clips.notice_accepted = true;
            self.config.player_clips.enabled = true;
            self.feed.paused = false;
            if !self.setup_complete() {
                self.start_clips_setup();
            }
        } else if cancel {
            self.feed.notice_open = false;
            if let Some(id) = self.feed.notice_from.take() {
                widgets::focus_next_frame(ctx, id);
            }
        }
    }
}

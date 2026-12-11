//! The first-run setup wizard: a full-window, seven-step walk from "what is
//! this" to a clip playing in voice chat. Shown while `ui.setup_done` is
//! false; Settings → General can run it again.

use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui;

use egui::accesskit::{AriaCurrent, Role};
use egui::{Align2, CornerRadius, FontId, RichText, Sense, Stroke, Ui, Vec2, WidgetInfo};

use super::app::SoundboredApp;
use super::jobs::JobResult;
use super::settings::RecordTarget;
use super::shell::chord_keys;
use super::theme::{self, c, icon, pal};
use super::widgets::{self, Button, Tone};
use crate::audio::devices;
use crate::audio::engine::EngineCommand;
use crate::config::Page;

pub const STEPS: [&str; 7] =
    ["Welcome", "Virtual cable", "Your microphone", "Connect voice chat", "Your hotkey", "First sounds", "All set"];

const SUGGESTIONS: [&str; 6] = ["bruh", "vine boom", "airhorn", "sad violin", "emotional damage", "bonk"];
const CABLE_NAME: &str = "CABLE Output (VB-Audio Virtual Cable)";

#[derive(Clone, Debug, PartialEq)]
pub enum Probe {
    Running,
    Heard,
    Silent,
    Failed(String),
}

#[derive(Default)]
pub struct Onboarding {
    pub step: usize,
    /// Cable found / Windows default output is the cable (checked every 2 s).
    cable: Option<(bool, bool)>,
    last_check: Option<Instant>,
    mic_level: f32,
    mic_heard: bool,
    probe: Option<Probe>,
    pub hud_opened: bool,
    suggestion: Option<usize>,
    /// Move focus to the step heading next frame.
    focus_heading: bool,
}

impl SoundboredApp {
    /// Is the wizard on screen?
    pub(super) fn in_setup(&self) -> bool {
        !self.config.ui.setup_done
    }

    pub(super) fn restart_setup(&mut self) {
        self.onboarding = Onboarding::default();
        self.config.ui.setup_done = false;
    }

    fn finish_setup(&mut self) {
        self.config.ui.setup_done = true;
        self.go(Page::Board);
        self.toast(format!("You're set. In game, press {} then a key.", chord_keys(&self.config.hotkeys.trigger).join("+")));
    }

    fn goto_step(&mut self, step: usize) {
        self.onboarding.step = step.min(STEPS.len() - 1);
        self.onboarding.focus_heading = true;
    }

    /// Simulate the hook opening the HUD (UI tests have no hook).
    #[doc(hidden)]
    pub fn test_hud_opened(&mut self) {
        self.onboarding.hud_opened = true;
    }

    pub(super) fn on_cable_probe(&mut self, result: Result<f32, String>) {
        self.onboarding.probe = Some(match result {
            Ok(peak) if peak > 0.02 => Probe::Heard,
            Ok(_) => Probe::Silent,
            Err(e) => Probe::Failed(e),
        });
    }

    /// The whole window while setting up.
    pub(super) fn setup_wizard(&mut self, root: &mut Ui) {
        let ctx = root.ctx().clone();
        let p = pal(&ctx);
        self.poll_setup_devices();
        egui::Panel::left("setup_rail")
            .exact_size(260.0)
            .resizable(false)
            .show_separator_line(false)
            .frame(
                egui::Frame::new()
                    .fill(c(p.sidebar))
                    .stroke(Stroke::new(1.0, c(p.border_faint)))
                    .inner_margin(egui::Margin::symmetric(16, 24)),
            )
            .show(root, |ui| self.setup_rail(ui));
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(c(p.page)).inner_margin(egui::Margin { left: 48, right: 48, top: 40, bottom: 24 }))
            .show(root, |ui| {
                egui::Panel::bottom("setup_nav")
                    .resizable(false)
                    .show_separator_line(false)
                    .frame(egui::Frame::NONE.inner_margin(egui::Margin { left: 0, right: 0, top: 12, bottom: 0 }))
                    .show(ui, |ui| self.setup_nav(ui));
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    ui.set_max_width(ui.available_width().min(640.0));
                    ui.vertical(|ui| self.setup_step(ui));
                });
            });
        self.recorder_dialog(&ctx);
        if self.onboarding.step == 2 || self.onboarding.step == 3 {
            ctx.request_repaint_after(Duration::from_millis(60));
        } else if self.onboarding.step == 1 {
            ctx.request_repaint_after(Duration::from_secs(1));
        }
    }

    fn poll_setup_devices(&mut self) {
        let due = self.onboarding.last_check.is_none_or(|t| t.elapsed() > Duration::from_secs(2));
        if self.onboarding.step == 1 && due {
            self.onboarding.last_check = Some(Instant::now());
            let found =
                if self.system { devices::list_devices().cable_output().is_some() } else { self.core.engine.status.snapshot().1.running };
            let hijacked = self.system && devices::defaults_are_cable().0;
            if self.onboarding.cable.is_some_and(|(was, _)| !was) && found {
                // Newly installed: start using it.
                self.core.configure_audio(self.config.audio.clone());
            }
            self.onboarding.cable = Some((found, hijacked));
        }
        if self.onboarding.step == 2 {
            let level = self.core.engine.status.mic_level.take();
            self.onboarding.mic_level = (self.onboarding.mic_level * 0.85).max(level);
            if level > 0.05 {
                self.onboarding.mic_heard = true;
            }
        }
    }

    fn setup_rail(&mut self, ui: &mut Ui) {
        let p = pal(ui.ctx());
        ui.horizontal(|ui| {
            ui.label(RichText::new(icon::WAVEFORM).size(22.0).color(c(p.accent)));
            ui.label(widgets::strong("Set up soundbored", theme::TITLE));
        });
        ui.add_space(20.0);
        let mut go = None;
        for (i, name) in STEPS.iter().enumerate() {
            if rail_item(ui, i, name, self.onboarding.step).clicked() {
                go = Some(i);
            }
        }
        if let Some(i) = go {
            self.goto_step(i);
        }
        ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
            if Button::new("Skip setup for now").ghost().tooltip("You can run it again from Settings → General").show(ui).clicked() {
                self.config.ui.setup_done = true;
            }
        });
    }

    fn setup_nav(&mut self, ui: &mut Ui) {
        let step = self.onboarding.step;
        ui.horizontal(|ui| {
            if step > 0 && Button::new("Back").icon(icon::CARET_LEFT).show(ui).clicked() {
                self.goto_step(step - 1);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let label = match step {
                    0 => "Get started",
                    s if s == STEPS.len() - 1 => "Finish",
                    _ => "Next",
                };
                if Button::new(label).primary().show(ui).clicked() {
                    if step == STEPS.len() - 1 {
                        self.finish_setup();
                    } else {
                        self.goto_step(step + 1);
                    }
                }
                ui.label(widgets::dim(ui, format!("Step {} of {}", step + 1, STEPS.len())));
            });
        });
    }

    /// The step's heading; takes keyboard focus after Next/Back so screen
    /// readers announce the new step.
    fn step_heading(&mut self, ui: &mut Ui, title: &str, intro: &str) {
        let label = ui.label(widgets::strong(title, 24.0));
        // A focusable region over the heading (a focusable Label would be underlined).
        let r = ui.interact(label.rect, ui.scope_id().with(("step_heading", self.onboarding.step)), Sense::focusable_noninteractive());
        let described = format!("Step {} of {}: {title}", self.onboarding.step + 1, STEPS.len());
        r.widget_info(|| WidgetInfo::labeled(Role::Heading, true, &described));
        if std::mem::take(&mut self.onboarding.focus_heading) {
            r.request_focus();
        }
        if !intro.is_empty() {
            ui.add_space(4.0);
            ui.add(egui::Label::new(widgets::secondary(ui, intro).size(15.0)).wrap());
        }
        ui.add_space(20.0);
    }

    fn setup_step(&mut self, ui: &mut Ui) {
        match self.onboarding.step {
            0 => self.step_welcome(ui),
            1 => self.step_cable(ui),
            2 => self.step_mic(ui),
            3 => self.step_connect(ui),
            4 => self.step_hotkey(ui),
            5 => self.step_sounds(ui),
            _ => self.step_done(ui),
        }
    }

    fn step_welcome(&mut self, ui: &mut Ui) {
        self.step_heading(
            ui,
            "Play sounds into voice chat",
            "soundbored mixes clips into your microphone, so everyone in Discord or your game hears them. Setup takes about three minutes.",
        );
        let p = pal(ui.ctx());
        ui.horizontal(|ui| {
            let boxes = [
                (icon::MICROPHONE, "Your mic + clips", "soundbored mixes them"),
                (icon::WAVEFORM, "Virtual cable", "a free audio driver"),
                (icon::CHAT_CIRCLE, "Discord or your game", "uses the cable as its mic"),
            ];
            for (i, (glyph, title, sub)) in boxes.iter().enumerate() {
                egui::Frame::new()
                    .fill(c(p.card))
                    .stroke(Stroke::new(1.0, c(p.border)))
                    .corner_radius(theme::RADIUS_CARD)
                    .inner_margin(14)
                    .show(ui, |ui| {
                        ui.set_width(150.0);
                        ui.vertical_centered(|ui| {
                            ui.label(RichText::new(*glyph).size(26.0).color(c(p.accent)));
                            ui.label(widgets::strong(*title, theme::BODY));
                            ui.label(widgets::dim(ui, *sub).size(theme::CAPTION));
                        });
                    });
                if i < boxes.len() - 1 {
                    let arrow = ui.label(RichText::new(icon::CARET_RIGHT).size(20.0).color(c(p.control_edge)));
                    arrow.widget_info(|| WidgetInfo::labeled(Role::Label, true, "goes into"));
                }
            }
        });
        ui.add_space(16.0);
        ui.label(widgets::secondary(ui, "You'll hear clips in your headphones too, and you can keep talking over them."));
    }

    fn step_cable(&mut self, ui: &mut Ui) {
        self.step_heading(
            ui,
            "Install the virtual cable",
            "VB-Audio Virtual Cable is a free driver that carries clips into voice chat. soundbored checks for it every couple of seconds.",
        );
        let (found, hijacked) = self.onboarding.cable.unwrap_or((false, false));
        let status = if self.onboarding.cable.is_none() {
            "Checking for the virtual cable…".to_owned()
        } else if found {
            "VB-Audio Virtual Cable is installed.".to_owned()
        } else {
            "VB-Audio Virtual Cable isn't installed yet.".to_owned()
        };
        widgets::live_region(ui, "setup_cable", &status, false);
        if found {
            widgets::callout(ui, Tone::Ok, &status, None);
        } else {
            widgets::callout(ui, Tone::Warn, &status, None);
            ui.add_space(8.0);
            widgets::card(ui, |ui| {
                ui.set_width(ui.available_width());
                for (n, text) in [
                    "Download VB-Cable from vb-audio.com (free).",
                    "Unzip it, right-click VBCABLE_Setup_x64.exe and choose “Run as administrator”, then Install Driver.",
                    "Restart Windows. This page notices when it's there.",
                ]
                .iter()
                .enumerate()
                {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(widgets::strong(format!("{}.", n + 1), theme::BODY));
                        ui.label(*text);
                    });
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if Button::new("Open vb-audio.com").icon(icon::ARROW_SQUARE_OUT).primary().show(ui).clicked() {
                        ui.ctx().open_url(egui::OpenUrl::new_tab("https://vb-audio.com/Cable/"));
                    }
                    if Button::new("Check again").show(ui).clicked() {
                        self.onboarding.last_check = None;
                    }
                });
            });
        }
        if hijacked {
            ui.add_space(8.0);
            if widgets::callout(
                ui,
                Tone::Bad,
                "Windows is sending all sound to “CABLE Input” (the installer does this), so you'd hear nothing. Make your headphones the default playback device; this warning clears by itself.",
                Some("Open Sound settings"),
            ) {
                super::app::open_sound_settings();
            }
        }
    }

    fn step_mic(&mut self, ui: &mut Ui) {
        self.step_heading(ui, "Check your microphone", "soundbored passes your real mic through to voice chat, so people still hear you.");
        let lists = self.settings_devices();
        let level = self.onboarding.mic_level;
        let heard = self.onboarding.mic_heard;
        widgets::card(ui, |ui| {
            ui.set_width(ui.available_width());
            let audio = &mut self.config.audio;
            let selected = audio
                .mic_device
                .as_ref()
                .and_then(|v| lists.inputs.iter().find(|d| &d.id == v))
                .map(|d| d.name.clone())
                .unwrap_or_else(|| "Windows default".to_owned());
            widgets::setting_row(ui, "Microphone", "", |ui, name| {
                super::settings::named_combo(ui, "setup_mic", &selected, 300.0, name, |ui| {
                    ui.selectable_value(&mut audio.mic_device, None, "Windows default");
                    for d in &lists.inputs {
                        ui.selectable_value(&mut audio.mic_device, Some(d.id.clone()), &d.name);
                    }
                });
            });
            ui.add_space(4.0);
            widgets::meter(ui, level, ui.available_width(), "Microphone level");
            let msg = if heard { "We can hear you." } else { "Say something: the bar should move." };
            ui.horizontal(|ui| {
                if heard {
                    widgets::status_mark(ui, Tone::Ok, "Heard");
                }
                ui.label(if heard { RichText::new(msg).color(c(pal(ui.ctx()).ok)) } else { widgets::secondary(ui, msg) });
            });
            widgets::live_region(ui, "setup_mic", if heard { msg } else { "" }, false);
            ui.add_space(6.0);
            widgets::setting_row(
                ui,
                "Pass my microphone through",
                "Turn off only if Discord or your game already uses your real mic.",
                |ui, name| widgets::toggle(ui, &mut audio.passthrough, name),
            );
        });
    }

    fn step_connect(&mut self, ui: &mut Ui) {
        self.step_heading(ui, "Point voice chat at the cable", "In Discord (or your game), choose the cable as your microphone.");
        let p = pal(ui.ctx());
        let mut copy = false;
        let mut test = false;
        widgets::card(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(widgets::secondary(ui, "In Discord: User Settings → Voice & Video → Input Device"));
            ui.horizontal(|ui| {
                egui::Frame::new().fill(c(p.sidebar)).stroke(Stroke::new(1.0, c(p.border_strong))).corner_radius(6).inner_margin(8).show(
                    ui,
                    |ui| {
                        ui.label(RichText::new(CABLE_NAME).family(theme::semibold()));
                    },
                );
                copy = Button::new("Copy").icon(icon::COPY).name("Copy the device name").show(ui).clicked();
            });
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(icon::INFO).color(c(p.accent)));
                ui.label(widgets::secondary(
                    ui,
                    "Also turn off Noise Suppression (Krisp) and Echo Cancellation there: they filter out sound effects.",
                ));
            });
        });
        ui.add_space(12.0);
        widgets::card(ui, |ui| {
            ui.set_width(ui.available_width());
            widgets::setting_row(
                ui,
                "Send a test sound",
                "Plays a chime into the cable and your headphones, and listens on the other end.",
                |ui, _| {
                    let running = self.onboarding.probe == Some(Probe::Running);
                    test = Button::new(if running { "Listening…" } else { "Send a test sound" })
                        .icon(icon::PLAY)
                        .enabled(!running)
                        .show(ui)
                        .clicked();
                },
            );
            let (tone, text) = match &self.onboarding.probe {
                Some(Probe::Heard) => (Some(Tone::Ok), "Sound is coming out of the cable. If friends still can't hear it, check the input device in Discord.".to_owned()),
                Some(Probe::Silent) => (Some(Tone::Warn), "Nothing came out of the cable. Is VB-Cable installed, and is “Voice chat cable” in Settings → Audio set to CABLE Input?".to_owned()),
                Some(Probe::Failed(e)) => (Some(Tone::Bad), format!("Couldn't listen to the cable: {e}")),
                _ => (None, String::new()),
            };
            if let Some(t) = tone {
                widgets::callout(ui, t, &text, None);
            }
            widgets::live_region(ui, "setup_probe", &text, tone == Some(Tone::Bad));
        });
        if copy {
            ui.ctx().copy_text(CABLE_NAME.to_owned());
            self.toast("Copied “CABLE Output (VB-Audio Virtual Cable)”");
        }
        if test {
            let cue = Arc::new(crate::audio::engine::cue_tone());
            self.core.engine.send(EngineCommand::Play { pcm: cue, gain: 1.0, exclusive: false });
            self.onboarding.probe = Some(Probe::Running);
            if self.system {
                self.jobs.spawn(|| {
                    JobResult::CableProbe(devices::probe_cable_output(Duration::from_millis(1500)).map_err(|e| format!("{e:#}")))
                });
            } else {
                self.onboarding.probe = Some(Probe::Silent);
            }
        }
    }

    fn step_hotkey(&mut self, ui: &mut Ui) {
        self.step_heading(ui, "Your hotkey", "In game, this opens the HUD: a keyboard of your clips. Then press a key to play its clip.");
        let p = pal(ui.ctx());
        let keys = chord_keys(&self.config.hotkeys.trigger);
        let mut change = None;
        widgets::card(ui, |ui| {
            ui.set_width(ui.available_width());
            widgets::setting_row(ui, "Open the HUD", "", |ui, _| {
                let r = Button::new("Change…").name("Change HUD shortcut").show(ui);
                if r.clicked() {
                    change = Some(r.id);
                }
                widgets::chord(ui, &keys);
            });
        });
        if let Some(id) = change {
            self.open_recorder(RecordTarget::Trigger, id);
        }
        ui.add_space(12.0);
        widgets::card(ui, |ui| {
            ui.set_width(ui.available_width());
            let done = self.onboarding.hud_opened;
            ui.horizontal_wrapped(|ui| {
                if done {
                    widgets::status_mark(ui, Tone::Ok, "Done");
                    ui.label(RichText::new("The HUD opened. Press Esc to close it.").color(c(p.ok)));
                } else {
                    ui.label(widgets::strong("Try it: press", theme::BODY));
                    widgets::chord(ui, &keys);
                    ui.label(widgets::strong("now.", theme::BODY));
                }
            });
            widgets::live_region(ui, "setup_hotkey", if done { "The HUD opened. Press Esc to close it." } else { "" }, false);
        });
    }

    fn step_sounds(&mut self, ui: &mut Ui) {
        self.step_heading(ui, "Add your first sounds", "Pick a few classics. Each one goes on the next free key.");
        let p = pal(ui.ctx());
        ui.horizontal_wrapped(|ui| {
            for (i, s) in SUGGESTIONS.iter().enumerate() {
                let on = self.onboarding.suggestion == Some(i);
                if widgets::filter_chip(ui, s, crate::palette::Rgb::hex(0x6E9BFF), on, s).clicked() && !on {
                    self.onboarding.suggestion = Some(i);
                    self.browse.mi_query = (*s).to_owned();
                    self.mi_search(1);
                }
            }
        });
        ui.add_space(10.0);
        let results: Vec<_> = self.browse.mi_results.iter().take(5).cloned().collect();
        let count =
            if self.onboarding.suggestion.is_some() && !self.browse.mi_busy { format!("{} results", results.len()) } else { String::new() };
        widgets::live_region(ui, "setup_results", &count, false);
        if self.browse.mi_busy {
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new());
                ui.label(widgets::dim(ui, "Searching…"));
            });
        } else if let Some(e) = self.browse.mi_error.clone() {
            widgets::callout(ui, Tone::Warn, &e, None);
        }
        if self.onboarding.suggestion.is_some() {
            widgets::card(ui, |ui| {
                ui.set_width(ui.available_width());
                for r in &results {
                    ui.horizontal(|ui| {
                        let previewing = self.browse.previewing.contains(&r.audio_url);
                        let play = Button::icon_only(if previewing { icon::STOP } else { icon::PLAY }, format!("Preview “{}”", r.title))
                            .selected(previewing);
                        if play.show(ui).clicked() {
                            self.preview_web(&r.audio_url, "mp3");
                        }
                        ui.label(RichText::new(&r.title).color(c(p.text)));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if let Some(id) = self.library.find_by_url(&r.audio_url).map(|c| c.id.clone()) {
                                let key = self.config.board.slots_for(&id).first().map(|s| self.slot_labels[s.index()].clone());
                                widgets::status_mark(ui, Tone::Ok, "Added");
                                ui.label(
                                    RichText::new(match key {
                                        Some(k) => format!("On {k}"),
                                        None => "Added".into(),
                                    })
                                    .color(c(p.ok)),
                                );
                            } else if self.browse.fetching.contains(&r.audio_url) {
                                ui.add(egui::Spinner::new());
                            } else if let Some(slot) = self.config.board.first_free() {
                                let key = self.slot_labels[slot.index()].clone();
                                let b = Button::new(format!("Add to {key}")).name(format!("Add to {key}: “{}”", r.title)).icon(icon::PLUS);
                                if b.show(ui).clicked() {
                                    self.fetch_instant(r, Some(slot));
                                }
                            }
                        });
                    });
                }
            });
        }
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            ui.label(widgets::secondary(ui, "Have your own sounds?"));
            if Button::new("Import audio files…").icon(icon::FOLDER_OPEN).show(ui).clicked()
                && let Some(files) = rfd::FileDialog::new()
                    .set_title("Import audio clips")
                    .add_filter("Audio", crate::library::SUPPORTED_EXTENSIONS)
                    .pick_files()
            {
                self.import_files(files);
            }
        });
    }

    fn step_done(&mut self, ui: &mut Ui) {
        self.step_heading(ui, "You're all set", "");
        let keys = chord_keys(&self.config.hotkeys.trigger);
        widgets::card(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.label(widgets::strong("In game:", theme::BODY));
                widgets::chord(ui, &keys);
                ui.label("then a key to play its clip.");
            });
            ui.label(widgets::secondary(ui, "Press F1 in this window any time for all the shortcuts."));
        });
        ui.add_space(12.0);
        widgets::card(ui, |ui| {
            ui.set_width(ui.available_width());
            let g = &mut self.config.general;
            widgets::setting_row(ui, "Start with Windows", "So your hotkeys are ready whenever you play.", |ui, name| {
                widgets::toggle(ui, &mut g.start_with_windows, name)
            });
        });
    }

    fn settings_devices(&mut self) -> crate::audio::devices::DeviceLists {
        if self.system { devices::list_devices() } else { Default::default() }
    }
}

/// One step in the left rail: number (or ✓), name, current marker.
fn rail_item(ui: &mut Ui, i: usize, name: &str, current: usize) -> egui::Response {
    let p = pal(ui.ctx());
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 38.0), Sense::click());
    let done = i < current;
    let is_current = i == current;
    if ui.is_rect_visible(rect) {
        if is_current {
            ui.painter().rect_filled(rect, CornerRadius::same(8), c(p.sidebar.mix(p.accent, 0.15)));
        } else if resp.hovered() {
            ui.painter().rect_filled(rect, CornerRadius::same(8), c(p.card));
        }
        let center = egui::pos2(rect.left() + 20.0, rect.center().y);
        if done {
            ui.painter().circle_filled(center, 11.0, c(p.ok));
            ui.painter().text(center, Align2::CENTER_CENTER, icon::CHECK, FontId::proportional(13.0), c(p.on_accent));
        } else if is_current {
            ui.painter().circle_filled(center, 11.0, c(p.accent));
            ui.painter().text(center, Align2::CENTER_CENTER, (i + 1).to_string(), FontId::new(12.0, theme::semibold()), c(p.on_accent));
        } else {
            ui.painter().circle_stroke(center, 10.5, Stroke::new(1.0, c(p.control_edge)));
            ui.painter().text(center, Align2::CENTER_CENTER, (i + 1).to_string(), FontId::new(12.0, theme::semibold()), c(p.text_dim));
        }
        let col = if is_current || done { p.text } else { p.text_secondary };
        let family = if is_current { theme::semibold() } else { egui::FontFamily::Proportional };
        ui.painter().text(
            egui::pos2(rect.left() + 42.0, rect.center().y),
            Align2::LEFT_CENTER,
            name,
            FontId::new(theme::BODY, family),
            c(col),
        );
    }
    let spoken = format!("{}. {name}{}", i + 1, if done { ", done" } else { "" });
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, &spoken));
    if is_current {
        ui.ctx().accesskit_node_builder(resp.id, |n| n.set_aria_current(AriaCurrent::Step));
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

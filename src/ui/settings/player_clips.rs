//! Settings → Player clips (moved here from the old Player clips tab).

use std::collections::BTreeSet;

use eframe::egui;

use egui::{RichText, Ui};

use super::{group, named_combo, named_slider, rule};
use crate::config::{AppRule, OverlayPosition, SttModel};
use crate::listen::apps;
use crate::sources::models;
use crate::ui::app::SoundboredApp;
use crate::ui::theme::{c, icon, pal};
use crate::ui::widgets::{self, Button, Tone};

impl SoundboredApp {
    pub(super) fn settings_player_clips(&mut self, ui: &mut Ui) {
        let status = self.core.listener().status();
        let playing = self.core.listener().shared.apps.load_full();
        group(ui, "Player clips", |ui| {
            let mut enabled = self.config.player_clips.enabled;
            widgets::setting_row(
                ui,
                "Suggest clips of what other players say",
                "Listens to voice chat and games on this PC and transcribes speech locally. Nothing is uploaded.",
                |ui, name| widgets::toggle(ui, &mut enabled, name),
            );
            if enabled != self.config.player_clips.enabled {
                if enabled && !self.config.player_clips.notice_accepted {
                    self.feed.notice_open = true;
                    self.feed.notice_at = ui.ctx().cumulative_frame_nr();
                } else {
                    self.config.player_clips.enabled = enabled;
                    if enabled && !self.setup_complete() {
                        self.start_clips_setup();
                    }
                }
            }
            if self.config.player_clips.enabled {
                rule(ui);
                widgets::setting_row(ui, "Status", "", |ui, _| {
                    let tone = match status {
                        crate::listen::ListenStatus::Listening => Tone::Ok,
                        crate::listen::ListenStatus::Error(_) => Tone::Bad,
                        crate::listen::ListenStatus::Off => Tone::Neutral,
                        _ => Tone::Warn,
                    };
                    widgets::pill(ui, &status.label(), tone);
                });
                self.setup_status(ui);
            }
        });
        if !self.config.player_clips.enabled {
            return;
        }

        let mut model_changed = false;
        group(ui, "Speech", |ui| {
            let pc = &mut self.config.player_clips;
            let before = pc.model;
            let detail = models::info(pc.model).map(|i| format!("{}: {} MB · {}", i.label, i.size_mb, i.file)).unwrap_or_default();
            widgets::setting_row(ui, "Speech model", &detail, |ui, name| {
                widgets::segmented(
                    ui,
                    &mut pc.model,
                    &[
                        (SttModel::Fast, "Fast"),
                        (SttModel::Balanced, "Balanced"),
                        (SttModel::Accurate, "Accurate"),
                        (SttModel::Custom, "File…"),
                    ],
                    name,
                )
            });
            if pc.model == SttModel::Custom && before != SttModel::Custom {
                match rfd::FileDialog::new().set_title("Choose a whisper.cpp (ggml) model").add_filter("ggml model", &["bin"]).pick_file() {
                    Some(file) => pc.custom_model = Some(file),
                    None => pc.model = before,
                }
            }
            model_changed = pc.model != before;
            if pc.model == SttModel::Custom {
                let path = pc.custom_model.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
                ui.label(widgets::dim(ui, path));
            }
            rule(ui);
            let mut tag = pc.save_tag.clone();
            widgets::setting_row(ui, "Tag saved clips", "Saved clips get this tag (made if it doesn't exist).", |ui, name| {
                let r = ui.add(egui::TextEdit::singleline(&mut tag).desired_width(140.0).hint_text("No tag"));
                widgets::name(ui, &r, name);
            });
            pc.save_tag = tag;
        });
        if model_changed && !self.setup_complete() {
            self.start_clips_setup();
        }

        group(ui, "In-game overlay", |ui| {
            let pc = &mut self.config.player_clips;
            widgets::setting_row(ui, "Show new clips in a corner of the screen", "", |ui, name| widgets::toggle(ui, &mut pc.overlay, name));
            if pc.overlay {
                rule(ui);
                widgets::setting_row(ui, "Position", "", |ui, name| {
                    named_combo(ui, "overlay_pos", pc.overlay_position.label(), 160.0, name, |ui| {
                        for p in OverlayPosition::ALL {
                            ui.selectable_value(&mut pc.overlay_position, p, p.label());
                        }
                    });
                });
                rule(ui);
                widgets::setting_row(ui, "Show each clip for", "", |ui, name| {
                    named_slider(ui, &mut pc.overlay_seconds, 5..=60, name, |v| format!("{v:.0} seconds"), |v| format!("{v:.0} s"))
                });
            }
        });

        group(ui, "Apps", |ui| {
            let p = pal(ui.ctx());
            ui.label(widgets::secondary(
                ui,
                "Each app is listened to separately, so voice chat never mixes with game sound. “Isolate voices” removes game \
                 sounds from speech (for voice chat built into a game).",
            ));
            let pc = &mut self.config.player_clips;
            let mut exes: BTreeSet<String> = pc.apps.keys().cloned().collect();
            exes.extend(playing.iter().map(|a| a.exe.clone()));
            if exes.is_empty() {
                ui.label(widgets::dim(ui, "Apps show up here once they play sound."));
            }
            for exe in exes {
                let live = playing.iter().find(|a| a.exe == exe);
                let pretty = apps::pretty_name(&exe);
                let mut rule_now = apps::rule_for(pc, &exe);
                let before = rule_now;
                ui.horizontal(|ui| {
                    let (tone, what) = match live {
                        Some(a) if a.speaking => (Tone::Ok, "speaking now"),
                        Some(_) => (Tone::Info, "playing sound"),
                        None => (Tone::Neutral, "quiet"),
                    };
                    widgets::status_mark(ui, tone, &format!("{pretty}: {what}"));
                    ui.label(RichText::new(&pretty).color(c(p.text))).on_hover_text(&exe);
                    let kind = if apps::is_voice_app(&exe) {
                        "voice chat"
                    } else if apps::is_music_app(&exe) {
                        "music"
                    } else {
                        ""
                    };
                    if !kind.is_empty() {
                        ui.label(widgets::dim(ui, kind));
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if rule_now.listen {
                            let b = Button::new("Isolate voices")
                                .name(format!("Isolate voices in {pretty}"))
                                .small()
                                .selected(rule_now.isolate);
                            if b.show(ui).clicked() {
                                rule_now.isolate = !rule_now.isolate;
                            }
                        }
                        let b = Button::new("Listen").name(format!("Listen to {pretty}")).small().selected(rule_now.listen);
                        if b.show(ui).clicked() {
                            rule_now.listen = !rule_now.listen;
                        }
                    });
                });
                if rule_now != before {
                    pc.apps.insert(exe.clone(), AppRule { ..rule_now });
                }
            }
        });

        group(ui, "Advanced", |ui| {
            let pc = &mut self.config.player_clips;
            widgets::setting_row(ui, "CPU threads", "More threads transcribe faster but take more CPU from your game.", |ui, name| {
                named_slider(ui, &mut pc.threads, 1..=8, name, |v| format!("{v:.0} threads"), |v| format!("{v:.0}"))
            });
            rule(ui);
            let mut secs = pc.max_bite_ms as f32 / 1000.0;
            widgets::setting_row(ui, "Longest clip", "", |ui, name| {
                named_slider(ui, &mut secs, 2.0..=12.0, name, |v| format!("{v:.0} seconds"), |v| format!("{v:.0} s"))
            });
            pc.max_bite_ms = (secs.round() * 1000.0) as u64;
            rule(ui);
            widgets::setting_row(ui, "Keep clips for", "Unsaved clips disappear after this.", |ui, name| {
                named_slider(ui, &mut pc.keep_minutes, 1..=60, name, |v| format!("{v:.0} minutes"), |v| format!("{v:.0} min"))
            });
        });
        let _ = icon::GEAR;
    }
}

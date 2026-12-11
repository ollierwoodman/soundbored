//! Settings → About: version, privacy, help, licences, reset.

use eframe::egui;

use egui::{RichText, Ui};

use super::{group, rule};
use crate::config::Config;
use crate::ui::app::SoundboredApp;
use crate::ui::theme::{self, c, icon, pal};
use crate::ui::widgets::{self, Button, Confirm};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

impl SoundboredApp {
    /// Versions, OS and device names for bug reports. Never key data.
    pub(in crate::ui) fn diagnostics(&self) -> String {
        let (mic, cable, monitor) = self.core.engine.status.snapshot();
        let dev = |s: &crate::audio::engine::StreamStatus| {
            format!(
                "{} ({})",
                s.device.clone().unwrap_or_else(|| "none".into()),
                if s.running { "running".to_owned() } else { s.error.clone().unwrap_or_else(|| "stopped".into()) }
            )
        };
        format!(
            "soundbored {VERSION}\nOS: {} {}\nAdministrator: {}\nMicrophone: {}\nVoice chat cable: {}\nHeadphones: {}\n\
             Player clips: {}\nClips: {}\nData folder: {}\n",
            std::env::consts::OS,
            std::env::consts::ARCH,
            if crate::platform::self_elevated() { "yes" } else { "no" },
            dev(&mic),
            dev(&cable),
            dev(&monitor),
            if self.config.player_clips.enabled { "on" } else { "off" },
            self.library.clips.len(),
            self.paths.root.display(),
        )
    }

    pub(super) fn settings_about(&mut self, ui: &mut Ui) {
        let p = pal(ui.ctx());
        let mut copy = false;
        let mut logs = false;
        let mut licences = false;
        widgets::card(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(icon::WAVEFORM).size(28.0).color(c(p.accent)));
                ui.vertical(|ui| {
                    ui.label(widgets::strong("soundbored", theme::TITLE));
                    ui.label(widgets::secondary(ui, format!("Version {VERSION}")));
                });
            });
        });
        ui.add_space(18.0);

        if crate::update::enabled() {
            self.updates_group(ui);
        }

        group(ui, "Privacy", |ui| {
            for line in [
                "No accounts, no ads, no telemetry.",
                "soundbored only goes online when you search or download sounds, to download tools it needs (yt-dlp, the speech model), \
                 and to check for updates (once a day, unless you turn it off).",
                "Player clips are transcribed on this PC. Nothing you or others say is uploaded.",
                "Hotkeys are watched only to open the HUD; keys you press are never stored or logged.",
            ] {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(icon::CHECK).color(c(p.ok)));
                    ui.label(widgets::secondary(ui, line));
                });
            }
        });

        group(ui, "Help", |ui| {
            widgets::setting_row(
                ui,
                "Something not working?",
                "Copy these details into a bug report: versions and device names, nothing personal.",
                |ui, _| {
                    copy = Button::new("Copy diagnostics").icon(icon::COPY).show(ui).clicked();
                },
            );
            rule(ui);
            widgets::setting_row(ui, "Log files", "", |ui, _| {
                logs = Button::new("Open logs folder").icon(icon::FOLDER_OPEN).show(ui).clicked();
            });
            rule(ui);
            widgets::setting_row(ui, "Third-party licences", "soundbored is built on open-source software.", |ui, _| {
                licences = Button::new("View licences").show(ui).clicked();
            });
        });

        group(ui, "Reset", |ui| {
            widgets::setting_row(
                ui,
                "Reset all settings",
                "Hotkeys, audio devices, HUD and player-clip settings go back to their defaults. Your clips, keys and tags stay.",
                |ui, _| {
                    let r = Button::new("Reset all settings…").danger().show(ui);
                    ui.ctx().accesskit_node_builder(r.id, |n| n.set_has_popup(egui::accesskit::HasPopup::Dialog));
                    if r.clicked() {
                        self.settings.reset_confirm = true;
                    }
                },
            );
        });

        if copy {
            ui.ctx().copy_text(self.diagnostics());
            self.toast("Copied the diagnostics");
        }
        if logs {
            crate::ui::library::open_folder(&self.paths.logs_dir);
        }
        if licences {
            let notices =
                std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join("THIRD-PARTY-NOTICES.txt"))).filter(|p| p.exists());
            match notices {
                Some(path) => crate::ui::library::open_folder(&path),
                None => self.toast_info("The licence list ships with the release download (THIRD-PARTY-NOTICES.txt)."),
            }
        }
    }

    pub(super) fn reset_dialog(&mut self, ctx: &egui::Context) {
        if !self.settings.reset_confirm {
            return;
        }
        let answer = widgets::confirm_dialog(
            ctx,
            "reset",
            "Reset all settings?",
            "Hotkeys, audio devices, HUD and player-clip settings go back to their defaults. Your clips, keys and tags stay. \
             This can't be undone.",
            "Reset settings",
            true,
        );
        match answer {
            Confirm::Confirmed => {
                self.settings.reset_confirm = false;
                let old = std::mem::take(&mut self.config);
                let mut fresh = Config { board: old.board, ..Config::default() };
                fresh.ui.setup_done = true;
                fresh.ui.window = old.ui.window;
                fresh.ui.last_page = old.ui.last_page;
                self.config = fresh;
                self.toast("Settings are back to their defaults");
            }
            Confirm::Cancelled => self.settings.reset_confirm = false,
            Confirm::Pending => {}
        }
    }
}

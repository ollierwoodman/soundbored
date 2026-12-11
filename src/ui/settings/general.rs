//! Settings → General: start-up, appearance, accessibility, data folder,
//! administrator mode.

use eframe::egui::Ui;

use super::{group, rule};
use crate::config::Tristate;
use crate::platform;
use crate::ui::app::SoundboredApp;
use crate::ui::widgets::{self, Button, Tone};

const TRISTATE: [(Tristate, &str); 3] = [(Tristate::Auto, "Auto"), (Tristate::On, "On"), (Tristate::Off, "Off")];

impl SoundboredApp {
    pub(super) fn settings_general(&mut self, ui: &mut Ui) {
        group(ui, "Start-up", |ui| {
            let g = &mut self.config.general;
            widgets::setting_row(ui, "Start with Windows", "Start soundbored when you sign in.", |ui, name| {
                widgets::toggle(ui, &mut g.start_with_windows, name)
            });
            rule(ui);
            widgets::setting_row(ui, "Start hidden", "Start in the system tray, without opening this window.", |ui, name| {
                widgets::toggle(ui, &mut g.start_minimized, name)
            });
            rule(ui);
            widgets::setting_row(
                ui,
                "Keep running when the window is closed",
                "Closing the window leaves soundbored in the tray, so hotkeys keep working.",
                |ui, name| widgets::toggle(ui, &mut g.close_to_tray, name),
            );
        });

        group(ui, "Appearance", |ui| {
            let mut scale = (self.config.ui.scale * 100.0).round() as u32;
            let note = match self.interface_size_cap() {
                Some(cap) => {
                    format!("Also Ctrl+= and Ctrl+−. This screen fits up to {:.0}%, so bigger sizes show at that.", (cap * 100.0).floor())
                }
                None => "Also Ctrl+= and Ctrl+−.".to_owned(),
            };
            widgets::setting_row(ui, "Interface size", &note, |ui, name| {
                widgets::segmented(ui, &mut scale, &[(90, "90%"), (100, "100%"), (110, "110%"), (125, "125%"), (150, "150%")], name)
            });
            if (scale as f32 / 100.0 - self.config.ui.scale).abs() > 0.004 && [90, 100, 110, 125, 150].contains(&scale) {
                self.config.ui.scale = scale as f32 / 100.0;
            }
        });

        group(ui, "Accessibility", |ui| {
            let u = &mut self.config.ui;
            widgets::setting_row(
                ui,
                "Increase contrast",
                "Stronger borders and brighter text. Auto follows Windows contrast themes.",
                |ui, name| widgets::segmented(ui, &mut u.contrast, &TRISTATE, name),
            );
            rule(ui);
            widgets::setting_row(
                ui,
                "Reduce motion",
                "Stops pulsing dots and sliding toasts. Live sound meters keep moving. Auto follows Windows.",
                |ui, name| widgets::segmented(ui, &mut u.reduce_motion, &TRISTATE, name),
            );
        });

        let elevated = self.system && platform::self_elevated();
        let mut restart = false;
        let mut open = false;
        let mut setup = false;
        group(ui, "Advanced", |ui| {
            widgets::setting_row(ui, "Setup", "Walk through the virtual cable, microphone and hotkey again.", |ui, _| {
                setup = Button::new("Run setup again").show(ui).clicked();
            });
            rule(ui);
            let root = self.paths.root.display().to_string();
            let what = if self.paths.portable() { format!("{root} (portable: settings travel with the folder)") } else { root };
            widgets::setting_row(ui, "Data folder", &what, |ui, _| {
                open = Button::new("Open folder").icon(crate::ui::theme::icon::FOLDER_OPEN).show(ui).clicked();
            });
            rule(ui);
            if elevated {
                widgets::setting_row(ui, "Running as administrator", "Hotkeys work in games that run as administrator too.", |ui, _| {
                    widgets::status_mark(ui, Tone::Ok, "Running as administrator");
                });
            } else {
                widgets::setting_row(
                    ui,
                    "Run as administrator",
                    "Games that run as administrator hide your hotkeys from soundbored unless it runs as administrator too.",
                    |ui, _| {
                        restart = Button::new("Restart as administrator").show(ui).clicked();
                    },
                );
            }
        });
        if open {
            crate::ui::library::open_folder(&self.paths.root);
        }
        if setup {
            self.restart_setup();
        }
        if restart {
            self.restart_as_admin();
        }
    }
}

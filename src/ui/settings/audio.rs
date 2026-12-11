//! Settings → Audio & voice chat: devices with live meters and tests, your
//! voice, clip volumes, and playback.

use std::sync::Arc;
use std::time::Duration;

use eframe::egui::Ui;

use super::{group, named_combo, named_slider, rule};
use crate::audio::devices::{self, DeviceInfo};
use crate::audio::engine::EngineCommand;
use crate::audio::mixer::PlaybackMode;
use crate::ui::app::SoundboredApp;
use crate::ui::theme::icon;
use crate::ui::widgets::{self, Button, Tone};

fn percent(v: f64) -> String {
    format!("{:.0}%", v * 100.0)
}

fn device_combo(ui: &mut Ui, id: &str, value: &mut Option<String>, devices: &[DeviceInfo], auto: &str, name: &str) {
    let selected =
        value.as_ref().and_then(|v| devices.iter().find(|d| &d.id == v)).map(|d| d.name.clone()).unwrap_or_else(|| auto.to_owned());
    named_combo(ui, id, &selected, 300.0, name, |ui| {
        ui.selectable_value(value, None, auto);
        for d in devices {
            ui.selectable_value(value, Some(d.id.clone()), &d.name);
        }
    });
}

impl SoundboredApp {
    pub(super) fn settings_audio(&mut self, ui: &mut Ui) {
        // Meters hold their peak and fall smoothly.
        let status = Arc::clone(&self.core.engine.status);
        let fresh = [status.mic_level.take(), status.cable_level.take(), status.monitor_level.take()];
        for (m, f) in self.settings.meters.iter_mut().zip(fresh) {
            *m = (*m * 0.85).max(f);
        }
        ui.ctx().request_repaint_after(Duration::from_millis(50));
        let lists = self.settings.devices.clone().unwrap_or_default();
        let (mic, cable, monitor) = status.snapshot();
        let meters = self.settings.meters;
        let mut refresh = false;
        let mut test_cable = false;
        let mut test_monitor = false;

        group(ui, "Devices", |ui| {
            let audio = &mut self.config.audio;
            widgets::setting_row(ui, "Microphone", "Your real mic. soundbored passes it through to voice chat.", |ui, name| {
                widgets::meter(ui, meters[0], 80.0, "Microphone level");
                device_combo(ui, "mic", &mut audio.mic_device, &lists.inputs, "Windows default", name);
            });
            rule(ui);
            widgets::setting_row(ui, "Voice chat cable", "Clips and your mic go in here. Usually “CABLE Input”.", |ui, name| {
                test_cable = Button::new("Test").name("Test voice chat cable").small().show(ui).clicked();
                widgets::meter(ui, meters[1], 80.0, "Voice chat cable level");
                device_combo(ui, "cable", &mut audio.cable_device, &lists.outputs, "Find “CABLE Input” automatically", name);
            });
            rule(ui);
            widgets::setting_row(ui, "Headphones", "Where you hear clips and previews.", |ui, name| {
                test_monitor = Button::new("Test").name("Test headphones").small().show(ui).clicked();
                widgets::meter(ui, meters[2], 80.0, "Headphones level");
                device_combo(ui, "monitor", &mut audio.monitor_device, &lists.outputs, "Windows default", name);
            });
            for (name, s) in [("Microphone", &mic), ("Voice chat cable", &cable), ("Headphones", &monitor)] {
                if let Some(e) = &s.error {
                    widgets::callout(ui, Tone::Warn, &format!("{name}: {e}"), None);
                }
            }
            if let Some(m) = &mic.device
                && devices::is_cable_output(m)
            {
                widgets::callout(ui, Tone::Bad, "Your microphone is set to the virtual cable. Pick your real mic.", None);
            }
            refresh = Button::new("Refresh devices").icon(icon::ARROW_COUNTER_CLOCKWISE).ghost().small().show(ui).clicked();
        });

        group(ui, "Your voice", |ui| {
            let audio = &mut self.config.audio;
            widgets::setting_row(
                ui,
                "Pass my microphone through",
                "So people still hear you talk. Turn off only if your game or Discord uses your real mic.",
                |ui, name| widgets::toggle(ui, &mut audio.passthrough, name),
            );
            rule(ui);
            widgets::setting_row(ui, "My voice", "How loud your mic is in voice chat.", |ui, name| {
                named_slider(ui, &mut audio.mic_gain, 0.0..=2.0, name, |v| format!("{:.0} percent", v * 100.0), percent)
            });
        });

        group(ui, "Clips", |ui| {
            let audio = &mut self.config.audio;
            widgets::setting_row(ui, "Volume in voice chat", "", |ui, name| {
                named_slider(ui, &mut audio.clips_to_mic_gain, 0.0..=1.5, name, |v| format!("{:.0} percent", v * 100.0), percent)
            });
            rule(ui);
            widgets::setting_row(ui, "Volume in my headphones", "", |ui, name| {
                named_slider(ui, &mut audio.clips_to_monitor_gain, 0.0..=1.5, name, |v| format!("{:.0} percent", v * 100.0), percent)
            });
            rule(ui);
            widgets::setting_row(ui, "When a new clip starts", "", |ui, name| {
                widgets::segmented(
                    ui,
                    &mut audio.playback_mode,
                    &[(PlaybackMode::StopPrevious, "Stop the previous one"), (PlaybackMode::Overlap, "Play over it")],
                    name,
                )
            });
            rule(ui);
            widgets::setting_row(ui, "Even out loudness", "Quiet clips get louder and loud ones quieter.", |ui, name| {
                widgets::toggle(ui, &mut audio.normalize_loudness, name)
            });
        });

        if refresh {
            self.settings.devices = Some(if self.system { devices::list_devices() } else { Default::default() });
            self.core.configure_audio(self.config.audio.clone());
        }
        let cue = || Arc::new(crate::audio::engine::cue_tone());
        if test_monitor {
            self.core.preview(cue(), 1.0);
            self.toast_info("Played a test sound in your headphones");
        }
        if test_cable {
            self.core.engine.send(EngineCommand::Play { pcm: cue(), gain: 1.0, exclusive: false });
            self.toast_info("Played a test sound into voice chat (and your headphones)");
        }
    }
}

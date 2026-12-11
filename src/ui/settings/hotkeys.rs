//! Settings → Hotkeys & push-to-talk, and the shortcut recorder dialog.

use eframe::egui;

use egui::accesskit::Role;
use egui::{RichText, Stroke, Ui, WidgetInfo};

use super::{group, named_combo, named_slider, rule};
use crate::input::chord::{KeySet, RecordMode};
use crate::input::keys::{KeyCode, Slot, is_modifier, key_label};
use crate::ptt::PttButton;
use crate::ui::app::SoundboredApp;
use crate::ui::shell::chord_keys;
use crate::ui::theme::{self, c, pal};
use crate::ui::widgets::{self, Button, Tone};

/// What the recorder is capturing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordTarget {
    Trigger,
    StopAll,
    PttKey,
}

impl RecordTarget {
    fn title(self) -> &'static str {
        match self {
            RecordTarget::Trigger => "Change the HUD shortcut",
            RecordTarget::StopAll => "Change the stop-all shortcut",
            RecordTarget::PttKey => "Change the push-to-talk key",
        }
    }
}

/// The verdict on a recorded shortcut.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChordCheck {
    Ok,
    /// Allowed, but likely to misfire.
    Risky(String),
    /// Not allowed.
    NotAllowed(String),
}

impl ChordCheck {
    pub fn allowed(&self) -> bool {
        !matches!(self, ChordCheck::NotAllowed(_))
    }
}

/// Is `keys` acceptable for `target`? `other` is the other shortcut (the
/// trigger and stop-all must differ).
pub fn validate_chord(target: RecordTarget, keys: &[KeyCode], other: &[KeyCode]) -> ChordCheck {
    if keys.is_empty() {
        return ChordCheck::NotAllowed("No keys were pressed.".into());
    }
    if target == RecordTarget::PttKey {
        return match keys {
            [_] => ChordCheck::Ok,
            _ => ChordCheck::NotAllowed("Press a single key for push-to-talk.".into()),
        };
    }
    if keys.len() == 1 && Slot::from_key(keys[0]).is_some() {
        return ChordCheck::NotAllowed(format!(
            "{} on its own can't be a shortcut: it plays a clip. Add Ctrl, Alt or Shift.",
            key_label(keys[0])
        ));
    }
    if keys.contains(&KeyCode::Escape) || keys.contains(&KeyCode::Backspace) {
        return ChordCheck::NotAllowed("Esc and Backspace are used inside the HUD.".into());
    }
    if keys.iter().all(|&k| is_modifier(k)) {
        return ChordCheck::NotAllowed("Add a key that isn't Ctrl, Alt, Shift or Win (for example Ctrl+Alt+S).".into());
    }
    if !other.is_empty() && KeySet::from_keys(keys) == KeySet::from_keys(other) {
        return ChordCheck::NotAllowed("The HUD shortcut and the stop-all shortcut must be different.".into());
    }
    let has_modifier = keys.iter().any(|&k| is_modifier(k));
    if !has_modifier && keys.iter().any(|&k| Slot::from_key(k).is_some()) {
        return ChordCheck::Risky("It has no Ctrl, Alt or Shift, so typing those keys together in chat will fire it.".into());
    }
    ChordCheck::Ok
}

/// Push-to-talk buttons offered in the picker: mouse buttons, then the keys
/// games commonly use, then the rest of the letters and digits.
fn ptt_choices() -> Vec<PttButton> {
    use KeyCode::*;
    let mut out = vec![PttButton::Mouse4, PttButton::Mouse5, PttButton::MouseMiddle];
    let keys = [
        KeyV,
        KeyT,
        KeyB,
        KeyC,
        KeyX,
        KeyZ,
        KeyQ,
        KeyE,
        KeyR,
        KeyF,
        KeyG,
        KeyY,
        KeyU,
        KeyN,
        KeyM,
        KeyH,
        KeyJ,
        KeyK,
        KeyL,
        KeyP,
        KeyO,
        KeyI,
        KeyA,
        KeyS,
        KeyD,
        KeyW,
        CapsLock,
        Tab,
        Backquote,
        AltLeft,
        ControlLeft,
        ShiftLeft,
        AltRight,
        ControlRight,
        Space,
        Digit1,
        Digit2,
        Digit3,
        Digit4,
        Digit5,
        Digit6,
        Digit7,
        Digit8,
        Digit9,
        Digit0,
        F1,
        F2,
        F3,
        F4,
        F5,
        F6,
        F7,
        F8,
        F9,
        F10,
        F11,
        F12,
        Insert,
        Home,
        PageUp,
        Delete,
        End,
        PageDown,
        Numpad0,
        NumpadAdd,
        NumpadSubtract,
        NumpadEnter,
    ];
    out.extend(keys.into_iter().map(PttButton::Key));
    out
}

impl SoundboredApp {
    /// The hook heard a full shortcut: hold it for the dialog to confirm.
    pub(in crate::ui) fn on_chord_recorded(&mut self, keys: Vec<KeyCode>) {
        if self.settings.recording.take().is_none() {
            return;
        }
        self.settings.captured = Some(keys);
    }

    pub(in crate::ui) fn on_record_timed_out(&mut self) {
        if self.settings.recording.take().is_some() {
            self.settings.timed_out = true;
        }
    }

    /// Simulate the hook recording `keys` (UI tests have no hook).
    #[doc(hidden)]
    pub fn test_record(&mut self, keys: Vec<KeyCode>) {
        self.on_chord_recorded(keys);
    }

    pub(in crate::ui) fn open_recorder(&mut self, target: RecordTarget, from: egui::Id) {
        self.settings.recorder = Some(target);
        self.settings.return_focus = Some(from);
        self.start_recording(target);
    }

    fn start_recording(&mut self, target: RecordTarget) {
        self.settings.captured = None;
        self.settings.timed_out = false;
        self.settings.heard.clear();
        self.settings.recording = Some(target);
        let mode = if target == RecordTarget::PttKey { RecordMode::SingleKey } else { RecordMode::Chord };
        self.core.start_recording(mode);
    }

    fn close_recorder(&mut self, ctx: &egui::Context) {
        if self.settings.recording.take().is_some() {
            self.core.cancel_recording();
        }
        self.settings.recorder = None;
        self.settings.captured = None;
        self.settings.timed_out = false;
        if let Some(id) = self.settings.return_focus.take() {
            widgets::focus_next_frame(ctx, id);
        }
    }

    fn apply_recorded(&mut self, target: RecordTarget, keys: Vec<KeyCode>) {
        match target {
            RecordTarget::Trigger => {
                self.config.hotkeys.trigger = keys;
                self.toast(format!("HUD shortcut is now {}", chord_keys(&self.config.hotkeys.trigger).join("+")));
            }
            RecordTarget::StopAll => {
                self.config.hotkeys.stop_all = keys;
                self.toast(format!("Stop-all shortcut is now {}", chord_keys(&self.config.hotkeys.stop_all).join("+")));
            }
            RecordTarget::PttKey => {
                if let [key] = keys.as_slice() {
                    self.config.push_to_talk.button = Some(PttButton::Key(*key));
                    self.config.push_to_talk.enabled = true;
                    self.toast(format!("Push-to-talk key is now {}", key_label(*key)));
                }
            }
        }
    }

    pub(in crate::ui) fn recorder_dialog(&mut self, ctx: &egui::Context) {
        let Some(target) = self.settings.recorder else { return };
        let p = pal(ctx);
        let other = match target {
            RecordTarget::Trigger => self.config.hotkeys.stop_all.clone(),
            RecordTarget::StopAll => self.config.hotkeys.trigger.clone(),
            RecordTarget::PttKey => Vec::new(),
        };
        let check = self.settings.captured.as_ref().map(|k| validate_chord(target, k, &other));
        let mut action = None;
        let modal = egui::Modal::new(egui::Id::unique("recorder"))
            .frame(
                egui::Frame::new()
                    .fill(c(p.popover))
                    .stroke(Stroke::new(1.0, c(p.border_strong)))
                    .corner_radius(theme::RADIUS_DIALOG)
                    .inner_margin(20),
            )
            .show(ctx, |ui| {
                ui.set_width(420.0);
                let h = ui.label(widgets::strong(target.title(), theme::TITLE));
                h.widget_info(|| WidgetInfo::labeled(Role::Heading, true, target.title()));
                ui.add_space(2.0);
                let prompt = if target == RecordTarget::PttKey {
                    "Press the key you hold to talk in your game."
                } else {
                    "Hold the keys you want together, then let go."
                };
                ui.label(widgets::secondary(ui, prompt));
                ui.add_space(10.0);
                // Live keycaps: what's held now, or what was captured.
                let shown: Vec<KeyCode> = self.settings.captured.clone().unwrap_or_else(|| self.settings.heard.clone());
                egui::Frame::new().fill(c(p.sidebar)).stroke(Stroke::new(1.0, c(p.border_strong))).corner_radius(8).inner_margin(14).show(
                    ui,
                    |ui| {
                        ui.set_width(ui.available_width());
                        ui.set_min_height(36.0);
                        ui.vertical_centered(|ui| {
                            if shown.is_empty() {
                                let waiting = if self.settings.timed_out { "No key press arrived" } else { "Waiting for keys…" };
                                ui.label(widgets::dim(ui, waiting));
                            } else {
                                widgets::chord(ui, &chord_keys(&shown));
                            }
                        });
                    },
                );
                ui.add_space(8.0);
                let (tone, text) = match (&check, self.settings.timed_out) {
                    (_, true) => (
                        Some(Tone::Bad),
                        "No key press reached soundbored. If the focused app runs as administrator, restart soundbored as \
                         administrator too."
                            .to_owned(),
                    ),
                    (Some(ChordCheck::Ok), _) => (Some(Tone::Ok), "Looks good.".to_owned()),
                    (Some(ChordCheck::Risky(m)), _) => (Some(Tone::Warn), format!("Risky: {m}")),
                    (Some(ChordCheck::NotAllowed(m)), _) => (Some(Tone::Bad), format!("Not allowed: {m}")),
                    (None, _) => (None, "Esc cancels.".to_owned()),
                };
                match tone {
                    Some(t) => {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new(t.icon()).color(c(t.color(p))).size(16.0));
                            ui.label(RichText::new(&text).color(c(t.text(p))));
                        });
                    }
                    None => {
                        ui.label(widgets::dim(ui, &text));
                    }
                }
                // Announce the verdict (and live keys) to screen readers.
                widgets::live_region(ui, "recorder", if tone.is_some() { &text } else { "" }, tone == Some(Tone::Bad));
                ui.add_space(12.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let can_save = check.as_ref().is_some_and(ChordCheck::allowed);
                    if Button::new("Save").primary().enabled(can_save).show(ui).clicked() {
                        action = Some("save");
                    }
                    if (self.settings.captured.is_some() || self.settings.timed_out) && Button::new("Try again").show(ui).clicked() {
                        action = Some("again");
                    }
                    let cancel = Button::new("Cancel").show(ui);
                    if self.settings.recording.is_none() && !ui.ctx().memory(|m| m.focused().is_some()) {
                        cancel.request_focus();
                    }
                    if cancel.clicked() {
                        action = Some("cancel");
                    }
                });
            });
        if modal.should_close() && action.is_none() && self.settings.recording.is_none() {
            action = Some("cancel");
        }
        match action {
            Some("save") => {
                if let Some(keys) = self.settings.captured.clone() {
                    self.apply_recorded(target, keys);
                }
                self.close_recorder(ctx);
            }
            Some("again") => self.start_recording(target),
            Some("cancel") => self.close_recorder(ctx),
            _ => {}
        }
    }

    /// Shortcut shown as keycaps, plus Change… (and Clear for stop-all).
    fn shortcut_row(&mut self, ui: &mut Ui, title: &str, description: &str, target: RecordTarget) {
        let keys = match target {
            RecordTarget::Trigger => self.config.hotkeys.trigger.clone(),
            RecordTarget::StopAll => self.config.hotkeys.stop_all.clone(),
            RecordTarget::PttKey => Vec::new(),
        };
        let change_name = match target {
            RecordTarget::Trigger => "Change HUD shortcut",
            RecordTarget::StopAll => "Change stop-all shortcut",
            RecordTarget::PttKey => "Change push-to-talk key",
        };
        widgets::setting_row(ui, title, description, |ui, _| {
            let change = Button::new("Change…").name(change_name).show(ui);
            ui.ctx().accesskit_node_builder(change.id, |n| n.set_has_popup(egui::accesskit::HasPopup::Dialog));
            if change.clicked() {
                self.open_recorder(target, change.id);
            }
            if target == RecordTarget::StopAll
                && !keys.is_empty()
                && Button::new("Clear").name("Clear stop-all shortcut").ghost().show(ui).clicked()
            {
                self.config.hotkeys.stop_all.clear();
            }
            if keys.is_empty() {
                ui.label(widgets::dim(ui, "Off"));
            } else {
                widgets::chord(ui, &chord_keys(&keys));
            }
        });
    }

    pub(super) fn settings_hotkeys(&mut self, ui: &mut Ui) {
        group(ui, "Shortcuts", |ui| {
            let mut on = self.config.hotkeys.enabled;
            widgets::setting_row(ui, "Global hotkeys", "Turn off to stop soundbored reacting to keys in games.", |ui, name| {
                widgets::toggle(ui, &mut on, name)
            });
            self.config.hotkeys.enabled = on;
            rule(ui);
            self.shortcut_row(ui, "Open the HUD", "Press in game, then a key to play its clip.", RecordTarget::Trigger);
            rule(ui);
            self.shortcut_row(ui, "Stop all sounds", "Works any time, without opening the HUD.", RecordTarget::StopAll);
        });

        group(ui, "While the HUD is open", |ui| {
            let rows: [(&[&str], &str); 5] = [
                (&["A key on the board"], "plays its clip"),
                (&["Enter"], "searches your whole library"),
                (&["Tab"], "shows player clips"),
                (&["Backspace"], "stops all sounds"),
                (&["Esc"], "closes the HUD"),
            ];
            egui::Grid::new("hud_keys").num_columns(2).spacing([16.0, 8.0]).show(ui, |ui| {
                for (keys, what) in rows {
                    let keys: Vec<String> = keys.iter().map(|k| (*k).to_owned()).collect();
                    widgets::chord(ui, &keys);
                    ui.label(widgets::secondary(ui, what));
                    ui.end_row();
                }
            });
        });

        group(ui, "Push-to-talk", |ui| {
            let ptt = &mut self.config.push_to_talk;
            let mut on = ptt.enabled;
            widgets::setting_row(
                ui,
                "Hold my push-to-talk button while clips play",
                "For games where you hold a key to talk. soundbored presses it just before a clip and lets go after.",
                |ui, name| widgets::toggle(ui, &mut on, name),
            );
            ptt.enabled = on;
            if !on {
                return;
            }
            rule(ui);
            let current = ptt.button.map(PttButton::label);
            let mut record = None;
            widgets::setting_row(ui, "Button", "The same one you use to talk in game.", |ui, name| {
                let change = Button::new("Change…").name("Change push-to-talk key").show(ui);
                if change.clicked() {
                    record = Some(change.id);
                }
                named_combo(ui, "ptt_pick", "Choose…", 120.0, &format!("{name}: choose from a list"), |ui| {
                    for b in ptt_choices() {
                        if ui.selectable_label(ptt.button == Some(b), b.label()).clicked() {
                            ptt.button = Some(b);
                        }
                    }
                });
                match &current {
                    Some(label) => {
                        widgets::keycap(ui, label);
                    }
                    None => {
                        ui.label(RichText::new("Not set").color(c(pal(ui.ctx()).warn)));
                    }
                }
            });
            if let Some(id) = record {
                self.open_recorder(RecordTarget::PttKey, id);
            }
            let ptt = &mut self.config.push_to_talk;
            widgets::disclosure(ui, "ptt_advanced", "Advanced", |ui| {
                widgets::setting_row(
                    ui,
                    "Press before the clip",
                    "Games need a moment to open your mic; too short and the start gets cut off.",
                    |ui, name| {
                        named_slider(ui, &mut ptt.lead_ms, 0..=500, name, |v| format!("{v:.0} milliseconds"), |v| format!("{v:.0} ms"))
                    },
                );
                widgets::setting_row(ui, "Keep holding after", "", |ui, name| {
                    named_slider(ui, &mut ptt.release_ms, 0..=2000, name, |v| format!("{v:.0} milliseconds"), |v| format!("{v:.0} ms"))
                });
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use KeyCode::*;

    #[test]
    fn modifier_chords_are_fine() {
        assert_eq!(validate_chord(RecordTarget::Trigger, &[ControlLeft, ShiftLeft, KeyF], &[]), ChordCheck::Ok);
        assert_eq!(validate_chord(RecordTarget::StopAll, &[PageUp, PageDown], &[ControlLeft, KeyS]), ChordCheck::Ok);
    }

    #[test]
    fn a_lone_board_key_is_not_allowed_and_names_the_key() {
        match validate_chord(RecordTarget::Trigger, &[KeyS], &[]) {
            ChordCheck::NotAllowed(m) => assert!(m.starts_with("S on its own"), "{m}"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn hud_keys_and_modifier_only_chords_are_not_allowed() {
        assert!(!validate_chord(RecordTarget::Trigger, &[ControlLeft, Escape], &[]).allowed());
        assert!(!validate_chord(RecordTarget::Trigger, &[ControlLeft, Backspace], &[]).allowed());
        assert!(!validate_chord(RecordTarget::Trigger, &[ControlLeft, AltLeft], &[]).allowed());
        assert!(!validate_chord(RecordTarget::Trigger, &[], &[]).allowed());
    }

    #[test]
    fn trigger_and_stop_all_must_differ() {
        let trigger = [ControlLeft, AltLeft, KeyS];
        assert!(!validate_chord(RecordTarget::StopAll, &[AltLeft, ControlLeft, KeyS], &trigger).allowed());
    }

    #[test]
    fn board_keys_without_a_modifier_are_risky_but_allowed() {
        let check = validate_chord(RecordTarget::Trigger, &[KeyS, KeyD], &[]);
        assert!(matches!(check, ChordCheck::Risky(_)) && check.allowed());
    }

    #[test]
    fn push_to_talk_takes_exactly_one_key() {
        assert_eq!(validate_chord(RecordTarget::PttKey, &[KeyV], &[]), ChordCheck::Ok);
        assert!(!validate_chord(RecordTarget::PttKey, &[ShiftLeft, KeyV], &[]).allowed());
    }
}

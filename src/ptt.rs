//! Push-to-talk: hold a user-chosen key or mouse button while clips play
//! into voice chat, for games that only transmit while PTT is held.
//!
//! [`PttController`] is the pure timing logic (press with a lead time before
//! the clip starts, release a little after the last clip ends). The audio
//! engine drives it; the platform layer performs the actual input
//! injection. [`PttShared`] lets the keyboard hook cooperate when the user
//! physically holds the same key.

use std::sync::atomic::AtomicBool;

use serde::{Deserialize, Serialize};

use crate::input::keys::{KeyCode, key_label};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PttButton {
    Key(KeyCode),
    MouseMiddle,
    /// Side button "back" (XBUTTON1).
    Mouse4,
    /// Side button "forward" (XBUTTON2).
    Mouse5,
}

impl PttButton {
    pub fn label(self) -> String {
        match self {
            // The side matters here: we press exactly this key.
            PttButton::Key(KeyCode::ControlLeft) => "Left Ctrl".into(),
            PttButton::Key(KeyCode::ControlRight) => "Right Ctrl".into(),
            PttButton::Key(KeyCode::ShiftLeft) => "Left Shift".into(),
            PttButton::Key(KeyCode::ShiftRight) => "Right Shift".into(),
            PttButton::Key(KeyCode::AltLeft) => "Left Alt".into(),
            PttButton::Key(KeyCode::AltRight) => "Right Alt".into(),
            PttButton::Key(k) => key_label(k),
            PttButton::MouseMiddle => "Middle mouse button".into(),
            PttButton::Mouse4 => "Mouse 4 (back)".into(),
            PttButton::Mouse5 => "Mouse 5 (forward)".into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PttConfig {
    pub enabled: bool,
    pub button: Option<PttButton>,
    /// Press this long before the clip starts, so the game opens the mic.
    pub lead_ms: u64,
    /// Keep holding this long after the last clip ends.
    pub release_ms: u64,
}

impl Default for PttConfig {
    fn default() -> Self {
        Self { enabled: false, button: None, lead_ms: 120, release_ms: 300 }
    }
}

impl PttConfig {
    /// The button to hold, if push-to-talk is on and configured.
    pub fn active_button(&self) -> Option<PttButton> {
        self.button.filter(|_| self.enabled)
    }

    /// The keyboard key the hook should watch, if any.
    pub fn watched_key(&self) -> Option<KeyCode> {
        match self.active_button() {
            Some(PttButton::Key(k)) => Some(k),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PttAction {
    Press(PttButton),
    Release(PttButton),
}

/// Who is holding the PTT key right now (shared with the keyboard hook).
#[derive(Debug, Default)]
pub struct PttShared {
    /// soundbored has pressed it and not yet released it.
    pub app_holding: AtomicBool,
    /// The user is physically holding it.
    pub user_holding: AtomicBool,
}

/// Pure press/release timing. Times are milliseconds on any monotonic clock.
#[derive(Debug, Default)]
pub struct PttController {
    cfg: PttConfig,
    held: Option<PttButton>,
    last_active: u64,
}

impl PttController {
    pub fn new(cfg: PttConfig) -> Self {
        Self { cfg, held: None, last_active: 0 }
    }

    pub fn is_held(&self) -> bool {
        self.held.is_some()
    }

    /// Apply new settings. Releases the old button if it changed or PTT was
    /// turned off while held.
    pub fn set_config(&mut self, cfg: PttConfig) -> Option<PttAction> {
        let release = match self.held {
            Some(b) if cfg.active_button() != Some(b) => {
                self.held = None;
                Some(PttAction::Release(b))
            }
            _ => None,
        };
        self.cfg = cfg;
        release
    }

    /// A clip is about to play into voice chat. Returns the action to take
    /// now and how long to wait before starting the audio.
    pub fn on_play(&mut self, now: u64) -> (Option<PttAction>, u64) {
        let Some(button) = self.cfg.active_button() else {
            return (None, 0);
        };
        self.last_active = now;
        if self.held.is_some() {
            return (None, 0);
        }
        self.held = Some(button);
        (Some(PttAction::Press(button)), self.cfg.lead_ms)
    }

    /// Call regularly. `audio_active` is true while clips are queued or playing.
    pub fn tick(&mut self, now: u64, audio_active: bool) -> Option<PttAction> {
        let button = self.held?;
        if audio_active {
            self.last_active = now;
            return None;
        }
        if now.saturating_sub(self.last_active) >= self.cfg.release_ms {
            self.held = None;
            return Some(PttAction::Release(button));
        }
        None
    }

    /// Release immediately (shutdown).
    pub fn release_now(&mut self) -> Option<PttAction> {
        self.held.take().map(PttAction::Release)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(button: PttButton) -> PttConfig {
        PttConfig { enabled: true, button: Some(button), lead_ms: 100, release_ms: 300 }
    }

    #[test]
    fn does_nothing_when_off_or_unset() {
        let mut c = PttController::new(PttConfig::default());
        assert_eq!(c.on_play(0), (None, 0));
        let mut c = PttController::new(PttConfig { enabled: true, ..Default::default() });
        assert_eq!(c.on_play(0), (None, 0));
        assert!(!c.is_held());
    }

    #[test]
    fn presses_with_lead_then_holds_without_repressing() {
        let mut c = PttController::new(cfg(PttButton::Key(KeyCode::KeyV)));
        assert_eq!(c.on_play(1000), (Some(PttAction::Press(PttButton::Key(KeyCode::KeyV))), 100));
        assert_eq!(c.on_play(1500), (None, 0));
        assert!(c.is_held());
    }

    #[test]
    fn releases_only_after_the_tail_of_silence() {
        let mut c = PttController::new(cfg(PttButton::Mouse4));
        c.on_play(0);
        assert_eq!(c.tick(50, true), None);
        assert_eq!(c.tick(2000, true), None); // still playing
        assert_eq!(c.tick(2100, false), None);
        assert_eq!(c.tick(2299, false), None);
        assert_eq!(c.tick(2300, false), Some(PttAction::Release(PttButton::Mouse4)));
        assert_eq!(c.tick(5000, false), None);
        // Next clip presses again.
        assert!(matches!(c.on_play(6000).0, Some(PttAction::Press(_))));
    }

    #[test]
    fn a_new_clip_during_the_tail_keeps_holding() {
        let mut c = PttController::new(cfg(PttButton::Mouse5));
        c.on_play(0);
        assert_eq!(c.tick(200, false), None); // in the 300 ms tail
        assert_eq!(c.on_play(250), (None, 0));
        assert_eq!(c.tick(500, false), None);
        assert!(c.tick(550, false).is_some());
    }

    #[test]
    fn changing_settings_while_held_releases_the_old_button() {
        let mut c = PttController::new(cfg(PttButton::MouseMiddle));
        c.on_play(0);
        assert_eq!(c.set_config(cfg(PttButton::MouseMiddle)), None);
        assert_eq!(c.set_config(cfg(PttButton::Mouse4)), Some(PttAction::Release(PttButton::MouseMiddle)));
        assert!(!c.is_held());
        c.on_play(10);
        assert_eq!(c.set_config(PttConfig::default()), Some(PttAction::Release(PttButton::Mouse4)));
        assert_eq!(c.release_now(), None);
    }

    #[test]
    fn config_round_trips_through_toml() {
        #[derive(Serialize, Deserialize, PartialEq, Debug)]
        struct Wrap {
            ptt: PttConfig,
        }
        for button in [PttButton::Key(KeyCode::KeyV), PttButton::Mouse4, PttButton::MouseMiddle] {
            let w = Wrap { ptt: cfg(button) };
            let text = toml::to_string(&w).unwrap();
            assert_eq!(toml::from_str::<Wrap>(&text).unwrap(), w, "{text}");
        }
        assert_eq!(PttConfig::default().watched_key(), None);
        assert_eq!(cfg(PttButton::Key(KeyCode::KeyV)).watched_key(), Some(KeyCode::KeyV));
        assert_eq!(cfg(PttButton::Mouse4).watched_key(), None);
    }
}

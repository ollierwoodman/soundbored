//! soundbored: a game voice-chat soundboard with a hotkey HUD.
//!
//! See `docs/design.md` for the design and behaviour spec. Platform-neutral
//! logic lives in pure modules (`input::chord`, `audio::mixer`,
//! `hud::model`, ...); Windows-specific code is isolated under
//! `cfg(windows)` modules.

pub mod audio;
pub mod board;
pub mod config;
pub mod core;
pub mod hud;
pub mod icon;
pub mod input;
pub mod library;
pub mod listen;
pub mod palette;
pub mod platform;
pub mod ptt;
pub mod search;
pub mod sources;
pub mod ui;
pub mod update;

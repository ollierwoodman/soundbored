//! The egui desktop UI.

mod app;
mod board;
mod discover;
mod feed;
mod jobs;
mod library;
mod onboarding;
mod pickers;
mod settings;
mod shell;
mod tags;
pub mod theme;
mod tray;
mod trim;
mod undo;
mod updates;
pub mod widgets;

pub use app::SoundboredApp;
pub use shell::{MIN_WINDOW, geometry_on_screen};
pub use theme::app_icon;
pub use theme::{Mode, install as install_theme};

//! The always-on-top slot HUD.

pub mod model;
pub mod raster;
#[cfg(windows)]
pub mod win32;

use std::sync::atomic::{AtomicBool, Ordering};

use crate::config::{HudPosition, OverlayPosition};
use crate::palette::Palette;

static HIGH_CONTRAST: AtomicBool = AtomicBool::new(false);

/// Follow the main window's appearance (*Increase contrast*); the HUD
/// picks it up the next time it's drawn.
pub fn set_high_contrast(on: bool) {
    HIGH_CONTRAST.store(on, Ordering::Relaxed);
}

pub fn high_contrast() -> bool {
    HIGH_CONTRAST.load(Ordering::Relaxed)
}

/// The palette the HUD paints with: the same one as the main window.
pub fn palette() -> &'static Palette {
    if high_contrast() { &crate::palette::HIGH_CONTRAST } else { &crate::palette::NORMAL }
}

/// One key on the HUD.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HudCell {
    /// Label for the key in the user's keyboard layout ("Q", "1", "Й" ...).
    pub key: String,
    /// Bound clip name, if any.
    pub name: Option<String>,
    /// Colour of the bound clip's primary tag, if it has one.
    pub color: Option<[u8; 3]>,
}

/// Everything the HUD needs to draw; rebuilt when the board/config changes.
#[derive(Clone, Debug, PartialEq)]
pub struct HudContent {
    /// Shown in the title bar, e.g. "Ctrl+Alt+S".
    pub chord: String,
    /// One cell per slot, in slot order.
    pub cells: Vec<HudCell>,
    pub position: HudPosition,
    pub scale: f32,
    /// Clip-name text size multiplier.
    pub text_scale: f32,
    pub opacity: f32,
    /// Player clips are on (the footer mentions Tab).
    pub feed: bool,
}

/// One row of HUD search results.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SearchItem {
    pub name: String,
    /// Slot label if the clip is bound to a key.
    pub key: Option<String>,
    /// Colour of the clip's primary tag, if it has one.
    pub color: Option<[u8; 3]>,
}

/// The HUD in library-search mode.
#[derive(Clone, Debug, PartialEq)]
pub struct SearchView {
    pub query: String,
    pub items: Vec<SearchItem>,
    pub selected: usize,
    /// The library has no clips at all.
    pub library_empty: bool,
    pub position: HudPosition,
    pub scale: f32,
    pub text_scale: f32,
    pub opacity: f32,
}

/// One row of the HUD's player-clip feed view.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FeedItem {
    pub text: String,
    /// App it came from ("Discord").
    pub app: String,
    pub duration_ms: u64,
    /// Seconds since it was heard.
    pub age_s: u64,
}

/// The HUD in player-clip feed mode (Tab from the key grid).
#[derive(Clone, Debug, PartialEq)]
pub struct FeedView {
    pub items: Vec<FeedItem>,
    pub selected: usize,
    /// Shown when there are no items ("Listening is off", ...).
    pub empty_text: String,
    pub position: HudPosition,
    pub scale: f32,
    pub text_scale: f32,
    pub opacity: f32,
}

/// The small click-through corner panel that shows new bites as they're
/// heard.
#[derive(Clone, Debug, PartialEq)]
pub struct OverlayView {
    /// Newest first: (text, app).
    pub items: Vec<(String, String)>,
    /// Hint line, e.g. "Ctrl+Alt+S, Tab to save".
    pub hint: String,
    /// A confirmation shown above the items ("✓ Saved to Q").
    pub notice: Option<String>,
    pub position: OverlayPosition,
    pub scale: f32,
    pub text_scale: f32,
    pub opacity: f32,
}

impl Default for HudContent {
    fn default() -> Self {
        Self {
            chord: String::new(),
            cells: vec![HudCell::default(); crate::input::keys::SLOT_COUNT],
            position: HudPosition::Center,
            scale: 1.0,
            text_scale: 1.0,
            opacity: 0.92,
            feed: false,
        }
    }
}

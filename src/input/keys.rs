//! Physical key identity, the 47-key slot layout, and human-readable labels.
//!
//! Keys are identified by their *physical* position (W3C `code` values via
//! winit's [`KeyCode`]), so slots stay in the same place on AZERTY/QWERTZ
//! layouts. Left/right modifiers are collapsed by [`normalize`].

pub use winit::keyboard::KeyCode;

use KeyCode::*;

/// Number of bindable slots on the board.
pub const SLOT_COUNT: usize = 47;

/// Slot rows as shown on the HUD and Board tab (US layout names).
pub const SLOT_ROWS: [&[KeyCode]; 4] = [
    &[Backquote, Digit1, Digit2, Digit3, Digit4, Digit5, Digit6, Digit7, Digit8, Digit9, Digit0, Minus, Equal],
    &[KeyQ, KeyW, KeyE, KeyR, KeyT, KeyY, KeyU, KeyI, KeyO, KeyP, BracketLeft, BracketRight, Backslash],
    &[KeyA, KeyS, KeyD, KeyF, KeyG, KeyH, KeyJ, KeyK, KeyL, Semicolon, Quote],
    &[KeyZ, KeyX, KeyC, KeyV, KeyB, KeyN, KeyM, Comma, Period, Slash],
];

/// Horizontal stagger of each row, in key widths (like a real keyboard).
pub const ROW_OFFSETS: [f32; 4] = [0.0, 1.5, 1.75, 2.25];

/// Width of the widest row including its offset, in key widths.
pub const BOARD_UNITS: f32 = 14.5;

const ALL_SLOT_KEYS: [KeyCode; SLOT_COUNT] = [
    Backquote,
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
    Minus,
    Equal, //
    KeyQ,
    KeyW,
    KeyE,
    KeyR,
    KeyT,
    KeyY,
    KeyU,
    KeyI,
    KeyO,
    KeyP,
    BracketLeft,
    BracketRight,
    Backslash, //
    KeyA,
    KeyS,
    KeyD,
    KeyF,
    KeyG,
    KeyH,
    KeyJ,
    KeyK,
    KeyL,
    Semicolon,
    Quote, //
    KeyZ,
    KeyX,
    KeyC,
    KeyV,
    KeyB,
    KeyN,
    KeyM,
    Comma,
    Period,
    Slash,
];

/// A bindable key on the board, indexed row-major from `` ` `` (0) to `/` (46).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Slot(pub u8);

impl Slot {
    pub fn index(self) -> usize {
        self.0 as usize
    }

    pub fn key(self) -> KeyCode {
        ALL_SLOT_KEYS[self.index()]
    }

    pub fn from_key(key: KeyCode) -> Option<Slot> {
        ALL_SLOT_KEYS.iter().position(|&k| k == key).map(|i| Slot(i as u8))
    }

    pub fn all() -> impl Iterator<Item = Slot> {
        (0..SLOT_COUNT as u8).map(Slot)
    }

    /// (row, column) on the board grid.
    pub fn row_col(self) -> (usize, usize) {
        let mut i = self.index();
        for (row, keys) in SLOT_ROWS.iter().enumerate() {
            if i < keys.len() {
                return (row, i);
            }
            i -= keys.len();
        }
        unreachable!("slot index out of range")
    }

    /// Stable, readable name used in config files ("1", "Q", "A" ...).
    pub fn name(self) -> String {
        key_label(self.key())
    }

    pub fn from_name(name: &str) -> Option<Slot> {
        Slot::all().find(|s| s.name().eq_ignore_ascii_case(name))
    }
}

/// Collapse left/right variants of modifiers so either side matches a chord.
pub fn normalize(key: KeyCode) -> KeyCode {
    match key {
        ShiftRight => ShiftLeft,
        ControlRight => ControlLeft,
        AltRight => AltLeft,
        SuperRight => SuperLeft,
        other => other,
    }
}

pub fn is_modifier(key: KeyCode) -> bool {
    matches!(normalize(key), ShiftLeft | ControlLeft | AltLeft | SuperLeft)
}

/// Ordering used when printing chords: Ctrl, Shift, Alt, Win, then the rest.
fn display_rank(key: KeyCode) -> u8 {
    match normalize(key) {
        ControlLeft => 0,
        ShiftLeft => 1,
        AltLeft => 2,
        SuperLeft => 3,
        _ => 4,
    }
}

/// Layout-agnostic label for a key ("Ctrl", "PgUp", "Q", "1" ...).
///
/// The UI may override slot labels with the active keyboard layout's
/// characters; this is the portable fallback.
pub fn key_label(key: KeyCode) -> String {
    let fixed = match normalize(key) {
        ControlLeft => "Ctrl",
        ShiftLeft => "Shift",
        AltLeft => "Alt",
        SuperLeft => "Win",
        Escape => "Esc",
        PageUp => "PgUp",
        PageDown => "PgDn",
        ArrowUp => "↑",
        ArrowDown => "↓",
        ArrowLeft => "←",
        ArrowRight => "→",
        Insert => "Ins",
        Delete => "Del",
        Backquote => "`",
        Minus => "-",
        Equal => "=",
        BracketLeft => "[",
        BracketRight => "]",
        Backslash => "\\",
        Semicolon => ";",
        Quote => "'",
        Comma => ",",
        Period => ".",
        Slash => "/",
        Space => "Space",
        CapsLock => "Caps",
        PrintScreen => "PrtSc",
        ScrollLock => "ScrLk",
        NumLock => "NumLk",
        ContextMenu => "Menu",
        _ => "",
    };
    if !fixed.is_empty() {
        return fixed.to_string();
    }
    let debug = format!("{key:?}");
    if let Some(rest) = debug.strip_prefix("Key")
        && rest.len() == 1
    {
        return rest.to_string();
    }
    if let Some(rest) = debug.strip_prefix("Digit") {
        return rest.to_string();
    }
    if let Some(rest) = debug.strip_prefix("Numpad") {
        return format!("Num{rest}");
    }
    debug
}

/// Sort keys into display order (modifiers first) without duplicates.
pub fn sorted_chord(keys: &[KeyCode]) -> Vec<KeyCode> {
    let mut out: Vec<KeyCode> = Vec::with_capacity(keys.len());
    for &k in keys {
        let k = normalize(k);
        if !out.contains(&k) {
            out.push(k);
        }
    }
    out.sort_by_key(|&k| (display_rank(k), format!("{k:?}")));
    out
}

/// "Ctrl+Alt+S" style label.
pub fn chord_label(keys: &[KeyCode]) -> String {
    if keys.is_empty() {
        return "(none)".to_string();
    }
    sorted_chord(keys).into_iter().map(key_label).collect::<Vec<_>>().join("+")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slots_round_trip_through_keys_and_names() {
        assert_eq!(SLOT_ROWS.iter().map(|r| r.len()).sum::<usize>(), SLOT_COUNT);
        for slot in Slot::all() {
            assert_eq!(Slot::from_key(slot.key()), Some(slot));
            assert_eq!(Slot::from_name(&slot.name()), Some(slot));
        }
        assert_eq!(Slot(0).name(), "`");
        assert_eq!(Slot(1).name(), "1");
        assert_eq!(Slot(13).name(), "Q");
        assert_eq!(Slot(46).name(), "/");
        for name in ["-", "=", "[", "]", "\\", ";", "'", ",", "."] {
            assert!(Slot::from_name(name).is_some(), "{name} is a slot");
        }
        assert_eq!(Slot::from_key(Escape), None);
        assert_eq!(Slot::from_key(Tab), None);
    }

    #[test]
    fn row_col_matches_layout() {
        assert_eq!(Slot::from_key(Digit0).unwrap().row_col(), (0, 10));
        assert_eq!(Slot::from_key(Equal).unwrap().row_col(), (0, 12));
        assert_eq!(Slot::from_key(KeyQ).unwrap().row_col(), (1, 0));
        assert_eq!(Slot::from_key(Backslash).unwrap().row_col(), (1, 12));
        assert_eq!(Slot::from_key(Quote).unwrap().row_col(), (2, 10));
        assert_eq!(Slot::from_key(Slash).unwrap().row_col(), (3, 9));
        let widest = SLOT_ROWS.iter().zip(ROW_OFFSETS).map(|(r, o)| r.len() as f32 + o).fold(0.0, f32::max);
        assert_eq!(widest, BOARD_UNITS);
    }

    #[test]
    fn modifiers_normalize_to_left_side() {
        assert_eq!(normalize(ShiftRight), ShiftLeft);
        assert_eq!(normalize(ControlRight), ControlLeft);
        assert_eq!(normalize(AltRight), AltLeft);
        assert_eq!(normalize(SuperRight), SuperLeft);
        assert_eq!(normalize(KeyA), KeyA);
        assert!(is_modifier(AltRight));
        assert!(!is_modifier(PageUp));
    }

    #[test]
    fn chord_labels_put_modifiers_first() {
        assert_eq!(chord_label(&[KeyS, AltLeft, ControlRight]), "Ctrl+Alt+S");
        assert_eq!(chord_label(&[PageUp, PageDown, ArrowUp]), "↑+PgDn+PgUp");
        assert_eq!(chord_label(&[ShiftLeft, ShiftRight, F5]), "Shift+F5");
        assert_eq!(chord_label(&[]), "(none)");
    }
}

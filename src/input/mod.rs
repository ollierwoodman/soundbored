//! Keyboard input: physical keys, the hotkey state machine, and the
//! platform hook that feeds it.

pub mod chord;
#[cfg(windows)]
pub mod hook_win;
pub mod keys;

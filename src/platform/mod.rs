//! OS integration behind a small, portable facade. Windows is implemented;
//! other platforms get safe fallbacks so the rest of the app compiles.

#[cfg(windows)]
mod win;

use crate::input::keys::{KeyCode, key_label};

#[cfg(windows)]
pub use win::InstanceGuard;

#[cfg(not(windows))]
pub struct InstanceGuard;

/// Tag on input events soundbored injects, so its own hook ignores them.
pub const INJECT_TAG: usize = 0x5B0A_4DED;

/// Press/release the push-to-talk button (no-op where unsupported).
pub fn inject_ptt(action: crate::ptt::PttAction) {
    #[cfg(windows)]
    win::inject_ptt(action, INJECT_TAG);
    #[cfg(not(windows))]
    let _ = action;
}

pub fn init_dpi_awareness() {
    #[cfg(windows)]
    win::init_dpi_awareness();
}

pub fn exclusive_fullscreen_active() -> bool {
    #[cfg(windows)]
    return win::exclusive_fullscreen_active();
    #[cfg(not(windows))]
    false
}

/// True when the focused app is elevated and we aren't, so global hotkeys
/// can't be seen while it has focus.
pub fn foreground_blocks_hotkeys() -> bool {
    #[cfg(windows)]
    return win::foreground_blocks_hotkeys();
    #[cfg(not(windows))]
    false
}

pub fn self_elevated() -> bool {
    #[cfg(windows)]
    return win::self_elevated();
    #[cfg(not(windows))]
    false
}

/// Label for a slot key in the user's current keyboard layout.
pub fn slot_label(key: KeyCode) -> String {
    #[cfg(windows)]
    if let Some(label) = win::layout_label(key) {
        return label;
    }
    key_label(key)
}

/// One instance per data folder (two instances sharing settings would fight).
pub fn acquire_single_instance(key: &str) -> Option<InstanceGuard> {
    #[cfg(windows)]
    return win::acquire_single_instance(key);
    #[cfg(not(windows))]
    {
        let _ = key;
        Some(InstanceGuard)
    }
}

/// Ask the running instance to show its window (false if none listens).
pub fn signal_activation(key: &str) -> bool {
    #[cfg(windows)]
    return win::signal_activation(key);
    #[cfg(not(windows))]
    {
        let _ = key;
        false
    }
}

/// Call `on_activate` when another launch asks this one to show itself.
pub fn watch_activation(key: &str, on_activate: impl Fn() + Send + 'static) {
    #[cfg(windows)]
    win::watch_activation(key, on_activate);
    #[cfg(not(windows))]
    let _ = (key, on_activate);
}

/// Does the "Start with Windows" entry point at this exe? (False when the
/// portable folder was moved since it was registered.)
pub fn autostart_points_here() -> bool {
    #[cfg(windows)]
    {
        let (Some(cmd), Ok(exe)) = (win::autostart_command(), std::env::current_exe()) else { return false };
        cmd.to_lowercase().contains(&exe.display().to_string().to_lowercase())
    }
    #[cfg(not(windows))]
    true
}

pub fn set_autostart(enabled: bool) -> anyhow::Result<()> {
    #[cfg(windows)]
    return win::set_autostart(enabled);
    #[cfg(not(windows))]
    {
        let _ = enabled;
        anyhow::bail!("start-with-system is not supported on this OS yet")
    }
}

pub fn autostart_enabled() -> bool {
    #[cfg(windows)]
    return win::autostart_enabled();
    #[cfg(not(windows))]
    false
}

pub fn relaunch_as_admin() -> anyhow::Result<()> {
    #[cfg(windows)]
    return win::relaunch_as_admin();
    #[cfg(not(windows))]
    anyhow::bail!("not supported on this OS")
}

/// Make sure a helper process (whisper-server, deep-filter) dies with us,
/// even if soundbored crashes or is killed.
pub fn kill_with_parent(child: &std::process::Child) {
    #[cfg(windows)]
    win::kill_with_parent(child);
    #[cfg(not(windows))]
    let _ = child;
}

pub fn message_box(title: &str, text: &str) {
    #[cfg(windows)]
    win::message_box(title, text);
    #[cfg(not(windows))]
    eprintln!("{title}: {text}");
}

/// Is a Windows contrast theme on? (Drives *Increase contrast* on Auto.)
pub fn high_contrast_on() -> bool {
    #[cfg(windows)]
    return win::high_contrast_on();
    #[cfg(not(windows))]
    false
}

/// Is Windows' *Animation effects* on? (Drives *Reduce motion* on Auto.)
pub fn animations_enabled() -> bool {
    #[cfg(windows)]
    return win::animations_enabled();
    #[cfg(not(windows))]
    true
}

/// Monitor work areas in physical pixels (left, top, right, bottom).
pub fn monitor_work_areas() -> Vec<(i32, i32, i32, i32)> {
    #[cfg(windows)]
    return win::monitor_work_areas();
    #[cfg(not(windows))]
    Vec::new()
}

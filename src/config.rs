//! User settings (`config.toml`) and on-disk locations.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use anyhow::Context;
use serde::{Deserialize, Serialize};

use crate::audio::mixer::PlaybackMode;
use crate::board::Board;
use crate::input::chord::{KeySet, MachineConfig};
use crate::input::keys::KeyCode;
use crate::ptt::PttConfig;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub hotkeys: HotkeyConfig,
    pub hud: HudConfig,
    pub audio: AudioConfig,
    pub general: GeneralConfig,
    pub push_to_talk: PttConfig,
    pub player_clips: PlayerClipsConfig,
    pub ui: UiConfig,
    pub update: UpdateConfig,
    /// Kept last so TOML writes it as the final table.
    pub board: Board,
}

/// A page of the main window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Page {
    #[default]
    Board,
    Library,
    Discover,
    PlayerClips,
    Settings,
}

impl Page {
    pub const ALL: [Page; 5] = [Page::Board, Page::Library, Page::Discover, Page::PlayerClips, Page::Settings];

    pub fn label(self) -> &'static str {
        match self {
            Page::Board => "Board",
            Page::Library => "Library",
            Page::Discover => "Discover",
            Page::PlayerClips => "Player clips",
            Page::Settings => "Settings",
        }
    }
}

/// Auto follows the Windows setting; On and Off override it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tristate {
    #[default]
    Auto,
    On,
    Off,
}

impl Tristate {
    pub fn resolve(self, system: bool) -> bool {
        match self {
            Tristate::Auto => system,
            Tristate::On => true,
            Tristate::Off => false,
        }
    }
}

/// Where the main window was, in logical points.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WindowGeometry {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub maximized: bool,
    /// Physical pixels per point when saved (to check it's still on screen).
    #[serde(default = "one")]
    pub ppp: f32,
}

fn one() -> f32 {
    1.0
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiConfig {
    /// The first-run setup wizard was finished or skipped.
    pub setup_done: bool,
    pub last_page: Page,
    pub window: Option<WindowGeometry>,
    /// Interface size (0.9 – 1.5).
    pub scale: f32,
    pub contrast: Tristate,
    pub reduce_motion: Tristate,
    /// The "still running in the tray" notice was shown once.
    pub tray_notice_shown: bool,
    /// Tips the user hid ("board_how_to", ...).
    pub dismissed_tips: Vec<String>,
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            setup_done: false,
            last_page: Page::Board,
            window: None,
            scale: 1.0,
            contrast: Tristate::Auto,
            reduce_motion: Tristate::Auto,
            tray_notice_shown: false,
            dismissed_tips: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateConfig {
    /// Check GitHub for a newer release on start and daily.
    pub check: bool,
    pub last_check_unix: u64,
    pub skipped_version: Option<String>,
}

impl Default for UpdateConfig {
    fn default() -> Self {
        Self { check: true, last_check_unix: 0, skipped_version: None }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HotkeyConfig {
    pub enabled: bool,
    pub trigger: Vec<KeyCode>,
    /// Stops every playing clip (empty = off).
    pub stop_all: Vec<KeyCode>,
}

impl Default for HotkeyConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            trigger: vec![KeyCode::ControlLeft, KeyCode::AltLeft, KeyCode::KeyS],
            stop_all: vec![KeyCode::ControlLeft, KeyCode::AltLeft, KeyCode::KeyX],
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum HudPosition {
    Top,
    #[default]
    Center,
    Bottom,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HudConfig {
    pub position: HudPosition,
    /// User scale on top of the monitor's DPI scale.
    pub scale: f32,
    /// Clip-name text size on the HUD (0.7 – 2.0).
    pub text_scale: f32,
    /// 0.3 – 1.0
    pub opacity: f32,
    pub show_delay_ms: u64,
    pub timeout_ms: u64,
    pub keep_open: bool,
    /// Play a short tone when the HUD arms over an exclusive-fullscreen game.
    pub fullscreen_cue: bool,
}

impl Default for HudConfig {
    fn default() -> Self {
        Self {
            position: HudPosition::Center,
            scale: 1.0,
            text_scale: 1.0,
            opacity: 0.92,
            show_delay_ms: 120,
            timeout_ms: 4_000,
            keep_open: false,
            fullscreen_cue: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioConfig {
    /// cpal `DeviceId` strings; `None` = system default / auto-detect.
    pub mic_device: Option<String>,
    pub cable_device: Option<String>,
    pub monitor_device: Option<String>,
    pub passthrough: bool,
    /// Linear gains.
    pub mic_gain: f32,
    pub clips_to_mic_gain: f32,
    pub clips_to_monitor_gain: f32,
    pub playback_mode: PlaybackMode,
    pub normalize_loudness: bool,
}

impl Default for AudioConfig {
    fn default() -> Self {
        Self {
            mic_device: None,
            cable_device: None,
            monitor_device: None,
            passthrough: true,
            mic_gain: 1.0,
            clips_to_mic_gain: 0.8,
            clips_to_monitor_gain: 0.5,
            playback_mode: PlaybackMode::StopPrevious,
            normalize_loudness: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GeneralConfig {
    pub start_with_windows: bool,
    pub start_minimized: bool,
    pub close_to_tray: bool,
}

impl Default for GeneralConfig {
    fn default() -> Self {
        Self { start_with_windows: false, start_minimized: false, close_to_tray: true }
    }
}

/// Speech-to-text model for player clips.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SttModel {
    /// tiny.en — fastest, least accurate.
    Fast,
    /// base.en — the default.
    #[default]
    Balanced,
    /// small.en — most accurate, ~3× the CPU of base.
    Accurate,
    /// A ggml model file the user picked ([`PlayerClipsConfig::custom_model`]).
    Custom,
}

/// Where the player-clip overlay sits on screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum OverlayPosition {
    TopLeft,
    TopRight,
    Left,
    #[default]
    Right,
    BottomLeft,
    BottomRight,
}

impl OverlayPosition {
    pub const ALL: [OverlayPosition; 6] = [
        OverlayPosition::TopLeft,
        OverlayPosition::TopRight,
        OverlayPosition::Left,
        OverlayPosition::Right,
        OverlayPosition::BottomLeft,
        OverlayPosition::BottomRight,
    ];

    pub fn label(self) -> &'static str {
        match self {
            OverlayPosition::TopLeft => "Top left",
            OverlayPosition::TopRight => "Top right",
            OverlayPosition::Left => "Left edge",
            OverlayPosition::Right => "Right edge",
            OverlayPosition::BottomLeft => "Bottom left",
            OverlayPosition::BottomRight => "Bottom right",
        }
    }
}

/// Per-app listening rule, keyed by lowercase exe name ("discord.exe").
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppRule {
    /// Cut bites from this app's audio.
    pub listen: bool,
    /// Clean game sounds out of its speech before cutting.
    pub isolate: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlayerClipsConfig {
    pub enabled: bool,
    /// The one-time privacy/consent notice was accepted.
    pub notice_accepted: bool,
    pub model: SttModel,
    pub custom_model: Option<PathBuf>,
    /// CPU threads for speech-to-text.
    pub threads: u32,
    /// Longest bite, in milliseconds.
    pub max_bite_ms: u64,
    /// How long bites stay in the feed.
    pub keep_minutes: u64,
    pub overlay: bool,
    pub overlay_position: OverlayPosition,
    /// Seconds each new bite stays on the overlay.
    pub overlay_seconds: u64,
    /// Tag given to saved bites (created if missing).
    pub save_tag: String,
    /// Apps seen so far; ones missing here use [`crate::listen::apps::default_rule`].
    pub apps: std::collections::BTreeMap<String, AppRule>,
}

impl Default for PlayerClipsConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            notice_accepted: false,
            model: SttModel::Balanced,
            custom_model: None,
            threads: 4,
            max_bite_ms: 6_000,
            keep_minutes: 10,
            overlay: true,
            overlay_position: OverlayPosition::Right,
            overlay_seconds: 20,
            save_tag: "PGA".into(),
            apps: Default::default(),
        }
    }
}

impl Config {
    /// Loads the config; a missing file yields defaults. A corrupt file is
    /// moved aside to `config.toml.bad` so the user's data isn't lost.
    pub fn load_or_default(path: &Path) -> Config {
        match fs::read_to_string(path) {
            Ok(text) => match toml::from_str::<Config>(&text) {
                Ok(mut cfg) => {
                    // Configs from before the setup wizard existed have no [ui]
                    // table: those users are already set up.
                    let has_ui = toml::from_str::<toml::Table>(&text).is_ok_and(|t| t.contains_key("ui"));
                    if !has_ui {
                        cfg.ui.setup_done = true;
                    }
                    cfg
                }
                Err(e) => {
                    tracing::warn!("config is invalid ({e}); starting from defaults");
                    let _ = fs::rename(path, path.with_extension("toml.bad"));
                    Config::default()
                }
            },
            Err(e) if e.kind() == io::ErrorKind::NotFound => Config::default(),
            Err(e) => {
                tracing::warn!("cannot read config ({e}); using defaults");
                Config::default()
            }
        }
    }

    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        let text = toml::to_string_pretty(self).context("serializing config")?;
        write_atomic(path, text.as_bytes()).with_context(|| format!("writing {}", path.display()))
    }

    pub fn machine_config(&self) -> MachineConfig {
        MachineConfig {
            enabled: self.hotkeys.enabled,
            trigger: KeySet::from_keys(&self.hotkeys.trigger),
            stop: KeySet::from_keys(&self.hotkeys.stop_all),
            bound: self.board.bound_mask(),
            hud_delay_ms: self.hud.show_delay_ms,
            timeout_ms: self.hud.timeout_ms.max(500),
            keep_open: self.hud.keep_open,
            feed: self.player_clips.enabled,
        }
    }
}

/// Write to a temp file then rename over the target, so a crash mid-write
/// never leaves a truncated file behind.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, bytes)?;
    fs::rename(&tmp, path)
}

/// How the data folder was chosen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RootKind {
    /// `SOUNDBORED_HOME`, or a path given in code (tests).
    Custom,
    /// A `data` folder next to soundbored.exe.
    Portable,
    /// `%APPDATA%\soundbored`.
    AppData,
}

/// Pick the data folder (see [`Paths::discover`]). `is_dir` is injected so
/// this can be tested without touching the disk.
pub fn resolve_root(
    env: Option<PathBuf>,
    exe_dir: Option<&Path>,
    appdata: Option<PathBuf>,
    is_dir: impl Fn(&Path) -> bool,
) -> Option<(PathBuf, RootKind)> {
    if let Some(p) = env.filter(|p| !p.as_os_str().is_empty()) {
        return Some((p, RootKind::Custom));
    }
    if let Some(data) = exe_dir.map(|d| d.join("data")).filter(|d| is_dir(d)) {
        return Some((data, RootKind::Portable));
    }
    appdata.map(|p| (p, RootKind::AppData))
}

/// Can we write to `dir`? (A portable copy under Program Files can't.)
pub fn writable(dir: &Path) -> bool {
    let probe = dir.join(".soundbored-write-test");
    let ok = fs::write(&probe, b"ok").is_ok();
    let _ = fs::remove_file(&probe);
    ok
}

/// All on-disk locations. Override the root with `SOUNDBORED_HOME`.
#[derive(Clone, Debug)]
pub struct Paths {
    pub root: PathBuf,
    /// How the root was chosen.
    pub kind: RootKind,
    pub config_file: PathBuf,
    pub library_file: PathBuf,
    pub clips_dir: PathBuf,
    pub tools_dir: PathBuf,
    /// Speech-to-text models.
    pub models_dir: PathBuf,
    pub logs_dir: PathBuf,
    pub cache_dir: PathBuf,
}

impl Paths {
    /// Where settings live: `SOUNDBORED_HOME` if set; else a `data` folder
    /// next to the exe (the portable zip ships one); else `%APPDATA%\soundbored`.
    pub fn discover() -> anyhow::Result<Paths> {
        let exe_dir = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf));
        let appdata = directories::BaseDirs::new().map(|b| b.config_dir().join("soundbored"));
        let env = std::env::var_os("SOUNDBORED_HOME").map(PathBuf::from);
        let (root, kind) =
            resolve_root(env, exe_dir.as_deref(), appdata, |p| p.is_dir()).context("cannot locate the user's app-data folder")?;
        let mut paths = Paths::at(root);
        paths.kind = kind;
        Ok(paths)
    }

    /// Names the single-instance lock: one soundbored per Windows session,
    /// or per data folder when it was chosen explicitly (tests, dev builds).
    pub fn instance_key(&self) -> String {
        if self.kind != RootKind::Custom {
            return "main".into();
        }
        self.folder_key()
    }

    /// The per-data-folder lock name (what versions before 0.2 used).
    pub fn folder_key(&self) -> String {
        use std::hash::{Hash, Hasher};
        // DefaultHasher::new() is unseeded, so every process gets the same name.
        let mut h = std::hash::DefaultHasher::new();
        self.root.to_string_lossy().to_lowercase().hash(&mut h);
        format!("{:016x}", h.finish())
    }

    /// Is this a portable install (settings next to the exe)?
    pub fn portable(&self) -> bool {
        self.kind == RootKind::Portable
    }

    pub fn at(root: PathBuf) -> Paths {
        Paths {
            kind: RootKind::Custom,
            config_file: root.join("config.toml"),
            library_file: root.join("library.json"),
            clips_dir: root.join("clips"),
            tools_dir: root.join("tools"),
            models_dir: root.join("models"),
            logs_dir: root.join("logs"),
            cache_dir: root.join("cache"),
            root,
        }
    }

    /// Deleted clips wait here until the next start, so Undo can restore them.
    pub fn trash_dir(&self) -> PathBuf {
        self.cache_dir.join("trash")
    }

    pub fn ensure_dirs(&self) -> io::Result<()> {
        for dir in [&self.root, &self.clips_dir, &self.tools_dir, &self.models_dir, &self.logs_dir, &self.cache_dir] {
            fs::create_dir_all(dir)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::keys::Slot;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("soundbored-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn round_trips_through_toml() {
        let dir = temp_dir("config");
        let path = dir.join("config.toml");
        let mut cfg = Config::default();
        cfg.hotkeys.trigger = vec![KeyCode::PageUp, KeyCode::PageDown, KeyCode::ArrowUp];
        cfg.hud.position = HudPosition::Top;
        cfg.audio.cable_device = Some("wasapi:{abc}".into());
        cfg.audio.playback_mode = PlaybackMode::Overlap;
        cfg.board.set(Slot::from_key(KeyCode::KeyQ).unwrap(), Some("clip-q".into()));
        cfg.board.set(Slot::from_key(KeyCode::Backslash).unwrap(), Some("clip-bs".into()));
        cfg.hotkeys.stop_all = vec![KeyCode::Pause];
        cfg.push_to_talk = PttConfig { enabled: true, button: Some(crate::ptt::PttButton::Mouse5), lead_ms: 80, release_ms: 500 };
        cfg.save(&path).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("[board]"), "{text}");
        assert_eq!(Config::load_or_default(&path), cfg);
        assert!(!path.with_extension("tmp").exists());
    }

    #[test]
    fn missing_or_partial_files_use_defaults() {
        let dir = temp_dir("partial");
        assert_eq!(Config::load_or_default(&dir.join("nope.toml")), Config::default());
        let path = dir.join("config.toml");
        fs::write(&path, "[hud]\nscale = 1.5\n").unwrap();
        let cfg = Config::load_or_default(&path);
        assert_eq!(cfg.hud.scale, 1.5);
        assert_eq!(cfg.hud.timeout_ms, HudConfig::default().timeout_ms);
        assert_eq!(cfg.hotkeys, HotkeyConfig::default());
    }

    #[test]
    fn existing_users_skip_the_setup_wizard_but_new_users_see_it() {
        let dir = temp_dir("setup_done");
        // No config at all: a new user.
        assert!(!Config::load_or_default(&dir.join("none.toml")).ui.setup_done);
        // A config written before [ui] existed: an existing user.
        let old = dir.join("old.toml");
        fs::write(
            &old,
            "[hud]
scale = 1.2
",
        )
        .unwrap();
        assert!(Config::load_or_default(&old).ui.setup_done);
        // A config with [ui] keeps what it says.
        let new = dir.join("new.toml");
        fs::write(
            &new,
            "[ui]
setup_done = false
last_page = \"library\"
",
        )
        .unwrap();
        let cfg = Config::load_or_default(&new);
        assert!(!cfg.ui.setup_done);
        assert_eq!(cfg.ui.last_page, Page::Library);
        assert_eq!(cfg.ui.contrast, Tristate::Auto);
    }

    #[test]
    fn tristate_follows_windows_on_auto() {
        assert!(Tristate::Auto.resolve(true) && !Tristate::Auto.resolve(false));
        assert!(Tristate::On.resolve(false) && !Tristate::Off.resolve(true));
    }

    #[test]
    fn data_folder_order_is_env_then_portable_then_appdata() {
        let exe = Path::new("D:/Games/soundbored");
        let appdata = Some(PathBuf::from("C:/Users/x/AppData/Roaming/soundbored"));
        let has_data = |p: &Path| p == Path::new("D:/Games/soundbored/data");
        let none = |_: &Path| false;
        assert_eq!(
            resolve_root(Some("E:/custom".into()), Some(exe), appdata.clone(), has_data),
            Some((PathBuf::from("E:/custom"), RootKind::Custom))
        );
        assert_eq!(
            resolve_root(None, Some(exe), appdata.clone(), has_data),
            Some((exe.join("data"), RootKind::Portable)),
            "a data folder next to the exe makes it portable"
        );
        assert_eq!(resolve_root(None, Some(exe), appdata.clone(), none).unwrap().1, RootKind::AppData);
        assert_eq!(resolve_root(Some(PathBuf::new()), None, appdata, none).unwrap().1, RootKind::AppData, "empty env var is ignored");
        assert!(resolve_root(None, None, None, none).is_none());
    }

    #[test]
    fn writable_detects_a_usable_folder() {
        let dir = temp_dir("writable");
        assert!(writable(&dir));
        assert!(!writable(&dir.join("does-not-exist")));
    }

    #[test]
    fn corrupt_file_is_moved_aside() {
        let dir = temp_dir("corrupt");
        let path = dir.join("config.toml");
        fs::write(&path, "this is = = not toml").unwrap();
        assert_eq!(Config::load_or_default(&path), Config::default());
        assert!(path.with_extension("toml.bad").exists());
    }

    #[test]
    fn machine_config_reflects_board_and_hud() {
        let mut cfg = Config::default();
        cfg.board.set(Slot(3), Some("x".into()));
        cfg.hud.keep_open = true;
        let m = cfg.machine_config();
        assert!(m.bound[3] && !m.bound[4]);
        assert!(m.keep_open);
        assert_eq!(m.trigger, KeySet::from_keys(&[KeyCode::ControlLeft, KeyCode::AltLeft, KeyCode::KeyS]));
    }
}

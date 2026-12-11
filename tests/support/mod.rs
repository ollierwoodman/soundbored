//! Shared set-up for the UI tests: a throwaway profile with a few tiny clips,
//! and kittest harnesses around the headless app.
//!
//! Headless means no keyboard hook, no HUD window, no tray icon, no registry
//! writes and no audio devices, so these tests are safe to run while
//! soundbored itself is running.

#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use eframe::egui;
use egui_kittest::{Harness, SnapshotOptions};
use soundbored::config::{Config, Paths};
use soundbored::core::CoreOptions;
use soundbored::input::keys::Slot;
use soundbored::library::Library;
use soundbored::ui::SoundboredApp;

pub const WIDE: egui::Vec2 = egui::Vec2::new(1320.0, 760.0);
pub const NARROW: egui::Vec2 = egui::Vec2::new(1000.0, 640.0);

/// A fresh, empty profile folder under the system temp dir.
pub fn temp_profile(name: &str) -> Paths {
    static N: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!("soundbored-ui-{name}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&dir);
    let paths = Paths::at(dir);
    paths.ensure_dirs().expect("temp profile");
    paths
}

/// A short sine-wave WAV.
pub fn write_wav(path: &Path, ms: u32, freq: f32) {
    let spec = hound::WavSpec { channels: 1, sample_rate: 8_000, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
    let mut w = hound::WavWriter::create(path, spec).expect("wav");
    for i in 0..(8 * ms) {
        let t = i as f32 / 8_000.0;
        w.write_sample(((t * freq * std::f32::consts::TAU).sin() * 8_000.0) as i16).unwrap();
    }
    w.finalize().unwrap();
}

/// Clip names used by [`fixture`], in the order they're added.
pub const CLIPS: &[(&str, &[&str])] = &[
    ("BRUH", &["Memes"]),
    ("vine boom bass boosted", &["Memes"]),
    ("sad violin", &["Sad"]),
    ("airhorn", &["Hype"]),
    ("windows xp shutdown", &["Retro"]),
    ("老师你好", &[]),
    ("nice shot", &["PGA", "Memes"]),
];

/// A profile with the clips above, tagged and coloured, and some keys bound
/// (`1` and `X` share BRUH, so the duplicate badge shows).
pub fn fixture(name: &str) -> (Paths, Config, Library) {
    let paths = temp_profile(name);
    let mut library = Library::default();
    let src = paths.root.join("src");
    std::fs::create_dir_all(&src).unwrap();
    let colors: &[(&str, [u8; 3])] = &[
        ("Memes", [0xF2, 0x8C, 0x5B]),
        ("PGA", [0x5C, 0xC9, 0x8B]),
        ("Hype", [0xE0, 0x6C, 0xC0]),
        ("Sad", [0xE8, 0xC1, 0x4F]),
        ("Retro", [0x4F, 0xC4, 0xD8]),
    ];
    for (tag, color) in colors {
        let id = library.ensure_tag(tag).unwrap();
        if let Some(t) = library.tags.iter_mut().find(|t| t.id == id) {
            t.color = *color;
        }
    }
    let mut ids = Vec::new();
    // One timestamp for all: the lists sort newest first, so clips added
    // either side of a second boundary would come out in a different order.
    let added = soundbored::library::unix_now();
    for (i, (name, tags)) in CLIPS.iter().enumerate() {
        let file = src.join(format!("{i}.wav"));
        write_wav(&file, 300 + 100 * i as u32, 220.0 + 40.0 * i as f32);
        let id = library.add_file(&paths.clips_dir, &file).expect("add clip");
        if let Some(c) = library.get_mut(&id) {
            c.name = (*name).to_owned();
            // Set up front: background decoding would fill it in at a
            // timing-dependent moment and make snapshots flaky.
            c.duration_ms = (300 + 100 * i) as u64;
            c.added_unix = added;
        }
        for t in *tags {
            let tag = library.ensure_tag(t).unwrap();
            library.set_clip_tag(&id, tag, true);
        }
        ids.push(id);
    }
    let mut config = Config::default();
    config.ui.setup_done = true; // an existing user; the wizard has its own tests
    // `1`..`4` are slots 1..4; Q is slot 13, W 14; X is slot 38.
    for (slot, clip) in [(1, 0), (2, 1), (3, 2), (4, 3), (13, 4), (14, 6), (38, 0)] {
        config.board.set(Slot(slot), Some(ids[clip].clone()));
    }
    (paths, config, library)
}

/// The system font provider the harnesses use.
///
/// The fixture's Chinese clip name (老师你好) is drawn with a system font. By
/// default the provider picks it by the machine's language, so a PC set to
/// English or Japanese could pick a different font from the one in the
/// snapshots. Pinning Simplified Chinese makes every Windows PC pick Microsoft
/// YaHei UI.
pub fn font_provider() -> egui_system_font_provider::SystemFontProvider {
    egui_system_font_provider::SystemFontProvider::new().with_locale(Some("zh-CN"))
}

fn font_setup(ctx: &egui::Context) {
    ctx.add_font_provider(Arc::new(font_provider()));
}

/// A brand-new user: empty profile, default settings (the wizard shows).
pub fn new_user_harness(name: &str, size: egui::Vec2) -> Harness<'static, SoundboredApp> {
    let paths = temp_profile(name);
    app_harness_with(paths, Config::default(), Library::default(), size)
}

/// The whole app, headless, at `size`.
pub fn app_harness(name: &str, size: egui::Vec2) -> Harness<'static, SoundboredApp> {
    let (paths, config, library) = fixture(name);
    app_harness_with(paths, config, library, size)
}

pub fn app_harness_with(paths: Paths, config: Config, library: Library, size: egui::Vec2) -> Harness<'static, SoundboredApp> {
    Harness::builder()
        .with_size(size)
        .with_context_setup(font_setup)
        .wgpu()
        .build_eframe(move |cc| SoundboredApp::with_context(cc.egui_ctx.clone(), paths, config, library, CoreOptions::HEADLESS))
}

/// A harness for a bare `ui` closure with the soundbored theme installed.
pub fn ui_harness<'a>(size: egui::Vec2, app: impl FnMut(&mut egui::Ui) + 'a) -> Harness<'a> {
    Harness::builder()
        .with_size(size)
        .with_context_setup(|ctx| {
            font_setup(ctx);
            soundbored::ui::install_theme(ctx, soundbored::ui::Mode::default());
        })
        .wgpu()
        .build_ui(app)
}

/// Snapshot options for the review images under `tests/snapshots/ui/`.
pub fn snapshot_options() -> SnapshotOptions {
    SnapshotOptions::new().output_path(PathBuf::from("tests/snapshots/ui"))
}

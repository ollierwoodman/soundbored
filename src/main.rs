// Release builds are GUI apps (no console window).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui;
use soundbored::config::{Config, Paths};
use soundbored::library::Library;
use soundbored::{platform, ui};

fn init_logging(paths: &Paths) -> Option<tracing_appender::non_blocking::WorkerGuard> {
    let appender = tracing_appender::rolling::Builder::new()
        .rotation(tracing_appender::rolling::Rotation::DAILY)
        .filename_prefix("soundbored")
        .filename_suffix("log")
        .max_log_files(5)
        .build(&paths.logs_dir)
        .ok()?;
    let (writer, guard) = tracing_appender::non_blocking(appender);
    tracing_subscriber::fmt().with_writer(writer).with_ansi(false).with_max_level(tracing::Level::INFO).init();
    Some(guard)
}

fn main() {
    platform::init_dpi_awareness();

    let paths = match Paths::discover() {
        Ok(p) => p,
        Err(e) => {
            platform::message_box("soundbored", &format!("Can't find a folder for settings: {e:#}"));
            return;
        }
    };
    if let Err(e) = paths.ensure_dirs() {
        platform::message_box("soundbored", &format!("Can't create {}: {e}", paths.root.display()));
        return;
    }
    if !soundbored::config::writable(&paths.root) {
        platform::message_box(
            "soundbored",
            &format!(
                "soundbored can't save its settings in
{}

If you unzipped it under Program Files, move the soundbored                  folder somewhere you can write to, such as Documents or the Desktop.",
                paths.root.display()
            ),
        );
        return;
    }
    let _log_guard = init_logging(&paths);
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        tracing::error!("panic: {info}");
        default_hook(info);
    }));
    tracing::info!("soundbored {} starting", env!("CARGO_PKG_VERSION"));

    let args: Vec<String> = std::env::args().collect();
    let relaunched = args.iter().any(|a| a == "--relaunch");
    let start_hidden_flag = args.iter().any(|a| a == "--minimized");

    // A relaunch (e.g. "Restart as administrator") waits for the old process to exit.
    let deadline = Instant::now() + Duration::from_secs(if relaunched { 8 } else { 0 });
    let key = paths.instance_key();
    let instance = loop {
        if let Some(guard) = platform::acquire_single_instance(&key) {
            break Some(guard);
        }
        if Instant::now() >= deadline {
            break None;
        }
        std::thread::sleep(Duration::from_millis(200));
    };
    // An older soundbored (per-folder lock, no activation) may be running.
    let legacy = if key == paths.folder_key() { None } else { platform::acquire_single_instance(&paths.folder_key()) };
    let instance = instance.filter(|_| key == paths.folder_key() || legacy.is_some());
    let Some(_instance) = instance else {
        // Already running: bring that window forward and quietly exit.
        if !platform::signal_activation(&key) {
            platform::message_box(
                "soundbored",
                "soundbored is already running. Look for its icon in the system tray (click the ^ arrow on the taskbar).",
            );
        }
        return;
    };

    let config = Config::load_or_default(&paths.config_file);
    let library = Library::load_or_default(&paths.library_file);
    let start_hidden = start_hidden_flag || config.general.start_minimized;

    let icon = egui::IconData { rgba: ui::app_icon(64), width: 64, height: 64 };
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("soundbored")
        .with_inner_size([1320.0, 760.0])
        .with_min_inner_size(ui::MIN_WINDOW)
        .with_icon(Arc::new(icon))
        .with_visible(!start_hidden);
    // Reopen where it was, if that's still on a connected monitor.
    if let Some(g) = config.ui.window.filter(|g| ui::geometry_on_screen(g, &platform::monitor_work_areas())) {
        viewport = viewport
            .with_inner_size([g.w.max(ui::MIN_WINDOW.x), g.h.max(ui::MIN_WINDOW.y)])
            .with_position([g.x, g.y])
            .with_maximized(g.maximized);
    }
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    let result =
        eframe::run_native("soundbored", options, Box::new(move |cc| Ok(Box::new(ui::SoundboredApp::new(cc, paths, config, library)))));
    if let Err(e) = result {
        tracing::error!("UI failed: {e}");
        platform::message_box("soundbored", &format!("soundbored couldn't open its window: {e}"));
    }
}

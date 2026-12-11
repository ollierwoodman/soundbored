//! Diagnostic: start the core inside a real eframe window (as the app does),
//! start a hotkey recording, press Ctrl+Shift+F13 (harmless keys) and report
//! what the hook recorded.
//!
//! ```text
//! cargo run --release --example record_probe
//! ```
//! Set `SOUNDBORED_TEST_CONFIG=<config.toml>` to use real settings.

use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui;
use soundbored::config::Config;
use soundbored::core::{Core, CoreEvent};
use soundbored::input::chord::RecordMode;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput, VIRTUAL_KEY,
};

fn send(vk: u16, scan: u16, up: bool) {
    let input = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                wScan: scan,
                dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    unsafe { SendInput(&[input], size_of::<INPUT>() as i32) };
}

fn press_chord() {
    let pause = |ms: u64| std::thread::sleep(Duration::from_millis(ms));
    send(0x11, 0x1D, false);
    pause(150);
    send(0x10, 0x2A, false);
    for _ in 0..10 {
        pause(33);
        send(0x10, 0x2A, false);
    }
    send(0x7C, 0x64, false);
    pause(120);
    send(0x7C, 0x64, true);
    pause(80);
    send(0x10, 0x2A, true);
    pause(60);
    send(0x11, 0x1D, true);
}

struct Probe {
    core: Core,
    opened: Instant,
    started: bool,
    events: Vec<String>,
}

impl eframe::App for Probe {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if !self.started && self.opened.elapsed() > Duration::from_millis(1500) {
            self.started = true;
            self.core.start_recording(RecordMode::Chord);
            std::thread::spawn(|| {
                std::thread::sleep(Duration::from_millis(300));
                press_chord();
            });
        }
        while let Ok(ev) = self.core.events.try_recv() {
            let done = matches!(ev, CoreEvent::Recorded(_) | CoreEvent::RecordCancelled | CoreEvent::RecordTimedOut);
            self.events.push(format!("{ev:?}"));
            if done {
                println!("RESULT {:?}", self.events);
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
        if self.opened.elapsed() > Duration::from_secs(15) {
            println!("RESULT timeout {:?}", self.events);
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        ctx.request_repaint_after(Duration::from_millis(30));
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        ui.label("soundbored record probe — recording starts in a moment; don't type.");
    }
}

fn main() -> eframe::Result {
    let config = match std::env::var_os("SOUNDBORED_TEST_CONFIG") {
        Some(path) => Config::load_or_default(std::path::Path::new(&path)),
        None => Config::default(),
    };
    let options =
        eframe::NativeOptions { viewport: egui::ViewportBuilder::default().with_inner_size([420.0, 120.0]), ..Default::default() };
    eframe::run_native(
        "soundbored record probe",
        options,
        Box::new(move |cc| {
            let ctx = cc.egui_ctx.clone();
            let core = Core::start(&config, Arc::new(move || ctx.request_repaint()));
            core.configure_ptt(config.push_to_talk.clone());
            Ok(Box::new(Probe { core, opened: Instant::now(), started: false, events: vec![] }))
        }),
    )
}

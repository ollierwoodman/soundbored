//! Records a chord through the real low-level keyboard hook, using
//! simulated key presses (swallowed by the hook while recording).
//! Ignored by default because it injects real input:
//!
//! ```text
//! cargo test --test hook_record -- --ignored --nocapture
//! ```
#![cfg(windows)]

use std::sync::Arc;
use std::time::Duration;

use soundbored::input::chord::{Action, MachineConfig, RecordMode};
use soundbored::input::hook_win::{HookCommand, KeyboardHook};
use soundbored::input::keys::KeyCode;
use soundbored::ptt::PttShared;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput, VIRTUAL_KEY,
};

fn key(vk: u16, scan: u16, up: bool) -> INPUT {
    INPUT {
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
    }
}

fn record(presses: &[(u16, u16)], ptt_key: Option<KeyCode>, mode: RecordMode) -> Vec<Action> {
    let (tx, rx) = crossbeam_channel::unbounded();
    let hook = KeyboardHook::start(MachineConfig::default(), ptt_key, Arc::new(PttShared::default()), move |a| {
        let _ = tx.send(a);
    })
    .unwrap();
    hook.send(HookCommand::StartRecording(mode));
    std::thread::sleep(Duration::from_millis(100));
    let mut inputs: Vec<INPUT> = presses.iter().map(|&(vk, sc)| key(vk, sc, false)).collect();
    inputs.extend(presses.iter().rev().map(|&(vk, sc)| key(vk, sc, true)));
    unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
    let mut got = Vec::new();
    while let Ok(a) = rx.recv_timeout(Duration::from_millis(1500)) {
        got.push(a);
        if matches!(a, Action::Recorded(_) | Action::RecordCancelled | Action::RecordTimedOut) {
            break;
        }
    }
    drop(hook);
    got
}

#[test]
#[ignore = "injects real key presses"]
fn records_a_single_key() {
    let got = record(&[(0x56, 0x2F)], None, RecordMode::SingleKey); // V
    println!("{got:?}");
    assert!(matches!(got.last(), Some(Action::Recorded(k)) if k.to_vec() == vec![KeyCode::KeyV]), "{got:?}");
}

#[test]
#[ignore = "injects real key presses"]
fn records_a_single_key_that_is_already_the_ptt_key() {
    let got = record(&[(0x56, 0x2F)], Some(KeyCode::KeyV), RecordMode::SingleKey);
    println!("{got:?}");
    assert!(matches!(got.last(), Some(Action::Recorded(_))), "{got:?}");
}

#[test]
#[ignore = "injects real key presses"]
fn records_a_chord() {
    let got = record(&[(0x11, 0x1D), (0x12, 0x38), (0x46, 0x21)], None, RecordMode::Chord); // Ctrl+Alt+F
    println!("{got:?}");
    assert!(matches!(got.last(), Some(Action::Recorded(k)) if k.len() == 3), "{got:?}");
}

/// F13+F14: harmless even if the hook failed to swallow them.
#[test]
#[ignore = "injects real key presses (F13/F14 only)"]
fn records_a_harmless_chord() {
    let got = record(&[(0x7C, 0x64), (0x7D, 0x65)], None, RecordMode::Chord);
    println!("{got:?}");
    assert!(matches!(got.last(), Some(Action::Recorded(k)) if k.len() == 2), "{got:?}");
}

/// The same through the whole app core (audio engine, HUD, listener,
/// hook), the way the Settings "Record" button uses it.
#[test]
#[ignore = "injects real key presses (F13/F14 only)"]
fn records_through_the_app_core() {
    use soundbored::config::Config;
    use soundbored::core::{Core, CoreEvent};
    let core = Core::start(&Config::default(), Arc::new(|| {}));
    std::thread::sleep(Duration::from_millis(500));
    core.start_recording(RecordMode::Chord);
    std::thread::sleep(Duration::from_millis(100));
    let presses = [(0x7Cu16, 0x64u16), (0x7D, 0x65)];
    let mut inputs: Vec<INPUT> = presses.iter().map(|&(vk, sc)| key(vk, sc, false)).collect();
    inputs.extend(presses.iter().rev().map(|&(vk, sc)| key(vk, sc, true)));
    unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
    let mut got = vec![];
    while let Ok(ev) = core.events.recv_timeout(Duration::from_millis(2_000)) {
        let done = matches!(ev, CoreEvent::Recorded(_) | CoreEvent::RecordCancelled | CoreEvent::RecordTimedOut);
        got.push(format!("{ev:?}"));
        if done {
            break;
        }
    }
    println!("{got:?}");
    assert!(got.last().is_some_and(|e| e.starts_with("Recorded")), "{got:?}");
}

/// Like a person: hold Ctrl, then Shift (both auto-repeating), then F13,
/// with pauses, then let go. Harmless keys only.
#[test]
#[ignore = "injects real key presses (Ctrl, Shift, F13 only)"]
fn records_a_held_modifier_chord_through_the_app_core() {
    use soundbored::config::Config;
    use soundbored::core::{Core, CoreEvent};
    let send = |vk: u16, sc: u16, up: bool| unsafe {
        SendInput(&[key(vk, sc, up)], size_of::<INPUT>() as i32);
    };
    let pause = |ms: u64| std::thread::sleep(Duration::from_millis(ms));
    // SOUNDBORED_TEST_CONFIG=<config.toml> reproduces someone's own settings.
    let config = match std::env::var_os("SOUNDBORED_TEST_CONFIG") {
        Some(path) => Config::load_or_default(std::path::Path::new(&path)),
        None => Config::default(),
    };
    let core = Core::start(&config, Arc::new(|| {}));
    core.configure_ptt(config.push_to_talk.clone());
    pause(500);
    core.start_recording(RecordMode::Chord);
    pause(300);
    send(0x11, 0x1D, false); // Ctrl
    pause(150);
    send(0x10, 0x2A, false); // Shift
    // Auto-repeat while both are held.
    for _ in 0..20 {
        pause(33);
        send(0x10, 0x2A, false);
    }
    send(0x7C, 0x64, false); // F13
    pause(120);
    send(0x7C, 0x64, true);
    pause(80);
    send(0x10, 0x2A, true);
    pause(60);
    send(0x11, 0x1D, true);
    let mut got = vec![];
    while let Ok(ev) = core.events.recv_timeout(Duration::from_millis(2_000)) {
        let done = matches!(ev, CoreEvent::Recorded(_) | CoreEvent::RecordCancelled | CoreEvent::RecordTimedOut);
        got.push(format!("{ev:?}"));
        if done {
            break;
        }
    }
    println!("{got:?}");
    assert!(got.last().is_some_and(|e| e.starts_with("Recorded")), "{got:?}");
}

/// Open a small window of this process and focus it (as when you click
/// "Record" in soundbored's own Settings). Returns whether it got focus.
fn focus_own_window() -> bool {
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DispatchMessageW, GetForegroundWindow, GetMessageW, MSG, RegisterClassW, SetForegroundWindow,
        TranslateMessage, WINDOW_EX_STYLE, WNDCLASSW, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
    };
    use windows::core::w;

    unsafe extern "system" fn proc_(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        unsafe { DefWindowProcW(h, m, w, l) }
    }
    let (hwnd_tx, hwnd_rx) = crossbeam_channel::bounded::<isize>(1);
    std::thread::spawn(move || unsafe {
        let inst = GetModuleHandleW(None).unwrap();
        let class = WNDCLASSW {
            lpfnWndProc: Some(proc_),
            hInstance: inst.into(),
            lpszClassName: w!("soundbored_focus_test"),
            ..Default::default()
        };
        RegisterClassW(&class);
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("soundbored_focus_test"),
            w!("soundbored focus test"),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            100,
            100,
            300,
            150,
            None,
            None,
            Some(inst.into()),
            None,
        )
        .unwrap();
        let _ = SetForegroundWindow(hwnd);
        let _ = hwnd_tx.send(hwnd.0 as isize);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    });
    let hwnd = hwnd_rx.recv().unwrap();
    std::thread::sleep(Duration::from_millis(300));
    unsafe { GetForegroundWindow() }.0 as isize == hwnd
}

/// Same, but with a window of this process focused.
#[test]
#[ignore = "opens a small window and injects real key presses (Ctrl, Shift, F13 only)"]
fn records_while_our_own_window_has_focus() {
    println!("our window has focus: {}", focus_own_window());
    records_a_held_modifier_chord_through_the_app_core();
}

/// The Raw Input path on its own (no low-level hook), with our own window
/// focused — what soundbored relies on when you record in its Settings.
#[test]
#[ignore = "opens a small window and injects real key presses (Ctrl, Shift, F13 only)"]
fn raw_input_records_while_our_own_window_has_focus() {
    assert!(focus_own_window(), "the test window must be focused");
    let (tx, rx) = crossbeam_channel::unbounded();
    let hook = KeyboardHook::start_raw_input_only(MachineConfig::default(), None, Arc::new(PttShared::default()), move |a| {
        let _ = tx.send(a);
    })
    .unwrap();
    hook.send(HookCommand::StartRecording(RecordMode::Chord));
    std::thread::sleep(Duration::from_millis(150));
    let presses = [(0x11u16, 0x1Du16), (0x10, 0x2A), (0x7C, 0x64)];
    let mut inputs: Vec<INPUT> = presses.iter().map(|&(vk, sc)| key(vk, sc, false)).collect();
    inputs.extend(presses.iter().rev().map(|&(vk, sc)| key(vk, sc, true)));
    unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
    let mut got = vec![];
    while let Ok(a) = rx.recv_timeout(Duration::from_millis(1500)) {
        got.push(a);
        if matches!(a, Action::Recorded(_) | Action::RecordCancelled | Action::RecordTimedOut) {
            break;
        }
    }
    drop(hook);
    println!("{got:?}");
    assert!(
        matches!(got.last(), Some(Action::Recorded(k)) if k.to_vec() == vec![KeyCode::ControlLeft, KeyCode::ShiftLeft, KeyCode::F13]),
        "{got:?}"
    );
}

/// With both paths on and our window focused, each key counts once.
#[test]
#[ignore = "opens a small window and injects real key presses (Ctrl, Shift, F13 only)"]
fn hook_and_raw_input_together_count_each_key_once() {
    assert!(focus_own_window(), "the test window must be focused");
    let got = record(&[(0x11, 0x1D), (0x10, 0x2A), (0x7C, 0x64)], None, RecordMode::Chord);
    println!("{got:?}");
    let progress = got.iter().filter(|a| matches!(a, Action::RecordProgress(_))).count();
    assert_eq!(progress, 3, "one progress step per key: {got:?}");
    assert!(matches!(got.last(), Some(Action::Recorded(k)) if k.len() == 3), "{got:?}");
}

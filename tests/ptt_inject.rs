//! Checks the push-to-talk key injection end to end on Windows: the event
//! must reach low-level hooks (as games/Discord see it) with the right
//! virtual key, scancode and our tag. Sends F13, which apps ignore.
//! Ignored by default because it injects real input:
//!
//! ```text
//! cargo test --test ptt_inject -- --ignored
//! ```
#![cfg(windows)]

use std::sync::Mutex;
use std::time::{Duration, Instant};

use soundbored::input::keys::KeyCode;
use soundbored::platform::{INJECT_TAG, inject_ptt};
use soundbored::ptt::{PttAction, PttButton};
use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, KBDLLHOOKSTRUCT, MSG, PM_REMOVE, PeekMessageW, SetWindowsHookExW, UnhookWindowsHookEx,
    WH_KEYBOARD_LL, WM_KEYDOWN, WM_KEYUP,
};

/// (message, vk, scancode, flags)
static SEEN: Mutex<Vec<(u32, u32, u32, u32)>> = Mutex::new(Vec::new());

unsafe extern "system" fn hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        let kb = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        if kb.dwExtraInfo == INJECT_TAG {
            SEEN.lock().unwrap().push((wparam.0 as u32, kb.vkCode, kb.scanCode, kb.flags.0));
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

#[test]
#[ignore = "injects a real F13 key press"]
fn ptt_key_reaches_hooks_with_vk_scancode_and_tag() {
    let module = unsafe { GetModuleHandleW(None) }.unwrap();
    let h = unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook), Some(module.into()), 0) }.unwrap();
    inject_ptt(PttAction::Press(PttButton::Key(KeyCode::F13)));
    inject_ptt(PttAction::Release(PttButton::Key(KeyCode::F13)));
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut msg = MSG::default();
    while SEEN.lock().unwrap().len() < 2 && Instant::now() < deadline {
        while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
            unsafe { DispatchMessageW(&msg) };
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let _ = unsafe { UnhookWindowsHookEx(h) };
    let seen = SEEN.lock().unwrap().clone();
    println!("{seen:x?}");
    const VK_F13: u32 = 0x7C;
    const LLKHF_INJECTED: u32 = 0x10;
    assert_eq!(seen.len(), 2, "{seen:x?}");
    assert_eq!((seen[0].0, seen[0].1, seen[0].2), (WM_KEYDOWN, VK_F13, 0x64));
    assert_eq!((seen[1].0, seen[1].1, seen[1].2), (WM_KEYUP, VK_F13, 0x64));
    assert!(seen.iter().all(|e| e.3 & LLKHF_INJECTED != 0));
}

//! Windows low-level keyboard hook (`WH_KEYBOARD_LL`) driving the
//! [`HotkeyMachine`].
//!
//! Rules (see `docs/design.md`):
//! - The hook callback only updates the machine and queues actions in a
//!   fixed-size buffer; it never allocates, locks, logs or panics.
//! - Side effects run in this thread's message loop after the callback
//!   returns (woken by a posted message).
//! - When we swallow a key while a modifier is held, a dummy key (VK 0xE8)
//!   is injected so Windows doesn't treat the modifier as a lone tap (Alt
//!   menu, Start menu, layout switch, IME toggle).
//! - Only events we injected ourselves (tagged in `dwExtraInfo`) are ignored.
//! - Key presses are never logged.
//! - Windows doesn't call a process's low-level hook for real key presses
//!   while one of that process's own windows is focused (e.g. recording a
//!   chord in Settings). For that case a Raw Input listener (a message-only
//!   window on this thread) feeds the same machine. Raw Input can't swallow
//!   keys, so they also reach soundbored's own window, which ignores typing
//!   while recording.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread::JoinHandle;

use anyhow::Context;
use crossbeam_channel::{Receiver, Sender};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::System::Threading::{
    GetCurrentProcessId, GetCurrentThread, GetCurrentThreadId, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP, MAPVK_VK_TO_VSC_EX,
    MAPVK_VSC_TO_VK_EX, MapVirtualKeyW, SendInput, VIRTUAL_KEY, VK_CONTROL, VK_LWIN, VK_MENU, VK_NUMLOCK, VK_PAUSE, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::Input::{
    GetRawInputData, HRAWINPUT, RAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER, RID_INPUT, RIDEV_INPUTSINK, RIM_TYPEKEYBOARD,
    RegisterRawInputDevices,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetForegroundWindow, GetMessageW,
    GetWindowThreadProcessId, HC_ACTION, HHOOK, HWND_MESSAGE, KBDLLHOOKSTRUCT, KBDLLHOOKSTRUCT_FLAGS, KillTimer, LLKHF_EXTENDED,
    LLKHF_INJECTED, MSG, PostQuitMessage, PostThreadMessageW, RegisterClassExW, SetTimer, SetWindowsHookExW, UnhookWindowsHookEx,
    WH_KEYBOARD_LL, WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WM_INPUT, WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN, WM_TIMER, WNDCLASSEXW,
};
use windows::core::w;
use winit::keyboard::PhysicalKey;
use winit::platform::scancode::PhysicalKeyExtScancode;

use super::chord::{Action, HotkeyMachine, MachineConfig, RecordMode};
use super::keys::{KeyCode, normalize};
use crate::ptt::PttShared;

use crate::platform::INJECT_TAG;
/// Unassigned virtual key used to "mask" modifier taps (same trick as AutoHotkey).
const MASK_VK: u16 = 0xE8;

const WM_WAKE: u32 = WM_APP + 1;
const WM_COMMAND_READY: u32 = WM_APP + 2;

const TICK_MS: u32 = 20;
/// Housekeeping interval: stale-key cleanup, and every few rounds a hook
/// re-install (Windows silently drops hooks that ever time out).
const HOUSEKEEPING_MS: u32 = 2_000;
const REINSTALL_EVERY: u32 = 8; // × 2 s
/// After this long without key events, keys we think are held are re-checked.
const QUIET_MS: u64 = 3_000;
const MAX_PENDING: usize = 32;
/// Hook events remembered to drop Raw Input duplicates of them.
const RECENT: usize = 8;
/// A Raw Input event this soon after the hook saw the same key is a duplicate.
const DUPLICATE_MS: u64 = 250;
/// Raw Input key flags (`RAWKEYBOARD::Flags`).
const RI_KEY_BREAK: u16 = 1;
const RI_KEY_E0: u16 = 2;
/// `RAWKEYBOARD::VKey` of the fake keys that pad escape sequences.
const VK_FAKE: u16 = 0xFF;

/// Where a key event came from.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Source {
    /// The low-level hook: can swallow the key.
    Hook,
    /// Raw Input, used while soundbored's own window is focused: can't swallow.
    Raw,
}

/// Commands from other threads to the hook thread.
pub enum HookCommand {
    SetConfig(MachineConfig),
    /// The keyboard key used for push-to-talk, if any.
    SetPttKey(Option<KeyCode>),
    StartRecording(RecordMode),
    CancelRecording,
    Shutdown,
}

/// State reachable from the hook callback (same thread, via thread-local).
struct HookState {
    machine: HotkeyMachine,
    thread_id: u32,
    pending: [Option<Action>; MAX_PENDING],
    pending_len: usize,
    mask_pending: bool,
    /// Tick count of the last key event the hook saw.
    last_event: u64,
    ptt_key: Option<KeyCode>,
    ptt: Arc<PttShared>,
    /// (vk, down, tick) of the last few hook events.
    recent: [(u32, bool, u64); RECENT],
    recent_pos: usize,
}

impl HookState {
    fn queue(&mut self, action: Action) {
        if self.pending_len < MAX_PENDING {
            self.pending[self.pending_len] = Some(action);
            self.pending_len += 1;
        }
    }

    fn take_pending(&mut self) -> ([Option<Action>; MAX_PENDING], usize) {
        let out = (self.pending, self.pending_len);
        self.pending = [None; MAX_PENDING];
        self.pending_len = 0;
        out
    }

    fn modifier_held(&self) -> bool {
        let held = self.machine.held();
        [KeyCode::AltLeft, KeyCode::SuperLeft, KeyCode::ControlLeft, KeyCode::ShiftLeft].iter().any(|&k| held.contains(k))
    }
}

/// Counts of what the hook callback saw since a recording started — never
/// which keys — logged when the recording ends, to diagnose "nothing
/// reached the hook" on a given machine.
struct HookStats {
    events: AtomicU32,
    ours: AtomicU32,
    unidentified: AtomicU32,
    busy: AtomicU32,
    injected_by_others: AtomicU32,
    tagged_by_others: AtomicU32,
    /// Raw Input key events used because soundbored's own window was focused.
    raw: AtomicU32,
    raw_duplicates: AtomicU32,
}

static STATS: HookStats = HookStats {
    events: AtomicU32::new(0),
    ours: AtomicU32::new(0),
    unidentified: AtomicU32::new(0),
    busy: AtomicU32::new(0),
    injected_by_others: AtomicU32::new(0),
    tagged_by_others: AtomicU32::new(0),
    raw: AtomicU32::new(0),
    raw_duplicates: AtomicU32::new(0),
};

impl HookStats {
    fn reset(&self) {
        for c in [
            &self.events,
            &self.ours,
            &self.unidentified,
            &self.busy,
            &self.injected_by_others,
            &self.tagged_by_others,
            &self.raw,
            &self.raw_duplicates,
        ] {
            c.store(0, Ordering::Relaxed);
        }
    }

    fn bump(c: &AtomicU32) {
        c.fetch_add(1, Ordering::Relaxed);
    }

    fn summary(&self) -> String {
        let g = |c: &AtomicU32| c.load(Ordering::Relaxed);
        format!(
            "hook saw {} key event(s): {} from soundbored itself, {} unidentified, {} while busy, \
             {} injected by other software ({} carrying extra info); raw input (soundbored focused): \
             {} used, {} duplicates",
            g(&self.events),
            g(&self.ours),
            g(&self.unidentified),
            g(&self.busy),
            g(&self.injected_by_others),
            g(&self.tagged_by_others),
            g(&self.raw),
            g(&self.raw_duplicates),
        )
    }
}

thread_local! {
    static STATE: RefCell<Option<HookState>> = const { RefCell::new(None) };
    static HOOK: RefCell<Option<HHOOK>> = const { RefCell::new(None) };
    /// False only in tests that exercise the Raw Input path on its own.
    static USE_LL_HOOK: Cell<bool> = const { Cell::new(true) };
}

fn is_down_now(vk: u32) -> bool {
    // High bit set = currently down.
    let state = unsafe { GetAsyncKeyState(vk as i32) };
    state < 0
}

/// OS-level "is this (normalized) key still down?" for stale-key recovery.
/// Only meaningful for keys we did *not* swallow.
fn still_down(key: KeyCode) -> bool {
    match key {
        KeyCode::ShiftLeft => is_down_now(VK_SHIFT.0 as u32),
        KeyCode::ControlLeft => is_down_now(VK_CONTROL.0 as u32),
        KeyCode::AltLeft => is_down_now(VK_MENU.0 as u32),
        KeyCode::SuperLeft => is_down_now(VK_LWIN.0 as u32) || is_down_now(VK_RWIN.0 as u32),
        KeyCode::Pause => is_down_now(VK_PAUSE.0 as u32),
        KeyCode::NumLock => is_down_now(VK_NUMLOCK.0 as u32),
        _ => {
            let Some(scan) = PhysicalKey::Code(key).to_scancode() else {
                return true; // can't tell: assume still down
            };
            match unsafe { MapVirtualKeyW(scan, MAPVK_VSC_TO_VK_EX) } {
                0 => true,
                vk => is_down_now(vk),
            }
        }
    }
}

/// The character a key types into HUD search. The virtual-key code already
/// reflects the user's keyboard layout (on AZERTY the physical Q key is VK_A).
fn search_text(vk: u32) -> Option<char> {
    const VK_SPACE: u32 = 0x20;
    const VK_NUMPAD0: u32 = 0x60;
    const VK_OEM_MINUS: u32 = 0xBD;
    const VK_OEM_PERIOD: u32 = 0xBE;
    match vk {
        0x41..=0x5A => char::from_u32(vk).map(|c| c.to_ascii_lowercase()), // A–Z
        0x30..=0x39 => char::from_u32(vk),                                 // 0–9
        VK_NUMPAD0..=0x69 => char::from_u32('0' as u32 + (vk - VK_NUMPAD0)),
        VK_SPACE => Some(' '),
        VK_OEM_MINUS => Some('-'),
        VK_OEM_PERIOD => Some('.'),
        _ => None,
    }
}

/// Map a hook event to a physical key.
fn key_from_event(kb: &KBDLLHOOKSTRUCT) -> Option<KeyCode> {
    // Pause and NumLock share scancode 0x45; tell them apart by VK.
    if kb.vkCode == VK_PAUSE.0 as u32 {
        return Some(KeyCode::Pause);
    }
    if kb.vkCode == VK_NUMLOCK.0 as u32 {
        return Some(KeyCode::NumLock);
    }
    let mut scan = kb.scanCode;
    if scan & 0x200 != 0 {
        // The fake LCtrl that AltGr layouts synthesize.
        return None;
    }
    if scan == 0 {
        scan = unsafe { MapVirtualKeyW(kb.vkCode, MAPVK_VK_TO_VSC_EX) };
    } else if kb.flags.0 & LLKHF_EXTENDED.0 != 0 {
        scan |= 0xE000;
    }
    match PhysicalKey::from_scancode(scan) {
        PhysicalKey::Code(code) => Some(code),
        PhysicalKey::Unidentified(_) => None,
    }
}

/// Runs inside the hook callback. Returns true to swallow the event.
fn on_hook_event(kb: &KBDLLHOOKSTRUCT, msg: u32) -> bool {
    HookStats::bump(&STATS.events);
    if kb.dwExtraInfo == INJECT_TAG {
        HookStats::bump(&STATS.ours);
        return false;
    }
    if kb.flags.0 & LLKHF_INJECTED.0 != 0 {
        HookStats::bump(&STATS.injected_by_others);
        if kb.dwExtraInfo != 0 {
            HookStats::bump(&STATS.tagged_by_others);
        }
    }
    handle_key(kb, msg, Source::Hook)
}

/// Feed one key event (from the hook or Raw Input) to the machine. Returns
/// true to swallow it (only possible for hook events).
fn handle_key(kb: &KBDLLHOOKSTRUCT, msg: u32, source: Source) -> bool {
    let Some(key) = key_from_event(kb) else {
        HookStats::bump(&STATS.unidentified);
        return false;
    };
    let down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
    STATE.with(|cell| {
        let Ok(mut guard) = cell.try_borrow_mut() else {
            HookStats::bump(&STATS.busy);
            return false;
        };
        let Some(st) = guard.as_mut() else {
            return false;
        };
        let now = unsafe { GetTickCount64() };
        match source {
            Source::Hook => {
                st.recent[st.recent_pos % RECENT] = (kb.vkCode, down, now);
                st.recent_pos = st.recent_pos.wrapping_add(1);
            }
            Source::Raw => {
                // The hook already handled this one (it is called for our own
                // window sometimes after all): don't count it twice.
                let seen =
                    st.recent.iter().any(|&(vk, d, t)| t != 0 && vk == kb.vkCode && d == down && now.saturating_sub(t) <= DUPLICATE_MS);
                if seen {
                    HookStats::bump(&STATS.raw_duplicates);
                    return false;
                }
                HookStats::bump(&STATS.raw);
            }
        }
        st.last_event = now;
        let norm = normalize(key);
        if down && !st.machine.held().contains(norm) {
            st.machine.release_stale(|k| k == norm || still_down(k));
        }
        let text = if down { search_text(kb.vkCode) } else { None };
        let mut decision = st.machine.on_key_text(key, down, now, text);
        // Push-to-talk shared with the user: track their physical presses,
        // and hold back their key-up while a clip still needs the key down.
        if st.ptt_key.map(normalize) == Some(norm) {
            st.ptt.user_holding.store(down, Ordering::Relaxed);
            if !down && st.ptt.app_holding.load(Ordering::Relaxed) {
                decision.swallow = true;
            }
        }
        for action in decision.actions.iter() {
            st.queue(action);
        }
        // Masking only matters for keys we actually swallow.
        if source == Source::Hook && decision.swallow && down && st.modifier_held() {
            st.mask_pending = true;
        }
        if st.pending_len > 0 || st.mask_pending {
            let _ = unsafe { PostThreadMessageW(st.thread_id, WM_WAKE, WPARAM(0), LPARAM(0)) };
        }
        source == Source::Hook && decision.swallow
    })
}

fn own_process_is_foreground() -> bool {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid)) };
    pid == unsafe { GetCurrentProcessId() }
}

/// A Raw Input keyboard event, used only while one of soundbored's own
/// windows is focused (the hook covers everything else).
fn on_raw_input(lparam: LPARAM) {
    let mut raw: RAWINPUT = unsafe { std::mem::zeroed() };
    let mut size = size_of::<RAWINPUT>() as u32;
    let n = unsafe {
        GetRawInputData(
            HRAWINPUT(lparam.0 as *mut c_void),
            RID_INPUT,
            Some(&mut raw as *mut RAWINPUT as *mut c_void),
            &mut size,
            size_of::<RAWINPUTHEADER>() as u32,
        )
    };
    if n == u32::MAX || n == 0 || raw.header.dwType != RIM_TYPEKEYBOARD.0 {
        return;
    }
    let rk = unsafe { raw.data.keyboard };
    if rk.VKey == VK_FAKE || rk.ExtraInformation as usize == INJECT_TAG || !own_process_is_foreground() {
        return;
    }
    let kb = KBDLLHOOKSTRUCT {
        vkCode: rk.VKey as u32,
        scanCode: rk.MakeCode as u32,
        flags: KBDLLHOOKSTRUCT_FLAGS(if rk.Flags & RI_KEY_E0 != 0 { LLKHF_EXTENDED.0 } else { 0 }),
        time: 0,
        dwExtraInfo: rk.ExtraInformation as usize,
    };
    let msg = if rk.Flags & RI_KEY_BREAK != 0 { WM_KEYUP } else { WM_KEYDOWN };
    handle_key(&kb, msg, Source::Raw);
}

unsafe extern "system" fn raw_wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_INPUT {
        let _ = std::panic::catch_unwind(AssertUnwindSafe(|| on_raw_input(lparam)));
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// A message-only window on this thread that receives keyboard Raw Input
/// from every device, focused or not.
fn create_raw_input_window() -> anyhow::Result<HWND> {
    unsafe {
        let instance = GetModuleHandleW(None).context("GetModuleHandleW")?;
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(raw_wnd_proc),
            hInstance: instance.into(),
            lpszClassName: w!("soundbored_raw_keys"),
            ..Default::default()
        };
        RegisterClassExW(&class);
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("soundbored_raw_keys"),
            w!(""),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(instance.into()),
            None,
        )
        .context("creating the raw input window")?;
        let device = RAWINPUTDEVICE {
            usUsagePage: 0x01, // generic desktop
            usUsage: 0x06,     // keyboard
            dwFlags: RIDEV_INPUTSINK,
            hwndTarget: hwnd,
        };
        if let Err(e) = RegisterRawInputDevices(&[device], size_of::<RAWINPUTDEVICE>() as u32) {
            let _ = DestroyWindow(hwnd);
            return Err(e).context("registering for keyboard raw input");
        }
        Ok(hwnd)
    }
}

unsafe extern "system" fn hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && lparam.0 != 0 {
        let kb = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        let msg = wparam.0 as u32;
        let swallow = std::panic::catch_unwind(AssertUnwindSafe(|| on_hook_event(kb, msg))).unwrap_or(false);
        if swallow {
            return LRESULT(1);
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

fn install_hook() -> anyhow::Result<()> {
    if !USE_LL_HOOK.with(Cell::get) {
        return Ok(());
    }
    let module = unsafe { GetModuleHandleW(None) }.context("GetModuleHandleW")?;
    let hook =
        unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook_proc), Some(module.into()), 0) }.context("installing the keyboard hook")?;
    HOOK.with(|h| {
        if let Some(old) = h.borrow_mut().replace(hook) {
            let _ = unsafe { UnhookWindowsHookEx(old) };
        }
    });
    Ok(())
}

fn uninstall_hook() {
    HOOK.with(|h| {
        if let Some(old) = h.borrow_mut().take() {
            let _ = unsafe { UnhookWindowsHookEx(old) };
        }
    });
}

fn send_mask_key() {
    let key = |flags: KEYBD_EVENT_FLAGS| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(MASK_VK), wScan: 0, dwFlags: flags, time: 0, dwExtraInfo: INJECT_TAG } },
    };
    let inputs = [key(KEYBD_EVENT_FLAGS(0)), key(KEYEVENTF_KEYUP)];
    unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
}

/// Handle to the hook thread. Dropping it shuts the thread down.
pub struct KeyboardHook {
    thread_id: u32,
    tx: Sender<HookCommand>,
    join: Option<JoinHandle<()>>,
}

impl KeyboardHook {
    /// Install the hook on a new thread. `on_action` runs on that thread's
    /// message loop (not inside the hook callback) and must return quickly.
    pub fn start(
        cfg: MachineConfig,
        ptt_key: Option<KeyCode>,
        ptt: Arc<PttShared>,
        on_action: impl FnMut(Action) + Send + 'static,
    ) -> anyhow::Result<KeyboardHook> {
        Self::start_with(cfg, ptt_key, ptt, on_action, true)
    }

    /// Raw Input only, without the low-level hook: for tests of the path
    /// used while soundbored's own window is focused.
    #[doc(hidden)]
    pub fn start_raw_input_only(
        cfg: MachineConfig,
        ptt_key: Option<KeyCode>,
        ptt: Arc<PttShared>,
        on_action: impl FnMut(Action) + Send + 'static,
    ) -> anyhow::Result<KeyboardHook> {
        Self::start_with(cfg, ptt_key, ptt, on_action, false)
    }

    fn start_with(
        cfg: MachineConfig,
        ptt_key: Option<KeyCode>,
        ptt: Arc<PttShared>,
        mut on_action: impl FnMut(Action) + Send + 'static,
        low_level_hook: bool,
    ) -> anyhow::Result<KeyboardHook> {
        let (tx, rx) = crossbeam_channel::unbounded::<HookCommand>();
        let (ready_tx, ready_rx) = crossbeam_channel::bounded::<anyhow::Result<u32>>(1);
        let join = std::thread::Builder::new()
            .name("keyboard-hook".into())
            .spawn(move || {
                // Keep the hook responsive even when a game saturates the CPU;
                // a slow callback makes Windows drop the hook.
                let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL) };
                USE_LL_HOOK.with(|c| c.set(low_level_hook));
                let thread_id = unsafe { GetCurrentThreadId() };
                STATE.with(|s| {
                    *s.borrow_mut() = Some(HookState {
                        machine: HotkeyMachine::new(cfg),
                        thread_id,
                        pending: [None; MAX_PENDING],
                        pending_len: 0,
                        mask_pending: false,
                        last_event: 0,
                        ptt_key,
                        ptt,
                        recent: [(0, false, 0); RECENT],
                        recent_pos: 0,
                    })
                });
                if let Err(e) = install_hook() {
                    let _ = ready_tx.send(Err(e));
                    return;
                }
                let raw_window = match create_raw_input_window() {
                    Ok(h) => Some(h),
                    Err(e) => {
                        tracing::warn!("keys pressed in soundbored's own window won't be seen: {e:#}");
                        None
                    }
                };
                let _ = ready_tx.send(Ok(thread_id));
                run_loop(&rx, &mut on_action);
                uninstall_hook();
                if let Some(h) = raw_window {
                    let _ = unsafe { DestroyWindow(h) };
                }
            })
            .context("spawning hook thread")?;
        let thread_id = ready_rx.recv().context("hook thread exited")??;
        tracing::info!("keyboard hook installed");
        Ok(KeyboardHook { thread_id, tx, join: Some(join) })
    }

    pub fn send(&self, cmd: HookCommand) {
        if self.tx.send(cmd).is_ok() {
            let _ = unsafe { PostThreadMessageW(self.thread_id, WM_COMMAND_READY, WPARAM(0), LPARAM(0)) };
        }
    }
}

impl Drop for KeyboardHook {
    fn drop(&mut self) {
        self.send(HookCommand::Shutdown);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

fn run_loop(rx: &Receiver<HookCommand>, on_action: &mut dyn FnMut(Action)) {
    let housekeeping = unsafe { SetTimer(None, 0, HOUSEKEEPING_MS, None) };
    let mut rounds: u32 = 0;
    let mut tick_timer: usize = 0;
    let mut msg = MSG::default();
    loop {
        let r = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        if r.0 <= 0 {
            break;
        }
        let now = unsafe { GetTickCount64() };
        let mut extra: [Option<Action>; 4] = [None; 4];
        let mut quit = false;
        match msg.message {
            WM_WAKE => {}
            WM_COMMAND_READY => {
                let mut recording_started = false;
                while let Ok(cmd) = rx.try_recv() {
                    let actions = with_state(|st| match cmd {
                        HookCommand::SetConfig(cfg) => st.machine.set_config(cfg),
                        HookCommand::SetPttKey(key) => {
                            st.ptt_key = key;
                            st.ptt.user_holding.store(false, Ordering::Relaxed);
                            Default::default()
                        }
                        HookCommand::StartRecording(mode) => {
                            tracing::info!("hotkey recording started ({mode:?})");
                            STATS.reset();
                            recording_started = true;
                            st.machine.start_recording(now, mode)
                        }
                        HookCommand::CancelRecording => st.machine.cancel_recording(),
                        HookCommand::Shutdown => {
                            quit = true;
                            Default::default()
                        }
                    });
                    if let Some(actions) = actions {
                        with_state(|st| actions.iter().for_each(|a| st.queue(a)));
                    }
                }
                // Recording must not depend on a hook Windows may have dropped
                // (re-installed once per recording, not on every command).
                if recording_started && let Err(e) = install_hook() {
                    tracing::error!("re-installing keyboard hook failed: {e:#}");
                }
            }
            WM_TIMER if msg.wParam.0 == tick_timer && tick_timer != 0 => {
                if let Some(actions) = with_state(|st| st.machine.tick(now)) {
                    for (i, a) in actions.iter().enumerate().take(extra.len()) {
                        extra[i] = Some(a);
                    }
                }
            }
            WM_TIMER if msg.wParam.0 == housekeeping => {
                // After a quiet spell, drop keys whose key-up we missed
                // (focus moved to a protected window, overlays, …).
                with_state(|st| {
                    if now.saturating_sub(st.last_event) >= QUIET_MS && !st.machine.held().is_empty() {
                        st.machine.release_stale(still_down);
                        st.machine.forget_swallowed();
                    }
                });
                rounds += 1;
                if rounds.is_multiple_of(REINSTALL_EVERY)
                    && let Err(e) = install_hook()
                {
                    tracing::error!("re-installing keyboard hook failed: {e:#}");
                }
            }
            _ => unsafe {
                DispatchMessageW(&msg);
            },
        }

        // Drain side effects outside of any borrow.
        let drained = with_state(|st| {
            let mask = std::mem::take(&mut st.mask_pending);
            (st.take_pending(), mask, st.machine.needs_tick())
        });
        let Some(((pending, len), mask, needs_tick)) = drained else {
            break;
        };
        if mask {
            send_mask_key();
        }
        for action in pending[..len].iter().flatten().chain(extra.iter().flatten()) {
            match action {
                Action::Recorded(keys) => {
                    tracing::info!("hotkey recording finished ({} key(s)); {}", keys.len(), STATS.summary())
                }
                Action::RecordCancelled => tracing::info!("hotkey recording cancelled; {}", STATS.summary()),
                Action::RecordTimedOut => tracing::warn!("hotkey recording timed out; {}", STATS.summary()),
                _ => {}
            }
            on_action(*action);
        }
        if needs_tick && tick_timer == 0 {
            tick_timer = unsafe { SetTimer(None, 0, TICK_MS, None) };
        } else if !needs_tick && tick_timer != 0 {
            let _ = unsafe { KillTimer(None, tick_timer) };
            tick_timer = 0;
        }
        if quit {
            unsafe { PostQuitMessage(0) };
        }
    }
    if tick_timer != 0 {
        let _ = unsafe { KillTimer(None, tick_timer) };
    }
    let _ = unsafe { KillTimer(None, housekeeping) };
}

fn with_state<R>(f: impl FnOnce(&mut HookState) -> R) -> Option<R> {
    STATE.with(|cell| cell.try_borrow_mut().ok().and_then(|mut g| g.as_mut().map(f)))
}

#[cfg(test)]
mod tests {
    use super::search_text;

    #[test]
    fn virtual_keys_map_to_search_text() {
        assert_eq!(search_text(0x41), Some('a')); // VK_A
        assert_eq!(search_text(0x5A), Some('z'));
        assert_eq!(search_text(0x37), Some('7'));
        assert_eq!(search_text(0x63), Some('3')); // VK_NUMPAD3
        assert_eq!(search_text(0x20), Some(' '));
        assert_eq!(search_text(0xBD), Some('-'));
        assert_eq!(search_text(0x10), None); // Shift
        assert_eq!(search_text(0x70), None); // F1
    }
}

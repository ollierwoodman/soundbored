//! Small Windows-only helpers. Everything here has a no-op or simple
//! fallback in `platform/mod.rs` for other OSes.

use std::ffi::c_void;

use anyhow::{Context, bail};
use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, ERROR_SUCCESS, GetLastError, HANDLE};
use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_SZ, RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW,
    RegSetValueExW,
};
use windows::Win32::System::Threading::{
    CreateMutexW, GetCurrentProcessId, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyboardLayout, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE,
    MAPVK_VK_TO_CHAR, MAPVK_VSC_TO_VK_EX, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, MOUSEINPUT,
    MapVirtualKeyExW, SendInput, VIRTUAL_KEY,
};
use windows::Win32::UI::Shell::{QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState, ShellExecuteW};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowThreadProcessId, MB_ICONINFORMATION, MB_OK, MessageBoxW, SW_SHOWNORMAL,
};
use windows::core::{HSTRING, w};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::platform::scancode::PhysicalKeyExtScancode;

/// A job object that kills its processes when its last handle closes —
/// i.e. when soundbored exits, however it exits.
static CHILD_JOB: std::sync::OnceLock<Option<isize>> = std::sync::OnceLock::new();

pub fn kill_with_parent(child: &std::process::Child) {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JobObjectExtendedLimitInformation, SetInformationJobObject,
    };
    let job = CHILD_JOB.get_or_init(|| unsafe {
        let job = CreateJobObjectW(None, None).ok()?;
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            &info as *const _ as *const c_void,
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )
        .ok()?;
        // Deliberately never closed: the handle lives until the process ends.
        Some(job.0 as isize)
    });
    if let Some(job) = job {
        let process = HANDLE(child.as_raw_handle());
        if let Err(e) = unsafe { AssignProcessToJobObject(HANDLE(*job as *mut c_void), process) } {
            tracing::debug!("couldn't tie helper process to soundbored's lifetime: {e}");
        }
    }
}

const RUN_KEY: windows::core::PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const RUN_VALUE: windows::core::PCWSTR = w!("soundbored");

pub fn init_dpi_awareness() {
    // Must happen before any window (including the HUD) is created.
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
}

/// True while a game runs in *exclusive* fullscreen (the HUD can't show).
pub fn exclusive_fullscreen_active() -> bool {
    matches!(unsafe { SHQueryUserNotificationState() }, Ok(s) if s == QUNS_RUNNING_D3D_FULL_SCREEN)
}

fn process_elevated(pid: u32) -> bool {
    unsafe {
        // Access denied usually means the target is elevated (or protected).
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return true;
        };
        let mut token = HANDLE::default();
        let elevated = if OpenProcessToken(process, TOKEN_QUERY, &mut token).is_ok() {
            let mut info = TOKEN_ELEVATION::default();
            let mut len = 0u32;
            let ok = GetTokenInformation(
                token,
                TokenElevation,
                Some(&mut info as *mut _ as *mut c_void),
                size_of::<TOKEN_ELEVATION>() as u32,
                &mut len,
            )
            .is_ok();
            let _ = CloseHandle(token);
            ok && info.TokenIsElevated != 0
        } else {
            true
        };
        let _ = CloseHandle(process);
        elevated
    }
}

pub fn self_elevated() -> bool {
    process_elevated(unsafe { GetCurrentProcessId() })
}

/// The focused app runs elevated while we don't, so our hook can't see keys.
pub fn foreground_blocks_hotkeys() -> bool {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_invalid() {
            return false;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 || pid == GetCurrentProcessId() {
            return false;
        }
        process_elevated(pid) && !self_elevated()
    }
}

/// The character this physical key produces in the user's keyboard layout.
pub fn layout_label(key: KeyCode) -> Option<String> {
    let scan = PhysicalKey::Code(key).to_scancode()?;
    unsafe {
        let layout = GetKeyboardLayout(0);
        let vk = MapVirtualKeyExW(scan, MAPVK_VSC_TO_VK_EX, Some(layout));
        if vk == 0 {
            return None;
        }
        let ch = MapVirtualKeyExW(vk, MAPVK_VK_TO_CHAR, Some(layout)) & 0x7FFF;
        char::from_u32(ch).filter(|c| !c.is_control() && !c.is_whitespace()).map(|c| c.to_uppercase().collect())
    }
}

pub struct InstanceGuard(HANDLE);

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// `None` if another instance already holds the lock named `key`.
pub fn acquire_single_instance(key: &str) -> Option<InstanceGuard> {
    let name = HSTRING::from(format!(r"Local\soundbored.{key}"));
    unsafe {
        let handle = CreateMutexW(None, true, &name).ok()?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = CloseHandle(handle);
            return None;
        }
        Some(InstanceGuard(handle))
    }
}

fn activation_event(key: &str) -> HSTRING {
    HSTRING::from(format!(r"Local\soundbored.{key}.show"))
}

/// Ask the running instance with this `key` to show its window. Returns
/// false if nothing is listening (an older version is running).
pub fn signal_activation(key: &str) -> bool {
    use windows::Win32::System::Threading::{EVENT_MODIFY_STATE, OpenEventW, SetEvent};
    unsafe {
        let Ok(event) = OpenEventW(EVENT_MODIFY_STATE, false, &activation_event(key)) else { return false };
        let ok = SetEvent(event).is_ok();
        let _ = CloseHandle(event);
        ok
    }
}

/// Run `on_activate` (on a background thread) whenever another launch
/// calls [`signal_activation`] with the same `key`.
pub fn watch_activation(key: &str, on_activate: impl Fn() + Send + 'static) {
    use windows::Win32::System::Threading::{CreateEventW, INFINITE, WaitForSingleObject};
    let Ok(event) = (unsafe { CreateEventW(None, false, false, &activation_event(key)) }) else { return };
    // HANDLE isn't Send; the raw value is fine to move (it lives for the process).
    let raw = event.0 as isize;
    let _ = std::thread::Builder::new().name("activation".into()).spawn(move || {
        let event = HANDLE(raw as *mut c_void);
        loop {
            let r = unsafe { WaitForSingleObject(event, INFINITE) };
            if r.0 != 0 {
                break; // WAIT_OBJECT_0 is 0; anything else means the handle is gone
            }
            on_activate();
        }
    });
}

fn open_run_key(access: windows::Win32::System::Registry::REG_SAM_FLAGS) -> anyhow::Result<HKEY> {
    let mut key = HKEY::default();
    let err = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, RUN_KEY, Some(0), access, &mut key) };
    if err != ERROR_SUCCESS {
        bail!("opening the Run registry key failed ({})", err.0);
    }
    Ok(key)
}

pub fn set_autostart(enabled: bool) -> anyhow::Result<()> {
    let key = open_run_key(KEY_SET_VALUE)?;
    let result = if enabled {
        let exe = std::env::current_exe().context("locating soundbored.exe")?;
        let command = format!("\"{}\" --minimized", exe.display());
        let mut bytes: Vec<u8> = command.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        bytes.shrink_to_fit();
        unsafe { RegSetValueExW(key, RUN_VALUE, Some(0), REG_SZ, Some(&bytes)) }
    } else {
        let e = unsafe { RegDeleteValueW(key, RUN_VALUE) };
        if e.0 == 2 { ERROR_SUCCESS } else { e } // ERROR_FILE_NOT_FOUND is fine
    };
    unsafe {
        let _ = RegCloseKey(key);
    }
    if result != ERROR_SUCCESS {
        bail!("updating the Run registry value failed ({})", result.0);
    }
    Ok(())
}

/// The command registered to start with Windows, if any.
pub fn autostart_command() -> Option<String> {
    let key = open_run_key(KEY_QUERY_VALUE).ok()?;
    let mut size = 0u32;
    let mut out = None;
    unsafe {
        if RegQueryValueExW(key, RUN_VALUE, None, None, None, Some(&mut size)) == ERROR_SUCCESS && size > 0 {
            let mut buf = vec![0u8; size as usize];
            if RegQueryValueExW(key, RUN_VALUE, None, None, Some(buf.as_mut_ptr()), Some(&mut size)) == ERROR_SUCCESS {
                let wide: Vec<u16> = buf.as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes(*b)).take_while(|&c| c != 0).collect();
                out = Some(String::from_utf16_lossy(&wide));
            }
        }
        let _ = RegCloseKey(key);
    }
    out
}

pub fn autostart_enabled() -> bool {
    let Ok(key) = open_run_key(KEY_QUERY_VALUE) else {
        return false;
    };
    let found = unsafe { RegQueryValueExW(key, RUN_VALUE, None, None, None, None) } == ERROR_SUCCESS;
    unsafe {
        let _ = RegCloseKey(key);
    }
    found
}

/// Relaunch elevated ("Run as administrator"). The caller should exit.
pub fn relaunch_as_admin() -> anyhow::Result<()> {
    let exe = std::env::current_exe().context("locating soundbored.exe")?;
    let result = unsafe { ShellExecuteW(None, w!("runas"), &HSTRING::from(exe.as_os_str()), w!("--relaunch"), None, SW_SHOWNORMAL) };
    if result.0 as isize <= 32 {
        bail!("Windows refused to start soundbored as administrator");
    }
    Ok(())
}

/// Press or release the push-to-talk button. Keys are sent as scancodes
/// (what games read); everything is tagged so our own hook ignores it.
pub fn inject_ptt(action: crate::ptt::PttAction, tag: usize) {
    use crate::ptt::{PttAction, PttButton};
    let (button, down) = match action {
        PttAction::Press(b) => (b, true),
        PttAction::Release(b) => (b, false),
    };
    let input = match button {
        PttButton::Key(code) => {
            let Some(scan) = PhysicalKey::Code(code).to_scancode() else {
                return;
            };
            let mut flags = KEYEVENTF_SCANCODE;
            if scan & 0xFF00 == 0xE000 {
                flags |= KEYEVENTF_EXTENDEDKEY;
            }
            if !down {
                flags |= KEYEVENTF_KEYUP;
            }
            INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT { wVk: VIRTUAL_KEY(0), wScan: (scan & 0xFF) as u16, dwFlags: flags, time: 0, dwExtraInfo: tag },
                },
            }
        }
        mouse => {
            let (flags, data) = match (mouse, down) {
                (PttButton::MouseMiddle, true) => (MOUSEEVENTF_MIDDLEDOWN, 0),
                (PttButton::MouseMiddle, false) => (MOUSEEVENTF_MIDDLEUP, 0),
                (PttButton::Mouse4, true) => (MOUSEEVENTF_XDOWN, 1), // XBUTTON1
                (PttButton::Mouse4, false) => (MOUSEEVENTF_XUP, 1),
                (_, true) => (MOUSEEVENTF_XDOWN, 2), // XBUTTON2
                (_, false) => (MOUSEEVENTF_XUP, 2),
            };
            INPUT {
                r#type: INPUT_MOUSE,
                Anonymous: INPUT_0 { mi: MOUSEINPUT { dx: 0, dy: 0, mouseData: data, dwFlags: flags, time: 0, dwExtraInfo: tag } },
            }
        }
    };
    let sent = unsafe { SendInput(&[input], size_of::<INPUT>() as i32) };
    if sent == 0 {
        tracing::warn!("push-to-talk input was blocked (the game may be running as administrator)");
    }
}

pub fn message_box(title: &str, text: &str) {
    unsafe {
        MessageBoxW(None, &HSTRING::from(text), &HSTRING::from(title), MB_OK | MB_ICONINFORMATION);
    }
}

/// Is a Windows contrast theme on?
pub fn high_contrast_on() -> bool {
    use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
    use windows::Win32::UI::WindowsAndMessaging::{SPI_GETHIGHCONTRAST, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW};
    let mut hc = HIGHCONTRASTW { cbSize: size_of::<HIGHCONTRASTW>() as u32, ..Default::default() };
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            hc.cbSize,
            Some(&mut hc as *mut _ as *mut c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    ok.is_ok() && hc.dwFlags.contains(HCF_HIGHCONTRASTON)
}

/// Is Windows' "Animation effects" setting on?
pub fn animations_enabled() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW};
    let mut on = windows::core::BOOL(1);
    let ok = unsafe {
        SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some(&mut on as *mut _ as *mut c_void), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0))
    };
    ok.is_err() || on.as_bool()
}

/// Work areas of every monitor, in physical pixels: (left, top, right, bottom).
pub fn monitor_work_areas() -> Vec<(i32, i32, i32, i32)> {
    use windows::Win32::Foundation::{LPARAM, RECT};
    use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO};
    unsafe extern "system" fn each(monitor: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> windows::core::BOOL {
        let out = unsafe { &mut *(data.0 as *mut Vec<(i32, i32, i32, i32)>) };
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        if unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
            let r = info.rcWork;
            out.push((r.left, r.top, r.right, r.bottom));
        }
        windows::core::BOOL(1)
    }
    let mut out: Vec<(i32, i32, i32, i32)> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(each), LPARAM(&mut out as *mut _ as isize));
    }
    out
}

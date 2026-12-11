//! Per-app audio capture (Windows process loopback) and the list of apps
//! currently playing sound. Each capture runs on its own thread and sends
//! mono 48 kHz chunks over a channel.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;

use crossbeam_channel::Receiver;

/// An app with an active audio session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioApp {
    pub pid: u32,
    /// Lowercase exe name ("discord.exe").
    pub exe: String,
}

/// Capturing one app's audio (its whole process tree).
pub struct Capture {
    pub rx: Receiver<Vec<i16>>,
    stop: Arc<AtomicBool>,
    failed: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl Capture {
    /// True once the capture thread gave up (e.g. the app exited).
    pub fn failed(&self) -> bool {
        self.failed.load(Ordering::Relaxed)
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

#[cfg(windows)]
pub use win::{audio_apps, start_capture};

#[cfg(not(windows))]
pub fn audio_apps() -> anyhow::Result<Vec<AudioApp>> {
    Ok(vec![])
}

#[cfg(not(windows))]
pub fn start_capture(_pid: u32) -> anyhow::Result<Capture> {
    anyhow::bail!("per-app capture isn't supported on this OS yet")
}

#[cfg(windows)]
mod win {
    use std::collections::VecDeque;
    use std::time::Duration;

    use anyhow::Context;
    use wasapi::{AudioClient, DeviceEnumerator, Direction, SampleType, SessionState, StreamMode, WaveFormat};
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    };
    use windows::core::PWSTR;

    use super::*;

    /// Lowercase exe file name of a process, if we may query it.
    fn process_exe(pid: u32) -> Option<String> {
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
            let mut buf = [0u16; 1024];
            let mut len = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len);
            let _ = CloseHandle(handle);
            ok.ok()?;
            let path = String::from_utf16_lossy(&buf[..len as usize]);
            path.rsplit(['\\', '/']).next().map(str::to_ascii_lowercase)
        }
    }

    /// Apps with an *active* audio session on any output device, except
    /// soundbored itself and system sounds. One entry per process.
    pub fn audio_apps() -> anyhow::Result<Vec<AudioApp>> {
        let _ = wasapi::initialize_mta();
        let me = std::process::id();
        let enumerator = DeviceEnumerator::new().context("listing audio devices")?;
        let mut apps: Vec<AudioApp> = vec![];
        for device in &enumerator.get_device_collection(Direction::Render)? {
            let Ok(device) = device else { continue };
            let Ok(manager) = device.get_iaudiosessionmanager() else { continue };
            let Ok(sessions) = manager.get_audiosessionenumerator() else { continue };
            for control in &sessions {
                let Ok(control) = control else { continue };
                if control.get_state().ok() != Some(SessionState::Active) {
                    continue;
                }
                let Ok(pid) = control.get_process_id() else { continue };
                if pid == 0 || pid == me || apps.iter().any(|a| a.pid == pid) {
                    continue;
                }
                if let Some(exe) = process_exe(pid) {
                    apps.push(AudioApp { pid, exe });
                }
            }
        }
        Ok(apps)
    }

    /// Start capturing `pid`'s process tree as mono 16-bit 48 kHz.
    pub fn start_capture(pid: u32) -> anyhow::Result<Capture> {
        let (tx, rx) = crossbeam_channel::bounded::<Vec<i16>>(400);
        let (ready_tx, ready_rx) = crossbeam_channel::bounded::<anyhow::Result<()>>(1);
        let stop = Arc::new(AtomicBool::new(false));
        let failed = Arc::new(AtomicBool::new(false));
        let (stop2, failed2) = (Arc::clone(&stop), Arc::clone(&failed));
        let join = std::thread::Builder::new()
            .name(format!("capture-{pid}"))
            .spawn(move || {
                let _ = wasapi::initialize_mta();
                let setup = || -> anyhow::Result<_> {
                    let format = WaveFormat::new(16, 16, SampleType::Int, 48_000, 2, None);
                    let mut client = AudioClient::new_application_loopback_client(pid, true).context("opening the app's audio")?;
                    client.initialize_client(
                        &format,
                        Direction::Capture,
                        StreamMode::EventsShared { autoconvert: true, buffer_duration_hns: 0 },
                        None,
                    )?;
                    let event = client.set_get_eventhandle()?;
                    let capture = client.get_audiocaptureclient()?;
                    client.start_stream()?;
                    Ok((client, event, capture))
                };
                let (client, event, capture) = match setup() {
                    Ok(v) => {
                        let _ = ready_tx.send(Ok(()));
                        v
                    }
                    Err(e) => {
                        failed2.store(true, Ordering::Relaxed);
                        let _ = ready_tx.send(Err(e));
                        return;
                    }
                };
                let mut bytes: VecDeque<u8> = VecDeque::new();
                while !stop2.load(Ordering::Relaxed) {
                    // Silence may mean no events at all; time out to check `stop`.
                    let _ = event.wait_for_event(200);
                    loop {
                        match capture.get_next_packet_size() {
                            Ok(Some(n)) if n > 0 => {
                                if capture.read_from_device_to_deque(&mut bytes).is_err() {
                                    failed2.store(true, Ordering::Relaxed);
                                    break;
                                }
                            }
                            Ok(_) => break,
                            Err(_) => {
                                failed2.store(true, Ordering::Relaxed);
                                break;
                            }
                        }
                    }
                    if failed2.load(Ordering::Relaxed) {
                        break;
                    }
                    // 4 bytes per stereo frame → one mono sample.
                    let frames = bytes.len() / 4;
                    if frames > 0 {
                        let raw: Vec<u8> = bytes.drain(..frames * 4).collect();
                        let mono: Vec<i16> = raw
                            .as_chunks::<4>()
                            .0
                            .iter()
                            .map(|f| {
                                let l = i16::from_le_bytes([f[0], f[1]]) as i32;
                                let r = i16::from_le_bytes([f[2], f[3]]) as i32;
                                ((l + r) / 2) as i16
                            })
                            .collect();
                        // If the listener falls behind, drop audio rather than block.
                        let _ = tx.try_send(mono);
                    }
                }
                let _ = client.stop_stream();
            })
            .context("spawning a capture thread")?;
        match ready_rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(())) => Ok(Capture { rx, stop, failed, join: Some(join) }),
            Ok(Err(e)) => {
                let _ = join.join();
                Err(e)
            }
            Err(_) => {
                stop.store(true, Ordering::Relaxed);
                anyhow::bail!("the app's audio didn't open in time")
            }
        }
    }
}

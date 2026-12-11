//! The audio engine: owns the cpal streams and routes audio.
//!
//! ```text
//! mic ─► [input cb] ─► rtrb ring ─► [CABLE cb: mic + clips + limiter] ─► "CABLE Input"
//!                                   [monitor cb: clips only]          ─► headphones
//! ```
//! The control thread (re)opens streams, forwards play commands to the
//! output callbacks through lock-free queues, and drops finished clip
//! buffers off the real-time threads.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{BufferSize, Device, ErrorKind, FromSample, SampleFormat, SizedSample, Stream, StreamConfig};
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};
use rtrb::{Consumer, Producer, RingBuffer};

use super::devices;
use super::mixer::{ClipPcm, MixCommand, Mixer, SAMPLE_RATE, apply_limiter, peak};
use super::passthrough::{DriftControl, Frame, LinearResampler};
use crate::config::AudioConfig;
use crate::ptt::{PttAction, PttConfig, PttController, PttShared};

/// Mic ring capacity (frames): 500 ms.
const MIC_RING_FRAMES: usize = SAMPLE_RATE as usize / 2;
/// Passthrough latency target and tolerance (frames).
const DRIFT_TARGET: usize = SAMPLE_RATE as usize / 50; // 20 ms
const DRIFT_TOLERANCE: usize = SAMPLE_RATE as usize / 200; // 5 ms
const RETRY_EVERY: Duration = Duration::from_secs(3);
const MIX_QUEUE: usize = 64;

/// Performs push-to-talk input (platform-specific; a no-op where unsupported).
pub type PttInjector = Arc<dyn Fn(PttAction) + Send + Sync>;

/// Lock-free f32 for gains and meters.
#[derive(Default)]
pub struct AtomicF32(AtomicU32);

impl AtomicF32 {
    pub fn new(v: f32) -> Self {
        Self(AtomicU32::new(v.to_bits()))
    }
    pub fn get(&self) -> f32 {
        f32::from_bits(self.0.load(Ordering::Relaxed))
    }
    pub fn set(&self, v: f32) {
        self.0.store(v.to_bits(), Ordering::Relaxed);
    }
    /// Read and reset to zero (peak meters).
    pub fn take(&self) -> f32 {
        f32::from_bits(self.0.swap(0, Ordering::Relaxed))
    }
}

#[derive(Default)]
pub struct Gains {
    pub mic: AtomicF32,
    pub clips_to_cable: AtomicF32,
    pub clips_to_monitor: AtomicF32,
    pub passthrough: AtomicBool,
}

impl Gains {
    fn apply(&self, cfg: &AudioConfig) {
        self.mic.set(cfg.mic_gain);
        self.clips_to_cable.set(cfg.clips_to_mic_gain);
        self.clips_to_monitor.set(cfg.clips_to_monitor_gain);
        self.passthrough.store(cfg.passthrough, Ordering::Relaxed);
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StreamStatus {
    pub device: Option<String>,
    pub running: bool,
    pub error: Option<String>,
}

/// Read by the UI.
#[derive(Default)]
pub struct EngineStatus {
    pub mic: Mutex<StreamStatus>,
    pub cable: Mutex<StreamStatus>,
    pub monitor: Mutex<StreamStatus>,
    pub mic_level: AtomicF32,
    pub cable_level: AtomicF32,
    pub monitor_level: AtomicF32,
}

impl EngineStatus {
    pub fn snapshot(&self) -> (StreamStatus, StreamStatus, StreamStatus) {
        let get = |m: &Mutex<StreamStatus>| m.lock().map(|s| s.clone()).unwrap_or_default();
        (get(&self.mic), get(&self.cable), get(&self.monitor))
    }
}

pub enum EngineCommand {
    Configure(AudioConfig),
    /// Play into voice chat and the monitor.
    Play {
        pcm: Arc<ClipPcm>,
        gain: f32,
        exclusive: bool,
    },
    /// Play on the monitor only (previews, HUD cue).
    Preview {
        pcm: Arc<ClipPcm>,
        gain: f32,
    },
    StopAll,
    SetPushToTalk(PttConfig),
    Shutdown,
}

/// Handle to the engine thread.
pub struct AudioEngine {
    tx: Sender<EngineCommand>,
    pub status: Arc<EngineStatus>,
    join: Option<JoinHandle<()>>,
}

impl AudioEngine {
    pub fn start(cfg: AudioConfig, ptt: PttConfig, ptt_shared: Arc<PttShared>, inject: PttInjector) -> AudioEngine {
        let (tx, rx) = crossbeam_channel::unbounded();
        let status = Arc::new(EngineStatus::default());
        let thread_status = Arc::clone(&status);
        let join = std::thread::Builder::new()
            .name("audio-engine".into())
            .spawn(move || Engine::new(cfg, thread_status, ptt, ptt_shared, inject).run(&rx))
            .expect("spawning audio thread");
        AudioEngine { tx, status, join: Some(join) }
    }

    /// A handle with no audio thread and no devices: commands go nowhere.
    /// Used by UI tests, so they never touch the user's microphone or cable.
    pub fn detached() -> AudioEngine {
        let (tx, _rx) = crossbeam_channel::unbounded();
        AudioEngine { tx, status: Arc::new(EngineStatus::default()), join: None }
    }

    pub fn sender(&self) -> Sender<EngineCommand> {
        self.tx.clone()
    }

    pub fn send(&self, cmd: EngineCommand) {
        let _ = self.tx.send(cmd);
    }
}

impl Drop for AudioEngine {
    fn drop(&mut self) {
        let _ = self.tx.send(EngineCommand::Shutdown);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

struct OutputChain {
    _stream: Stream,
    commands: Producer<MixCommand>,
    garbage: Consumer<Arc<ClipPcm>>,
    failed: Arc<AtomicBool>,
    /// Voices playing as of the last callback.
    active: Arc<AtomicUsize>,
}

impl OutputChain {
    /// Something is playing, or queued for the callback to pick up.
    fn busy(&self) -> bool {
        self.active.load(Ordering::Relaxed) > 0 || self.commands.slots() < MIX_QUEUE
    }

    fn send(&mut self, cmd: MixCommand) {
        if self.commands.push(cmd).is_err() {
            tracing::warn!("mixer command queue full; dropping command");
        }
    }

    fn collect_garbage(&mut self) {
        while self.garbage.pop().is_ok() {}
    }
}

struct Engine {
    cfg: AudioConfig,
    gains: Arc<Gains>,
    status: Arc<EngineStatus>,
    /// The voice chain: mic input feeding the CABLE output.
    mic: Option<(Stream, Arc<AtomicBool>)>,
    cable: Option<OutputChain>,
    monitor: Option<OutputChain>,
    retry_at: Option<Instant>,
    ptt: PttController,
    ptt_shared: Arc<PttShared>,
    inject: PttInjector,
    /// Clips waiting for the push-to-talk lead time: (start at, pcm, gain, exclusive).
    pending: VecDeque<(Instant, Arc<ClipPcm>, f32, bool)>,
    epoch: Instant,
}

impl Engine {
    fn new(cfg: AudioConfig, status: Arc<EngineStatus>, ptt: PttConfig, ptt_shared: Arc<PttShared>, inject: PttInjector) -> Engine {
        let gains = Arc::new(Gains::default());
        gains.apply(&cfg);
        Engine {
            cfg,
            gains,
            status,
            mic: None,
            cable: None,
            monitor: None,
            retry_at: None,
            ptt: PttController::new(ptt),
            ptt_shared,
            inject,
            pending: VecDeque::new(),
            epoch: Instant::now(),
        }
    }

    fn now_ms(&self) -> u64 {
        self.epoch.elapsed().as_millis() as u64
    }

    fn apply_ptt(&self, action: PttAction) {
        match action {
            PttAction::Press(_) => {
                self.ptt_shared.app_holding.store(true, Ordering::Relaxed);
                (self.inject)(action);
            }
            PttAction::Release(_) => {
                self.ptt_shared.app_holding.store(false, Ordering::Relaxed);
                // If the user is physically holding the key, leave it down;
                // their own key-up will release it.
                if !self.ptt_shared.user_holding.load(Ordering::Relaxed) {
                    (self.inject)(action);
                }
            }
        }
    }

    fn start_clip(&mut self, pcm: Arc<ClipPcm>, gain: f32, exclusive: bool) {
        for chain in [&mut self.cable, &mut self.monitor].into_iter().flatten() {
            chain.send(MixCommand::Play { pcm: Arc::clone(&pcm), gain, exclusive });
        }
    }

    /// A voice-chat clip was requested: press PTT first if configured.
    fn play(&mut self, pcm: Arc<ClipPcm>, gain: f32, exclusive: bool) {
        let (action, lead_ms) = self.ptt.on_play(self.now_ms());
        if let Some(a) = action {
            self.apply_ptt(a);
        }
        let mut start = Instant::now() + Duration::from_millis(lead_ms);
        // Keep order behind clips still waiting for the lead time.
        if let Some((last, ..)) = self.pending.back() {
            start = start.max(*last);
        }
        if start <= Instant::now() {
            self.start_clip(pcm, gain, exclusive);
        } else {
            self.pending.push_back((start, pcm, gain, exclusive));
        }
    }

    fn voice_busy(&self) -> bool {
        // The cable carries voice chat; without it, fall back to the monitor.
        match (&self.cable, &self.monitor) {
            (Some(c), _) => c.busy(),
            (None, Some(m)) => m.busy(),
            (None, None) => false,
        }
    }

    /// Start due clips and release push-to-talk once everything has finished.
    fn service_ptt(&mut self) {
        let now = Instant::now();
        while self.pending.front().is_some_and(|(t, ..)| *t <= now) {
            let (_, pcm, gain, exclusive) = self.pending.pop_front().unwrap();
            self.start_clip(pcm, gain, exclusive);
        }
        let active = !self.pending.is_empty() || self.voice_busy();
        if let Some(a) = self.ptt.tick(self.now_ms(), active) {
            self.apply_ptt(a);
        }
    }

    fn wait_time(&self) -> Duration {
        let mut wait = Duration::from_millis(100);
        if self.ptt.is_held() {
            wait = Duration::from_millis(15);
        }
        if let Some((t, ..)) = self.pending.front() {
            wait = wait.min(t.saturating_duration_since(Instant::now()));
        }
        wait
    }

    fn run(mut self, rx: &Receiver<EngineCommand>) {
        self.open_all();
        loop {
            match rx.recv_timeout(self.wait_time()) {
                Ok(EngineCommand::Configure(cfg)) => {
                    let devices_changed = cfg.mic_device != self.cfg.mic_device
                        || cfg.cable_device != self.cfg.cable_device
                        || cfg.monitor_device != self.cfg.monitor_device;
                    self.gains.apply(&cfg);
                    self.cfg = cfg;
                    if devices_changed {
                        self.open_all();
                    }
                }
                Ok(EngineCommand::Play { pcm, gain, exclusive }) => self.play(pcm, gain, exclusive),
                Ok(EngineCommand::Preview { pcm, gain }) => {
                    if let Some(chain) = &mut self.monitor {
                        chain.send(MixCommand::Play { pcm, gain, exclusive: false });
                    }
                }
                Ok(EngineCommand::StopAll) => {
                    self.pending.clear();
                    for chain in [&mut self.cable, &mut self.monitor].into_iter().flatten() {
                        chain.send(MixCommand::StopAll);
                    }
                }
                Ok(EngineCommand::SetPushToTalk(cfg)) => {
                    if let Some(a) = self.ptt.set_config(cfg) {
                        self.apply_ptt(a);
                    }
                }
                Ok(EngineCommand::Shutdown) | Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => {}
            }
            self.service_ptt();
            for chain in [&mut self.cable, &mut self.monitor].into_iter().flatten() {
                chain.collect_garbage();
            }
            self.check_health();
        }
        if let Some(a) = self.ptt.release_now() {
            self.apply_ptt(a);
        }
        tracing::info!("audio engine stopped");
    }

    /// Reopen anything that failed, at most every few seconds.
    fn check_health(&mut self) {
        let voice_failed = self.mic.as_ref().is_some_and(|(_, f)| f.load(Ordering::Relaxed))
            || self.cable.as_ref().is_some_and(|c| c.failed.load(Ordering::Relaxed));
        let monitor_failed = self.monitor.as_ref().is_some_and(|c| c.failed.load(Ordering::Relaxed));
        let missing = self.cable.is_none() || self.monitor.is_none() || self.mic.is_none();
        if !(voice_failed || monitor_failed || missing) {
            return;
        }
        let now = Instant::now();
        if self.retry_at.is_some_and(|t| now < t) {
            return;
        }
        self.retry_at = Some(now + RETRY_EVERY);
        if voice_failed || self.cable.is_none() || self.mic.is_none() {
            self.open_voice_chain(false);
        }
        if monitor_failed || self.monitor.is_none() {
            self.open_monitor(false);
        }
    }

    fn open_all(&mut self) {
        self.open_voice_chain(true);
        self.open_monitor(true);
        self.retry_at = Some(Instant::now() + RETRY_EVERY);
    }

    fn open_monitor(&mut self, log_missing: bool) {
        self.monitor = None;
        let host = cpal::default_host();
        let result = match devices::resolve_monitor(&host, self.cfg.monitor_device.as_deref()) {
            Some(device) => build_output(&device, false, &self.gains, None, &self.status).map(|c| (c, device.to_string())),
            None => Err(anyhow::anyhow!("no headphone/speaker output found")),
        };
        set_status(&self.status.monitor, &result, log_missing);
        self.monitor = result.ok().map(|(c, _)| c);
    }

    fn open_voice_chain(&mut self, log_missing: bool) {
        self.mic = None;
        self.cable = None;
        let host = cpal::default_host();
        let Some(cable_device) = devices::resolve_cable(&host, self.cfg.cable_device.as_deref()) else {
            set_status::<()>(&self.status.cable, &Err(anyhow::anyhow!("VB-Audio Virtual Cable not found")), log_missing);
            set_status::<()>(&self.status.mic, &Err(anyhow::anyhow!("waiting for the virtual cable")), false);
            return;
        };
        let (producer, consumer) = RingBuffer::<Frame>::new(MIC_RING_FRAMES);
        let mic_result = match devices::resolve_input(&host, self.cfg.mic_device.as_deref()) {
            Some(device) => build_input(&device, producer, &self.status).map(|s| (s, device.to_string())),
            None => Err(anyhow::anyhow!("no microphone found")),
        };
        set_status(&self.status.mic, &mic_result, log_missing);
        let consumer = mic_result.is_ok().then_some(consumer);
        let cable_result = build_output(&cable_device, true, &self.gains, consumer, &self.status).map(|c| (c, cable_device.to_string()));
        set_status(&self.status.cable, &cable_result, log_missing);
        self.mic = mic_result.ok().map(|(s, _)| s);
        self.cable = cable_result.ok().map(|(c, _)| c);
    }
}

fn set_status<T>(slot: &Mutex<StreamStatus>, result: &anyhow::Result<(T, String)>, log: bool) {
    let status = match result {
        Ok((_, name)) => StreamStatus { device: Some(name.clone()), running: true, error: None },
        Err(e) => {
            if log {
                tracing::warn!("audio: {e:#}");
            }
            StreamStatus { device: None, running: false, error: Some(format!("{e:#}")) }
        }
    };
    if let Ok(mut s) = slot.lock() {
        *s = status;
    }
}

fn error_callback(failed: Arc<AtomicBool>, what: &'static str) -> impl FnMut(cpal::Error) + Send + 'static {
    let mut last_glitch_log: Option<Instant> = None;
    move |e: cpal::Error| match e.kind() {
        // Still running: re-routed default device, a glitch, or no RT priority.
        ErrorKind::DeviceChanged | ErrorKind::RealtimeDenied => {}
        ErrorKind::Xrun => {
            if last_glitch_log.is_none_or(|t| t.elapsed() > Duration::from_secs(60)) {
                last_glitch_log = Some(Instant::now());
                tracing::debug!("{what} stream glitch: {e}");
            }
        }
        _ => {
            tracing::warn!("{what} stream error: {e}");
            failed.store(true, Ordering::Relaxed);
        }
    }
}

/// An output at 48 kHz stereo f32 (WASAPI converts to the device format).
/// `is_cable` streams also mix in the mic from `mic`.
fn build_output(
    device: &Device,
    is_cable: bool,
    gains: &Arc<Gains>,
    mut mic: Option<Consumer<Frame>>,
    status: &Arc<EngineStatus>,
) -> anyhow::Result<OutputChain> {
    let config = StreamConfig { channels: 2, sample_rate: SAMPLE_RATE, buffer_size: BufferSize::Default };
    let (commands, mut command_rx) = RingBuffer::<MixCommand>::new(MIX_QUEUE);
    let active = Arc::new(AtomicUsize::new(0));
    let active_cb = Arc::clone(&active);
    let (mut garbage_tx, garbage) = RingBuffer::<Arc<ClipPcm>>::new(64);
    let failed = Arc::new(AtomicBool::new(false));
    let gains = Arc::clone(gains);
    let status = Arc::clone(status);
    let mut mixer = Mixer::new();
    let mut drift = DriftControl::new(DRIFT_TARGET, DRIFT_TOLERANCE);
    let channels = config.channels as usize;

    let data = move |out: &mut [f32], _: &cpal::OutputCallbackInfo| {
        let mut retire = |pcm: Arc<ClipPcm>| {
            let _ = garbage_tx.push(pcm);
        };
        while let Ok(cmd) = command_rx.pop() {
            mixer.apply(cmd, &mut retire);
        }
        out.fill(0.0);
        if let Some(mic) = mic.as_mut() {
            if gains.passthrough.load(Ordering::Relaxed) {
                let g = gains.mic.get();
                let frames = out.len() / channels;
                let available = mic.slots();
                let mut i = 0usize;
                drift.read(available, frames, &mut || mic.pop().ok(), &mut |(l, r)| {
                    out[i * channels] = l * g;
                    out[i * channels + 1] = r * g;
                    i += 1;
                });
            } else {
                while mic.pop().is_ok() {}
                drift.reset();
            }
        }
        let master = if is_cable { gains.clips_to_cable.get() } else { gains.clips_to_monitor.get() };
        mixer.render_add(out, channels, master, &mut retire);
        active_cb.store(mixer.active_voices(), Ordering::Relaxed);
        apply_limiter(out);
        let level = if is_cable { &status.cable_level } else { &status.monitor_level };
        level.set(level.get().max(peak(out)));
    };
    let what = if is_cable { "cable" } else { "monitor" };
    let stream = device
        .build_output_stream::<f32, _, _>(config, data, error_callback(Arc::clone(&failed), what), None)
        .with_context(|| format!("opening {device}"))?;
    stream.play().with_context(|| format!("starting {device}"))?;
    Ok(OutputChain { _stream: stream, commands, garbage, failed, active })
}

fn build_input(device: &Device, producer: Producer<Frame>, status: &Arc<EngineStatus>) -> anyhow::Result<(Stream, Arc<AtomicBool>)> {
    let supported = device.default_input_config().with_context(|| format!("querying {device}"))?;
    let failed = Arc::new(AtomicBool::new(false));
    let stream = match supported.sample_format() {
        SampleFormat::F32 => input_stream::<f32>(device, &supported.config(), producer, status, &failed),
        SampleFormat::I16 => input_stream::<i16>(device, &supported.config(), producer, status, &failed),
        SampleFormat::I32 => input_stream::<i32>(device, &supported.config(), producer, status, &failed),
        SampleFormat::U8 => input_stream::<u8>(device, &supported.config(), producer, status, &failed),
        other => bail!("unsupported microphone sample format {other:?}"),
    }?;
    stream.play().with_context(|| format!("starting {device}"))?;
    Ok((stream, failed))
}

fn input_stream<T>(
    device: &Device,
    config: &StreamConfig,
    mut producer: Producer<Frame>,
    status: &Arc<EngineStatus>,
    failed: &Arc<AtomicBool>,
) -> anyhow::Result<Stream>
where
    T: SizedSample + Send + 'static,
    f32: FromSample<T>,
{
    let channels = config.channels as usize;
    let mut resampler = LinearResampler::new(config.sample_rate, SAMPLE_RATE);
    let identity = resampler.is_identity();
    let status = Arc::clone(status);
    let data = move |input: &[T], _: &cpal::InputCallbackInfo| {
        let mut level = 0f32;
        let mut push = |f: Frame| {
            let _ = producer.push(f); // full: drop (output stalled)
        };
        let mut handle = |l: f32, r: f32| {
            level = level.max(l.abs()).max(r.abs());
            if identity {
                push((l, r));
            } else {
                resampler.push((l, r), &mut push);
            }
        };
        if channels == 1 {
            for &s in input {
                let v = s.to_sample::<f32>();
                handle(v, v);
            }
        } else if channels > 1 {
            for frame in input.chunks_exact(channels) {
                handle(frame[0].to_sample::<f32>(), frame[1].to_sample::<f32>());
            }
        }
        status.mic_level.set(status.mic_level.get().max(level));
    };
    device
        .build_input_stream::<T, _, _>(*config, data, error_callback(Arc::clone(failed), "microphone"), None)
        .with_context(|| format!("opening {device}"))
}

/// A short two-note chime, played on the monitor when the HUD can't be shown.
pub fn cue_tone() -> ClipPcm {
    let rate = SAMPLE_RATE as f32;
    let note = |freq: f32, secs: f32| {
        let n = (rate * secs) as usize;
        (0..n).map(move |i| {
            let t = i as f32 / rate;
            let env = (1.0 - i as f32 / n as f32).powi(2) * (i as f32 / (rate * 0.004)).min(1.0);
            (t * freq * std::f32::consts::TAU).sin() * 0.35 * env
        })
    };
    let samples: Vec<f32> = note(880.0, 0.07).chain(note(1320.0, 0.09)).flat_map(|v| [v, v]).collect();
    ClipPcm::from_interleaved_stereo(samples)
}

/// Explain why the engine can't run at all (no host), for the UI.
pub fn host_available() -> bool {
    cpal::default_host().output_devices().is_ok()
}

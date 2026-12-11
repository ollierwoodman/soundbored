//! End-to-end checks for player clips. Ignored by default because they
//! download whisper.cpp, a speech model and DeepFilterNet (into the normal
//! soundbored data folder, or `SOUNDBORED_HOME`) and run them, and the
//! capture test plays sound:
//!
//! ```text
//! cargo test --test player_clips -- --ignored --nocapture --test-threads=1
//! ```
//!
//! Speech comes from Windows' built-in text-to-speech, so no recordings
//! are needed.

#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::AtomicU32;
use std::time::{Duration, Instant};

use soundbored::config::{Paths, SttModel};
use soundbored::listen::dsp::{PER_MS, RATE, rms};
use soundbored::listen::isolate::{DeepFilterTool, Denoiser, read_wav_i16, write_mono_wav};
use soundbored::listen::stt::{ServerConfig, WhisperServer, dtw_preset};
use soundbored::listen::{capture, offline_bites};
use soundbored::sources::{models, tools};

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("soundbored-clips-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Install whatever's missing; returns (tools, model path).
fn setup() -> (tools::ToolPaths, PathBuf) {
    let paths = Paths::discover().unwrap();
    paths.ensure_dirs().unwrap();
    let tools = tools::ToolPaths::new(&paths.tools_dir);
    let progress = AtomicU32::new(0);
    if !tools.whisper_ready() {
        eprintln!("downloading whisper.cpp…");
        tools::install_whisper(&tools, &progress).unwrap();
    }
    if !tools.deep_filter_ready() {
        eprintln!("downloading DeepFilterNet…");
        tools::install_deep_filter(&tools, &progress).unwrap();
    }
    let model = paths.models_dir.join(models::info(SttModel::Balanced).unwrap().file);
    if !model.exists() {
        eprintln!("downloading the base.en model…");
        models::download(SttModel::Balanced, &paths.models_dir, &progress).unwrap();
    }
    (tools, model)
}

fn start_server(tools: &tools::ToolPaths, model: &Path) -> WhisperServer {
    let started = Instant::now();
    let server = WhisperServer::start(&ServerConfig {
        exe: tools.whisper_server.clone(),
        model: model.to_path_buf(),
        threads: 4,
        dtw: dtw_preset(model),
        log_file: Some(std::env::temp_dir().join("soundbored-test-whisper-server.log")),
    })
    .expect("whisper-server starts (see soundbored-test-whisper-server.log in %TEMP%)");
    eprintln!("whisper-server ready in {:?}", started.elapsed());
    server
}

fn powershell(script: &str) {
    let ok = Command::new("powershell").args(["-NoProfile", "-NonInteractive", "-Command", script]).status().unwrap().success();
    assert!(ok, "powershell failed: {script}");
}

/// Speak `sentences` with Windows TTS into a mono 16-bit 48 kHz WAV, with
/// a pause between sentences.
fn tts_wav(path: &Path, sentences: &[&str], pause_ms: u32) -> Vec<i16> {
    let parts: Vec<String> = sentences
        .iter()
        .map(|s| format!("$p.AppendText('{}'); $p.AppendBreak([TimeSpan]::FromMilliseconds({pause_ms}));", s.replace('\'', "''")))
        .collect();
    powershell(&format!(
        "Add-Type -AssemblyName System.Speech; \
         $s = New-Object System.Speech.Synthesis.SpeechSynthesizer; \
         $f = New-Object System.Speech.AudioFormat.SpeechAudioFormatInfo(48000, [System.Speech.AudioFormat.AudioBitsPerSample]::Sixteen, [System.Speech.AudioFormat.AudioChannel]::Mono); \
         $s.SetOutputToWaveFile('{}', $f); \
         $p = New-Object System.Speech.Synthesis.PromptBuilder; {} \
         $s.Speak($p); $s.Dispose()",
        path.display(),
        parts.join(" ")
    ));
    read_wav_i16(path).unwrap()
}

fn lower(s: &str) -> String {
    s.to_lowercase().chars().filter(|c| c.is_alphanumeric() || *c == ' ').collect()
}

#[test]
#[ignore = "downloads and runs whisper.cpp"]
fn speech_becomes_bites_split_at_sentences() {
    let (tools, model) = setup();
    let dir = scratch("stt");
    let mut audio = vec![0i16; (PER_MS * 500) as usize];
    audio.extend(tts_wav(&dir.join("speech.wav"), &["No way he just did that.", "Who has the bomb?"], 1_200));
    let mut server = start_server(&tools, &model);
    let started = Instant::now();
    let bites = offline_bites(&audio, &mut server, None, 6_000).unwrap();
    eprintln!("{} bites in {:?}:", bites.len(), started.elapsed());
    for (text, pcm) in &bites {
        eprintln!("  {:5} ms  “{text}”", pcm.len() as u64 / PER_MS);
    }
    let texts: Vec<String> = bites.iter().map(|(t, _)| lower(t)).collect();
    assert!(texts.iter().any(|t| t.contains("no way")), "{texts:?}");
    assert!(texts.iter().any(|t| t.contains("bomb")), "{texts:?}");
    assert!(bites.len() >= 2, "a 1.2 s pause separates the sentences: {texts:?}");
    for (text, pcm) in &bites {
        let ms = pcm.len() as u64 / PER_MS;
        assert!((400..=6_600).contains(&ms), "“{text}” is {ms} ms");
        // Cuts land in quiet: the first and last 10 ms are much quieter than the bite.
        let edge = (PER_MS * 10) as usize;
        let loud = rms(pcm);
        assert!(rms(&pcm[..edge]) < loud * 0.5 && rms(&pcm[pcm.len() - edge..]) < loud * 0.5, "“{text}” cut mid-word");
    }
    for (i, (_, pcm)) in bites.iter().enumerate() {
        write_mono_wav(&dir.join(format!("bite{i}.wav")), pcm).unwrap();
    }
    eprintln!("bites saved in {}", dir.display());
}

/// Short, loud broadband bursts (like gunshots) every 400 ms.
fn gunfire(len: usize) -> Vec<i16> {
    let mut seed = 12_345u32;
    (0..len)
        .map(|i| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            let noise = ((seed >> 16) as i16 as f32) / 32_768.0;
            let t = i % (RATE as usize * 2 / 5);
            let env = (-(t as f32) / (RATE as f32 * 0.04)).exp();
            (noise * env * 20_000.0) as i16
        })
        .collect()
}

#[test]
#[ignore = "downloads and runs whisper.cpp and DeepFilterNet"]
fn isolation_removes_gunfire_and_keeps_the_words() {
    let (tools, model) = setup();
    let dir = scratch("isolate");
    let mut speech = vec![0i16; (PER_MS * 500) as usize];
    speech.extend(tts_wav(&dir.join("speech.wav"), &["Watch out, he is behind the wall."], 0));
    speech.extend(vec![0i16; (PER_MS * 800) as usize]);
    let noise = gunfire(speech.len());
    let mixed: Vec<i16> = speech.iter().zip(&noise).map(|(&s, &n)| s.saturating_add(n)).collect();
    write_mono_wav(&dir.join("mixed.wav"), &mixed).unwrap();

    let mut df = DeepFilterTool::new(&tools.deep_filter, &dir.join("work")).unwrap();
    let started = Instant::now();
    let clean = df.clean(&mixed).unwrap();
    eprintln!("isolated {} ms of audio in {:?}", mixed.len() as u64 / PER_MS, started.elapsed());
    write_mono_wav(&dir.join("clean.wav"), &clean).unwrap();
    assert_eq!(clean.len(), mixed.len());
    // Where there's no speech (the trailing 800 ms), the gunfire should be mostly gone.
    let tail = mixed.len() - (PER_MS * 700) as usize..mixed.len() - (PER_MS * 100) as usize;
    let before = rms(&mixed[tail.clone()]);
    let after = rms(&clean[tail]);
    let db = 20.0 * (after.max(1e-6) / before).log10();
    eprintln!("noise between words: {before:.4} → {after:.4} ({db:.1} dB)");
    assert!(db < -15.0, "only {db:.1} dB quieter");

    let mut server = start_server(&tools, &model);
    let bites = offline_bites(&mixed, &mut server, Some(&mut df), 6_000).unwrap();
    let texts: Vec<String> = bites.iter().map(|(t, _)| lower(t)).collect();
    eprintln!("{texts:?}");
    assert!(texts.iter().any(|t| t.contains("behind the wall")), "{texts:?}");
}

/// Goertzel power of `freq` in `x`.
fn tone_power(x: &[i16], freq: f32) -> f32 {
    let w = 2.0 * std::f32::consts::PI * freq / RATE as f32;
    let (mut s1, mut s2) = (0f32, 0f32);
    for &v in x {
        let s = v as f32 / 32_768.0 + 2.0 * w.cos() * s1 - s2;
        s2 = s1;
        s1 = s;
    }
    (s1 * s1 + s2 * s2 - 2.0 * w.cos() * s1 * s2) / x.len().max(1) as f32
}

/// A child PowerShell looping a WAV; killed (and reaped) when dropped.
struct Player(std::process::Child);

impl Drop for Player {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A child PowerShell that loops a WAV for `secs` seconds.
fn play_in_child(wav: &Path, secs: u32) -> Player {
    Player(
        Command::new("powershell")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                &format!(
                    "$p = New-Object System.Media.SoundPlayer('{}'); $p.PlayLooping(); Start-Sleep -Seconds {secs}; $p.Stop()",
                    wav.display()
                ),
            ])
            .spawn()
            .unwrap(),
    )
}

fn sine_wav(path: &Path, freq: f32, secs: f32) {
    let samples: Vec<i16> = (0..(RATE as f32 * secs) as usize)
        .map(|i| ((i as f32 * freq * 2.0 * std::f32::consts::PI / RATE as f32).sin() * 8_000.0) as i16)
        .collect();
    write_mono_wav(path, &samples).unwrap();
}

#[test]
#[ignore = "plays two tones on the default output for a few seconds"]
fn each_app_is_captured_on_its_own() {
    let dir = scratch("capture");
    let (a_wav, b_wav) = (dir.join("a440.wav"), dir.join("b2000.wav"));
    sine_wav(&a_wav, 440.0, 1.0);
    sine_wav(&b_wav, 2_000.0, 1.0);
    let a = play_in_child(&a_wav, 8);
    let b = play_in_child(&b_wav, 8);

    // Wait for A's audio session to appear (it may belong to a child of A).
    let deadline = Instant::now() + Duration::from_secs(6);
    let a_pid = loop {
        let apps = capture::audio_apps().unwrap();
        if let Some(app) = apps.iter().find(|x| x.pid == a.0.id()) {
            break app.pid;
        }
        assert!(Instant::now() < deadline, "A never showed up as playing sound: {apps:?}");
        std::thread::sleep(Duration::from_millis(200));
    };
    let cap = capture::start_capture(a_pid).unwrap();
    let mut got: Vec<i16> = vec![];
    let until = Instant::now() + Duration::from_secs(2);
    while Instant::now() < until {
        if let Ok(chunk) = cap.rx.recv_timeout(Duration::from_millis(100)) {
            got.extend(chunk);
        }
    }
    drop(cap);
    drop((a, b));
    assert!(got.len() as u64 > PER_MS * 1_000, "captured only {} samples", got.len());
    let (p440, p2000) = (tone_power(&got, 440.0), tone_power(&got, 2_000.0));
    let db = 10.0 * (p440 / p2000.max(1e-12)).log10();
    eprintln!("A's channel: 440 Hz is {db:.1} dB above B's 2 kHz");
    assert!(db > 30.0, "B leaked into A's channel ({db:.1} dB)");
}

/// Pretends every request is one word spanning the audio, so each
/// utterance the VAD finds becomes exactly one bite.
struct OneWordPerUtterance;

impl soundbored::listen::stt::Transcriber for OneWordPerUtterance {
    fn transcribe(&mut self, pcm16k: &[f32]) -> anyhow::Result<Vec<soundbored::listen::stt::Segment>> {
        let ms = (pcm16k.len() as u64 * 1000 / 16_000) as u32;
        Ok(vec![soundbored::listen::stt::Segment {
            start_ms: 0,
            end_ms: ms,
            words: vec![soundbored::listen::segment::Word {
                text: format!("utterance{ms}"),
                start_ms: 250,
                end_ms: ms.saturating_sub(300),
                p: 0.9,
            }],
            no_speech: 0.0,
            avg_logprob: -0.1,
        }])
    }
}

#[test]
#[ignore = "uses Windows text-to-speech (silent, no downloads)"]
fn vad_finds_each_sentence_in_real_speech() {
    let dir = scratch("vad");
    let mut audio = vec![0i16; (PER_MS * 500) as usize];
    audio.extend(tts_wav(&dir.join("speech.wav"), &["No way he just did that.", "Who has the bomb?", "Bruh."], 1_200));
    let bites = offline_bites(&audio, &mut OneWordPerUtterance, None, 6_000).unwrap();
    for (text, pcm) in &bites {
        eprintln!("{text}: {} ms", pcm.len() as u64 / PER_MS);
    }
    assert_eq!(bites.len(), 3, "three sentences, 1.2 s apart");
    for (_, pcm) in &bites {
        let edge = (PER_MS * 10) as usize;
        assert!(rms(&pcm[..edge]) < rms(pcm) * 0.5, "bite starts mid-word");
    }
}

#[test]
#[ignore = "lists audio sessions (silent)"]
fn lists_apps_playing_sound() {
    let apps = capture::audio_apps().unwrap();
    eprintln!("apps playing sound: {apps:?}");
    assert!(apps.iter().all(|a| a.pid != std::process::id() && a.exe.ends_with(".exe")));
}

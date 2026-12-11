//! Speech-to-text via whisper.cpp's `whisper-server`, run as a child
//! process (so a crash in the model can never take down the keyboard hook).
//!
//! The pure helpers here (WAV and multipart encoding, response parsing,
//! packing several utterances into one request) are unit-tested; the
//! server itself is exercised by the opt-in `stt_pipeline` test.

use std::io::Read;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use serde::Deserialize;

use super::dsp::STT_RATE;
use super::segment::{Transcript, Word};

/// Anything that can turn 16 kHz mono audio into timed words.
pub trait Transcriber: Send {
    fn transcribe(&mut self, pcm16k: &[f32]) -> anyhow::Result<Vec<Segment>>;
}

/// One whisper segment with its words (ms from the start of the request).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Segment {
    pub start_ms: u32,
    pub end_ms: u32,
    pub words: Vec<Word>,
    pub no_speech: f32,
    pub avg_logprob: f32,
}

// ----- encoding ------------------------------------------------------------

/// A 16-bit mono WAV file at [`STT_RATE`], in memory.
pub fn wav_16k(pcm: &[f32]) -> Vec<u8> {
    let data_len = (pcm.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&STT_RATE.to_le_bytes());
    out.extend_from_slice(&(STT_RATE * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for &s in pcm {
        out.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32_767.0) as i16).to_le_bytes());
    }
    out
}

/// A `multipart/form-data` body with text fields and one file.
pub fn multipart(boundary: &str, fields: &[(&str, &str)], file_field: &str, file_name: &str, file: &[u8]) -> Vec<u8> {
    let mut body = Vec::with_capacity(file.len() + 512);
    for (name, value) in fields {
        body.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n").as_bytes());
    }
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"{file_field}\"; filename=\"{file_name}\"\r\nContent-Type: audio/wav\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(file);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    body
}

// ----- response parsing ----------------------------------------------------

#[derive(Deserialize)]
struct VerboseJson {
    #[serde(default)]
    segments: Vec<RawSegment>,
}

#[derive(Deserialize)]
struct RawSegment {
    #[serde(default)]
    start: f64,
    #[serde(default)]
    end: f64,
    #[serde(default)]
    words: Vec<RawToken>,
    #[serde(default)]
    no_speech_prob: f32,
    #[serde(default)]
    avg_logprob: f32,
}

/// whisper-server calls these "words", but they're tokens (" No", "!").
#[derive(Deserialize)]
struct RawToken {
    word: String,
    #[serde(default)]
    start: f64,
    #[serde(default)]
    end: f64,
    /// DTW timestamp in centiseconds, -1 if not computed.
    #[serde(default = "minus_one")]
    t_dtw: i64,
    #[serde(default)]
    probability: f32,
}

fn minus_one() -> i64 {
    -1
}

fn secs_to_ms(s: f64) -> u32 {
    (s.max(0.0) * 1000.0).round() as u32
}

/// Join tokens into words: a token starting with a space begins a word;
/// others ("!", "ANK") continue the current one. A word's probability is
/// its least confident token. DTW times, when present and sane, give a
/// better word start than the token timestamps.
pub fn merge_tokens(tokens: &[(String, u32, u32, Option<u32>, f32)]) -> Vec<Word> {
    let mut words: Vec<Word> = vec![];
    for (text, start, end, dtw, p) in tokens {
        if text.is_empty() {
            continue;
        }
        let starts_word = text.starts_with(' ') || words.is_empty();
        if starts_word {
            let start = match dtw {
                Some(d) if d.abs_diff(*start) < 1_000 => *d,
                _ => *start,
            };
            words.push(Word { text: text.trim_start().to_string(), start_ms: start, end_ms: (*end).max(start), p: *p });
        } else if let Some(w) = words.last_mut() {
            w.text.push_str(text);
            w.end_ms = w.end_ms.max(*end);
            w.p = w.p.min(*p);
        }
    }
    words.retain(|w| !w.text.trim().is_empty());
    words
}

pub fn parse_verbose_json(json: &str) -> anyhow::Result<Vec<Segment>> {
    let v: VerboseJson = serde_json::from_str(json).context("parsing whisper-server response")?;
    Ok(v.segments
        .into_iter()
        .map(|s| {
            let tokens: Vec<_> = s
                .words
                .iter()
                .map(|t| {
                    let dtw = (t.t_dtw >= 0).then(|| (t.t_dtw * 10) as u32);
                    (t.word.clone(), secs_to_ms(t.start), secs_to_ms(t.end), dtw, t.probability)
                })
                .collect();
            Segment {
                start_ms: secs_to_ms(s.start),
                end_ms: secs_to_ms(s.end),
                words: merge_tokens(&tokens),
                no_speech: s.no_speech_prob,
                avg_logprob: s.avg_logprob,
            }
        })
        .collect())
}

/// The part of a transcription that falls in `[from_ms, to_ms)`, with
/// times made relative to `from_ms`. Words are assigned by their midpoint.
pub fn transcript_between(segments: &[Segment], from_ms: u32, to_ms: u32) -> Transcript {
    let mut t = Transcript::default();
    let mut logprobs = vec![];
    for s in segments {
        let overlaps = s.start_ms < to_ms && s.end_ms > from_ms;
        let mut any = false;
        for w in &s.words {
            let mid = (w.start_ms + w.end_ms) / 2;
            if (from_ms..to_ms).contains(&mid) {
                any = true;
                t.words.push(Word {
                    text: w.text.clone(),
                    start_ms: w.start_ms.saturating_sub(from_ms),
                    end_ms: w.end_ms.saturating_sub(from_ms).min(to_ms - from_ms),
                    p: w.p,
                });
            }
        }
        if overlaps || any {
            t.no_speech = t.no_speech.max(s.no_speech);
            logprobs.push(s.avg_logprob);
        }
    }
    if !logprobs.is_empty() {
        t.avg_logprob = logprobs.iter().sum::<f32>() / logprobs.len() as f32;
    }
    t
}

// ----- batching ------------------------------------------------------------

/// Several utterances joined into one request (whisper always encodes a
/// 30 s window, so a short request costs as much as a long one).
pub struct Packed {
    pub audio: Vec<f32>,
    /// (start, length) of each utterance in the joined audio, in ms.
    pub spans: Vec<(u32, u32)>,
}

/// Silence between packed utterances.
pub const PACK_GAP_MS: u32 = 600;
/// Longest packed request.
pub const PACK_MAX_MS: u32 = 25_000;

fn samples_to_ms(n: usize) -> u32 {
    (n as u64 * 1000 / STT_RATE as u64) as u32
}

/// Join as many of `utterances` (in order) as fit in `max_ms`; always takes
/// at least one. Returns how many were used.
pub fn pack(utterances: &[&[f32]], max_ms: u32) -> (Packed, usize) {
    let gap = vec![0.0f32; (PACK_GAP_MS as u64 * STT_RATE as u64 / 1000) as usize];
    let mut audio = Vec::new();
    let mut spans = Vec::new();
    for (i, u) in utterances.iter().enumerate() {
        let extra = if i == 0 { 0 } else { gap.len() } + u.len();
        if i > 0 && samples_to_ms(audio.len() + extra) > max_ms {
            return (Packed { audio, spans }, i);
        }
        if i > 0 {
            audio.extend_from_slice(&gap);
        }
        spans.push((samples_to_ms(audio.len()), samples_to_ms(u.len())));
        audio.extend_from_slice(u);
    }
    let n = utterances.len();
    (Packed { audio, spans }, n)
}

/// Split a packed transcription back into one transcript per utterance.
pub fn unpack(segments: &[Segment], packed: &Packed) -> Vec<Transcript> {
    packed.spans.iter().map(|&(start, len)| transcript_between(segments, start, start + len)).collect()
}

// ----- whisper-server ------------------------------------------------------

/// How to launch whisper-server.
#[derive(Clone, Debug, PartialEq)]
pub struct ServerConfig {
    pub exe: PathBuf,
    pub model: PathBuf,
    pub threads: u32,
    /// DTW alignment preset ("base.en"), for models we know.
    pub dtw: Option<&'static str>,
    /// Where the server's own output goes.
    pub log_file: Option<PathBuf>,
}

pub struct WhisperServer {
    child: Child,
    port: u16,
    agent: ureq::Agent,
}

fn free_port() -> anyhow::Result<u16> {
    let l = TcpListener::bind("127.0.0.1:0").context("finding a free local port")?;
    Ok(l.local_addr()?.port())
}

fn local_agent(timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder().timeout_global(Some(timeout)).http_status_as_error(false).proxy(None).build().into()
}

impl WhisperServer {
    /// Start the server and wait (up to a minute) for the model to load.
    pub fn start(cfg: &ServerConfig) -> anyhow::Result<WhisperServer> {
        if !cfg.exe.exists() {
            bail!("whisper-server isn't installed");
        }
        if !cfg.model.exists() {
            bail!("the speech model {} is missing", cfg.model.display());
        }
        let port = free_port()?;
        let mut cmd = Command::new(&cfg.exe);
        cmd.arg("-m")
            .arg(&cfg.model)
            .args(["-t", &cfg.threads.clamp(1, 16).to_string()])
            .args(["-l", "en", "--host", "127.0.0.1", "--port", &port.to_string()])
            // Greedy decoding without temperature fallback: fast and steady.
            .args(["-bs", "1", "-bo", "1", "-nf", "-sns", "-nlp"]);
        if let Some(preset) = cfg.dtw {
            // DTW is silently skipped with flash attention on.
            cmd.args(["-nfa", "--dtw", preset]);
        }
        if let Some(dir) = cfg.exe.parent() {
            cmd.current_dir(dir);
        }
        cmd.stdin(Stdio::null());
        match cfg.log_file.as_ref().and_then(|p| std::fs::File::create(p).ok()) {
            Some(f) => {
                let f2 = f.try_clone()?;
                cmd.stdout(f).stderr(f2);
            }
            None => {
                cmd.stdout(Stdio::null()).stderr(Stdio::null());
            }
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;
            cmd.creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS);
        }
        let child = cmd.spawn().context("starting whisper-server")?;
        crate::platform::kill_with_parent(&child);
        let mut server = WhisperServer { child, port, agent: local_agent(Duration::from_secs(60)) };
        server.wait_ready(Duration::from_secs(60))?;
        Ok(server)
    }

    fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }

    fn wait_ready(&mut self, limit: Duration) -> anyhow::Result<()> {
        let started = Instant::now();
        let probe = local_agent(Duration::from_secs(2));
        loop {
            if let Some(status) = self.child.try_wait()? {
                bail!("whisper-server exited during start-up ({status})");
            }
            if let Ok(resp) = probe.get(&self.url("/health")).call()
                && resp.status() == 200
            {
                return Ok(());
            }
            if started.elapsed() > limit {
                bail!("whisper-server didn't become ready within {} s", limit.as_secs());
            }
            std::thread::sleep(Duration::from_millis(150));
        }
    }

    /// False once the process has exited.
    pub fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
}

impl Transcriber for WhisperServer {
    fn transcribe(&mut self, pcm16k: &[f32]) -> anyhow::Result<Vec<Segment>> {
        let boundary = format!("soundbored{:016x}", crate::library::unix_now() ^ pcm16k.len() as u64);
        let body = multipart(
            &boundary,
            &[("response_format", "verbose_json"), ("temperature", "0"), ("language", "en")],
            "file",
            "speech.wav",
            &wav_16k(pcm16k),
        );
        let mut resp = self
            .agent
            .post(&self.url("/inference"))
            .header("Content-Type", &format!("multipart/form-data; boundary={boundary}"))
            .send(&body[..])
            .context("sending audio to whisper-server")?;
        let status = resp.status();
        let mut text = String::new();
        resp.body_mut().as_reader().take(16 * 1024 * 1024).read_to_string(&mut text).context("reading whisper-server's reply")?;
        if status != 200 {
            bail!("whisper-server error {status}: {}", text.chars().take(200).collect::<String>());
        }
        parse_verbose_json(&text)
    }
}

impl Drop for WhisperServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// DTW preset for the models we ship, by file name.
pub fn dtw_preset(model: &Path) -> Option<&'static str> {
    let name = model.file_name()?.to_str()?.to_ascii_lowercase();
    [("tiny.en", "tiny.en"), ("base.en", "base.en"), ("small.en", "small.en")]
        .iter()
        .find(|(needle, _)| name.contains(&format!("ggml-{needle}")))
        .map(|(_, preset)| *preset)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_header_is_valid() {
        let wav = wav_16k(&[0.0, 0.5, -1.0]);
        assert_eq!(wav.len(), 44 + 6);
        let r = hound::WavReader::new(std::io::Cursor::new(wav)).unwrap();
        let spec = r.spec();
        assert_eq!((spec.channels, spec.sample_rate, spec.bits_per_sample), (1, 16_000, 16));
        let samples: Vec<i16> = r.into_samples().map(Result::unwrap).collect();
        assert_eq!(samples, vec![0, 16_383, -32_767]);
    }

    #[test]
    fn multipart_body_has_fields_and_file() {
        let body = multipart("XyZ", &[("a", "1")], "file", "s.wav", b"DATA");
        let text = String::from_utf8(body).unwrap();
        assert!(text.starts_with("--XyZ\r\nContent-Disposition: form-data; name=\"a\"\r\n\r\n1\r\n"));
        assert!(text.contains("name=\"file\"; filename=\"s.wav\"\r\nContent-Type: audio/wav\r\n\r\nDATA\r\n--XyZ--\r\n"));
    }

    /// Shape of whisper-server's verbose_json (tokens, not words).
    const SAMPLE: &str = r#"{
      "task": "transcribe", "language": "english", "duration": 3.2, "text": " No way! He just did that.",
      "segments": [
        {"id": 0, "text": " No way!", "start": 0.0, "end": 1.1, "tokens": [1,2,3],
         "words": [
           {"word": " No", "start": 0.26, "end": 0.40, "t_dtw": 27, "probability": 0.98},
           {"word": " way", "start": 0.42, "end": 0.66, "t_dtw": -1, "probability": 0.91},
           {"word": "!", "start": 0.66, "end": 0.70, "t_dtw": -1, "probability": 0.80}
         ],
         "temperature": 0.0, "avg_logprob": -0.21, "no_speech_prob": 0.02},
        {"id": 1, "text": " He just did that.", "start": 1.1, "end": 3.2, "tokens": [4],
         "words": [
           {"word": " He", "start": 1.30, "end": 1.42, "t_dtw": -1, "probability": 0.95},
           {"word": " just", "start": 1.42, "end": 1.70, "t_dtw": -1, "probability": 0.93},
           {"word": " d", "start": 1.72, "end": 1.80, "t_dtw": -1, "probability": 0.70},
           {"word": "id", "start": 1.80, "end": 1.95, "t_dtw": -1, "probability": 0.99},
           {"word": " that", "start": 1.96, "end": 2.30, "t_dtw": -1, "probability": 0.97},
           {"word": ".", "start": 2.30, "end": 2.32, "t_dtw": -1, "probability": 0.99}
         ],
         "temperature": 0.0, "avg_logprob": -0.15, "no_speech_prob": 0.01}
      ]
    }"#;

    #[test]
    fn parses_tokens_into_words() {
        let segs = parse_verbose_json(SAMPLE).unwrap();
        assert_eq!(segs.len(), 2);
        let words: Vec<&str> = segs.iter().flat_map(|s| s.words.iter().map(|w| w.text.as_str())).collect();
        assert_eq!(words, vec!["No", "way!", "He", "just", "did", "that."]);
        let no = &segs[0].words[0];
        assert_eq!((no.start_ms, no.end_ms), (270, 400), "DTW start used");
        let way = &segs[0].words[1];
        assert_eq!((way.start_ms, way.end_ms), (420, 700));
        assert!((way.p - 0.80).abs() < 1e-6, "least confident token");
        assert_eq!(segs[1].words[2].p, 0.70);
        assert_eq!(segs[1].end_ms, 3_200);
        assert!(parse_verbose_json("{}").unwrap().is_empty());
        assert!(parse_verbose_json("nope").is_err());
    }

    #[test]
    fn packs_and_unpacks_utterances() {
        let a = vec![0.1f32; 16_000]; // 1 s
        let b = vec![0.1f32; 8_000]; // 0.5 s
        let c = vec![0.1f32; 16_000 * 30];
        let (p, n) = pack(&[&a, &b, &c], PACK_MAX_MS);
        assert_eq!(n, 2, "the 30 s one doesn't fit");
        assert_eq!(p.spans, vec![(0, 1_000), (1_600, 500)]);
        assert_eq!(p.audio.len(), 16_000 + 9_600 + 8_000);
        // A single long one is still taken.
        let (_, n) = pack(&[&c], PACK_MAX_MS);
        assert_eq!(n, 1);

        let segs = vec![Segment {
            start_ms: 0,
            end_ms: 2_100,
            words: vec![
                Word { text: "Hi.".into(), start_ms: 100, end_ms: 600, p: 0.9 },
                Word { text: "Bye.".into(), start_ms: 1_700, end_ms: 2_000, p: 0.8 },
            ],
            no_speech: 0.1,
            avg_logprob: -0.2,
        }];
        let t = unpack(&segs, &p);
        assert_eq!(t[0].words.len(), 1);
        assert_eq!(t[1].words[0].text, "Bye.");
        assert_eq!((t[1].words[0].start_ms, t[1].words[0].end_ms), (100, 400), "rebased");
        assert_eq!(t[1].no_speech, 0.1);
    }

    #[test]
    fn dtw_presets_follow_model_names() {
        assert_eq!(dtw_preset(Path::new("m/ggml-base.en-q5_1.bin")), Some("base.en"));
        assert_eq!(dtw_preset(Path::new("ggml-tiny.en.bin")), Some("tiny.en"));
        assert_eq!(dtw_preset(Path::new("my-model.bin")), None);
    }
}

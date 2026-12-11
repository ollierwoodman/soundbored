//! Decode audio files (mp3, AAC/m4a/mp4, ogg/vorbis, flac, wav) with
//! symphonia, and prepare playable clips at the engine rate.

use std::fs::File;
use std::io::{self, Cursor};
use std::path::Path;

use anyhow::{Context, bail};
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::errors::Error as SymError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::{MediaSource, MediaSourceStream};
use symphonia::core::meta::MetadataOptions;

use super::mixer::{ClipPcm, SAMPLE_RATE};
use super::resample;

/// Longest audio decoded in full (web previews). Long files go through
/// [`scan_file`] / [`decode_range`] instead.
pub const MAX_DECODE_SECS: usize = 120;
/// Longest playable clip after trimming.
pub const MAX_CLIP_MS: u64 = 30_000;
/// Edge fade applied after trimming so cuts don't click.
const EDGE_FADE_MS: u64 = 3;

/// Decoded audio in its original rate and channel layout.
#[derive(Clone, Debug)]
pub struct Decoded {
    pub samples: Vec<f32>,
    pub channels: usize,
    pub rate: u32,
}

impl Decoded {
    pub fn frames(&self) -> usize {
        self.samples.len() / self.channels.max(1)
    }

    pub fn duration_ms(&self) -> u64 {
        self.frames() as u64 * 1000 / self.rate.max(1) as u64
    }

    /// Max-abs peaks in `buckets` equal slices (for waveform drawing).
    pub fn peaks(&self, buckets: usize) -> Vec<f32> {
        let frames = self.frames();
        if frames == 0 || buckets == 0 {
            return vec![0.0; buckets];
        }
        (0..buckets)
            .map(|b| {
                let start = b * frames / buckets;
                let end = ((b + 1) * frames / buckets).max(start + 1).min(frames);
                self.samples[start * self.channels..end * self.channels].iter().fold(0.0f32, |m, s| m.max(s.abs()))
            })
            .collect()
    }
}

pub fn decode_file(path: &Path) -> anyhow::Result<Decoded> {
    decode_source(open(path)?, ext_of(path))
}

pub fn decode_bytes(bytes: Vec<u8>, ext: Option<&str>) -> anyhow::Result<Decoded> {
    decode_source(Box::new(Cursor::new(bytes)), ext)
}

fn open(path: &Path) -> anyhow::Result<Box<dyn MediaSource>> {
    let file = File::open(path).with_context(|| format!("opening {}", path.display()))?;
    Ok(Box::new(file))
}

fn ext_of(path: &Path) -> Option<&str> {
    path.extension().and_then(|e| e.to_str())
}

/// What the stream reported once decoding finished or was stopped.
struct StreamInfo {
    channels: usize,
    rate: u32,
    /// Total playable frames, if the container says.
    total_frames: Option<u64>,
}

/// Decode `source` chunk by chunk. `sink(interleaved, channels, rate)`
/// returns `false` to stop early. Nothing is accumulated here, so long
/// files can be scanned without holding them in memory.
fn stream(source: Box<dyn MediaSource>, ext: Option<&str>, mut sink: impl FnMut(&[f32], usize, u32) -> bool) -> anyhow::Result<StreamInfo> {
    let mss = MediaSourceStream::new(source, Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = ext {
        hint.with_extension(ext);
    }
    let mut format = symphonia::default::get_probe()
        .probe(&hint, mss, FormatOptions::default(), MetadataOptions::default())
        .context("unrecognised audio format")?;
    let track = format.default_track(TrackType::Audio).context("the file has no audio track")?;
    let track_id = track.id;
    let total_frames = track.num_frames;
    let params = track.codec_params.as_ref().and_then(|p| p.audio()).context("the audio track has no codec parameters")?;
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(params, &AudioDecoderOptions::default())
        .context("unsupported audio codec (Opus/WebM is not supported yet)")?;

    let mut chunk: Vec<f32> = Vec::new();
    let (mut channels, mut rate) = (0usize, 0u32);
    let mut got_any = false;
    loop {
        let packet = match format.next_packet() {
            Ok(Some(p)) => p,
            Ok(None) => break,
            Err(SymError::IoError(e)) if e.kind() == io::ErrorKind::UnexpectedEof => break,
            Err(SymError::ResetRequired) => break,
            Err(e) if got_any => {
                tracing::debug!("stopping decode early: {e}");
                break;
            }
            Err(e) => return Err(e).context("reading audio packets"),
        };
        if packet.track_id != track_id {
            continue;
        }
        match decoder.decode(&packet) {
            Ok(buf) => {
                if channels == 0 {
                    channels = buf.spec().channels().count();
                    rate = buf.spec().rate();
                }
                buf.copy_to_vec_interleaved::<f32>(&mut chunk);
                if chunk.is_empty() || channels == 0 {
                    continue;
                }
                got_any = true;
                if !sink(&chunk, channels, rate) {
                    break;
                }
            }
            Err(SymError::DecodeError(_)) => continue,
            Err(e) if got_any => {
                tracing::debug!("stopping decode early: {e}");
                break;
            }
            Err(e) => return Err(e).context("decoding audio"),
        }
    }
    if !got_any || rate == 0 {
        bail!("no audio could be decoded from this file");
    }
    Ok(StreamInfo { channels, rate, total_frames })
}

fn decode_source(source: Box<dyn MediaSource>, ext: Option<&str>) -> anyhow::Result<Decoded> {
    let mut samples: Vec<f32> = Vec::new();
    let info = stream(source, ext, |chunk, channels, rate| {
        samples.extend_from_slice(chunk);
        samples.len() / channels <= rate as usize * MAX_DECODE_SECS
    })?;
    Ok(Decoded { samples, channels: info.channels, rate: info.rate })
}

/// Decode only `[start_ms, end_ms)` (capped at [`MAX_CLIP_MS`]), stopping
/// as soon as the range is done. Also returns the file's total duration
/// when the container states it.
pub fn decode_range(path: &Path, start_ms: u64, end_ms: Option<u64>) -> anyhow::Result<(Decoded, Option<u64>)> {
    let mut samples: Vec<f32> = Vec::new();
    let mut pos = 0usize;
    let info = stream(open(path)?, ext_of(path), |chunk, ch, rate| {
        let start = ms_to_frames(start_ms, rate);
        let end = end_ms.map(|e| ms_to_frames(e, rate)).unwrap_or(usize::MAX).min(start + ms_to_frames(MAX_CLIP_MS, rate));
        let n = chunk.len() / ch;
        let a = start.saturating_sub(pos).min(n);
        let b = end.saturating_sub(pos).min(n);
        if b > a {
            samples.extend_from_slice(&chunk[a * ch..b * ch]);
        }
        pos += n;
        pos < end
    })?;
    if samples.is_empty() {
        bail!("the selected range is empty");
    }
    let total_ms = info
        .total_frames
        .map(|f| f * 1000 / info.rate.max(1) as u64)
        .or_else(|| end_ms.is_none().then(|| pos as u64 * 1000 / info.rate.max(1) as u64));
    Ok((Decoded { samples, channels: info.channels, rate: info.rate }, total_ms))
}

/// A whole-file overview for the trim editor: duration plus one peak per
/// [`SCAN_BLOCK_MS`], computed while streaming (constant memory).
#[derive(Clone, Debug)]
pub struct Scan {
    pub duration_ms: u64,
    pub peaks: Vec<f32>,
}

pub const SCAN_BLOCK_MS: u64 = 10;
/// Longest file the trim editor will scan.
pub const MAX_SCAN_SECS: usize = 60 * 60;

pub fn scan_file(path: &Path) -> anyhow::Result<Scan> {
    let mut peaks = Vec::new();
    let (mut acc, mut in_block, mut frames) = (0f32, 0usize, 0usize);
    let info = stream(open(path)?, ext_of(path), |chunk, ch, rate| {
        let block = ms_to_frames(SCAN_BLOCK_MS, rate).max(1);
        for frame in chunk.chunks_exact(ch) {
            acc = frame.iter().fold(acc, |m, s| m.max(s.abs()));
            in_block += 1;
            if in_block == block {
                peaks.push(acc);
                acc = 0.0;
                in_block = 0;
            }
        }
        frames += chunk.len() / ch;
        frames < rate as usize * MAX_SCAN_SECS
    })?;
    if in_block > 0 {
        peaks.push(acc);
    }
    Ok(Scan { duration_ms: frames as u64 * 1000 / info.rate.max(1) as u64, peaks })
}

/// Interleaved stereo from any channel layout (mono is duplicated, extra
/// channels beyond the first two are dropped).
pub fn to_stereo(samples: &[f32], channels: usize) -> Vec<f32> {
    match channels {
        0 => Vec::new(),
        1 => samples.iter().flat_map(|&s| [s, s]).collect(),
        2 => samples.to_vec(),
        n => samples.chunks_exact(n).flat_map(|f| [f[0], f[1]]).collect(),
    }
}

fn ms_to_frames(ms: u64, rate: u32) -> usize {
    (ms * rate as u64 / 1000) as usize
}

/// Trim, convert to stereo and resample to the engine rate.
pub fn prepare_clip(decoded: &Decoded, trim_start_ms: u64, trim_end_ms: Option<u64>) -> anyhow::Result<ClipPcm> {
    let frames = decoded.frames();
    let start = ms_to_frames(trim_start_ms, decoded.rate).min(frames);
    let end = trim_end_ms
        .map(|ms| ms_to_frames(ms, decoded.rate))
        .unwrap_or(frames)
        .clamp(start, frames)
        .min(start + ms_to_frames(MAX_CLIP_MS, decoded.rate));
    if end <= start {
        bail!("the trimmed clip is empty");
    }
    let ch = decoded.channels;
    let stereo = to_stereo(&decoded.samples[start * ch..end * ch], ch);
    let mut out = resample::resample_interleaved(&stereo, 2, decoded.rate, SAMPLE_RATE)?;
    apply_edge_fades(&mut out);
    Ok(ClipPcm::from_interleaved_stereo(out))
}

fn apply_edge_fades(stereo: &mut [f32]) {
    let frames = stereo.len() / 2;
    let fade = (ms_to_frames(EDGE_FADE_MS, SAMPLE_RATE)).min(frames / 2);
    for i in 0..fade {
        let g = i as f32 / fade as f32;
        stereo[i * 2] *= g;
        stereo[i * 2 + 1] *= g;
        let j = frames - 1 - i;
        stereo[j * 2] *= g;
        stereo[j * 2 + 1] *= g;
    }
}

/// Decode a library file and prepare it for playback. Only the trimmed
/// range is decoded. Also returns the file's duration if known.
pub fn load_clip(path: &Path, trim_start_ms: u64, trim_end_ms: Option<u64>) -> anyhow::Result<(ClipPcm, Option<u64>)> {
    let (decoded, total_ms) = decode_range(path, trim_start_ms, trim_end_ms)?;
    Ok((prepare_clip(&decoded, 0, None)?, total_ms))
}

/// Save a clip as 16-bit 48 kHz stereo WAV (used for trimmed downloads).
pub fn write_wav(path: &Path, pcm: &ClipPcm) -> anyhow::Result<()> {
    let spec = hound::WavSpec { channels: 2, sample_rate: SAMPLE_RATE, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
    let mut writer = hound::WavWriter::create(path, spec).with_context(|| format!("creating {}", path.display()))?;
    for &s in pcm.samples() {
        writer.write_sample((s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16)?;
    }
    writer.finalize()?;
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use std::path::PathBuf;

    use super::*;

    /// Write a sine WAV for tests.
    pub fn sine_wav(name: &str, rate: u32, channels: u16, secs: f32, amp: f32) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("soundbored-decode-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        let spec = hound::WavSpec { channels, sample_rate: rate, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
        let mut w = hound::WavWriter::create(&path, spec).unwrap();
        for i in 0..(rate as f32 * secs) as usize {
            let v = (i as f32 * 440.0 * std::f32::consts::TAU / rate as f32).sin() * amp;
            for _ in 0..channels {
                w.write_sample((v * i16::MAX as f32) as i16).unwrap();
            }
        }
        w.finalize().unwrap();
        path
    }

    #[test]
    fn decodes_wav_and_reports_format() {
        let path = sine_wav("mono44.wav", 44_100, 1, 1.0, 0.5);
        let d = decode_file(&path).unwrap();
        assert_eq!((d.channels, d.rate, d.frames()), (1, 44_100, 44_100));
        assert_eq!(d.duration_ms(), 1000);
        let peaks = d.peaks(10);
        assert_eq!(peaks.len(), 10);
        assert!(peaks.iter().all(|&p| (0.45..=0.51).contains(&p)), "{peaks:?}");
    }

    #[test]
    fn prepares_stereo_48k_clip_with_trim() {
        let path = sine_wav("stereo44.wav", 44_100, 2, 2.0, 0.5);
        let (pcm, duration) = load_clip(&path, 500, Some(1500)).unwrap();
        assert_eq!(duration, Some(2000));
        let frames = pcm.frames() as i64;
        assert!((frames - 48_000).abs() <= 2, "{frames}");
        // Edge fades start and end at silence.
        assert!(pcm.samples()[0].abs() < 1e-3);
        assert!(pcm.samples()[pcm.samples().len() - 1].abs() < 0.02);
    }

    #[test]
    fn clip_length_is_capped() {
        let path = sine_wav("long.wav", 8_000, 1, 40.0, 0.1);
        let (pcm, _) = load_clip(&path, 0, None).unwrap();
        assert_eq!(pcm.duration_ms(), MAX_CLIP_MS);
    }

    #[test]
    fn scan_reports_duration_and_block_peaks() {
        let path = sine_wav("scan.wav", 22_050, 2, 3.0, 0.5);
        let scan = scan_file(&path).unwrap();
        assert_eq!(scan.duration_ms, 3000);
        assert!((300..=301).contains(&scan.peaks.len()), "{}", scan.peaks.len());
        assert!(scan.peaks.iter().all(|&p| (0.45..=0.51).contains(&p)));
    }

    #[test]
    fn decode_range_stops_at_the_end_of_the_selection() {
        let path = sine_wav("range.wav", 8_000, 1, 10.0, 0.5);
        let (d, total) = decode_range(&path, 2_000, Some(2_500)).unwrap();
        assert_eq!(total, Some(10_000));
        assert_eq!(d.frames(), 4_000);
    }

    #[test]
    fn rejects_empty_trim_and_garbage() {
        let path = sine_wav("short.wav", 8_000, 1, 0.5, 0.1);
        assert!(load_clip(&path, 400, Some(300)).is_err());
        assert!(decode_bytes(b"definitely not audio".to_vec(), Some("mp3")).is_err());
    }

    #[test]
    fn wav_round_trip() {
        let pcm = ClipPcm::from_interleaved_stereo(vec![0.25; 4800 * 2]);
        let dir = std::env::temp_dir().join(format!("soundbored-wav-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("out.wav");
        write_wav(&path, &pcm).unwrap();
        let d = decode_file(&path).unwrap();
        assert_eq!((d.channels, d.rate, d.frames()), (2, SAMPLE_RATE, 4800));
        assert!((d.samples[100] - 0.25).abs() < 1e-3);
    }
}

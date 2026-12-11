//! The user's clip library: metadata in `library.json`, audio files in `clips/`.

use std::fs;
use std::hash::{BuildHasher, Hasher};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, bail};
use serde::{Deserialize, Serialize};

use crate::config::write_atomic;

pub type ClipId = String;
pub type TagId = u32;

/// Longest tag name, in characters.
pub const MAX_TAG_LEN: usize = 32;

/// New tags start neutral grey; colour is opt-in. Keys bound to untagged
/// clips are drawn in this grey too.
pub const DEFAULT_TAG_COLOR: [u8; 3] = [0x8A, 0x8F, 0x9C];

/// Suggested tag colours (one-click swatches in the Tags window).
pub const TAG_PALETTE: [[u8; 3]; 10] = [
    [0x6E, 0x9B, 0xFF],
    [0xF2, 0x8C, 0x5B],
    [0x5C, 0xC9, 0x8B],
    [0xE0, 0x6C, 0xC0],
    [0xE8, 0xC1, 0x4F],
    [0x4F, 0xC4, 0xD8],
    [0xB0, 0x8B, 0xF5],
    [0xE8, 0x5D, 0x6A],
    [0x9C, 0xC2, 0x4D],
    [0xC8, 0x9B, 0x6E],
];

/// A user-defined label that clips can carry.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Tag {
    pub id: TagId,
    pub name: String,
    #[serde(default = "default_tag_color")]
    pub color: [u8; 3],
}

fn default_tag_color() -> [u8; 3] {
    DEFAULT_TAG_COLOR
}

/// File extensions we can import and decode.
pub const SUPPORTED_EXTENSIONS: &[&str] = &["mp3", "wav", "ogg", "oga", "flac", "m4a", "mp4", "aac"];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClipSource {
    #[default]
    Local,
    MyInstants,
    YtDlp,
    /// Cut from someone talking in voice chat (player clips).
    VoiceChat,
}

impl ClipSource {
    pub fn label(self) -> &'static str {
        match self {
            ClipSource::Local => "Local file",
            ClipSource::MyInstants => "MyInstants",
            ClipSource::YtDlp => "yt-dlp",
            ClipSource::VoiceChat => "Voice chat",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Clip {
    pub id: ClipId,
    pub name: String,
    /// File name inside the clips folder.
    pub file: String,
    #[serde(default)]
    pub source: ClipSource,
    #[serde(default)]
    pub source_url: Option<String>,
    #[serde(default)]
    pub duration_ms: u64,
    #[serde(default)]
    pub trim_start_ms: u64,
    #[serde(default)]
    pub trim_end_ms: Option<u64>,
    /// User gain in dB.
    #[serde(default)]
    pub gain_db: f32,
    /// Gain that brings the clip to the loudness target, measured on import.
    #[serde(default)]
    pub loudness_gain_db: Option<f32>,
    #[serde(default)]
    pub added_unix: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<TagId>,
    /// What was said, for clips cut from voice chat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transcript: Option<String>,
}

impl Clip {
    /// Linear playback gain.
    pub fn linear_gain(&self, normalize: bool) -> f32 {
        let norm = if normalize { self.loudness_gain_db.unwrap_or(0.0) } else { 0.0 };
        db_to_linear(self.gain_db + norm)
    }

    pub fn path(&self, clips_dir: &Path) -> PathBuf {
        clips_dir.join(&self.file)
    }

    /// Length after trimming.
    pub fn trimmed_ms(&self) -> u64 {
        let end = self.trim_end_ms.unwrap_or(self.duration_ms).min(self.duration_ms.max(1));
        end.saturating_sub(self.trim_start_ms)
    }
}

pub fn db_to_linear(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Library {
    #[serde(default)]
    pub clips: Vec<Clip>,
    #[serde(default)]
    pub tags: Vec<Tag>,
}

impl Library {
    pub fn load_or_default(path: &Path) -> Library {
        match fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_else(|e| {
                tracing::warn!("library is invalid ({e}); keeping a backup and starting empty");
                let _ = fs::copy(path, path.with_extension("json.bad"));
                Library::default()
            }),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Library::default(),
            Err(e) => {
                tracing::warn!("cannot read library ({e})");
                Library::default()
            }
        }
    }

    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        let text = serde_json::to_string_pretty(self)?;
        write_atomic(path, text.as_bytes()).with_context(|| format!("writing {}", path.display()))
    }

    pub fn get(&self, id: &str) -> Option<&Clip> {
        self.clips.iter().find(|c| c.id == id)
    }

    pub fn get_mut(&mut self, id: &str) -> Option<&mut Clip> {
        self.clips.iter_mut().find(|c| c.id == id)
    }

    pub fn find_by_url(&self, url: &str) -> Option<&Clip> {
        self.clips.iter().find(|c| c.source_url.as_deref() == Some(url))
    }

    /// Removes the entry and deletes its audio file.
    pub fn remove(&mut self, id: &str, clips_dir: &Path) -> Option<Clip> {
        let idx = self.clips.iter().position(|c| c.id == id)?;
        let clip = self.clips.remove(idx);
        let _ = fs::remove_file(clip.path(clips_dir));
        Some(clip)
    }

    /// Removes the entry and moves its audio file into `trash_dir`, so
    /// [`Library::restore`] can bring it back. Returns its old position.
    pub fn remove_to_trash(&mut self, id: &str, clips_dir: &Path, trash_dir: &Path) -> Option<(usize, Clip)> {
        let idx = self.clips.iter().position(|c| c.id == id)?;
        let clip = self.clips.remove(idx);
        let from = clip.path(clips_dir);
        if fs::create_dir_all(trash_dir).is_ok() && fs::rename(&from, trash_dir.join(&clip.file)).is_err() {
            // Can't move it: leave the file where it is, so restoring still works.
            tracing::warn!("couldn't move {} to the trash", from.display());
        }
        Some((idx, clip))
    }

    /// Put a clip removed by [`Library::remove_to_trash`] back at `index`.
    pub fn restore(&mut self, clip: Clip, index: usize, clips_dir: &Path, trash_dir: &Path) -> anyhow::Result<()> {
        let trashed = trash_dir.join(&clip.file);
        let home = clip.path(clips_dir);
        if trashed.exists() {
            fs::rename(&trashed, &home).with_context(|| format!("restoring {}", home.display()))?;
        }
        if !home.exists() {
            bail!("the audio file for “{}” is gone", clip.name);
        }
        if self.get(&clip.id).is_none() {
            let index = index.min(self.clips.len());
            self.clips.insert(index, clip);
        }
        Ok(())
    }

    /// Delete everything in the trash (run at start-up: undo doesn't survive a restart).
    pub fn purge_trash(trash_dir: &Path) {
        if let Ok(entries) = fs::read_dir(trash_dir) {
            for e in entries.flatten() {
                let _ = fs::remove_file(e.path());
            }
        }
    }

    /// Case-insensitive search, newest clips first. Every word must appear
    /// in the name or start one of the clip's tag names; a `#word` must start
    /// a tag name. The clip must also carry every tag in `required`.
    pub fn search(&self, query: &str, required: &[TagId]) -> Vec<&Clip> {
        let terms: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        let mut hits: Vec<&Clip> = self
            .clips
            .iter()
            .filter(|c| required.iter().all(|t| c.tags.contains(t)))
            .filter(|c| {
                let name = c.name.to_lowercase();
                let tags: Vec<String> = self.clip_tag_names(c).iter().map(|t| t.to_lowercase()).collect();
                terms.iter().all(|t| match t.strip_prefix('#') {
                    Some(tag) => tags.iter().any(|n| n.starts_with(tag)),
                    None => name.contains(t.as_str()) || tags.iter().any(|n| n.starts_with(t.as_str())),
                })
            })
            .collect();
        hits.sort_by(|a, b| b.added_unix.cmp(&a.added_unix).then_with(|| a.name.cmp(&b.name)));
        hits
    }

    // ----- tags -------------------------------------------------------------

    pub fn tag(&self, id: TagId) -> Option<&Tag> {
        self.tags.iter().find(|t| t.id == id)
    }

    /// Case-insensitive lookup by (cleaned) name.
    pub fn tag_by_name(&self, name: &str) -> Option<&Tag> {
        let name = clean_tag_name(name)?;
        let lower = name.to_lowercase();
        self.tags.iter().find(|t| t.name.to_lowercase() == lower)
    }

    /// A clip's tags in the clip's own order (the first is its primary tag).
    pub fn clip_tags(&self, clip: &Clip) -> Vec<&Tag> {
        clip.tags.iter().filter_map(|&id| self.tag(id)).collect()
    }

    /// Names of a clip's tags, in the clip's order.
    pub fn clip_tag_names(&self, clip: &Clip) -> Vec<&str> {
        self.clip_tags(clip).into_iter().map(|t| t.name.as_str()).collect()
    }

    /// The clip's first tag: it colours the clip's key on the HUD.
    pub fn primary_tag(&self, clip: &Clip) -> Option<&Tag> {
        self.clip_tags(clip).into_iter().next()
    }

    /// Move one of a clip's tags to position `to` (clamped; 0 = primary).
    pub fn move_clip_tag(&mut self, clip: &str, tag: TagId, to: usize) {
        let Some(c) = self.get_mut(clip) else { return };
        let Some(from) = c.tags.iter().position(|&t| t == tag) else { return };
        let t = c.tags.remove(from);
        let to = to.min(c.tags.len());
        c.tags.insert(to, t);
    }

    pub fn tag_count(&self, id: TagId) -> usize {
        self.clips.iter().filter(|c| c.tags.contains(&id)).count()
    }

    pub fn create_tag(&mut self, name: &str) -> anyhow::Result<TagId> {
        let Some(name) = clean_tag_name(name) else { bail!("tag names can't be empty") };
        if self.tag_by_name(&name).is_some() {
            bail!("there's already a tag called “{name}”");
        }
        let id = self.tags.iter().map(|t| t.id).max().map_or(1, |m| m + 1);
        self.tags.push(Tag { id, name, color: DEFAULT_TAG_COLOR });
        Ok(id)
    }

    /// The tag with this name, created if it doesn't exist yet.
    pub fn ensure_tag(&mut self, name: &str) -> Option<TagId> {
        if let Some(t) = self.tag_by_name(name) {
            return Some(t.id);
        }
        self.create_tag(name).ok()
    }

    pub fn rename_tag(&mut self, id: TagId, name: &str) -> anyhow::Result<()> {
        let Some(name) = clean_tag_name(name) else { bail!("tag names can't be empty") };
        if self.tag_by_name(&name).is_some_and(|t| t.id != id) {
            bail!("there's already a tag called “{name}”");
        }
        let tag = self.tags.iter_mut().find(|t| t.id == id).context("no such tag")?;
        tag.name = name;
        Ok(())
    }

    /// Removes the tag from the list and from every clip.
    pub fn delete_tag(&mut self, id: TagId) {
        self.tags.retain(|t| t.id != id);
        for c in &mut self.clips {
            c.tags.retain(|&t| t != id);
        }
    }

    /// Add (`on`) or remove a tag from a clip. Unknown tags are ignored.
    pub fn set_clip_tag(&mut self, clip: &str, tag: TagId, on: bool) {
        if self.tag(tag).is_none() {
            return;
        }
        if let Some(c) = self.get_mut(clip) {
            match (on, c.tags.contains(&tag)) {
                (true, false) => c.tags.push(tag),
                (false, true) => c.tags.retain(|&t| t != tag),
                _ => {}
            }
        }
    }

    /// Store `bytes` as a new clip file and add an entry for it.
    pub fn add_bytes(
        &mut self,
        clips_dir: &Path,
        bytes: &[u8],
        ext: &str,
        name: &str,
        source: ClipSource,
        source_url: Option<String>,
    ) -> anyhow::Result<ClipId> {
        let ext = ext.trim_start_matches('.').to_ascii_lowercase();
        if !SUPPORTED_EXTENSIONS.contains(&ext.as_str()) {
            bail!("unsupported audio format: .{ext}");
        }
        fs::create_dir_all(clips_dir)?;
        let id = new_clip_id();
        let file = format!("{id}.{ext}");
        fs::write(clips_dir.join(&file), bytes).context("saving clip file")?;
        self.clips.push(Clip {
            id: id.clone(),
            name: clean_name(name),
            file,
            source,
            source_url,
            duration_ms: 0,
            trim_start_ms: 0,
            trim_end_ms: None,
            gain_db: 0.0,
            loudness_gain_db: None,
            added_unix: unix_now(),
            tags: Vec::new(),
            transcript: None,
        });
        Ok(id)
    }

    /// Copy a local file into the library.
    pub fn add_file(&mut self, clips_dir: &Path, src: &Path) -> anyhow::Result<ClipId> {
        let ext = src.extension().and_then(|e| e.to_str()).context("file has no extension")?;
        let name = src.file_stem().and_then(|s| s.to_str()).unwrap_or("clip");
        let bytes = fs::read(src).with_context(|| format!("reading {}", src.display()))?;
        self.add_bytes(clips_dir, &bytes, ext, name, ClipSource::Local, None)
    }
}

/// Trim, drop a leading `#`, collapse whitespace and cap the length of a
/// tag name. `None` if nothing is left.
pub fn clean_tag_name(name: &str) -> Option<String> {
    let name = name.trim().trim_start_matches('#');
    let collapsed = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let out: String = collapsed.chars().take(MAX_TAG_LEN).collect();
    (!out.is_empty()).then_some(out)
}

/// Trim, collapse whitespace and cap length of a display name.
pub fn clean_name(name: &str) -> String {
    let collapsed = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out: String = collapsed.chars().take(80).collect();
    if out.is_empty() {
        out = "Untitled clip".to_string();
    }
    out
}

pub fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// 12 hex chars; unique enough for a personal library.
pub fn new_clip_id() -> ClipId {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let mut h = std::hash::RandomState::new().build_hasher();
    h.write_u128(SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
    h.write_u64(COUNTER.fetch_add(1, Ordering::Relaxed));
    format!("{:012x}", h.finish() & 0xFFFF_FFFF_FFFF)
}

#[cfg(test)]
mod tests {
    #[test]
    fn deleted_clips_go_to_the_trash_and_come_back() {
        let dir = std::env::temp_dir().join(format!("soundbored-trash-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let (clips, trash) = (dir.join("clips"), dir.join("trash"));
        fs::create_dir_all(&clips).unwrap();
        let src = dir.join("a.wav");
        fs::write(&src, b"RIFF0000WAVEfake").unwrap();
        let mut lib = Library::default();
        let first = lib.add_file(&clips, &src).unwrap();
        let second = lib.add_file(&clips, &src).unwrap();
        let file = lib.get(&first).unwrap().path(&clips);
        assert!(file.exists());

        let (index, clip) = lib.remove_to_trash(&first, &clips, &trash).unwrap();
        assert_eq!(index, 0);
        assert!(!file.exists() && trash.join(&clip.file).exists(), "file moved to the trash");
        assert!(lib.get(&first).is_none());

        lib.restore(clip.clone(), index, &clips, &trash).unwrap();
        assert!(file.exists(), "file back in the clips folder");
        assert_eq!(lib.clips[0].id, first, "back in its old position");
        assert_eq!(lib.clips[1].id, second);
        // Restoring twice doesn't duplicate it.
        lib.restore(clip, index, &clips, &trash).unwrap();
        assert_eq!(lib.clips.len(), 2);

        let (_, gone) = lib.remove_to_trash(&second, &clips, &trash).unwrap();
        Library::purge_trash(&trash);
        assert!(lib.restore(gone, 0, &clips, &trash).is_err(), "purged clips can't come back");
    }

    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("soundbored-lib-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn add_search_save_load_remove() {
        let dir = temp_dir("roundtrip");
        let clips = dir.join("clips");
        let mut lib = Library::default();
        let a = lib.add_bytes(&clips, b"ID3", "MP3", "  Bruh   sound ", ClipSource::MyInstants, Some("https://x/bruh.mp3".into())).unwrap();
        let b = lib.add_bytes(&clips, b"RIFF", "wav", "Air horn", ClipSource::Local, None).unwrap();
        assert_ne!(a, b);
        assert_eq!(lib.get(&a).unwrap().name, "Bruh sound");
        assert!(clips.join(format!("{a}.mp3")).exists());

        assert_eq!(lib.search("BRUH", &[]).len(), 1);
        assert_eq!(lib.search("air horn", &[]).len(), 1);
        assert_eq!(lib.search("horn bruh", &[]).len(), 0);
        assert_eq!(lib.search("", &[]).len(), 2);
        assert!(lib.find_by_url("https://x/bruh.mp3").is_some());

        let path = dir.join("library.json");
        lib.save(&path).unwrap();
        let loaded = Library::load_or_default(&path);
        assert_eq!(loaded, lib);

        lib.remove(&a, &clips).unwrap();
        assert!(!clips.join(format!("{a}.mp3")).exists());
        assert!(lib.get(&a).is_none());
    }

    #[test]
    fn rejects_unsupported_formats() {
        let dir = temp_dir("reject");
        let mut lib = Library::default();
        assert!(lib.add_bytes(&dir, b"x", "exe", "bad", ClipSource::Local, None).is_err());
        assert!(lib.clips.is_empty());
    }

    #[test]
    fn gain_and_trim_math() {
        let mut c = Clip {
            id: "x".into(),
            name: "x".into(),
            file: "x.wav".into(),
            source: ClipSource::Local,
            source_url: None,
            duration_ms: 5_000,
            trim_start_ms: 1_000,
            trim_end_ms: Some(3_500),
            gain_db: -6.0,
            loudness_gain_db: Some(6.0),
            added_unix: 0,
            tags: vec![],
            transcript: None,
        };
        assert!((c.linear_gain(true) - 1.0).abs() < 1e-6);
        assert!((c.linear_gain(false) - 0.501).abs() < 1e-3);
        assert_eq!(c.trimmed_ms(), 2_500);
        c.trim_end_ms = None;
        assert_eq!(c.trimmed_ms(), 4_000);
    }

    #[test]
    fn tags_create_rename_delete_and_filter() {
        let dir = temp_dir("tags");
        let clips = dir.join("clips");
        let mut lib = Library::default();
        let bruh = lib.add_bytes(&clips, b"x", "mp3", "Bruh", ClipSource::MyInstants, None).unwrap();
        let boom = lib.add_bytes(&clips, b"x", "mp3", "Vine boom", ClipSource::MyInstants, None).unwrap();

        let pga = lib.create_tag("  #PGA ").unwrap();
        assert_eq!(lib.tag(pga).unwrap().name, "PGA");
        assert!(lib.create_tag("pga").is_err(), "names are unique ignoring case");
        assert!(lib.create_tag(" # ").is_err());
        assert_eq!(lib.ensure_tag("Pga"), Some(pga));
        let memes = lib.ensure_tag("memes").unwrap();
        assert_ne!(memes, pga);
        assert_eq!(lib.tag(memes).unwrap().color, DEFAULT_TAG_COLOR, "new tags start grey");
        assert_eq!(lib.tag(pga).unwrap().color, DEFAULT_TAG_COLOR);

        lib.set_clip_tag(&bruh, pga, true);
        lib.set_clip_tag(&bruh, pga, true); // no duplicates
        lib.set_clip_tag(&bruh, memes, true);
        lib.set_clip_tag(&boom, memes, true);
        lib.set_clip_tag(&boom, 999, true); // unknown tag ignored
        assert_eq!(lib.get(&bruh).unwrap().tags, vec![pga, memes]);
        assert_eq!(lib.get(&boom).unwrap().tags, vec![memes]);
        assert_eq!(lib.tag_count(memes), 2);

        // Plain words match names or tag names; #word must be a tag.
        let ids = |v: Vec<&Clip>| v.into_iter().map(|c| c.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(lib.search("pga", &[])), vec![bruh.clone()]);
        assert_eq!(ids(lib.search("#mem", &[])).len(), 2);
        assert_eq!(ids(lib.search("#boom", &[])).len(), 0, "#word only matches tags");
        assert_eq!(ids(lib.search("boom", &[memes])), vec![boom.clone()]);
        assert_eq!(ids(lib.search("", &[pga, memes])), vec![bruh.clone()]);

        // Clip order is kept and can be changed; the first tag is primary.
        lib.move_clip_tag(&bruh, memes, 0);
        assert_eq!(lib.get(&bruh).unwrap().tags, vec![memes, pga]);
        assert_eq!(lib.primary_tag(lib.get(&bruh).unwrap()).unwrap().id, memes);
        lib.move_clip_tag(&bruh, memes, 99);
        assert_eq!(lib.get(&bruh).unwrap().tags, vec![pga, memes], "clamped to the end");
        lib.move_clip_tag(&bruh, 999, 0); // not on the clip: ignored
        assert_eq!(lib.primary_tag(lib.get(&bruh).unwrap()).unwrap().id, pga);
        assert!(lib.primary_tag(lib.get(&boom).unwrap()).is_some_and(|t| t.id == memes));

        assert!(lib.rename_tag(memes, "PGA").is_err());
        lib.rename_tag(memes, "Classics").unwrap();
        assert_eq!(lib.clip_tag_names(lib.get(&bruh).unwrap()), vec!["PGA", "Classics"]);

        lib.delete_tag(pga);
        assert!(lib.tag(pga).is_none());
        assert_eq!(lib.get(&bruh).unwrap().tags, vec![memes]);
        assert_eq!(lib.ensure_tag("pga"), Some(memes + 1), "ids are not reused while others exist");

        let path = dir.join("library.json");
        lib.save(&path).unwrap();
        assert_eq!(Library::load_or_default(&path), lib);
    }

    #[test]
    fn old_library_files_still_load() {
        let json = r#"{"clips":[{"id":"a","name":"Bruh","file":"a.mp3","source":"MyInstants"}]}"#;
        let lib: Library = serde_json::from_str(json).unwrap();
        assert!(lib.tags.is_empty());
        assert!(lib.clips[0].tags.is_empty() && lib.clips[0].transcript.is_none());
        // Untagged clips don't grow new fields on disk.
        let out = serde_json::to_string(&lib).unwrap();
        assert!(!out.contains("\"transcript\""), "{out}");
        assert_eq!(out.matches("\"tags\"").count(), 1, "only the library-level list: {out}");
    }

    #[test]
    fn ids_are_unique_and_names_cleaned() {
        let ids: std::collections::HashSet<_> = (0..1000).map(|_| new_clip_id()).collect();
        assert_eq!(ids.len(), 1000);
        assert_eq!(clean_name("   "), "Untitled clip");
        assert_eq!(clean_name(&"a".repeat(200)).len(), 80);
        assert_eq!(clean_tag_name("  ##funny   moments "), Some("funny moments".into()));
        assert_eq!(clean_tag_name(&"t".repeat(50)).unwrap().len(), MAX_TAG_LEN);
        assert_eq!(clean_tag_name("#"), None);
    }
}

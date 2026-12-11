//! The in-memory feed of player-clip suggestions, and the HUD's selection
//! over it. Nothing here touches the disk.

use std::sync::Arc;

use super::dsp::PER_MS;
use super::segment::same_text;

/// A cut sound bite waiting in the feed.
#[derive(Debug)]
pub struct Bite {
    pub id: u64,
    pub text: String,
    /// App it was heard in ("Discord").
    pub app: String,
    /// Mono 16-bit at 48 kHz.
    pub pcm: Arc<[i16]>,
    /// When it was heard, in the feed clock's milliseconds.
    pub heard_ms: u64,
    /// When it was heard (for "12s ago" labels).
    pub heard_at: std::time::Instant,
}

impl Bite {
    pub fn duration_ms(&self) -> u64 {
        self.pcm.len() as u64 / PER_MS
    }
}

/// Bites with the same text within this window are duplicates.
pub const DEDUPE_MS: u64 = 10_000;

pub struct FeedStore {
    /// Newest first.
    items: Vec<Arc<Bite>>,
    cap: usize,
    keep_ms: u64,
}

impl FeedStore {
    pub fn new(cap: usize, keep_ms: u64) -> Self {
        Self { items: Vec::new(), cap: cap.max(1), keep_ms }
    }

    pub fn set_limits(&mut self, cap: usize, keep_ms: u64) {
        self.cap = cap.max(1);
        self.keep_ms = keep_ms;
        self.items.truncate(self.cap);
    }

    pub fn items(&self) -> &[Arc<Bite>] {
        &self.items
    }

    /// Adds a bite unless the same text was heard very recently.
    pub fn push(&mut self, bite: Bite) -> bool {
        let dup =
            self.items.iter().take_while(|b| bite.heard_ms.saturating_sub(b.heard_ms) < DEDUPE_MS).any(|b| same_text(&b.text, &bite.text));
        if dup {
            return false;
        }
        self.items.insert(0, Arc::new(bite));
        self.items.truncate(self.cap);
        true
    }

    /// Drops bites older than the keep time. True if anything changed.
    pub fn expire(&mut self, now_ms: u64) -> bool {
        let before = self.items.len();
        self.items.retain(|b| now_ms.saturating_sub(b.heard_ms) < self.keep_ms);
        self.items.len() != before
    }

    pub fn dismiss(&mut self, id: u64) -> bool {
        let before = self.items.len();
        self.items.retain(|b| b.id != id);
        self.items.len() != before
    }

    pub fn clear(&mut self) {
        self.items.clear();
    }
}

/// The HUD feed view's selection. Holds bite ids, so dismissing or
/// expiring a bite elsewhere never shifts the selection onto another one.
#[derive(Default)]
pub struct FeedSession {
    ids: Vec<u64>,
    selected: usize,
}

impl FeedSession {
    /// Start over on the current feed, newest selected.
    pub fn open(&mut self, items: &[Arc<Bite>]) {
        self.ids = items.iter().map(|b| b.id).collect();
        self.selected = 0;
    }

    /// Bites still in the feed, in session order, and the selected index.
    pub fn visible(&mut self, items: &[Arc<Bite>]) -> (Vec<Arc<Bite>>, usize) {
        let selected_id = self.ids.get(self.selected).copied();
        self.ids.retain(|id| items.iter().any(|b| b.id == *id));
        // Keep the same bite selected, or the one that took its place.
        if let Some(id) = selected_id
            && let Some(i) = self.ids.iter().position(|x| *x == id)
        {
            self.selected = i;
        }
        self.selected = self.selected.min(self.ids.len().saturating_sub(1));
        let list = self.ids.iter().filter_map(|id| items.iter().find(|b| b.id == *id).cloned()).collect();
        (list, self.selected)
    }

    pub fn step(&mut self, delta: i8) {
        if self.ids.is_empty() {
            return;
        }
        let last = self.ids.len() as i64 - 1;
        self.selected = (self.selected as i64 + delta as i64).clamp(0, last) as usize;
    }

    pub fn current(&mut self, items: &[Arc<Bite>]) -> Option<Arc<Bite>> {
        let (list, i) = self.visible(items);
        list.get(i).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bite(id: u64, text: &str, at: u64) -> Bite {
        Bite {
            id,
            text: text.into(),
            app: "Discord".into(),
            pcm: Arc::from(vec![0i16; 48 * 500]),
            heard_ms: at,
            heard_at: std::time::Instant::now(),
        }
    }

    #[test]
    fn newest_first_capped_and_deduped() {
        let mut f = FeedStore::new(3, 600_000);
        assert!(f.push(bite(1, "no way", 0)));
        assert!(!f.push(bite(2, "No way!", 5_000)), "same words within 10 s");
        assert!(f.push(bite(3, "no way", 15_000)), "but fine later");
        assert!(f.push(bite(4, "bruh", 16_000)));
        assert!(f.push(bite(5, "who has the bomb", 17_000)));
        let ids: Vec<u64> = f.items().iter().map(|b| b.id).collect();
        assert_eq!(ids, vec![5, 4, 3], "capped at 3, newest first");
        assert_eq!(f.items()[0].duration_ms(), 500);
    }

    #[test]
    fn expiry_and_dismissal() {
        let mut f = FeedStore::new(10, 60_000);
        f.push(bite(1, "a", 0));
        f.push(bite(2, "b", 50_000));
        assert!(!f.expire(59_999));
        assert!(f.expire(60_000));
        assert_eq!(f.items().len(), 1);
        assert!(f.dismiss(2));
        assert!(!f.dismiss(2));
        assert!(f.items().is_empty());
    }

    #[test]
    fn session_selection_survives_feed_changes() {
        let mut f = FeedStore::new(10, 600_000);
        for (i, t) in ["a", "b", "c", "d"].iter().enumerate() {
            f.push(bite(i as u64 + 1, t, i as u64 * 20_000));
        }
        let mut s = FeedSession::default();
        s.open(f.items());
        assert_eq!(s.current(f.items()).unwrap().id, 4, "newest selected");
        s.step(2);
        assert_eq!(s.current(f.items()).unwrap().id, 2);
        // A new bite arriving doesn't move the selection.
        f.push(bite(9, "new", 200_000));
        let (list, i) = s.visible(f.items());
        assert_eq!((list.len(), list[i].id), (4, 2), "the session keeps its own list");
        // Dismissing the selected bite selects its neighbour.
        f.dismiss(2);
        assert_eq!(s.current(f.items()).unwrap().id, 1);
        s.step(-9);
        assert_eq!(s.current(f.items()).unwrap().id, 4);
        f.clear();
        assert!(s.current(f.items()).is_none());
        s.step(1);
    }
}

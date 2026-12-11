//! Cuts one transcribed utterance into sound bites, and rejects likely
//! speech-to-text hallucinations. Pure: times are milliseconds relative to
//! the start of the utterance audio.

/// One word with timing (ms from the utterance start) and confidence.
#[derive(Clone, Debug, PartialEq)]
pub struct Word {
    pub text: String,
    pub start_ms: u32,
    pub end_ms: u32,
    /// Lowest token probability in the word (0–1).
    pub p: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Transcript {
    pub words: Vec<Word>,
    /// Highest no-speech probability of any segment.
    pub no_speech: f32,
    /// Mean token log-probability.
    pub avg_logprob: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct SegmentConfig {
    pub min_ms: u32,
    pub max_ms: u32,
    /// A gap this long between words ends a phrase.
    pub pause_ms: u32,
    /// Phrases are only merged across gaps shorter than this.
    pub merge_gap_ms: u32,
    pub pre_pad_ms: u32,
    pub post_pad_ms: u32,
}

impl Default for SegmentConfig {
    fn default() -> Self {
        Self { min_ms: 400, max_ms: 6_000, pause_ms: 350, merge_gap_ms: 700, pre_pad_ms: 120, post_pad_ms: 200 }
    }
}

/// A bite to cut, relative to the utterance start. `end_ms` may run past
/// the utterance (into the silence after it).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BiteSpan {
    pub start_ms: u32,
    pub end_ms: u32,
    pub text: String,
}

const FILLERS: &[&str] = &["um", "uh", "umm", "uhh", "hmm", "hm", "mm", "mhm", "mmm", "ah", "er", "erm", "eh"];

/// Stock phrases Whisper produces from noise or silence.
const HALLUCINATIONS: &[&str] = &[
    "thank you",
    "thanks for watching",
    "thank you for watching",
    "thank you so much for watching",
    "please subscribe",
    "like and subscribe",
    "thanks for watching and please subscribe",
    "subtitles by the amaraorg community",
    "you",
    "bye",
    "the end",
];

/// Lowercase letters, digits, apostrophes and single spaces only.
fn normalize(text: &str) -> String {
    let kept: String = text
        .chars()
        .filter_map(|c| {
            if c.is_alphanumeric() || c == '\'' {
                Some(c.to_lowercase().next().unwrap_or(c))
            } else if c.is_whitespace() || c == '-' {
                Some(' ')
            } else {
                None
            }
        })
        .collect();
    kept.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Bracketed annotations (`[BLANK_AUDIO]`, `(laughs)`, `*music*`) and
/// symbol-only tokens aren't words anyone said.
fn is_annotation(text: &str) -> bool {
    let t = text.trim();
    t.is_empty()
        || t.starts_with('[')
        || t.starts_with('(')
        || t.starts_with('*')
        || t.starts_with('♪')
        || !t.chars().any(char::is_alphanumeric)
}

fn spoken_words(t: &Transcript) -> Vec<&Word> {
    t.words.iter().filter(|w| !is_annotation(&w.text)).collect()
}

/// Same text, ignoring case and punctuation (for duplicate detection).
pub fn same_text(a: &str, b: &str) -> bool {
    normalize(a) == normalize(b)
}

/// Whether the transcript looks like real speech worth cutting.
pub fn accept(t: &Transcript) -> bool {
    let words = spoken_words(t);
    if words.is_empty() {
        return false;
    }
    let mean_p = words.iter().map(|w| w.p).sum::<f32>() / words.len() as f32;
    if mean_p < 0.35 || (t.no_speech > 0.6 && mean_p < 0.6) {
        return false;
    }
    let text = normalize(&words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" "));
    let stock_phrase = HALLUCINATIONS.contains(&text.as_str());
    !(stock_phrase && (t.no_speech > 0.3 || mean_p < 0.7))
}

fn is_filler_only(words: &[&Word]) -> bool {
    words.iter().all(|w| FILLERS.contains(&normalize(&w.text).as_str()))
}

fn ends_sentence(text: &str) -> bool {
    text.trim_end_matches(['"', '\'', ')']).ends_with(['.', '!', '?'])
}

/// Split `words` at its largest internal gap until every piece spans at
/// most `max_ms` (a single overlong word is left alone).
fn split_long<'a>(words: &[&'a Word], max_ms: u32, out: &mut Vec<Vec<&'a Word>>) {
    let span = words.last().unwrap().end_ms.saturating_sub(words[0].start_ms);
    if span <= max_ms || words.len() < 2 {
        out.push(words.to_vec());
        return;
    }
    let (cut, _) = (1..words.len())
        .map(|i| (i, words[i].start_ms.saturating_sub(words[i - 1].end_ms)))
        .max_by_key(|&(i, gap)| (gap, std::cmp::Reverse(i.abs_diff(words.len() / 2))))
        .unwrap();
    split_long(&words[..cut], max_ms, out);
    split_long(&words[cut..], max_ms, out);
}

/// Cut a transcribed utterance into bites.
///
/// `speech_start_ms`/`speech_end_ms` are the VAD's speech boundaries
/// within the utterance audio; they bound the outer edges of the first and
/// last bite (they're more precise than Whisper's word times).
pub fn bites(t: &Transcript, speech_start_ms: u32, speech_end_ms: u32, cfg: &SegmentConfig) -> Vec<BiteSpan> {
    let words = spoken_words(t);
    if words.is_empty() {
        return vec![];
    }
    // 1. Phrases: break after sentence ends and at pauses.
    let mut phrases: Vec<Vec<&Word>> = vec![];
    let mut current: Vec<&Word> = vec![];
    for (i, w) in words.iter().enumerate() {
        current.push(w);
        let gap = words.get(i + 1).map(|n| n.start_ms.saturating_sub(w.end_ms));
        if ends_sentence(&w.text) || gap.is_some_and(|g| g >= cfg.pause_ms) {
            phrases.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        phrases.push(current);
    }
    // 2. Overlong phrases split at their biggest gaps.
    let mut pieces = vec![];
    for p in &phrases {
        split_long(p, cfg.max_ms, &mut pieces);
    }
    // 3. Greedily merge neighbours while they fit and the gap is small.
    let mut groups: Vec<Vec<&Word>> = vec![];
    for piece in pieces {
        if let Some(last) = groups.last_mut() {
            let gap = piece[0].start_ms.saturating_sub(last.last().unwrap().end_ms);
            let span = piece.last().unwrap().end_ms.saturating_sub(last[0].start_ms);
            if gap < cfg.merge_gap_ms && span <= cfg.max_ms {
                last.extend(piece);
                continue;
            }
        }
        groups.push(piece);
    }
    // 4. Edges: outer edges from the VAD, inner cuts mid-gap.
    let n = groups.len();
    let mut spans = Vec::with_capacity(n);
    for (i, g) in groups.iter().enumerate() {
        let first = g[0];
        let last = *g.last().unwrap();
        let start = if i == 0 {
            speech_start_ms.min(first.start_ms).saturating_sub(cfg.pre_pad_ms)
        } else {
            let prev_end = groups[i - 1].last().unwrap().end_ms;
            let mid = prev_end + first.start_ms.saturating_sub(prev_end) / 2;
            mid.max(first.start_ms.saturating_sub(cfg.pre_pad_ms))
        };
        let end = if i + 1 == n {
            speech_end_ms.max(last.end_ms) + cfg.post_pad_ms
        } else {
            let next_start = groups[i + 1][0].start_ms;
            let mid = last.end_ms + next_start.saturating_sub(last.end_ms) / 2;
            mid.min(last.end_ms + cfg.post_pad_ms)
        };
        if is_filler_only(g) || end.saturating_sub(start) < cfg.min_ms {
            continue;
        }
        let text = g.iter().map(|w| w.text.trim()).collect::<Vec<_>>().join(" ");
        spans.push(BiteSpan { start_ms: start, end_ms: end, text });
    }
    spans
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(text: &str, start: u32, end: u32) -> Word {
        Word { text: text.into(), start_ms: start, end_ms: end, p: 0.9 }
    }

    fn t(words: Vec<Word>) -> Transcript {
        Transcript { words, no_speech: 0.05, avg_logprob: -0.3 }
    }

    #[test]
    fn a_short_utterance_is_one_bite_on_vad_edges() {
        let tr = t(vec![w("No", 260, 400), w("way!", 420, 700)]);
        let b = bites(&tr, 250, 720, &SegmentConfig::default());
        assert_eq!(b, vec![BiteSpan { start_ms: 130, end_ms: 920, text: "No way!".into() }]);
    }

    #[test]
    fn sentences_merge_until_the_max_then_split() {
        let tr = t(vec![
            w("No", 250, 400),
            w("way.", 420, 700),
            w("He", 900, 1000),
            w("just", 1010, 1200),
            w("did", 1210, 1400),
            w("that.", 1410, 1700),
        ]);
        let cfg = SegmentConfig::default();
        let b = bites(&tr, 250, 1700, &cfg);
        assert_eq!(b.len(), 1, "two short sentences fit one bite: {b:?}");
        assert_eq!(b[0].text, "No way. He just did that.");

        let tight = SegmentConfig { max_ms: 1_000, ..cfg };
        let b = bites(&tr, 250, 1700, &tight);
        assert_eq!(b.iter().map(|x| x.text.as_str()).collect::<Vec<_>>(), vec!["No way.", "He just did that."]);
        // The inner cut sits in the gap between "way." (700) and "He" (900).
        assert!(b[0].end_ms > 700 && b[0].end_ms <= 900 && b[1].start_ms >= 700 && b[1].start_ms < 900, "{b:?}");
        assert!(b[0].end_ms <= b[1].start_ms + 1);
    }

    #[test]
    fn long_pauses_never_merge() {
        let tr = t(vec![w("Wait", 250, 500), w("what", 1400, 1700)]);
        let b = bites(&tr, 250, 1700, &SegmentConfig::default());
        assert_eq!(b.len(), 2);
    }

    #[test]
    fn overlong_runs_split_at_the_biggest_gap() {
        let words: Vec<Word> = (0..20)
            .map(|i| {
                let s = 250 + i * 500;
                // A slightly bigger gap before word 12.
                let s = if i >= 12 { s + 150 } else { s };
                w("blah", s, s + 400)
            })
            .collect();
        let b = bites(&t(words), 250, 10_400, &SegmentConfig::default());
        assert_eq!(b.len(), 2, "{b:?}");
        assert_eq!(b[0].text.split(' ').count(), 12);
        assert!(b.iter().all(|x| x.end_ms - x.start_ms <= 6_000 + 400));
    }

    #[test]
    fn fillers_annotations_and_tiny_bites_are_dropped() {
        let cfg = SegmentConfig::default();
        assert!(bites(&t(vec![w("Um,", 250, 600), w("uh...", 650, 900)]), 250, 900, &cfg).is_empty());
        assert!(bites(&t(vec![w("[BLANK_AUDIO]", 0, 2000)]), 250, 900, &cfg).is_empty());
        let b = bites(&t(vec![w("(laughs)", 250, 600), w("Bruh", 700, 900)]), 250, 900, &cfg);
        assert_eq!(b.len(), 1);
        assert_eq!(b[0].text, "Bruh");
        let tiny = SegmentConfig { min_ms: 2_000, ..cfg };
        assert!(bites(&t(vec![w("Hi", 250, 400)]), 250, 400, &tiny).is_empty());
    }

    #[test]
    fn hallucinations_and_low_confidence_are_rejected() {
        let mut tr = t(vec![w("Thank", 300, 500), w("you.", 500, 700)]);
        assert!(accept(&tr), "a clear 'thank you' is fine");
        tr.no_speech = 0.5;
        assert!(!accept(&tr), "but not from near-silence");
        let mut low = t(vec![w("something", 300, 700)]);
        low.words[0].p = 0.2;
        assert!(!accept(&low));
        assert!(!accept(&t(vec![w("[BLANK_AUDIO]", 0, 1000)])));
        assert!(!accept(&t(vec![])));
        assert!(accept(&t(vec![w("NOOOO!", 300, 900)])));
    }

    #[test]
    fn same_text_ignores_case_and_punctuation() {
        assert!(same_text("No way!", "no way"));
        assert!(same_text("who's got the bomb?", "Who's got the bomb"));
        assert!(!same_text("no way", "no wait"));
    }
}

//! Library search for the HUD: rank clip names against a typed query.
//!
//! Every whitespace-separated word of the query must match the name or one
//! of the clip's tags. A word matches a name as a substring (better at the
//! start of the name or of a word), or, for words of 3+ letters, as an
//! in-order abbreviation ("vnbm" → "vine boom"), which ranks lowest. A word
//! that starts a tag name scores like a word-start match; `#word` must
//! start a tag name.

/// One searchable clip: lowercase name, lowercase tag names, added-at time.
#[derive(Clone, Copy, Debug)]
pub struct Candidate<'a> {
    pub name: &'a str,
    pub tags: &'a [String],
    pub added: u64,
}

fn tag_score(tags: &[String], word: &str) -> Option<u32> {
    tags.iter().any(|t| t.starts_with(word)).then_some(2)
}

fn candidate_word_score(c: &Candidate, word: &str) -> Option<u32> {
    match word.strip_prefix('#') {
        Some("") => Some(0),
        Some(tag) => tag_score(c.tags, tag),
        None => word_score(c.name, word).max(tag_score(c.tags, word)),
    }
}

/// How well one query word matches `name` (both lowercase), if at all.
fn word_score(name: &str, word: &str) -> Option<u32> {
    let mut best = None;
    for (pos, _) in name.match_indices(word) {
        let at_word_start = name[..pos].chars().next_back().is_none_or(|c| !c.is_alphanumeric());
        let s = if pos == 0 {
            4
        } else if at_word_start {
            3
        } else {
            1
        };
        best = best.max(Some(s));
    }
    if best.is_none() && word.chars().count() >= 3 && is_subsequence(word, name) {
        best = Some(0);
    }
    best
}

fn is_subsequence(needle: &str, hay: &str) -> bool {
    let mut it = hay.chars();
    needle.chars().filter(|c| !c.is_whitespace()).all(|c| it.any(|h| h == c))
}

/// Total score for a candidate, or `None` if any word doesn't match.
pub fn score(c: &Candidate, words: &[String]) -> Option<u32> {
    words.iter().map(|w| candidate_word_score(c, w)).sum()
}

/// Indices of the best `limit` entries for `query`. An empty query lists
/// the newest.
pub fn rank(entries: &[Candidate], query: &str, limit: usize) -> Vec<usize> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    let mut hits: Vec<(usize, u32)> = entries.iter().enumerate().filter_map(|(i, c)| score(c, &words).map(|s| (i, s))).collect();
    hits.sort_by(|&(a, sa), &(b, sb)| {
        sb.cmp(&sa).then_with(|| entries[a].name.len().cmp(&entries[b].name.len()).then(entries[b].added.cmp(&entries[a].added)))
    });
    if words.is_empty() {
        // Newest first.
        hits.sort_by(|&(a, _), &(b, _)| entries[b].added.cmp(&entries[a].added));
    }
    hits.into_iter().take(limit).map(|(i, _)| i).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const NO_TAGS: &[String] = &[];

    fn names(list: &[&'static str]) -> Vec<Candidate<'static>> {
        list.iter().enumerate().map(|(i, n)| Candidate { name: n, tags: NO_TAGS, added: i as u64 }).collect()
    }

    #[test]
    fn tags_match_plain_words_and_hash_words() {
        let pga = vec!["pga".to_string()];
        let memes = vec!["memes".to_string(), "pga".to_string()];
        let e = [
            Candidate { name: "no way he just did that", tags: &pga, added: 1 },
            Candidate { name: "vine boom", tags: &memes, added: 2 },
            Candidate { name: "pgashot", tags: NO_TAGS, added: 3 },
        ];
        // "pga" starts the name of #2 (score 4) and tags of #0/#1 (score 2).
        assert_eq!(rank(&e, "pga", 10), vec![2, 1, 0]);
        assert_eq!(rank(&e, "#pga", 10), vec![1, 0], "#word needs a tag");
        assert_eq!(rank(&e, "#mem boom", 10), vec![1]);
        assert_eq!(rank(&e, "#", 10).len(), 3, "a bare # matches anything");
        assert_eq!(rank(&e, "#nope", 10), Vec::<usize>::new());
    }

    #[test]
    fn all_words_must_match_in_any_order() {
        let e = names(&["vine boom", "bruh", "boom headshot", "airhorn"]);
        assert_eq!(rank(&e, "boom", 10), vec![2, 0]); // name-start beats word-start
        assert_eq!(rank(&e, "boom vine", 10), vec![0]);
        assert_eq!(rank(&e, "xyz", 10), Vec::<usize>::new());
    }

    #[test]
    fn prefer_start_of_name_then_word_start_then_inside() {
        let e = names(&["the rock", "rocket launch", "shamrock"]);
        assert_eq!(rank(&e, "rock", 10), vec![1, 0, 2]);
    }

    #[test]
    fn abbreviations_match_last() {
        let e = names(&["vine boom", "very nice bomb"]);
        assert_eq!(rank(&e, "vnb", 10), vec![0, 1]);
        // Short words don't fuzzy-match (too noisy).
        assert_eq!(rank(&e, "vb", 10), Vec::<usize>::new());
    }

    #[test]
    fn empty_query_lists_newest_first_and_limit_applies() {
        let e = names(&["a", "b", "c", "d"]);
        assert_eq!(rank(&e, "  ", 3), vec![3, 2, 1]);
        assert_eq!(rank(&e, "", 10).len(), 4);
    }

    #[test]
    fn ties_prefer_shorter_names() {
        let e = names(&["bruh sound effect", "bruh"]);
        assert_eq!(rank(&e, "bruh", 10), vec![1, 0]);
    }
}

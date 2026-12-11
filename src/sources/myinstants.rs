//! MyInstants search. There is no official API, so this reads the public
//! search page. If the markup changes, `parse_search_page` is the only place
//! that needs updating (see `tests/fixtures/myinstants_search_bruh.html`).

use std::sync::LazyLock;

use anyhow::Context;
use regex::Regex;
use scraper::{Html, Selector};

use super::http;

pub const BASE_URL: &str = "https://www.myinstants.com";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Instant {
    pub id: Option<String>,
    pub title: String,
    pub audio_url: String,
    pub page_url: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SearchPage {
    Results(Vec<Instant>),
    /// Past the last page.
    End,
    /// The page loaded but had no results markup (e.g. a bot check).
    Unavailable,
}

static SEL_INSTANT: LazyLock<Selector> = LazyLock::new(|| Selector::parse("div.instant").unwrap());
static SEL_PLAY: LazyLock<Selector> = LazyLock::new(|| Selector::parse("button.small-button").unwrap());
static SEL_LINK: LazyLock<Selector> = LazyLock::new(|| Selector::parse("a.instant-link").unwrap());
static SEL_ACTION: LazyLock<Selector> = LazyLock::new(|| Selector::parse("button.instant-action-button").unwrap());
static RE_PLAY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"play\('([^']+)'").unwrap());
static RE_FAVORITE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"favorite\('(\d+)'\)").unwrap());
static RE_NO_RESULTS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)no instants found|no results").unwrap());

fn absolute(path: &str) -> String {
    if path.starts_with("http://") || path.starts_with("https://") {
        path.to_string()
    } else {
        format!("{BASE_URL}/{}", path.trim_start_matches('/'))
    }
}

/// Extract results from a search results page.
pub fn parse_search_page(html: &str) -> SearchPage {
    let doc = Html::parse_document(html);
    let mut out = Vec::new();
    let mut saw_instant = false;
    for node in doc.select(&SEL_INSTANT) {
        saw_instant = true;
        let Some(onclick) = node.select(&SEL_PLAY).find_map(|b| b.value().attr("onclick")) else {
            continue;
        };
        let Some(path) = RE_PLAY.captures(onclick).map(|c| c[1].to_string()) else {
            continue;
        };
        let link = node.select(&SEL_LINK).next();
        let mut title = link.map(|a| a.text().collect::<String>().trim().to_string()).unwrap_or_default();
        if title.is_empty() {
            title = path.rsplit('/').next().unwrap_or("clip").trim_end_matches(".mp3").to_string();
        }
        let id = node
            .select(&SEL_ACTION)
            .filter_map(|b| b.value().attr("onclick"))
            .find_map(|oc| RE_FAVORITE.captures(oc).map(|c| c[1].to_string()));
        out.push(Instant { id, title, audio_url: absolute(&path), page_url: link.and_then(|a| a.value().attr("href")).map(absolute) });
    }
    if saw_instant {
        SearchPage::Results(out)
    } else if RE_NO_RESULTS.is_match(html) {
        SearchPage::End
    } else {
        SearchPage::Unavailable
    }
}

/// Fetch one page (1-based) of search results.
pub fn search(query: &str, page: u32) -> anyhow::Result<SearchPage> {
    let page = page.max(1).to_string();
    let result = http::agent().get(format!("{BASE_URL}/en/search/")).query("name", query).query("page", &page).call();
    let mut resp = match result {
        Ok(r) => r,
        Err(ureq::Error::StatusCode(404)) => return Ok(SearchPage::End),
        Err(e) => return Err(e).context("MyInstants search failed"),
    };
    let html = resp.body_mut().read_to_string().context("reading MyInstants page")?;
    Ok(parse_search_page(&html))
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = include_str!("../../tests/fixtures/myinstants_search_bruh.html");

    #[test]
    fn parses_the_saved_search_page() {
        let SearchPage::Results(results) = parse_search_page(FIXTURE) else {
            panic!("expected results");
        };
        assert_eq!(results.len(), 36);
        assert_eq!(
            results[0],
            Instant {
                id: Some("23010".into()),
                title: "BRUH".into(),
                audio_url: "https://www.myinstants.com/media/sounds/movie_1.mp3".into(),
                page_url: Some("https://www.myinstants.com/en/instant/bruh/".into()),
            }
        );
        assert!(results.iter().all(|r| r.audio_url.starts_with("https://www.myinstants.com/media/")));
        assert!(results.iter().all(|r| !r.title.is_empty()));
    }

    #[test]
    fn decodes_html_entities_in_titles() {
        let html = r#"<div class="instant"><button class="small-button" onclick="play('/media/sounds/a.mp3', 'l', 'a')"></button>
            <a href="/en/instant/a/" class="instant-link">Don&#x27;t &amp; stop</a></div>"#;
        let SearchPage::Results(r) = parse_search_page(html) else { panic!() };
        assert_eq!(r[0].title, "Don't & stop");
        assert_eq!(r[0].id, None);
    }

    #[test]
    fn classifies_empty_and_blocked_pages() {
        assert_eq!(parse_search_page("<html><body><p>No instants found</p></body></html>"), SearchPage::End);
        assert_eq!(parse_search_page("<html><body>Just a moment... checking your browser</body></html>"), SearchPage::Unavailable);
    }
}

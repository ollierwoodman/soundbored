//! Shared HTTP client. Uses a generic browser-like User-Agent and never
//! sends anything about the user.

use std::sync::LazyLock;
use std::time::Duration;

use anyhow::{Context, bail};

pub const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) soundbored/0.1";
/// Largest single clip we will download from a web source.
pub const MAX_CLIP_BYTES: u64 = 25 * 1024 * 1024;

static AGENT: LazyLock<ureq::Agent> =
    LazyLock::new(|| ureq::Agent::config_builder().user_agent(USER_AGENT).timeout_global(Some(Duration::from_secs(30))).build().into());

pub fn agent() -> &'static ureq::Agent {
    &AGENT
}

/// GET a URL into memory, refusing bodies over `limit` bytes.
pub fn download(url: &str, limit: u64) -> anyhow::Result<Vec<u8>> {
    let mut resp = agent().get(url).call().with_context(|| format!("downloading {url}"))?;
    let bytes = resp.body_mut().with_config().limit(limit).read_to_vec().with_context(|| format!("reading {url}"))?;
    if bytes.is_empty() {
        bail!("{url} returned an empty file");
    }
    Ok(bytes)
}

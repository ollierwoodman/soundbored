//! Update checker and installer (GitHub Releases).
//!
//! The UI (Settings → About) checks once a day when [`check_due`] says so, or
//! when asked. Checks send a plain `soundbored/<version>` User-Agent and
//! nothing else. Installing swaps the exe in place with the same rename trick
//! dev builds use: the running exe can be renamed, so `soundbored.exe` →
//! `soundbored.old.exe`, the new one moves in, and the old one is deleted on
//! the next start.

use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};

use anyhow::{Context, bail};
use sha2::{Digest, Sha256};

use crate::config::UpdateConfig;

/// `owner/name` of the GitHub repository releases come from. `None` hides
/// every update control (e.g. for a fork that doesn't publish releases).
pub const RELEASES_REPO: Option<&str> = Some("ollierwoodman/soundbored");

pub const CURRENT: &str = env!("CARGO_PKG_VERSION");

/// Time between automatic checks.
pub const CHECK_INTERVAL_SECS: u64 = 24 * 60 * 60;

pub fn enabled() -> bool {
    RELEASES_REPO.is_some()
}

/// Is an automatic check due at `now_unix`? Once a day while checks are
/// switched on. A last check in the future (the clock went back) counts as due.
pub fn check_due(cfg: &UpdateConfig, now_unix: u64) -> bool {
    cfg.check && now_unix.checked_sub(cfg.last_check_unix).is_none_or(|since| since >= CHECK_INTERVAL_SECS)
}

/// Start this exe again (the new one, after [`install`]). `--relaunch` makes
/// it wait for this process to exit; the caller exits straight after.
pub fn relaunch() -> anyhow::Result<()> {
    let exe = std::env::current_exe().context("locating soundbored.exe")?;
    std::process::Command::new(exe).arg("--relaunch").spawn().context("starting soundbored again")?;
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asset {
    pub name: String,
    pub url: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    /// Without a leading "v".
    pub version: String,
    pub notes: String,
    pub page: String,
    pub assets: Vec<Asset>,
}

/// "v1.2.3" / "1.2.3" / "1.2.3-beta" → (1, 2, 3).
pub fn parse_version(s: &str) -> Option<(u64, u64, u64)> {
    let core = s.trim().trim_start_matches(['v', 'V']).split(['-', '+']).next()?;
    let mut it = core.split('.').map(|p| p.parse::<u64>().ok());
    Some((it.next()??, it.next().unwrap_or(Some(0))?, it.next().unwrap_or(Some(0))?))
}

/// Is `candidate` newer than `current`?
pub fn is_newer(current: &str, candidate: &str) -> bool {
    match (parse_version(current), parse_version(candidate)) {
        (Some(a), Some(b)) => b > a,
        _ => false,
    }
}

/// Parse GitHub's `releases/latest` JSON. Drafts and pre-releases are
/// ignored (`Ok(None)`).
pub fn parse_release(json: &str) -> anyhow::Result<Option<Release>> {
    let v: serde_json::Value = serde_json::from_str(json).context("reading the release information")?;
    if v["draft"].as_bool() == Some(true) || v["prerelease"].as_bool() == Some(true) {
        return Ok(None);
    }
    let tag = v["tag_name"].as_str().context("the release has no version tag")?;
    let assets = v["assets"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| Some(Asset { name: x["name"].as_str()?.to_owned(), url: x["browser_download_url"].as_str()?.to_owned() }))
                .collect()
        })
        .unwrap_or_default();
    Ok(Some(Release {
        version: tag.trim_start_matches(['v', 'V']).to_owned(),
        notes: v["body"].as_str().unwrap_or_default().to_owned(),
        page: v["html_url"].as_str().unwrap_or_default().to_owned(),
        assets,
    }))
}

/// The release zip's file name for `version`.
pub fn asset_name(version: &str) -> String {
    format!("soundbored-{version}-windows-x64.zip")
}

pub fn asset_for(release: &Release) -> Option<&Asset> {
    let want = asset_name(&release.version);
    release.assets.iter().find(|a| a.name == want)
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// Check `bytes` against the line for `name` in a `SHA256SUMS` file
/// (`<hex>  <name>` per line, as `sha256sum` writes it).
pub fn verify(bytes: &[u8], sums: &str, name: &str) -> anyhow::Result<()> {
    let expected = sums
        .lines()
        .filter_map(|l| {
            let mut parts = l.split_whitespace();
            Some((parts.next()?, parts.next()?.trim_start_matches('*')))
        })
        .find(|(_, n)| *n == name)
        .map(|(h, _)| h.to_lowercase())
        .with_context(|| format!("SHA256SUMS has no entry for {name}"))?;
    let actual = sha256_hex(bytes);
    if actual != expected {
        bail!("the download is damaged (checksum mismatch for {name})");
    }
    Ok(())
}

/// `soundbored.exe` from inside the release zip.
pub fn extract_exe(zip_bytes: &[u8]) -> anyhow::Result<Vec<u8>> {
    let mut archive = zip::ZipArchive::new(Cursor::new(zip_bytes)).context("reading the update zip")?;
    for i in 0..archive.len() {
        let mut file = archive.by_index(i)?;
        let name = file.name()?.to_string();
        // Zips made by Windows PowerShell separate folders with '\' instead of '/'.
        if name.rsplit(['/', '\\']).next().is_some_and(|b| b.eq_ignore_ascii_case("soundbored.exe")) {
            let mut bytes = Vec::with_capacity(file.size() as usize);
            file.read_to_end(&mut bytes)?;
            return Ok(bytes);
        }
    }
    bail!("the update zip has no soundbored.exe")
}

fn sibling(exe: &Path, suffix: &str) -> PathBuf {
    exe.with_file_name(format!("soundbored.{suffix}.exe"))
}

/// Put `new_exe` in place of `exe`, keeping the running one as `.old`.
pub fn swap_exe(exe: &Path, new_exe: &[u8]) -> anyhow::Result<()> {
    let new = sibling(exe, "new");
    let old = sibling(exe, "old");
    std::fs::write(&new, new_exe).with_context(|| format!("writing {}", new.display()))?;
    let _ = std::fs::remove_file(&old);
    std::fs::rename(exe, &old).with_context(|| format!("moving {} aside", exe.display()))?;
    if let Err(e) = std::fs::rename(&new, exe) {
        // Put the old one back so soundbored still starts.
        let _ = std::fs::rename(&old, exe);
        return Err(e).with_context(|| format!("moving the new {} into place", exe.display()));
    }
    Ok(())
}

/// Delete the previous exe left by an update (call once the window is up).
pub fn cleanup_old(exe: &Path) {
    let _ = std::fs::remove_file(sibling(exe, "old"));
    let _ = std::fs::remove_file(sibling(exe, "new"));
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder().user_agent(format!("soundbored/{CURRENT}")).build().into()
}

fn get(url: &str, limit: u64) -> anyhow::Result<Vec<u8>> {
    let mut resp = agent().get(url).header("Accept", "application/vnd.github+json").call().with_context(|| format!("fetching {url}"))?;
    Ok(resp.body_mut().with_config().limit(limit).read_to_vec()?)
}

/// The latest release, if it's newer than this build and not skipped.
pub fn check(skipped: Option<&str>) -> anyhow::Result<Option<Release>> {
    let Some(repo) = RELEASES_REPO else { return Ok(None) };
    let json = get(&format!("https://api.github.com/repos/{repo}/releases/latest"), 1 << 20)?;
    let Some(release) = parse_release(&String::from_utf8_lossy(&json))? else { return Ok(None) };
    if !is_newer(CURRENT, &release.version) || skipped == Some(release.version.as_str()) {
        return Ok(None);
    }
    Ok(Some(release))
}

/// Download, verify and swap in `release`. The caller relaunches.
pub fn install(release: &Release) -> anyhow::Result<()> {
    let asset = asset_for(release).context("this release has no Windows download")?;
    let sums = release.assets.iter().find(|a| a.name == "SHA256SUMS").context("this release has no SHA256SUMS")?;
    let zip = get(&asset.url, 200 << 20)?;
    let sums = String::from_utf8_lossy(&get(&sums.url, 1 << 16)?).into_owned();
    verify(&zip, &sums, &asset.name)?;
    let exe_bytes = extract_exe(&zip)?;
    let exe = std::env::current_exe().context("locating soundbored.exe")?;
    swap_exe(&exe, &exe_bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_numerically() {
        assert!(is_newer("0.1.0", "0.2.0"));
        assert!(is_newer("0.9.9", "v0.10.0"));
        assert!(is_newer("1.2.3", "1.2.4-beta"));
        assert!(!is_newer("0.2.0", "0.2.0"));
        assert!(!is_newer("0.2.0", "0.1.9"));
        assert!(!is_newer("0.2.0", "nonsense"));
        assert_eq!(parse_version("v2"), Some((2, 0, 0)));
    }

    #[test]
    fn release_json_is_parsed_and_prereleases_ignored() {
        let json = r#"{"tag_name":"v0.2.0","html_url":"https://github.com/o/r/releases/tag/v0.2.0","body":"Fixes",
            "draft":false,"prerelease":false,
            "assets":[{"name":"soundbored-0.2.0-windows-x64.zip","browser_download_url":"https://x/z.zip"},
                      {"name":"SHA256SUMS","browser_download_url":"https://x/s"}]}"#;
        let r = parse_release(json).unwrap().unwrap();
        assert_eq!(r.version, "0.2.0");
        assert_eq!(asset_for(&r).unwrap().url, "https://x/z.zip");
        let pre = json.replace(r#""prerelease":false"#, r#""prerelease":true"#);
        assert_eq!(parse_release(&pre).unwrap(), None);
        assert!(parse_release("not json").is_err());
    }

    #[test]
    fn checksums_must_match() {
        let data = b"hello";
        let hex = sha256_hex(data);
        assert_eq!(hex, "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824");
        let sums = format!("{hex}  soundbored-0.2.0-windows-x64.zip\nabc  other.txt\n");
        verify(data, &sums, "soundbored-0.2.0-windows-x64.zip").unwrap();
        assert!(verify(b"tampered", &sums, "soundbored-0.2.0-windows-x64.zip").is_err());
        assert!(verify(data, &sums, "missing.zip").is_err());
    }

    #[test]
    fn swap_keeps_the_old_exe_until_cleanup() {
        let dir = std::env::temp_dir().join(format!("soundbored-swap-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("soundbored.exe");
        std::fs::write(&exe, b"old build").unwrap();
        swap_exe(&exe, b"new build").unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), b"new build");
        assert_eq!(std::fs::read(dir.join("soundbored.old.exe")).unwrap(), b"old build");
        cleanup_old(&exe);
        assert!(!dir.join("soundbored.old.exe").exists());
    }

    #[test]
    fn the_exe_is_found_inside_the_release_zip() {
        let mut buf = Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut buf);
            let opts = zip::write::SimpleFileOptions::default();
            zw.start_file("soundbored/README.txt", opts).unwrap();
            std::io::Write::write_all(&mut zw, b"hi").unwrap();
            zw.start_file("soundbored/soundbored.exe", opts).unwrap();
            std::io::Write::write_all(&mut zw, b"MZ fake exe").unwrap();
            zw.finish().unwrap();
        }
        assert_eq!(extract_exe(&buf.into_inner()).unwrap(), b"MZ fake exe");
    }

    /// Windows PowerShell's Compress-Archive (which scripts/package.ps1 uses)
    /// stores `soundbored\soundbored.exe`, with a backslash.
    #[test]
    fn the_exe_is_found_when_the_zip_uses_backslashes() {
        let mut buf = Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut buf);
            let opts = zip::write::SimpleFileOptions::default();
            zw.start_file("soundbored\\LICENSE", opts).unwrap();
            std::io::Write::write_all(&mut zw, b"MIT").unwrap();
            zw.start_file("soundbored\\soundbored.exe", opts).unwrap();
            std::io::Write::write_all(&mut zw, b"MZ fake exe").unwrap();
            zw.finish().unwrap();
        }
        assert_eq!(extract_exe(&buf.into_inner()).unwrap(), b"MZ fake exe");
    }

    #[test]
    fn automatic_checks_run_once_a_day_when_switched_on() {
        let day = CHECK_INTERVAL_SECS;
        let at = |last| UpdateConfig { check: true, last_check_unix: last, skipped_version: None };
        assert!(check_due(&at(0), 1_000_000), "never checked");
        assert!(!check_due(&at(1_000_000), 1_000_000 + day - 1), "checked less than a day ago");
        assert!(check_due(&at(1_000_000), 1_000_000 + day), "a day has passed");
        assert!(check_due(&at(2_000_000), 1_000_000), "the clock went backwards");
        let off = UpdateConfig { check: false, ..at(0) };
        assert!(!check_due(&off, 1_000_000), "switched off");
    }
}

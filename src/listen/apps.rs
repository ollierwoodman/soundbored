//! Which apps to listen to by default, and whether their speech needs
//! cleaning up (voice isolation).

use crate::config::{AppRule, PlayerClipsConfig};

/// Voice-chat apps: already clean (they do their own noise suppression).
const VOICE_APPS: &[&str] = &[
    "discord.exe",
    "discordptb.exe",
    "discordcanary.exe",
    "teamspeak.exe",
    "ts3client_win64.exe",
    "ts3client_win32.exe",
    "mumble.exe",
    "steam.exe",
    "steamwebhelper.exe",
    "ms-teams.exe",
    "teams.exe",
    "zoom.exe",
    "guilded.exe",
    "element.exe",
    "slack.exe",
    "skype.exe",
    "kook.exe",
    "yy.exe",
    "wechat.exe",
    "weixin.exe",
    "qq.exe",
];

/// Music players: listening to them would fill the feed with lyrics.
const MUSIC_APPS: &[&str] = &[
    "spotify.exe",
    "foobar2000.exe",
    "aimp.exe",
    "musicbee.exe",
    "itunes.exe",
    "applemusic.exe",
    "winamp.exe",
    "vlc.exe",
    "potplayermini64.exe",
    "mpc-hc64.exe",
    "qqmusic.exe",
    "cloudmusic.exe",
    "kugou.exe",
    "kwmusic.exe",
    "tidal.exe",
    "deezer.exe",
    "amazon music.exe",
    "groove.exe",
    "music.ui.exe",
];

pub fn is_voice_app(exe: &str) -> bool {
    VOICE_APPS.contains(&exe.to_ascii_lowercase().as_str())
}

pub fn is_music_app(exe: &str) -> bool {
    MUSIC_APPS.contains(&exe.to_ascii_lowercase().as_str())
}

/// Default rule for an app the user hasn't configured.
pub fn default_rule(exe: &str) -> AppRule {
    if is_voice_app(exe) {
        AppRule { listen: true, isolate: false }
    } else if is_music_app(exe) {
        AppRule { listen: false, isolate: false }
    } else {
        AppRule { listen: true, isolate: true }
    }
}

/// The user's rule for `exe`, or the default.
pub fn rule_for(cfg: &PlayerClipsConfig, exe: &str) -> AppRule {
    cfg.apps.get(&exe.to_ascii_lowercase()).copied().unwrap_or_else(|| default_rule(exe))
}

/// "discord.exe" → "Discord" (used when the app has no display name).
pub fn pretty_name(exe: &str) -> String {
    let stem = exe.strip_suffix(".exe").or_else(|| exe.strip_suffix(".EXE")).unwrap_or(exe);
    let mut chars = stem.chars();
    match chars.next() {
        Some(c) => c.to_uppercase().chain(chars).collect(),
        None => exe.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_by_kind() {
        assert_eq!(default_rule("Discord.exe"), AppRule { listen: true, isolate: false });
        assert_eq!(default_rule("Spotify.exe"), AppRule { listen: false, isolate: false });
        assert_eq!(default_rule("cs2.exe"), AppRule { listen: true, isolate: true });
    }

    #[test]
    fn user_rules_override_defaults() {
        let mut cfg = PlayerClipsConfig::default();
        cfg.apps.insert("cs2.exe".into(), AppRule { listen: false, isolate: true });
        assert!(!rule_for(&cfg, "CS2.exe").listen);
        assert!(rule_for(&cfg, "discord.exe").listen);
        assert_eq!(pretty_name("discord.exe"), "Discord");
        assert_eq!(pretty_name("cs2.exe"), "Cs2");
    }
}

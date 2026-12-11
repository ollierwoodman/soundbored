# Changelog

All notable changes to soundbored are listed here. Versions follow [Semantic Versioning](https://semver.org/).
The release workflow uses each version's section as its GitHub release notes, which the app shows
when it offers an update.

## Unreleased

## 0.1.0 - 2026-12-11

The first public release.

- **Play clips into game voice chat** through VB-Audio Virtual Cable, with your real microphone
  mixed in so you can keep talking.
- **In-game HUD:** press the trigger (Ctrl+Alt+S by default), then a key, to play a clip. Hold the
  trigger and press a key to play it without the HUD. Search your whole library from the HUD.
- **47-key board:** drag clips onto any character key, `` ` `` through `/`.
- **Find clips** on MyInstants, YouTube, TikTok, X, Reddit and other sites (via yt-dlp), or add your
  own audio files. Trim, rename and adjust gain; loudness is evened out automatically.
- **Player clips:** optionally transcribe voice chat on your PC and cut what other players say into
  sound bites you can save and bind in game.
- **Tags** with colours, filtering and search.
- **Push-to-talk** support for games that only transmit while a key is held.
- **Setup wizard** for the virtual cable, microphone, Discord and hotkeys.
- **Accessibility:** full keyboard use, screen-reader names, high contrast, reduced motion and
  interface sizes from 90% to 150%.
- Portable: everything lives in a `data` folder next to the exe. Runs in the tray and can start
  with Windows.
- **Updates:** checks GitHub once a day (you can turn this off) and installs new versions in place,
  after checking the download's SHA-256.

# soundbored

A lightweight soundboard for game voice chat, written in Rust. Press a hotkey in game, a small HUD
pops up over the game, press a key and the clip plays **through your microphone**. Your real mic
is mixed in, so you can keep talking while a clip plays.

> **Early version.** soundbored is at 0.x: expect rough edges, and please
> [report what breaks](../../issues/new/choose). The app tells you when an update is out.

![The Board page: clips bound to keys on a keyboard layout, colour-coded by tag](tests/snapshots/ui/board_wide.png)

- **Find clips** on MyInstants, YouTube, TikTok, X, Reddit and other sites (via yt-dlp), or drop in
  your own audio files (mp3, wav, ogg, flac, m4a/mp4).
- **Bind clips** by dragging them onto a keyboard-shaped board: 47 keys, every character key from
  `` ` `` `1`–`0` `-` `=` through `Z`–`M` `,` `.` `/`.
- **Player clips:** soundbored can listen to voice chat, transcribe it locally, and cut what other
  players say into sound bites. Grab one in game and bind it to a key in two key presses.
- **Tags:** label clips with your own tags, then filter and search by them.
- **Trim, rename, adjust gain.** Clip loudness is evened out automatically.
- **Runs in the system tray.** It can start with Windows.

Windows 10/11 for now. The OS-specific pieces (keyboard hook, HUD window, autostart) live behind
small interfaces (`src/platform`, `src/input/hook_win.rs`, `src/hud/win32.rs`), so Linux and macOS
backends can be added later.

## Install

soundbored is **portable**: there's no installer.

1. Download `soundbored-<version>-windows-x64.zip` from the [latest release](../../releases/latest)
   and unzip it anywhere you can write to, such as
   Documents, the Desktop or a games drive (not Program Files).
2. Run `soundbored\soundbored.exe`. Windows SmartScreen may say *"Windows protected your PC"*
   because the exe isn't code-signed yet. Choose **More info → Run anyway**.
3. A **setup wizard** walks you through the virtual cable, your microphone, Discord and your
   hotkey, and adds a few sounds. It takes about three minutes. Run it again any time from
   *Settings → General*.

Settings and clips live in the `data` folder next to the exe, so you can move or copy the whole
`soundbored` folder. *Start with Windows* follows it if you move it.

## One-time setup (what the wizard does)

Windows has no built-in "virtual microphone", so soundbored uses the free **VB-Audio Virtual
Cable**:

1. Install VB-Cable from <https://vb-audio.com/Cable/>. Run the installer as administrator, then
   restart Windows.
2. In Discord or your game's voice settings, set the **microphone / input device** to
   **CABLE Output (VB-Audio Virtual Cable)**.
3. Turn off Discord's noise suppression (Krisp) and echo cancellation; they tend to filter out sound
   effects.
4. Keep soundbored running while you play. It passes your real mic through to the cable. Turn on
   *Settings → General → Start with Windows* so you don't forget.

soundbored finds the cable automatically. **Settings → Audio & voice chat** lets you pick a
different microphone, cable or headphones, shows level meters for each, and has **Test** buttons.

```
real mic ──► [soundbored mixer, 48 kHz] ──► "CABLE Input" ──► game / Discord ("CABLE Output")
clips ─────┘          └──(clips only)──► your headphones
```

## Using it

| Do this | What happens |
|---|---|
| Press the trigger (default **Ctrl+Alt+S**) | The HUD appears over the game |
| …then press a slot key (`1`, `Q`, `A`, …) | The clip plays into voice chat; the HUD closes |
| Hold the trigger **and** press a slot key | The clip plays instantly, with no HUD |
| `Enter` while the HUD is open | Search your whole library (see below) |
| `Tab` while the HUD is open | Player clips heard in voice chat (see below) |
| `Esc` while the HUD is open | Cancel |
| `Backspace` while the HUD is open | Stop all sounds |
| **Ctrl+Alt+X** (stop-all shortcut) | Stop all sounds, any time |

- **Changing the shortcuts:** you can use any combination, such as `Shift+Alt+F` or
  `PgUp+PgDn+↑`. In *Settings → Hotkeys & push-to-talk*, choose **Change…** and hold the keys; the
  dialog shows them as you press and says if a shortcut isn't allowed or is risky (for example a
  single letter that would fire while you type in chat). The stop-all shortcut can also be cleared.
- **Keys reaching the game:** keys pressed *before* the last key of the trigger still reach your
  game, so modifier-based combinations work best.
- **While the HUD is open:** keys that have no clip bound pass through to the game, so you can
  keep moving.
- **Clip names on the HUD:** names wrap onto two lines. Change their size with
  *Settings → HUD → Clip name size* (keys grow to fit), and check it with **Preview HUD**.
- **Timeout:** the HUD closes itself after 4 s. You can change this, and choose whether it stays
  open after playing, in *Settings → HUD*.

**Searching your library from the HUD.** Press `Enter` while the HUD is open to switch it to a
search box.
- **Typing:** type to filter (every word must match; abbreviations like "vnbm" find "Vine Boom").
  Your newest clips show before you type anything.
- **Keys:** `↑`/`↓` choose, `Enter` plays the highlighted clip, `Backspace` deletes, `Esc` cancels.
- **Game input:** everything you type is kept away from the game.
- **Timeout:** search closes after 20 s without a key press.
- **Unbound clips:** clips that aren't bound to a key are loaded when you press `Enter`, which is
  instant for short clips.
- **Limitation:** search typing is letters, digits and spaces only, so clips with names in Chinese
  or other non-Latin scripts can't be found by typing yet.

**Player clips.** Turn them on in *Settings → Player clips* (or the *Player clips* tab).
- **What it does:** soundbored listens to the sound of each app separately, finds speech with a
  voice detector, transcribes it with a local Whisper model, and cuts it into short bites
  (sentence by sentence, up to 6 s by default). The first time, it downloads whisper.cpp (9 MB),
  an English speech model (60 MB) and DeepFilterNet voice isolation (27 MB).
- **In game:** new bites show in a small click-through panel at the edge of the screen. Press
  your trigger, then `Tab`: `↑`/`↓` pick a bite, `Space` lets you hear it, and **any key on the
  board saves it to your library and binds it to that key**. `Enter` saves without binding, `Del`
  dismisses, `Tab` goes back to the keys, `Esc` closes.
- **Saved bites** land in your library tagged **PGA** (choose another tag in Settings), named after
  what was said. Trim them like any other clip.
- **Game sounds stay out:** each app is captured on its own, so Discord voice is never mixed with
  game audio. For voice chat built into a game, *Isolate voices* (on for games by default) cleans
  gunfire and music out of the speech before it's cut. Music players are ignored by default; tick
  or untick any app in *Settings → Player clips → Apps*.
- **Privacy:** everything runs on your PC. Bites live in memory for 10 minutes (configurable)
  and are never written to disk unless you save them. Recording people may need their consent
  where you live.
- **CPU:** transcription runs at below-normal priority on 4 threads by default. Pick the *Fast*
  model or fewer threads if your game stutters, or pause listening from the tray.

**Tags.** In the Library's detail panel, use **Edit tags** to tag a clip (or create a tag on the
spot), click tag chips at the top to filter, and open **Tags…** to rename, recolour or delete tags.
In any search box, a word also matches tag names, and `#word` matches only tags. HUD search finds
tags too, so typing `pga` lists your player clips.
- **Colour-coded keys:** a clip's **first tag** (marked ★) is its primary tag, and the clip's key
  on the HUD and the Board tab takes that tag's colour. New tags start neutral grey, the same as
  untagged keys, so colour only appears where you choose it: pick one in **Tags…** (swatches
  under ▾, or any colour from the colour button).
- **Reordering a clip's tags:** use ▲/▼ in **Edit tags**.

**Push-to-talk.** If your game only transmits while you hold a key, turn on
*Settings → Push-to-talk* and record the same key, or pick Mouse 4, Mouse 5 or the middle button.
- **Timing:** soundbored presses it slightly before the clip starts (default 120 ms, so the game
  opens your mic in time). It keeps holding until the last clip ends, then lets go after a short
  tail (default 300 ms).
- **Sharing the key:** if you're holding the key yourself when the clip ends, it stays down until
  you let go. Letting go mid-clip doesn't cut the clip off.
- **Limitations:** this works for keyboard keys only; mouse buttons are pressed and released by
  soundbored alone. Games that ignore simulated input, and games running as administrator while
  soundbored isn't, won't see the press.

**Board.** Click a key to select it; the panel under the keyboard plays, previews, trims, changes
(searchable picker) or unbinds its clip. Click a clip in the list on the right to put it on the
selected key, or drag it onto any key; drag a key onto another to move or swap. With the keyboard:
arrow keys move between keys, `Enter` picks a clip, `Space` previews, `Delete` unbinds.
- **The same clip on several keys** gets a dashed amber outline and a ×2 (×3, …) badge, and the
  panel offers *Keep it only on …*. This is only shown on the Board, not the HUD.

**Library.** A sortable, filterable table of every clip (filter by source and tag). Tick rows for
bulk actions (tag, unbind, delete). The detail panel renames, sets volume, edits tags, puts the
clip on a key and shows what was said for player clips.

**Undo.** Unbinding, moving, deleting and retagging happen at once and offer **Undo** in the
notification (or `Ctrl+Z`). Deleted clips go to a trash folder until the next start.

**Discover.** One search box: search meme sounds (MyInstants) or YouTube, or paste a link from
YouTube, TikTok, X, Reddit… and choose **Get audio from link**, then pick the part to keep in the
trim editor. Each result has **Add** (to your library) and **▾** (add straight to a key).
- The first time you use YouTube or a link, soundbored downloads **yt-dlp** and **Deno** (about
  65 MB, from their official GitHub releases) into its data folder. Use *Update yt-dlp* when
  YouTube changes something.

**Shortcuts in the window.** `Ctrl+1`…`Ctrl+5` switch pages, `Ctrl+F` searches, `Ctrl+Z` undoes,
`F1` (or `Ctrl+/`) lists every shortcut, and `Ctrl+=` / `Ctrl+−` change the interface size.
None of them fire while you're typing in a text box.

## Accessibility

soundbored aims for WCAG 2.2 AA in its main window:
- **Keyboard:** everything works from the keyboard, with a visible focus ring. Lists and the Board's
  keyboard are one Tab stop each, with arrow keys inside. Dialogs take focus when they open, `Esc`
  closes them, and focus returns to where you were.
- **Screen readers:** every control is named for Narrator and other screen readers (via AccessKit).
  Keys read like "Q, emotional damage, Memes, also on X". Notifications and results are announced.
- **Contrast:** text is at least 4.5:1 and control edges 3:1. *Settings → General → Increase
  contrast* switches to a high-contrast palette, and on *Auto* follows Windows contrast themes.
- **Motion:** *Reduce motion* (Auto follows Windows' *Animation effects*) stops animations; live
  sound meters keep moving.
- **Size:** *Interface size* goes from 90% to 150%. The window's minimum size grows with it, so
  pages never get squeezed; on a screen too small for the size you picked, soundbored uses the
  biggest size that fits and says so in Settings.
- **Contrast in game:** the HUD follows *Increase contrast* too.
- **The in-game HUD** isn't readable by screen readers. Everything it does can also be done from the
  main window.

## Privacy

No accounts, no ads, no telemetry. soundbored goes online only when you search or download sounds,
to download the tools it needs (yt-dlp, Deno, whisper.cpp, the speech model), and to check for
updates. Player clips are transcribed on your PC and nothing is uploaded. Keys are watched only to
open the HUD; they're never stored or logged.

## Updates

Once a day, soundbored asks GitHub for its latest release; the request carries nothing but
soundbored's version. When there's a newer one, a note appears at the top of the window.
*Settings → About → Updates* shows what's new. There you can:
- **Install and restart:** the download is checked against the release's published SHA-256, and
  soundbored replaces itself in place, keeping your `data` folder.
- **Skip this version:** you won't hear about it again.
- **Check now**, or turn automatic checks off.

## Known limitations

- **Exclusive fullscreen:** a game in exclusive fullscreen can't show overlays. soundbored plays a
  short beep on your headphones instead, and the slot keys still work. Borderless or windowed
  fullscreen shows the HUD normally.
- **Games running as administrator:** Windows hides your hotkeys from soundbored while such a game
  has focus. soundbored warns you and offers *Restart as administrator*.
- **Unsupported media:** some media only offers Opus/WebM or HLS streams, and soundbored can't
  decode those yet. It tells you when that happens.
- **MyInstants changes:** MyInstants has no official API. If the site changes,
  `src/sources/myinstants.rs` is the single place to update.
- **Player clips:** there's no way to tell which player said something, word timings are
  approximate (cuts are snapped to the nearest quiet moment), and in-game NPC dialogue counts as
  speech too. The overlay can't show over exclusive fullscreen, but `Tab` on the HUD still works by
  key. whisper.cpp needs the Microsoft C++ runtime; soundbored links to it if it's missing.
- **Antivirus:** the exe is unsigned and uses a global keyboard hook, which some antivirus tools
  flag. soundbored never records or logs what you type.

## Data

Everything lives in the `data` folder next to `soundbored.exe` when there is one (the portable
zip ships it), otherwise in `%APPDATA%\soundbored`. Set `SOUNDBORED_HOME` to use another folder.

| Item | What's in it |
|---|---|
| `config.toml` | Settings and key bindings (readable, e.g. `Q = "<clip id>"`) |
| `library.json` | Clip names, sources, trim, gain and tags |
| `clips\` | The audio files |
| `tools\` | yt-dlp, Deno, whisper.cpp's server and DeepFilterNet |
| `models\` | Speech-to-text models |
| `logs\` | Daily logs (the last 5 are kept) |
| `cache\trash\` | Deleted clips, kept until the next start so Undo works |

## Building

Requires Rust 1.95 or later, plus the MSVC build tools on Windows.

```sh
cargo run                 # debug build (shows a console with logs)
cargo build --release     # target/release/soundbored.exe, no console
cargo test                # unit tests, plus headless UI tests (egui_kittest)
UPDATE_SNAPSHOTS=1 cargo test   # accept intended UI changes (images in tests/snapshots/ui/)
powershell -File scripts/package.ps1   # release zip + SHA256SUMS in dist/
cargo test --test live_sources -- --ignored --nocapture   # live MyInstants + yt-dlp checks
cargo test --test ptt_engine -- --ignored --nocapture     # push-to-talk timing (real audio devices, silent clip)
cargo test --test ptt_inject -- --ignored --nocapture     # push-to-talk key injection (sends F13)
cargo test --test player_clips -- --ignored --nocapture   # speech-to-text + isolation + per-app capture (plays sound)
```

The UI tests (`tests/ui_*.rs`) run the app headless: no keyboard hook, HUD, tray, registry or audio
devices, so they're safe while soundbored itself is running. They also fail if any control lacks
an accessible name.

The exe links the C runtime statically (`.cargo/config.toml`), so it needs no Visual C++
Redistributable.

Command-line flags:

| Flag | Effect |
|---|---|
| `--minimized` | Start hidden in the tray (used by autostart) |
| `--relaunch` | Wait for the previous instance to exit (used by *Restart as administrator*) |

## Layout

| Path | Contents |
|---|---|
| `src/input/chord.rs` | The hotkey state machine; pure and table-tested. The spec is in `docs/design.md` |
| `src/input/hook_win.rs` | `WH_KEYBOARD_LL` hook thread, modifier masking, watchdog |
| `src/hud/` | Layout model plus the Win32 layered, topmost window that never takes focus |
| `src/audio/` | Decoding (symphonia), resampling (rubato), mixer, mic passthrough with drift control, cpal engine |
| `src/sources/` | MyInstants scraper, yt-dlp wrapper, tool and speech-model downloads |
| `src/listen/` | Player clips: per-app capture, VAD, whisper-server client, voice isolation, bite cutting, feed |
| `src/palette.rs` | Colour tokens shared by the window and the HUD, with contrast tests |
| `src/ui/` | egui interface: `shell` (sidebar, toasts, shortcuts), `widgets` (component kit), `onboarding` (setup wizard), `board`, `library`, `discover`, `feed` (player clips), `settings/`, `pickers`, `trim`, `tray` |
| `src/update.rs` | Update check and in-place install from GitHub Releases (`RELEASES_REPO`); the UI is `src/ui/updates.rs` |
| `src/ptt.rs` | Push-to-talk settings and press/release timing (pure, tested) |
| `src/search.rs` | Ranking for HUD library search |
| `src/core.rs` | Wires the hook, HUD and audio together so they work while the window is hidden |

## Contributing

Bug reports, fixes and ideas are welcome: see [CONTRIBUTING.md](CONTRIBUTING.md). Please report
security problems privately, as described in [SECURITY.md](SECURITY.md).

## Licence

soundbored is released under the [MIT licence](LICENSE). `THIRD-PARTY-NOTICES.txt` in the release
zip lists the open-source software it's built on, with their licences.

soundbored isn't affiliated with MyInstants, YouTube, VB-Audio or any other site or tool it works
with. You're responsible for having the right to use the clips you download, and recording other
people may need their consent where you live.

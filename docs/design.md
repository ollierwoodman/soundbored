# Soundbored: Rust game-voice soundboard (Windows first)

> The original v1 design record. Some details have changed since (see `docs/player-clips.md` and
> the README); where they disagree, the code and README are current.

## Context

The goal is a lightweight desktop soundboard that plays clips **into game voice chat** while the player keeps talking.
- **Clips** come from MyInstants, from YouTube and other sites via yt-dlp, and from local files.
- **Playing a clip:** press a trigger chord you choose to open a small HUD over the game, then press a slot key (1–0 / Q–P / A–L / Z–M).
- **Shortcuts:** chord + slot key together plays the clip straight away. Esc cancels.

**Decisions:**
- **UI:** egui/eframe.
- **Platform:** Windows-only v1, with every OS-specific part behind a small interface so Linux and macOS can be added later.
- **Online sources:** MyInstants and yt-dlp.

### Hard constraint: the virtual microphone
Windows has no API for creating a virtual mic without a signed kernel driver. The app therefore relies on **VB-Audio Virtual Cable**, which is free.
- **Install:** you install it yourself. Its licence doesn't allow bundling, so the app detects it and links to it.
- **Mixing:** the app passes your real mic through and mixes the clips in, so you can talk while a clip plays:

```
real mic ──► [soundbored mixer @48 kHz] ──► "CABLE Input"   (game/Discord mic = "CABLE Output")
clips ─────┘            └──(clips only)──► headphones (monitor)
```

- **When the app isn't running:** the game hears no mic. A setup guide explains this, and there's an option to start the app with Windows.

## Behaviour spec: hotkeys and HUD (the core of the app)
- **Key identity:** physical keys, so slot positions stay put on non-QWERTY layouts and labels show the active layout.
  - Stored as winit `KeyCode`, mapped from scancode plus the extended flag.
  - Left and right modifiers count as the same key when matching chords.
- **Slots:** 36 keys in rows `1234567890`, `qwertyuiop`, `asdfghjkl`, `zxcvbnm`, all on one board.
- **Trigger:** fires on a key-down when the set of held keys **exactly equals** the chord, so Ctrl+Shift+Alt+F does not fire Shift+Alt+F.
  - The key that completes the chord is swallowed. Keys pressed earlier in the chord inevitably reach the game.
  - Default chord: Ctrl+Alt+S. Change it in Settings with a recorder that reads the raw keyboard hook.
- **Arming:** the trigger arms the HUD, but it is drawn only after a short delay (default 120 ms).
  - The delay stops the HUD flashing when you play a clip directly.
  - If the game is in exclusive fullscreen, where the HUD can't be shown, a short tone plays on the monitor output instead.
- **While armed:**
  - A **bound** slot key, newly pressed, plays its clip and closes the HUD (optional setting: keep the HUD open).
  - **Esc** cancels.
  - **Backspace** stops all playing clips.
  - These keys are swallowed along with their key-ups.
  - Any other key, including unbound slots, passes through to the game, so movement keys still work.
  - Auto-repeat is ignored. Keys already held when the HUD armed don't count as slot presses.
  - The HUD cancels itself after 4 s by default.
- **Direct play:** pressing a slot key while the full chord is still held, or completing the chord while a slot key is held, plays the clip without showing the HUD.
- **Playback mode:** by default a new clip stops the previous one; a setting allows clips to overlap, up to 8 at once.

## Architecture
A single binary crate, with all core work kept **off the UI thread** so it keeps running while the window is hidden in the tray.

| Thread | Owns |
|---|---|
| main (eframe) | UI and tray. Edits config and the library, publishes `Arc<ArcSwap<Board>>`, sends commands |
| hook | `WH_KEYBOARD_LL` plus its message loop, the `HotkeyMachine`, timers (`SetTimer`), a watchdog that reinstalls the hook. The callback only updates state and posts a message to its own thread; side effects run in the loop |
| HUD | Layered popup window and its message loop, driven by posted messages |
| audio (cpal) | Mic capture callback → `rtrb` ring → CABLE output callback (mic + voices + soft limiter); monitor output callback (voices only) |
| workers | Network, yt-dlp, decode/import jobs. Results go back over channels, followed by `ctx.request_repaint()` |

### Hard rules for the keyboard hook
- The callback must not allocate, lock, log or panic (wrap it in `catch_unwind`). Windows removes a hook that takes longer than about 1 s.
- When a key is swallowed while Alt, Win, Ctrl or Shift is held, inject a dummy key (VK 0xE8) tagged in `dwExtraInfo`. Otherwise Windows sees a lone modifier tap that opens the Alt menu or Start, switches layout, or toggles Pinyin.
- Ignore only the injected events that carry our own tag, so AutoHotkey and Synapse users still work.
- Re-sync held keys with `GetAsyncKeyState` and clear them on session lock and unlock, to recover from lost key-ups.
- Reinstall the hook every 60 s and after resume.
- Never log key presses, both for privacy and to reduce antivirus keylogger heuristics.

### Hard rules for the HUD window
- Extended styles: `WS_EX_LAYERED|TOPMOST|TOOLWINDOW|NOACTIVATE|TRANSPARENT`.
- On every show:
  - call `SetWindowPos(HWND_TOPMOST, SWP_NOACTIVATE|SWP_SHOWWINDOW)`;
  - place it on the foreground window's monitor;
  - size it for that monitor's DPI.
- Embed a per-monitor-v2 DPI manifest.
- It looks like a piece of the main window: the same palette (`src/palette.rs`, including *Increase contrast*), Board key colours, keycaps, list-row selection and Phosphor icons.
- Shapes come from the small anti-aliased rasteriser in `src/hud/raster.rs`. Text is drawn with GDI `DrawTextW`, which gives CJK font linking and ellipsis truncation; icons use the Phosphor font loaded with `AddFontMemResourceEx`.
- The frame is shown with `UpdateLayeredWindow` (per-pixel alpha), so the rounded corners are smooth; the opacity setting is the constant alpha.
- The painted key grid is kept and shown again as is until the board or HUD settings change, so opening the HUD doesn't repaint.
- Layout lives in a pure `HudModel` so other OSes can reuse it.
- Detect exclusive fullscreen with `SHQueryUserNotificationState`.

### Audio
- **Internal rate:** 48 kHz stereo, fixed.
- **Output streams:** cpal 0.18 converts the rate for output streams, so CABLE Input and the monitor are both opened at 48 kHz.
- **Mic:** captured at its native rate and resampled only if it isn't 48 kHz.
- **Clock drift:** drop or duplicate one frame when the ring drifts more than about 5 ms from its target fill.
- **Clips:** decoded with symphonia (mp3, AAC-LC in m4a or mp4, ogg/vorbis, flac, wav) and resampled offline with rubato.
  - All bound clips are decoded ahead of time. Clips are capped at about 30 s.
  - Finished clip buffers are returned over a queue so nothing is freed inside a callback.
- **Devices:** saved by `DeviceId`, falling back to a name containing "CABLE Input". If a device is lost, it is reopened with retries.
- **Volume:** a soft limiter on the cable output, plus a gain per clip and a loudness normaliser using ebur128.

### Clip sources
- **MyInstants:**
  - Search with `GET https://www.myinstants.com/en/search/?name=Q&page=N`.
  - Each `div.instant` result has the mp3 path in `button.small-button[onclick]`, matched by the regex `play\('([^']+)'`; the title in `a.instant-link`; and the id in `favorite('N')`.
  - No `.instant` elements means the source is unavailable (for example, a Cloudflare check).
  - Requests use a generic User-Agent and stay polite.
- **yt-dlp:**
  - `yt-dlp.exe` and `deno.exe` are downloaded on demand into `%APPDATA%\soundbored\tools`. YouTube now needs a JavaScript runtime.
  - Settings has an "Update yt-dlp" button that runs `-U`.
  - Search runs `ytsearch10:<q> --flat-playlist -J`. Pasting a URL works for YouTube, TikTok, X, Reddit and other sites.
  - Downloads use the format chain `ba[acodec^=mp4a.40.2]/ba[ext=m4a]/b[ext=mp4][acodec^=mp4a]`, so there's no ffmpeg dependency. Opus-only or HLS-only media shows an "unsupported format" error in v1.
  - The trim dialog opens on import.

### Storage
- Location: `%APPDATA%\soundbored\`.
- `config.toml`: devices, volumes, chord, HUD options, playback mode.
- `library.json`: id, name, source, url, file, duration, trim, gain.
- `clips\`: the original audio files.
- `logs\`: log files.
- Writes are atomic: write a temp file, then rename.

### UI (eframe)
- **Board:** a keyboard-shaped grid. Drag a clip onto a key with egui's drag and drop; right-click to unbind or preview.
- **Library:** search filter, preview (monitor only), rename, trim with a waveform, gain, delete, and import by file picker or by dropping files from Explorer.
- **Browse:** a source switch (MyInstants / YouTube & URL), results with preview, plus Add and Add & bind.
- **Settings:**
  - mic, CABLE and monitor devices, with level meters;
  - volumes;
  - chord recorder;
  - HUD position, scale, opacity, delay and timeout;
  - playback mode;
  - start with Windows;
  - yt-dlp tools.
- **VB-Cable setup banner and guide:** install link, "set the game or Discord mic to CABLE Output", and "turn off Discord Krisp/echo cancellation".
- **Admin hint:** shown when an elevated game is in the foreground, with a "restart as admin" button.
- **Tray icon:** close-to-tray.

## Project layout (`soundbored/`)
- **`Cargo.toml`** and **`build.rs`**: `build.rs` embeds the manifest and icon with winresource.
- **`assets/`**: the icon.
- **`src/`**:
  - `main.rs`: logging, panic hook, single-instance mutex, `core::start()`, `run_native`;
  - `core.rs`: starts and owns everything that runs without the UI;
  - `config.rs`, `library.rs`, `board.rs`.
- **`src/input/`**:
  - `chord.rs`: pure state machine, `on_key(KeyEvent) -> Decision { swallow, actions }`;
  - `keymap.rs`, `hook_win.rs`.
- **`src/hud/`**: `model.rs`, `win32.rs`.
- **`src/audio/`**: `engine.rs`, `mixer.rs` (pure), `passthrough.rs`, `decode.rs`, `resample.rs`, `loudness.rs`, `devices.rs`.
- **`src/sources/`**: `myinstants.rs`, `ytdlp.rs`, `tools.rs` (downloads and updates yt-dlp and Deno).
- **`src/platform/win/`**: `single_instance.rs`, `autostart.rs` (HKCU Run key), `elevation.rs`, `fullscreen.rs`.
- **`src/ui/`**: `app.rs`, `board.rs`, `library.rs`, `browse.rs`, `settings.rs`, `trim.rs`, `tray.rs`.
- **`tests/fixtures/`**: a saved MyInstants search page and a yt-dlp search JSON file.

**Dependencies**, at the versions checked on 2026-12-05 (use the latest compatible versions at build time):
- **UI:** eframe 0.38 (`default-features=false`; features `glow`, `default_fonts`, `system_fonts`, `clipboard`, `links`), tray-icon 0.28, rfd, image (png only).
- **Keys:** winit 0.30 (feature `serde`), used only for `KeyCode` and scancode mapping.
- **Audio:** cpal 0.18.2, symphonia 0.6 (features `mp3`, `aac`, `isomp4`), rubato, rtrb, ebur128.
- **Windows:** windows 0.62, the same version cpal uses.
- **Network and parsing:** ureq 3, scraper, regex, zip.
- **Shared state and channels:** crossbeam-channel, arc-swap.
- **Config and errors:** serde, serde_json, toml, directories, anyhow.
- **Logging:** tracing, tracing-subscriber, tracing-appender.
- **Build:** winresource.

The newer crates changed their APIs: egui 0.38 split `App` into `logic`/`ui`, cpal 0.18 uses `DeviceId` and an explicit `play()`, and symphonia 0.6 has a new decoder API. Code against their current docs, not older tutorials.

## Phases (each ends runnable and tested)
0. **Setup:**
   - Rust 1.95 or later (stable, MSVC toolchain);
   - Cargo skeleton, `build.rs` with manifest and icon, logging, panic hook;
   - an empty tabbed eframe window and `cargo test` set up.
1. **Input:**
   - `chord.rs`, written test-first with table-driven tests covering every rule in the behaviour spec;
   - keymap, `hook_win.rs` with the watchdog, dummy key and recorder;
   - a debug panel showing the machine's state.
2. **Audio:**
   - device enumeration and selection, VB-Cable detection;
   - decode and resample;
   - `mixer.rs` and drift handling, test-first;
   - the CABLE and monitor streams and mic passthrough.
3. **HUD, tray and core wiring:**
   - the HUD thread and model;
   - the fullscreen cue;
   - tray, close-to-tray and the full hotkey → HUD → play flow with the window hidden.
4. **Library and Board:**
   - import by picker or dropping files, `library.json` and `config.toml`;
   - drag-and-drop binding grid;
   - preview, trim with waveform, gain and loudness normalisation.
5. **MyInstants:** parser tested against the fixture, search with paging, preview, Add and Add & bind.
6. **yt-dlp:** tool download and update, search, URL import, the format chain, progress, trim on import.
7. **Hardening:**
   - single instance, autostart, elevation detection and hint, VB-Cable setup guide;
   - device-loss recovery;
   - a release build with `windows_subsystem = "windows"`.

**Out of v1, but the code leaves room for them:**
- Linux (evdev plus a PipeWire virtual source the app creates) and macOS (CGEventTap plus BlackHole);
- push-to-talk key injection;
- Opus/ffmpeg support;
- multiple boards or pages;
- code signing.

## Verification
- **Automated** (`cargo test`, `cargo clippy -- -D warnings`):
  - **HotkeyMachine:** exact-match chords, either-side modifiers, direct play in both orders, Esc, Backspace, timeout, auto-repeat, keys held before arming, matched swallowing of key-ups, unbound keys passing through;
  - **mixer:** mic + voices sum, limiter, drift drop and duplicate, the stop-previous vs overlap modes;
  - **decode:** a WAV generated in the test, plus an m4a fixture;
  - **MyInstants parser** on the fixture and the **yt-dlp JSON parse**;
  - **config and library** load and save round trips.
- **Manual end-to-end** (after installing VB-Cable):
  1. Set Discord's input to "CABLE Output" and run its Mic Test. Talk while triggering clips and hear both, with no clicks or drift over 10 minutes.
  2. Check the CABLE Output level meter in Windows Sound settings → Recording.
  3. In Notepad, with the HUD open, slot keys don't type, Esc and Backspace are swallowed, Alt chords don't open menus, and Shift chords don't toggle Pinyin.
  4. In a borderless-fullscreen game, the HUD appears on top without stealing focus and direct play shows no HUD.
  5. In an exclusive-fullscreen game, the tone plays and the slot keys still work.
  6. With the window hidden in the tray, the full flow still works.
  7. Unplugging and re-plugging the headset recovers.
  8. With an elevated app in front, the admin hint appears.
  9. Browse searches MyInstants and YouTube, adds a clip, trims and binds it, and it plays in-game.
- **Release check:** the release exe is roughly 10–15 MB and uses little CPU at idle.

## Risks and limitations (communicated in the app's guide)
- **Exclusive fullscreen:** the HUD can't appear over it; the tone is the fallback.
- **Elevated games:** the app must run as admin to see keys while one is focused.
- **Keys leak to the game:** the earlier keys of a chord, and unbound keys while the HUD is open, still reach the game.
- **Discord/game noise suppression** can eat clips; turn it off for best results.
- **MyInstants scraping and YouTube changes** can break; yt-dlp updates itself on demand.
- **Antivirus:** an unsigned exe with a keyboard hook may be flagged as a keylogger.
- **Content:** you're responsible for the rights to what you download.

## Later additions
- **Player clips, tags and the 47-key board:** see `docs/player-clips.md`. The board now covers every character key (`` ` `` through `/`); slot rows and offsets live in `src/input/keys.rs`.

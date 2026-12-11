# Soundbored: player clips from voice chat, tags, and 11 more keys

> Design record for player clips, tags and the 47-key board (approved 2026-12-06). The original
> v1 design is in `docs/design.md`.

## Context

Three additions to soundbored:

1. **Player clips.** A local speech-to-text model "hears" game voice chat and cuts what other players say into short sound bites on its own. The bites appear in a feed you can see in game; pressing a key saves one to the library and binds it to that key. Saved bites get a tag, `PGA` by default.
2. **Tags.** Create your own tags, tag clips, and filter and search by tag.
3. **More keys.** `` ` - = [ ] \ ; ' , . / `` become bindable, taking the board from 36 to 47 keys.

**Decisions made:**
- Voice chat is **English**, so English-only Whisper models are used.
- The feed shows as a **corner overlay plus a HUD view**: new bites pop into a click-through corner panel that fades out, and *HUD chord → Tab* opens a list you act on.
- **Voice comes from any app, and game sounds must be kept out of bites.** Two layers handle this (see C):
  1. **Per-app channels:** every app is captured separately, so Discord voice is never mixed with game audio.
  2. **Voice isolation:** a speech-enhancement model removes game sounds when the voice chat lives inside the game's own audio.

**Target hardware:**
- A typical gaming laptop: an 8-core CPU and an integrated GPU that the game is already using.
- Speech-to-text therefore runs on the **CPU**, at lower priority, using about 4 threads.
- The build must not need CMake or libclang (see "No build changes" below).

## Behaviour spec

### A. 47 bindable keys
```
`  1  2  3  4  5  6  7  8  9  0  -  =
     Q  W  E  R  T  Y  U  I  O  P  [  ]  \
      A  S  D  F  G  H  J  K  L  ;  '
        Z  X  C  V  B  N  M  ,  .  /
```
- **Row offsets:** `ROW_OFFSETS = [0.0, 1.5, 1.75, 2.25]`, matching a real keyboard now that the row starts with `` ` ``.
- **Labels:** keys still show the active layout's character via `platform::layout_label`.
- **Saved bindings carry over.** The board is saved by key *name*, not slot index, so existing bindings survive even though the indices change.
- **HUD size:** the HUD becomes about 38% wider (14.5 key widths instead of 10.5). `place()` shrinks it to fit within 96% of the monitor's work area.

### B. Tags
- **Data:** `library.json` gains `tags: [{id, name, color}]`, and each clip gains `tags: [id]`. Fields use `#[serde(default)]`, so old files load unchanged.
- **Names:** trimmed, unique ignoring case, at most 32 characters. Colours are picked automatically from a palette and can be changed.
- **Search** (Library tab, Board clip list and HUD search):
  - a plain word matches the clip name *or* a tag name, so typing `pga` in the HUD lists your player clips;
  - `#word` must match a tag (prefix match) and only works in the app windows, since the HUD can't type `#`.
- **Library tab:**
  - a row of tag chips that filter the list (selecting several requires all of them);
  - tag chips on each clip;
  - a 🏷 button with checkboxes for each tag and a "new tag" box;
  - a **Tags…** window to rename, recolour or delete tags (with confirmation), showing how many clips use each.
- **Board tab:** the clip list gets the same chip filter.

### C. Listening and cutting bites (off until you turn it on)
- **Turning it on** in *Settings → Player clips*:
  1. A one-time notice appears: "Transcription runs on this PC. Nothing leaves it, and nothing is kept unless you save a clip. Recording people may need their consent where you live."
  2. whisper-server (9 MB) and the base.en model (60 MB) download, plus DeepFilterNet the first time an app needs isolation.
  3. The tray tooltip and Feed tab show **● Listening**. The tray menu gets *Pause listening*.
- **Per-app channels:** each app is captured on its own channel.
  - **How:** every 3 s soundbored lists the apps that have an active audio session and opens one *include-process-tree* loopback capture per app. Soundbored itself is never captured.
  - **Why:** each channel has its own history, VAD and bites, so a Discord bite holds only Discord audio and never the gunfire the game played at the same moment.
  - **Labels:** bites show their app ("Discord", "cs2").
  - **Settings list:** apps seen so far, each with ☑ listen and ☑ isolate voices, remembered by exe name.
    - Known **voice apps** (Discord, TeamSpeak, Mumble, Steam, Teams, Zoom…) default to listen on, isolation off, since they're already clean.
    - Known **music players** (Spotify, foobar2000, AIMP, MusicBee, QQMusic, CloudMusic, KuGou…) default to off, to avoid lyric spam.
    - **Everything else**, including games and browsers, defaults to listen on, isolation on.
- **Voice isolation**, for in-game voice chat mixed with game sounds:
  - Each utterance from an isolating channel is cleaned with **DeepFilterNet 3**, a 48 kHz speech-enhancement model, before transcription.
  - Bites are cut from the cleaned audio, so both the text and the saved clip lose most gunfire and music.
  - **Engine:** the official prebuilt `deep-filter` command-line tool, downloaded on demand into `tools\` like yt-dlp (48 kHz WAV in, WAV out).
  - **Fallback:** if no Windows build is published, use the pure-Rust `nnnoiseless` (RNNoise) in-process. It's weaker on gunfire but needs no download.
  - It runs only on detected speech, about 0.1× real time.
- **Cutting bites:**
  1. VAD finds where each stretch of speech starts and ends.
  2. Whisper transcribes that stretch with word timings.
  3. The stretch is cut into bites:
     - a short stretch becomes **one bite**, cut on the VAD boundaries, which are the most accurate;
     - longer speech splits at sentence ends or pauses of 350 ms or more, and neighbouring phrases are merged up to the maximum length (6 s by default);
     - every cut moves to the quietest 10 ms nearby, with 120 ms of padding before and 200 ms after.
- **What gets dropped:**
  - bites shorter than 0.4 s;
  - filler-only bites ("um", "uh");
  - blank or bracketed tags like `[BLANK_AUDIO]`;
  - likely Whisper hallucinations: low average word confidence, high no-speech probability, or stock phrases such as "Thanks for watching!" on short noise;
  - the same text repeated within 10 s.
- **Feed limits:** the feed keeps the newest 50 bites, held **in memory only**, for 10 minutes (configurable). Nothing reaches disk unless you save it.

### D. In-game feed
- **Corner overlay:**
  - a second layered window: topmost, click-through, never takes focus;
  - shows the last 4 bites as `🎙 "text"`, each for 20 s, with a hint line ("Ctrl+Alt+S, Tab to save");
  - it hides itself when nothing is fresh;
  - position, scale and on/off are set in Settings (default: right edge, vertically centred).
- **HUD feed view:** with the HUD armed, **Tab** opens the list, newest first, with the newest selected. Each row shows the text, its length and how long ago it was heard. Keys:

| Key | Action |
|---|---|
| ↑ / ↓ (hold to repeat) | select |
| Space | hear it yourself (monitor only) |
| any of the 47 slot keys | save, tag and **bind to that key**, then close |
| Enter | save and tag without binding, then close |
| Del / Backspace | dismiss from the feed |
| Tab | back to the key grid |
| Esc, or the stop chord | close (the stop chord also stops sounds) |

- **While the feed view is open,** every key is swallowed, as in search. It closes after 20 s with no key press.
- **Empty states:** "Listening is off" / "Nothing yet — bites appear when someone talks".
- **Binding to a key that's already used** replaces that binding. The old clip stays in the library, and the overlay confirms: `✓ "BRUH" → Q (was "vine boom")`.

### E. Saved clip
- Saved as `clips/<id>.wav`: mono, 16-bit, 48 kHz.
- **Name** is the transcript (`clean_name`, at most 80 characters), and **source** is the new `ClipSource::VoiceChat`. The transcript is also stored for search.
- **Tag** is the one from Settings (`PGA` by default; the tag is created if missing).
- Loudness normalisation is applied the usual way. You can trim it later in the normal trim editor.
- **Feed tab** (new main-window tab): status, Pause/Resume, and the same list with ▶ / 💾 Save / ⌨ Bind… (key picker) / ✕.

## Architecture

```
per-app captures (WASAPI process loopback, 48k, one per audio app) ──rtrb──► listener thread
     channel = { History ring (mono i16 48 kHz, 60 s), 48→16 kHz FIR, earshot VAD → utterances }
     utterance ─► [isolate? DeepFilterNet] ─► STT client ──HTTP 127.0.0.1──► whisper-server.exe (child process, below-normal priority)
               ─► segment → bites → Feed (ArcSwap, owner = listener)
               └─ overlay updates ──► HUD thread (overlay window)
hook thread: HotkeyMachine Phase::Feed → actions → FeedSession (core) → HUD feed view / engine Preview
                                                 └─ CoreEvent::SaveBite{bite, slot} ──► UI thread (owns library+config)
```
- **Who owns what:**
  - the listener thread owns the feed; everyone else reads a published `Arc` (the same pattern as `Snapshot`);
  - the UI thread stays the only writer of the library and config.
- **Saving while soundbored is hidden in the tray:** this works, because `logic()` keeps running after `request_repaint` (the tray's *Show* already relies on this). The UI then republishes the snapshot, so the new key plays at once.
- **Hook callback** stays allocation-free. It only gains a new phase and new actions. Feed contents live in core's `FeedSession`, as search does today.

### Speech-to-text engine: `whisper-server.exe` from whisper.cpp, run as a child process
**Why this engine:**
- **No build changes and a small exe.** Linking whisper-rs would need CMake plus either LLVM or bundled bindings, and the `GGML_NATIVE` CPU-target trap. sherpa-onnx pulls a 128 MB static library or extra DLLs, and its main benefit is Chinese, which soundbored doesn't need (voice chat is English).
- **Crash isolation.** A native crash in the model can never take down the keyboard hook.
- **Same pattern as yt-dlp and Deno:** downloaded on demand, with no CMake or libclang needed.

**Download:**
- Pin a nightly build of whisper.cpp, because the latest tagged release has no binaries: `releases/download/b5907/whisper-bin-x64.zip` (9 MB). Confirm the tag when implementing.
- Extract only `whisper-server.exe`, `whisper.dll`, `ggml*.dll` and the `ggml-cpu-*.dll` set into `tools\whisper\`. The CPU DLLs pick the right instruction set at runtime.
- The exe needs the VC++ 2015–2022 runtime. Check for `vcruntime140.dll`/`msvcp140.dll`/`vcomp140.dll` and show the Microsoft redistributable link if any is missing (VS 2022 is installed here, so they're present).

**Launch:** `-m <model> -t <threads> -l en --host 127.0.0.1 --port <free> -nfa --dtw <preset> --no-fallback -bs 1`.
- `--dtw` matches the model (`tiny.en`, `base.en` or `small.en`); it's skipped for a custom model file.
- **Process handling:**
  - `CREATE_NO_WINDOW`, at `BELOW_NORMAL_PRIORITY_CLASS`;
  - assigned to a Job object with kill-on-close, so it never outlives soundbored;
  - restarted with backoff after a crash (2 s, 10 s, 60 s, then an error status).
- **Lifetime:** started when listening is on, and stopped on Pause or Off to free its RAM (about 200 MB for base.en).

**Requests:**
- `POST /inference`, multipart `file` (16 kHz mono 16-bit WAV built in memory), `response_format=verbose_json`, `temperature=0`.
- **Token → word merge** (pure, `stt.rs`): a token starting with a space begins a new word; special tokens `[_…]` are skipped. Words take `start`/`end`/`t_dtw` and the minimum token probability. The segment's `no_speech_prob` and `avg_logprob` feed the hallucination filter.
- **Batching:** whisper.cpp always encodes a 30 s window, so a 2 s request costs as much as a 30 s one. When utterances queue up, `pack()` joins them with 0.6 s gaps of silence, up to 25 s, into one request, and `unpack()` maps the words back. Both are pure and tested.

**Model:**
- `ggml-base.en-q5_1.bin` (60 MB, default), `tiny.en` (32 MB) or `small.en` (190 MB) from `huggingface.co/ggerganov/whisper.cpp/resolve/main/`.
- If that fails, it falls back automatically to the same path on `hf-mirror.com`.
- **Use a model file…** accepts any ggml model.
- **Expected cost:** with base.en on 4 threads, about 0.5–1 s per request.

## Files

**Keys:**
- `src/input/keys.rs`: 47 slots, new rows and offsets, tests.
- Tests that use `Slot(n)` (`board.rs`, `config.rs`, `keys.rs`) switch to `Slot::from_key`.
- `src/ui/board.rs`: grid unit = width / 14.5, wider clamp.
- `src/hud/model.rs`: fit-to-monitor scale clamp.

**Tags:**
- `src/library.rs`: `Tag`, `TagId`, `Clip.tags`, `Clip.transcript`, `ClipSource::VoiceChat`.
  - New methods: `create_tag`, `ensure_tag`, `rename_tag`, `delete_tag`, `set_clip_tag`.
  - `search` learns `#tag` and matching on tag names.
- `src/search.rs`: `rank` takes `Candidate { name, tags, added }`; a tag match scores 2.
- `src/core.rs`: `SearchEntry.tags_lower`.
- New `src/ui/tags.rs`: chip filter bar, tag picker popup, Tags… manager. Used from `ui/library.rs` and `ui/board.rs`.

**Listening:**
- New `src/listen/`:
  - `mod.rs`: `Listener::start/configure/pause/dismiss/shutdown`, and a status of Off, Downloading, Loading, Listening, Paused or Error.
  - `dsp.rs` (pure): downmix, 3:1 FIR decimator, `History` ring with absolute sample positions, `snap_to_quiet`, fades.
  - `utterance.rs` (pure): `UtteranceTracker` over a `FrameClassifier` trait; earshot implements it, and tests use a fake. Settings:
    - start above 0.6, continue above 0.35;
    - 250 ms pre-roll, 450 ms hang-over;
    - utterances limited to 0.2–20 s, forcing a cut at the quietest point.
  - `segment.rs` (pure): words + utterance → `BiteSpan`s, following the rules in C.
  - `feed.rs` (pure): the store (cap, expiry, dedupe, dismiss) and `FeedSession` (selection, view).
  - `stt.rs`: `Transcriber` trait and `Transcript { words: [{text, start_ms, end_ms, p}], no_speech, avg_logprob }`.
    - Pure helpers: `merge_tokens`, `pack`/`unpack`, an in-memory WAV builder and a multipart body builder (ureq has no multipart support).
    - `WhisperServer`: spawn, health check, `transcribe`, restart, Job object.
    - Parser tests run against `tests/fixtures/whisper_verbose.json`, a real response captured in step 4.
  - `channels.rs`: polls `audio_apps()` every 3 s and opens or closes one capture + `Channel` per enabled app. Each channel holds 60 s of history, roughly 6 MB.
  - `isolate.rs`: a `Denoiser` trait with two implementations: the `deep-filter` tool (temp WAV round trip) and the `nnnoiseless` fallback.
  - `apps.rs` (pure): the known voice-app and music-player tables, and per-app defaults.
- New `src/platform/loopback_win.rs`:
  - process-loopback capture of one process tree, via the **`wasapi` 0.28** crate (`AudioClient::new_application_loopback_client(pid, include_tree)`). It uses the same `windows 0.62` as us, so nothing is duplicated.
    - Event-driven, on its own MTA thread, requesting 48 kHz stereo 16-bit (the format must be given explicitly; `GetMixFormat` isn't available).
    - Research says the crate maps `include_tree=false` to *exclude* mode, so the first test checks that include mode really captures only the target app.
  - `audio_apps()`: enumerates audio sessions on all render devices and returns PID, exe name and display name. Soundbored's own PID is skipped.
  - A facade in `platform/mod.rs`; other OSes return "not supported yet".
- `src/sources/tools.rs`:
  - `install_whisper()`: pinned zip, extracting the matching files (`extract_single` generalised to `extract_matching`);
  - `install_deep_filter()`: the release binary, using the same progress pattern as yt-dlp.
- `src/sources/models.rs`: model catalogue, a streaming `.part` download with progress, and a mirror fallback. Models go in `%APPDATA%\soundbored\models\`.

**Hotkeys and HUD:**
- `src/input/chord.rs`: `MachineConfig.feed`, `Phase::Feed{deadline}`, `FEED_TIMEOUT_MS = 20_000`.
  - New actions: `FeedOpen`, `FeedMove(i8)`, `FeedPreview`, `FeedSave(Option<Slot>)`, `FeedDismiss`, `FeedBack`.
  - Table-driven tests in the existing style.
- `src/hud/`:
  - `FeedView`/`FeedItem` and `OverlayView` in `mod.rs`;
  - `feed_layout` and `overlay_layout` in `model.rs`;
  - in `win32.rs`: `View::Feed` + `paint_feed`, which reuses the search row drawing; the overlay `HWND` + `paint_overlay`; and `HudCommand::{Feed, Overlay}`.
- `src/core.rs`:
  - owns the `Listener` and `FeedSession`;
  - new `CoreEvent::SaveBite { bite, slot }`;
  - previews go through the existing `EngineCommand::Preview`.

**UI and config:**
- `src/ui/app.rs`:
  - `Tab::Feed`;
  - `on_save_bite()`: write the WAV with `hound`, call `library` add + `ensure_tag` + `board.set`, publish, toast;
  - tray *Pause listening*.
- New `src/ui/feed.rs`.
- `src/ui/settings.rs`: a *Player clips* section covering:
  - enable;
  - the per-app list (listen / isolate voices toggles, live "speaking" dot per app);
  - model (Fast tiny.en / **Balanced base.en** / Accurate small.en / file…) with download;
  - threads (1–8, default 4);
  - maximum bite length;
  - keep-for minutes;
  - overlay on/off, position and time;
  - save tag.
- `src/config.rs`: `PlayerClipsConfig` (all `serde(default)`).
- `Cargo.toml`:
  - `earshot` 1.2: pure-Rust neural VAD, 16 kHz, 256-sample frames, about 95 KB.
  - `wasapi` 0.28.
  - `nnnoiseless`, only if the DeepFilterNet tool turns out to be unavailable.
  - `windows` features `Win32_Media_Audio`, `Win32_System_Com` and `Win32_System_JobObjects`, for audio sessions and the worker job.
  - The exe grows by well under 1 MB; whisper and the model live in `%APPDATA%`.
- `README.md` and `docs/design.md`: new sections.

## Build order (each step ends with tests green and clippy clean)
1. **47 keys:** keys, board, HUD and grid widths; PNG render check.
2. **Tags:** model + search + UI; old `library.json` still loads.
3. **Pure listening core:** dsp, utterance, segment, feed, with unit tests.
4. **STT engine and model download:**
   1. Confirm the pinned whisper nightly tag, and whether a Windows `deep-filter` build exists (if not, use `nnnoiseless`).
   2. Capture a real `verbose_json` response as a test fixture.
   3. Run the opt-in test on synthesised speech.
5. **Process-loopback capture and the per-app channel manager;** opt-in test.
6. **Integration:**
   - `Phase::Feed` and `FeedSession`;
   - HUD feed view and overlay;
   - `SaveBite`;
   - Feed tab and Settings;
   - README.
7. **Release build** using the rename trick.

## Verification
- **Unit tests** (`cargo test`, `cargo clippy -- -D warnings`):
  - 47-slot round trip;
  - board TOML with names `` ` ``, `\`, `'`;
  - tags CRUD and back-compat;
  - `#tag` and plain-word tag search;
  - `Phase::Feed` key table, including timeout, repeat and the stop chord;
  - decimator stopband, `snap_to_quiet`, utterance tracker with a fake classifier, segment rules;
  - feed store cap, expiry and dedupe; `FeedSession`;
  - layouts fit;
  - PNG renders of the wide grid, feed view, empty feed and overlay (`SOUNDBORED_HUD_PNG`).
- **Opt-in** (`SOUNDBORED_STT_TEST=1`): Windows SAPI synthesises "No way he just did that. Who has the bomb?" into a WAV. The full pipeline then has to produce bites whose text matches and whose boundaries fall within ±150 ms of the silence gaps.
- **Opt-in loopback** (`SOUNDBORED_LOOPBACK_TEST=1`; plays sound, so only run with your OK when you're not gaming):
  - Two child PowerShell processes play at the same time: A plays synthesised speech and B plays loud noise bursts.
  - A's channel must contain the speech and almost none of B's noise (correlation check), and B's channel must have no utterances.
  - A tone played by soundbored itself appears in no channel.
- **Opt-in isolation:** synthesised speech is mixed with gunshot-like noise bursts at 0 dB SNR. After `Denoiser`, the noise energy between words drops by at least 15 dB, and STT on the cleaned audio still yields the sentence.
- **Manual** (asked for, never while you're playing):
  1. Play a YouTube video of people talking; bites appear in the overlay within about 2 s of each phrase ending.
  2. Ctrl+Alt+S, Tab, ↓, press `[`: the clip is in the Library tagged PGA and bound to `[`.
  3. Ctrl+Alt+S, `[` plays it into voice chat.
  4. With listening on and continuous speech, total CPU for soundbored stays below about 10% (base.en, 4 threads), and the HUD and hook show no lag.
  5. With soundbored hidden in the tray, step 2 still works.

## Risks and limitations
- **Exclusive fullscreen:** the overlay isn't visible, though Tab in the HUD still works by key.
- **Game sounds:**
  - Per-app channels fully separate Discord from the game.
  - For in-game voice chat, isolation removes most, but not all, game sound: loud explosions under a voice may leave artefacts.
  - Game NPC or cutscene dialogue is speech too, so it will produce bites. You can untick the game, or dismiss those bites.
- **Speakers:** there's no way to tell who said what; bites aren't labelled per player.
- **Timing and accuracy:** word timings are approximate, which is why short phrases use VAD boundaries and cuts are snapped to quiet points. Fast or slang speech will sometimes be mistranscribed, but the audio is still correct.
- **Consent:** recording people may require their consent; the one-time notice says so.
- **Pinned downloads:**
  - whisper.cpp ships its Windows binaries only as nightly builds, so the build is pinned (a known-good one) rather than "latest", and a future update means bumping one constant.
  - whisper-server needs the VC++ runtime, so the app checks for it and links the redistributable if it's missing.
- **Laptop load:** listening adds CPU load and heat while gaming. Fast (tiny.en) and fewer threads are available, and the tray's *Pause listening* stops it entirely.

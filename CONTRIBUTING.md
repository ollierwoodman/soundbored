# Contributing to soundbored

Thanks for helping. Bug reports, fixes and ideas are all welcome. For anything bigger than a small
fix, please open an issue first so we can agree on the approach before you spend time on it.

## Building and testing

You need Rust 1.95 or later and the MSVC build tools (Visual Studio Build Tools with the C++
workload). soundbored is Windows-only for now. The README's [Building](README.md#building) section
has the full list of commands. The ones you'll use most:

```sh
cargo run                                          # debug build, with a console showing logs
cargo fmt                                          # format (settings in rustfmt.toml)
cargo clippy --all-targets -- -D warnings          # CI fails on any warning
cargo test                                         # unit tests plus headless UI tests
```

CI runs `cargo fmt --check`, clippy and `cargo test` on Windows for every pull request.

### UI snapshots

The UI tests (`tests/ui_*.rs`) run the whole app headless with
[egui_kittest](https://github.com/emilk/egui/tree/main/crates/egui_kittest) and compare each page
against a PNG in `tests/snapshots/ui/`. They also fail if any control has no accessible name.

If you change the UI on purpose, update the images and commit them with your change:

```sh
UPDATE_SNAPSHOTS=1 cargo test
```

Look at the changed PNGs before committing: they're the reviewer's view of your change. If CI fails
on a snapshot you didn't touch, download the `snapshot-diffs` artifact from the run to see why.

### Tests that touch your machine

Some tests are `#[ignore]`d because they use the network, real audio devices or simulated key
presses. CI doesn't run them; run the ones related to your change by hand:

| Test | What it does |
|---|---|
| `cargo test --test live_sources -- --ignored` | Searches MyInstants; downloads yt-dlp and Deno and searches YouTube |
| `cargo test --test ptt_engine -- --ignored` | Opens real audio devices (plays a silent clip) |
| `cargo test --test ptt_inject -- --ignored` | Sends a real F13 key press |
| `cargo test --test hook_record -- --ignored` | Sends real key presses, including `V` and Ctrl+Alt+F, which can reach whatever window has focus; opens a small window |
| `cargo test --test player_clips -- --ignored` | Downloads and runs whisper.cpp and DeepFilterNet, plays tones, uses Windows text-to-speech |

Add `--nocapture` to see their output.

## Where things are

The README's [Layout](README.md#layout) table maps the source tree. The design records in `docs/`
explain why things work the way they do:
- `docs/design.md`: the hotkey and HUD behaviour spec, threading and audio.
- `docs/player-clips.md`: player clips, tags and the 47-key board.

A few areas need extra care:
- **The hotkey state machine** (`src/input/chord.rs`) is pure and table-tested against the spec in
  `docs/design.md`. Changes to it need matching test rows.
- **The keyboard hook** (`src/input/hook_win.rs`) runs inside every key press on the system. It must
  stay fast, never block, and never store or log keys.
- **Privacy:** soundbored has no telemetry, and its logs and diagnostics never contain keys typed or
  speech heard. Please keep it that way.

## Pull requests

- Keep each pull request to one change, and say what you tested by hand if tests can't cover it
  (audio, the HUD over a game, the hook).
- Run `cargo fmt`, `cargo clippy --all-targets -- -D warnings` and `cargo test` before pushing.
- User-facing changes: update the README, and add a line under *Unreleased* in `CHANGELOG.md`.

By contributing, you agree that your contribution is licensed under the project's
[MIT licence](LICENSE).

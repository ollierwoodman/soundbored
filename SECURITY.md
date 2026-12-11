# Security policy

soundbored runs a system-wide keyboard hook, downloads and runs helper tools (yt-dlp, Deno,
whisper.cpp, DeepFilterNet), and can replace its own exe when it updates. A security problem in any
of these could affect everything on your PC, so reports are very welcome.

## Reporting a vulnerability

Please **don't open a public issue**. Report it privately instead: on this repository's
**Security** tab, choose **Report a vulnerability**. Only the maintainer can see the report.

Please include:
- what an attacker could do, and what they'd need (for example: on the same network, a malicious
  web page, or a crafted MyInstants page);
- steps or a proof of concept;
- the soundbored version (Settings → About).

soundbored is maintained by one person in their spare time. You can expect an acknowledgement
within a week. Fixes ship in a new release, and you'll be credited in the advisory unless you'd
rather not be.

## Supported versions

Only the latest release gets security fixes.

## In scope

- The keyboard hook: keys leaking into storage, logs or the network, or the hook being used to
  inject input.
- The updater: anything that gets soundbored to install an exe that didn't come from this
  repository's releases.
- Tool and model downloads, and running those tools.
- Parsing untrusted content: MyInstants pages, yt-dlp output, audio files, `config.toml` and
  `library.json`.
- Player clips: speech or audio leaving the PC, or being written to disk without the user saving it.

Problems in yt-dlp, Deno, whisper.cpp or DeepFilterNet themselves belong with those projects.

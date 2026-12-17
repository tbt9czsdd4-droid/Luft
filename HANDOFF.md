# Handoff: 2026-12-17, before M9.5

## State
- Milestone: **M9 Polish and release** (4/6 complete: **M9.1**, **M9.2**, **M9.3**, **M9.4** done; next: **M9.5**).
- Build and tests: green (`./scripts/check.sh`, 267 offline tests passing, 5 `#[ignore]` live/stress tests; `dev-mcp` builds cleanly; `desktop-file-validate` and `xmllint`/`plistlib` pass).

## User Blockers
- **Linux build dependency (before M9.5):** Install ALSA dev headers (`sudo dnf install alsa-lib-devel` on Fedora 45) so `rodio` (`cpal`/`alsa-sys`) can compile (`pkg-config --modversion alsa` is currently missing; runtime `libasound.so.2`/`libpulse`/`libpipewire` are present).
- **Visual confirmation (M9.4):** Please launch `cargo run -p luft`, check the window/taskbar icon (and Preferences / Engine I/O Log windows), and open `Help -> About Luft` to confirm the icon design and sizing look good.

## Confirmed M9.5 Decisions (locked with user)
- **Audio crate:** `rodio` with minimal WAV playback features on an off-UI worker thread (never blocks UI; safe/silent in headless tests). Record `rodio` in `AGENTS.md` Decisions log when added.
- **Playback triggers:** Play sounds on entered moves AND stepping through moves (`Left`/`Right`/move-list jumps); silent during batch analysis and game load.
- **Sound assets & config:** Synthesize crisp original wooden chess WAVs (`move`, `capture`, `check`, `castle`, `promotion`, `game_end`) via a reproducible generator script, bundled under `assets/sounds/` (GPL-3.0-or-later, with user-dir override support alongside `pieces/`/`boards/`), plus a sound toggle in `Preferences -> General` persisted under `[general]`.

## Done in M9.4
- **Icons & desktop targets (`assets/icons/`, `scripts/generate-icons.py`, `assets/{desktop,macos,windows}/`):** Designed original `assets/icons/luft.svg`, generated hicolor PNGs (16–512 px), `luft.ico`, and `luft.icns`, wired window icons + `Help -> About Luft` icon + `slint::set_xdg_app_id("luft")`, and added `luft.desktop`, `Info.plist`, and Windows `luft.rc` embedding in `crates/app/build.rs` with unit tests.

## Next
- Verify `pkg-config --modversion alsa` succeeds (after user runs `sudo dnf install alsa-lib-devel`), then implement **M9.5** in `ROADMAP.md`, followed by **M9.6** (release packaging & `README.md`).

## Open issues and gotchas
- Panel stats rows elide on narrow panels; revisit if needed.

## How to run
- `./scripts/check.sh`
- `cargo run -p luft`
- `python3 scripts/generate-icons.py`

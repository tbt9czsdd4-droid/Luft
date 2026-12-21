# Handoff: 2026-12-21, after M16.2 (M16 complete, pending user visual verification & milestone gate)

## State
- Milestone: **M16: Offline ECO Opening Classification** (`M16.1`–`M16.2` implemented; awaiting user visual verification and M16 milestone gate review).
- Release baseline: **v0.1.9** (M15 complete).
- Build and tests: green (`LUFT_ASSETS_DIR=$PWD/assets ./scripts/check.sh`). **Gotcha:** `~/.local/share/luft/assets` (an installed copy without `icons/`) shadows the repo assets during `cargo test`, failing `bundled_app_icon_assets_and_desktop_targets_are_valid`; pass `LUFT_ASSETS_DIR=$PWD/assets` when running checks (or re-run `./scripts/install-linux.sh` after building release).

## What landed in M16.2
- **Config & user decision (`crates/app/src/config.rs`, `preferences.rs`, `action.rs`, `state.rs`, `menu.rs`):** Added backward-compatible `[general].show_opening_name` (default `true`) and `[general].opening_name_position` (`above_moves` default / `below_moves`), persisted in place via `patch_config_file`. Exposed as **Above moves / Below moves / Hidden** in **Preferences → General** and as **View → Opening Name** + **View → Opening Name Position** (`Above Moves` / `Below Moves`).
- **Passive UI strip & off-thread lazy loader (`crates/app/ui/main.slint`, `ui/preferences.slint`, `crates/app/src/main.rs`, `themes.rs`):** Added passive 1-line `OpeningStrip` (`ECO · Opening Name`, 24 px, elided, 0 px when hidden/unmatched) switchable above or below the scrollable move list. Added `AssetRoots::openings_dir` / `locate_openings_dir` and one-shot off-thread lazy `OpeningIndex` loading on first non-root standard position (0 ms startup I/O, zero UI-thread blocking, 0 idle timers/wakeups).
- **Packaging & docs:** Updated `scripts/package-linux.sh`, `scripts/package-macos.sh`, `scripts/package-windows.ps1`, and `scripts/install-linux.sh` to bundle and verify `assets/openings/a.tsv`–`e.tsv`, `assets/openings/LICENSE`, and `assets/licenses/CC0-1.0.txt`. Documented offline ECO recognition and CC0 attribution in `README.md`.
- **Tests:** Added config round-trip/backward-compat assertions, `themes.rs` packaging-layout & override tests, and `headless_opening_strip_lazy_load_transpositions_view_and_preferences` in `crates/app/src/main.rs`.

## Next
- Complete the user's visual verification of M16.2 and M16 milestone gate review (and optional v0.1.10 release / local install refresh if requested).
- No further unchecked milestones remain in `ROADMAP.md`; decide next milestone with the user after M16 gate sign-off.

## Open issues and gotchas
- `AGENTS.md` is ~1,260 words, slightly over the ~1,200 target.
- Deferred post-v1 ideas: local Polyglot `.bin` opening book explorer (Layer 2), M9.5 move sounds, narrow-panel stats elision, 3D board homography, scoresheet OCR, CLI file arg, unsaved-changes close guard, undo/redo.

## How to run
- `LUFT_ASSETS_DIR=$PWD/assets ./scripts/check.sh`
- `cargo run --release`

# Handoff: 2026-12-21, v0.1.10 release (M16 complete & verified)

## State
- Milestone: **M16: Offline ECO Opening Classification** (`M16.1`–`M16.2`): **complete**. The user passed every M16.2 visual check and approved the M16 milestone gate.
- Release baseline: **v0.1.10** (M16 complete; tag `v0.1.10` triggers `.github/workflows/release.yml`).
- Build and tests: green (`LUFT_ASSETS_DIR=$PWD/assets ./scripts/check.sh`). **Gotcha:** `~/.local/share/luft/assets` (an installed copy without `icons/`) shadows the repo assets during `cargo test`, failing `bundled_app_icon_assets_and_desktop_targets_are_valid`; pass `LUFT_ASSETS_DIR=$PWD/assets` when running checks (`install-linux.sh` does not copy `icons/`, so refreshing the install does not help).

## What landed in M16.2
- **Config & controls (`crates/app/src/config.rs`, `preferences.rs`, `action.rs`, `state.rs`, `menu.rs`):** Added backward-compatible `[general].show_opening_name` (default `true`) and `[general].opening_name_position` (`above_moves` default / `below_moves`), persisted in place via `patch_config_file`. Exposed as **Above moves / Below moves / Hidden** in **Preferences → General** and **View → Opening Name** + **View → Opening Name Position**.
- **Passive UI strip & off-thread lazy loader (`crates/app/ui/main.slint`, `ui/preferences.slint`, `crates/app/src/main.rs`, `themes.rs`):** Added passive 1-line `OpeningStrip` (`ECO · Opening Name`, 24 px, elided, 0 px when hidden/unmatched) switchable above or below the scrollable move list. Added `AssetRoots::openings_dir` / `locate_openings_dir` and one-shot off-thread lazy `OpeningIndex` loading on first non-root standard position (0 ms startup I/O, zero UI-thread blocking, 0 idle timers/wakeups).
- **Packaging & docs:** Updated `scripts/package-linux.sh`, `scripts/package-macos.sh`, `scripts/package-windows.ps1`, and `scripts/install-linux.sh` to bundle and verify `assets/openings/a.tsv`–`e.tsv`, `assets/openings/LICENSE`, and `assets/licenses/CC0-1.0.txt`. Documented offline ECO recognition and CC0 attribution in `README.md`.
- **Verification:** `LUFT_ASSETS_DIR=$PWD/assets ./scripts/check.sh` green; user passed all M16.2 visual checks and M16 milestone gate.

## Next
- **M17.1** (save-completion race, a confirmed data-loss bug): `handle_pgn_saved` in `crates/app/src/state.rs` assigns the saved path to whichever store is loaded. Then continue through **M17: Safe & Instant** and **M18: Everyday Comfort** (user-approved after the 2026-12-21 audit).
- Confirm the undo/redo shortcuts with the user before M17.2.

## Open issues and gotchas
- `AGENTS.md` is ~1,260 words, slightly over the ~1,200 target.
- Deferred post-v1 ideas: local Polyglot `.bin` opening book explorer (Layer 2), M9.5 move sounds, narrow-panel stats elision, 3D board homography, scoresheet OCR.

## How to run
- `LUFT_ASSETS_DIR=$PWD/assets ./scripts/check.sh`
- `cargo run --release`

# Handoff: 2026-12-21, M17.1 done (save-completion race)

## State
- Milestone: **M17: Safe & Instant**, `M17.1` complete, `M17.2`–`M17.6` open. **M18: Everyday Comfort** follows (both user-approved after the 2026-12-21 audit).
- Release baseline: **v0.1.10** (M16 complete). M17.1 is committed but not released.
- Build and tests: green (`LUFT_ASSETS_DIR=$PWD/assets ./scripts/check.sh`). **Gotcha:** `~/.local/share/luft/assets` (an installed copy without `icons/`) shadows the repo assets during `cargo test`, failing `bundled_app_icon_assets_and_desktop_targets_are_valid`; always pass `LUFT_ASSETS_DIR=$PWD/assets`.

## What landed in M17.1
- **`SaveToken { store_id, revision }`** (`crates/app/src/pgn_store.rs`) replaces the bare `revision` in `Effect::SavePgnDialog`/`WritePgnFile`, `FileIoRequest`, `FileIoEvent::Saved`, and `Action::PgnFileSaved`.
- **`AppState::install_store`** (`state.rs`) is now the only place that replaces `store`; it clears `dirty`, bumps `edit_revision`, and derives a fresh `store_id` from it (revisions never repeat, so ids are unique per session).
- **`handle_pgn_saved`** ignores the path and leaves `dirty` alone when the token's store is no longer loaded, and shows `Saved previous game to <file>` instead. For the same store it still sets the path and clears `dirty` only if the revision matches.
- **Tests** (`state.rs`): `save_completing_after_game_replacement_never_touches_the_new_game` (Save and Save As, each followed by New Game, Open, PGN paste, FEN paste) and `save_completing_after_edits_to_the_same_store_keeps_path_and_stays_dirty`.

## Verification
- The user passed the manual M17.1 check on 2026-12-21, using File -> Save PGN As... with the mouse.
- `Save PGN As` has no default shortcut (`default_chord: None` in `crates/app/src/keymap.rs`). The user tried `Ctrl+Shift+S` and expected it to work; the chord is unused by default. Adding it awaits the user's decision.

## Next
- **M17.2** (undo/redo for game edits). **Blocker:** confirm the shortcuts with the user first (proposed `Ctrl+Z` / `Ctrl+Shift+Z`).
- **M17.3 note:** when a retained store is restored by undo, restore its `store_id` with it (do not go through `install_store`'s fresh id), so a save still in flight for that store is matched again; a late save for a retained, not displayed store should update that store's path and `dirty` state.

## Open issues and gotchas
- `AGENTS.md` is ~1,260 words, slightly over the ~1,200 target.
- Deferred post-v1 ideas: local Polyglot `.bin` opening book explorer (Layer 2), M9.5 move sounds, narrow-panel stats elision, 3D board homography, scoresheet OCR.

## How to run
- `LUFT_ASSETS_DIR=$PWD/assets ./scripts/check.sh`
- `cargo run --release`

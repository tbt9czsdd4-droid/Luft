# Handoff: 2026-12-21, M17.2 done (undo/redo for game edits)

## State
- Milestone: **M17: Safe & Instant**, `M17.1`-`M17.2` complete, `M17.3`-`M17.6` open. **M18: Everyday Comfort** follows.
- Release baseline: **v0.1.10** (M16 complete). M17.1 and M17.2 are committed but not released.
- Build and tests: green. **Gotcha:** `~/.local/share/luft/assets` (an installed copy without `icons/`) shadows the repo assets during `cargo test`; always pass `LUFT_ASSETS_DIR=$PWD/assets`.

## What landed in M17.2
- **`crates/app/src/history.rs`**: `EditHistory` (undo/redo stacks, 200 steps), `EditKind`, `EditSnapshot`. Every edit in `state.rs` takes `edit_snapshot()` first and calls `record_edit(kind, before)` once `current` is final. New edits must do the same.
- **Cheap snapshots**: `GameTree` nodes are `Arc`-shared copy-on-write. `GameTree::restore` swaps in a snapshot and keeps every issued `NodeId` reserved, so the `NodeId`-keyed analysis cache stays valid.
- **Dirty state** is derived: `edit_revision` (content, restored by undo) versus `saved_revision`. `last_revision` only hands out fresh ids.
- **Grouping**: typing in one comment is one step until any other action (navigation, save, ...); a whole-game analysis run is one step (`begin_batch_run`/`end_batch_run`). Undo/redo are refused while a run is active.
- **Displayed node**: undo and redo return to where the edit happened, switching games in multi-game files. Undoing an analysis run keeps the current node if it still exists.
- Edit menu, keymap (`undo`, `redo`), cheat sheet, README and ROADMAP updated.

## Verification
- Automated: headless tests in `tree.rs`, `state.rs`, and the whole-game analysis window test in `main.rs`.
- **Pending: the user's manual check** (`cargo run --release`): undo/redo moves, a deletion, a drawing and a comment with `Ctrl+Z`/`Ctrl+Y` and the Edit menu; `Ctrl+Z` inside the comment box must only undo text; the title's `*` must vanish when undoing back to the saved state.

## Next
- **M17.3** (undo game replacement and close guard), after the manual check. `install_store` currently clears the history. When undo restores a retained store, restore its `store_id`, `saved_revision`, path and active game too (not `install_store`'s fresh id), so a save still in flight is matched. A late save for a retained, not displayed store should update that store's path and saved revision.

## Open issues and gotchas
- Flaky under load: `process::tests::handshake_sends_advertised_options_and_flushes_queued_commands` (engine) can miss the mock's stderr banner, which arrives on a separate reader thread. It failed once, before any M17.2 change.
- `AGENTS.md` is slightly over its ~1,200-word target.
- Deferred post-v1 ideas: Polyglot `.bin` book explorer, M9.5 move sounds, narrow-panel stats elision, 3D board homography, scoresheet OCR.

## How to run
- `LUFT_ASSETS_DIR=$PWD/assets ./scripts/check.sh`
- `cargo run --release`

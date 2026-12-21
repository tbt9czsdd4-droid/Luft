# Handoff: 2026-12-21, M17.3 done (undo game replacement and close guard)

## State
- Milestone: **M17: Safe & Instant**, `M17.1`-`M17.3` complete, `M17.4`-`M17.6` open. **M18: Everyday Comfort** follows.
- Release baseline: **v0.1.10** (M16 complete). M17.1-M17.3 are committed but not released.
- Build and tests: green. **Gotcha:** `~/.local/share/luft/assets` (an installed copy without `icons/`) shadows the repo assets during `cargo test`; always pass `LUFT_ASSETS_DIR=$PWD/assets`.

## What landed in M17.3
- **`history.rs`**: `HistoryEntry` is now `Edit` or `Replacement(LoadedGame)`. `LoadedGame` holds the store, displayed node, `store_id`, and both revisions. Limits: 200 edits, 10 replaced games; games with unsaved edits are never dropped.
- **`state.rs`**: every replacement goes through `install_store`, which records the previous game. A late save finds its replaced game by `store_id` and updates its path and saved revision.
- **Close guard**: `Action::RequestClose` sets `ClosePrompt` (`UnsavedGame`, `UnsavedReplacedGames`, `Saving`) or emits `Effect::CloseWindow`. After each matching save, `advance_close` re-checks what is still unsaved. `FileDialogCancelled` and `FileIoFailed` keep the window open.
- **`main.rs`**: `wire_main_window_close` replaces the old shutdown wiring; `close_main_window` hides all windows. The overlay sits at the end of `main.slint`.

## Verification
- Automated: headless tests in `state.rs` (each replacement kind, late saves, limits, all prompt outcomes) and `headless_close_guard_prompts_for_unsaved_changes_and_closes_every_window` in `main.rs`. Prompt layout checked in rendered snapshots.
- **Manual check still open** (real window manager and native dialogs), `cargo run --release`:
  1. Play `e4`, press `Ctrl+N`, then `Ctrl+Z`: `e4` is back and the title shows `*`.
  2. Close the window: the prompt appears; `Esc` stays.
  3. Close, `Enter`, dismiss the Save dialog: the window stays open. Repeat and save: Luft exits.
  4. Restart, play a move, `Ctrl+N`, close: **Go Back** returns to the game; closing again with **Discard** exits.

## Next
- **M17.4** (event-driven engine wakeups). No open blockers.

## Open issues and gotchas
- Flaky under load: `process::tests::handshake_sends_advertised_options_and_flushes_queued_commands` (engine) can miss the mock's stderr banner, which arrives on a separate reader thread. It failed once, before any M17.2 change.
- Deferred post-v1 ideas: Polyglot `.bin` book explorer, M9.5 move sounds, narrow-panel stats elision, 3D board homography, scoresheet OCR.

## How to run
- `LUFT_ASSETS_DIR=$PWD/assets ./scripts/check.sh`
- `cargo run --release`

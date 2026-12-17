# Handoff: 2026-12-17, after M6.2

## State
- Milestone: **M6 Drawing and annotations** (2/3 done). Next task: **M6.3** (annotation UI: node comment editor, NAG shortcuts `Alt+1`–`Alt+6`, and move-list `ContextMenu` with promote, promote to main line, delete from here, edit comment, set NAG).
- Last commit: `M6.2: Consolidate PGN [%cal]/[%csl] serialization and round-trip tests`.
- Build and tests: green (`./scripts/check.sh`, 202 offline tests passing, 3 `#[ignore]` live tests).

## Done in M6.2
- `crates/core/src/pgn.rs`:
  - Consolidated `format_drawing_commands` so interleaved circles and arrows emit at most one `[%csl ...]` and one `[%cal ...]` per node (preserving relative order within each kind, ordering `[%csl]` vs `[%cal]` by whichever kind appears first so both Lichess and Chess.com fixtures round-trip identically, and normalizing degenerate `from == to` arrows to `[%csl]`).
  - Replaced exact-match `push_unique_drawing` with geometry-keyed `upsert_drawing` (last colour wins) so parsed nodes preserve `NodeAnnotations`'s 1-drawing-per-geometry invariant across duplicate/conflicting `[%cal]`/`[%csl]` tags and `[%cal Ge4e4]` + `[%csl Re4]`.
  - Accepted uppercase square files (`GE2E4`, `bD5`) alongside case-insensitive colour codes, and avoided synthesizing extra blank lines when a `[%...]` tag sits on its own line inside multi-line prose.
  - Added comprehensive round-trip unit tests covering all 4 colours, interleaved shapes, same-geometry overrides, consecutive `{ ... } { ... }` comments, wrapped/malformed items preserved in `extra_commands`, root-only diagrams, and custom Black-to-move FEN games.
- `crates/app/src/state.rs`: added end-to-end `AppState` test verifying `ApplySmartPaste` -> `ToggleDrawing` / `SetComment` / `ClearDrawings` -> `CopyPgn` / `SavePgn` -> `ApplySmartPaste` round-trip while preserving prose and `[%eval]`/`[%clk]`/`[%emt]`.

## Next
Start **M6.3** (final task of M6; stop at the M6 `Done when:` gate afterward for user review):
- Add annotation UI in `crates/app`:
  - Node comment editor (prose only; preserves `[%cal]`/`[%csl]`/`[%eval]`/`[%clk]` and other tags via `Action::SetComment`, suppressing single-key shortcuts while text input has focus).
  - NAG shortcuts (`Alt+1`–`Alt+6` -> `$1`–`$6` via `Action::SetMoveNag`, already in `Action`/keymap—verify bindings and UI display).
  - Move-list `ContextMenu` (promote, promote to main line, delete from here, edit comment, set NAG).
  - Note: check `HANDOFF.md` open issues—remove M0 `--spike-draw`/`--spike-engine` flags at the end of M6 if appropriate, or confirm with the user at the M6 gate.

## Open issues and gotchas
- Keep `--spike-draw`/`--spike-engine` until M6 gate review (decide removal with user).
- Panel stats rows elide on narrow panels; revisit if needed.

## How to run
- `./scripts/check.sh`
- `cargo run -p luft`
- `cargo run --features dev-mcp -p luft` with `SLINT_BACKEND=headless SLINT_MCP_PORT=<port>`

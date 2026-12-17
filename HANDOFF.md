# Handoff: 2026-12-17, after M8.2 (ready for M8.3)

## State
- Milestone: **M8 Link import** (2/3 done: **M8.1** and **M8.2** complete; final task **M8.3** next).
- Build and tests: green (`./scripts/check.sh`, 245 offline tests passing, 4 `#[ignore]` live tests — both live Lichess and Chess.com smoke tests also verified green).

## User Blockers
- None. `User-Agent` (`Luft/0.1.0 (+https://github.com/tbt9czsdd4-droid/Luft)`) and full-study chapter behavior were confirmed by the user in M8.2.

## Done in M8.2
- Added `ureq` 3 (`rustls` + `gzip`) and `serde_json` 1 to `crates/app/Cargo.toml` and logged them in `AGENTS.md`.
- Implemented blocking HTTP fetcher and lazy background worker thread (`LinkImportWorker`) in `crates/app/src/link_fetch.rs` (exported from `crates/app/src/lib.rs`):
  - HTTPS-only `ureq::Agent` with `LINK_IMPORT_USER_AGENT`, 10 s connect / 20 s global timeout, and 32 MiB body cap.
  - **Lichess:** fetches `/game/export/{id}?clocks=true&evals=true` for games and full `/api/study/{studyId}.pgn` for studies (computing `initial_game_index` by matching the chapter's `[Site]` header when a chapter ID was linked).
  - **Chess.com:** fetches `/callback/{live|daily}/game/{id}` to resolve players and UTC archive month(s) (end date prioritized over start date), then queries `https://api.chess.com/pub/player/{user}/games/{YYYY}/{MM}` serially across candidate players/months and matches the exact numeric game ID against both archive `url` and PGN `[Link]` tag.
  - Emits `LinkImportEvent::{Progress, Loaded, Failed}` with clear user-facing errors suggesting PGN paste.
- Added JSON fixtures (`tests/fixtures/chesscom_callback_live.json`, `chesscom_callback_daily.json`, `chesscom_archive_month.json`), 8 offline unit/worker tests, and 2 `#[ignore]` live smoke tests (both passing against real Lichess and Chess.com).

## Next
- Start **M8.3** in `ROADMAP.md` (final task of M8 — trigger the M8 milestone gate review when done!):
  - Wire link import into Smart Paste (`Ctrl+V`) in `crates/app/src/paste.rs` / `state.rs` / `main.rs` and add `File -> Import from Link...` (with a lightweight URL input dialog).
  - Dispatch imports to `LinkImportWorker` off the UI thread, drain `LinkImportEvent`s on the UI poll timer with non-blocking progress feedback, load fetched single/multi-game PGNs (selecting `initial_game_index` for linked study chapters and opening the game picker for multi-game studies), and show clear error messages suggesting PGN paste on failure.
  - Include concrete manual/visual verification steps (and `dev-mcp` inspection if helpful) for the user at the M8 milestone gate.

## Open issues and gotchas
- Panel stats rows elide on narrow panels; revisit if needed.

## How to run
- `./scripts/check.sh`
- `cargo test -p luft --lib link_fetch::tests::live_smoke -- --ignored`
- `cargo run -p luft`

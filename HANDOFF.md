# Handoff: 2026-12-17, after M8.1 (ready for M8.2)

## State
- Milestone: **M8 Link import** (1/3 done: **M8.1** complete; next is **M8.2**).
- Build and tests: green (`./scripts/check.sh`, 237 offline tests passing, 2 `#[ignore]` live tests).

## User Blockers
- Confirm a `User-Agent` contact string for Chess.com PubAPI requests before finalizing **M8.2** (Chess.com requires `User-Agent` with app name and contact info, e.g. GitHub repo URL or email).

## Done in M8.1
- Added offline URL parser and classifier in `crates/app/src/link_import.rs` (exported from `crates/app/src/lib.rs`) with `ChessLink`, `ChessComGameKind`, `LinkParseError`, and `parse_chess_url`:
  - **Lichess games:** `/{id}` (plus `/white`, `/black`), `/game/export/{id}[.pgn]`, `/embed/[game/]{id}`, scheme-less links, angle-bracket wrappers, and subdomains; trims 12-char player IDs to canonical 8-char IDs while preserving base62 case and rejecting reserved 8/12-char Lichess pages (`training`, `analysis`, `practice`, etc.).
  - **Lichess studies:** `/study/{studyId}[/{chapterId}][.pgn]`, `/study/embed/{studyId}[/{chapterId}]`, and `/api/study/{studyId}[/{chapterId}][.pgn]`.
  - **Chess.com games:** `/game/{live|daily}/{id}`, `/analysis/game/{live|daily}/{id}` (with optional `/review` or `/analysis` and query/fragment params), optional locale prefixes (`/es/`, `/pt-BR/`, etc.), legacy `/live/game/{id}`, `/daily/game/{id}`, `/live#g={id}` / `#a={id}`, `/callback/{live|daily}/game/{id}`, `/echess/game?id={id}`, and `/livechess/game?id={id}`.
  - Added 5 offline unit test suites covering all supported variants, 12->8 ID trimming, display/canonical formatting, and specific errors suggesting PGN paste for unsupported/invalid URLs.

## Next
- Start **M8.2** in `ROADMAP.md`: add `ureq` (with `rustls` + JSON parsing, log crates in `AGENTS.md`) and implement the blocking HTTP fetcher on a worker thread with timeouts and custom `User-Agent`:
  - Lichess game export (`GET https://lichess.org/game/export/{id}?clocks=true&evals=true`) and study PGN export (`GET https://lichess.org/api/study/{studyId}.pgn`, or chapter when specified — check preference if relevant).
  - Chess.com: verify whether PubAPI now offers a single-game endpoint; otherwise resolve players & month via `/callback/{live|daily}/game/{id}`, fetch PubAPI monthly archive `https://api.chess.com/pub/player/{user}/games/{YYYY}/{MM}`, and match numeric game ID against both archive `url` and PGN `Link` tag.
  - Add offline fixture tests for JSON parsing/matching and `#[ignore]` live smoke tests.
- Keep Smart Paste and File menu UI wiring for **M8.3**.

## Open issues and gotchas
- Panel stats rows elide on narrow panels; revisit if needed.

## How to run
- `./scripts/check.sh`
- `cargo run -p luft`
- `cargo run --features dev-mcp -p luft` with `SLINT_BACKEND=headless SLINT_MCP_PORT=<port>`

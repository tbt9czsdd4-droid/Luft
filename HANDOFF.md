# Handoff: 2026-12-18, after M10.3

## State
- Latest release: **v0.1.2** (`linux-x86_64`, `macos-arm64`, `windows-x86_64`, `SHA256SUMS.txt`).
- Milestone: **M10 Post-release optimizations** — **M10.1**, **M10.2**, and **M10.3** complete (M10.3 is uncommitted to release tag yet).
- Build and tests: green (`./scripts/check.sh` passes — `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --workspace`).

## What M10.3 changed
- **Automatic `UCI_Chess960` synchronization (`crates/engine/src/search.rs`, `crates/engine/src/batch.rs`):**
  - `SearchRequest` now carries `castling_mode: CastlingMode` (populated from `GameTree::castling_mode()` in both interactive analysis and `BatchCoordinator`).
  - `SearchMachine` tracks `applied_chess960` and automatically sends `setoption name UCI_Chess960 value true|false` before `ucinewgame` / `position` whenever switching between Standard and Chess960 games or after an engine crash/restart (skipping redundant `false` on default Standard startup unless a profile overrode it, and logging a warning if an engine does not advertise `UCI_Chess960`).
- **Alpha-beta arrows always respect `MultiPV` (`crates/app/src/arrows.rs`, `config.rs`, `main.rs`, `ui/preferences.slint`):**
  - Removed the alpha-beta E-loss hide threshold (`alpha_beta_max_loss` / `arrow_max_loss`) from filtering and Preferences → Analysis so classical engines like Stockfish never drop arrows below the active `MultiPV` setting as search depth increases.
  - Alpha-beta arrows are capped only by active `MultiPV` (`ArrowOptions::alpha_beta_max_arrows`) and colour/width-coded by loss; MCTS (Lc0) keeps its `MCTS minimum visit share` filter. Legacy `arrow_max_loss` keys in existing `config.toml` files load cleanly without warnings.

## Next
- Ask the user to visually verify M10.3 (paste a Chess960 FEN/PGN with Stockfish/Lc0 and test a sharp tactical Stockfish MultiPV position), then decide the next post-v0.1.2 task (e.g., macOS `Ctrl+C`/`Cmd+C` test + Windows clippy fix in `ci.yml`, Chess960 UI generator/indicator, M9.5 move sounds, narrow-panel stats elision, or cutting `v0.1.3`).

## Open issues and gotchas
- Earlier GitHub Actions CI run (`ci.yml`) showed `menubar_and_keyboard_shortcuts_dispatch_once_and_sync_menu_state` failing on `macos-latest` (`Ctrl+C` vs `Cmd+C`) and a `windows-latest` clippy issue.
- Chess960 UI items still optional: "New Chess960 Game" generator, Chess960 mode badge.
- Deferred post-v1 ideas: M9.5 move sounds, narrow-panel stats elision.

## How to run
- `./scripts/check.sh`
- `cargo run --release`
- `./scripts/install-linux.sh` (after `cargo build --release`)

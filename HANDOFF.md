# Handoff: 2026-12-18, after M10.3 & v0.1.3 release

## State
- Release: **v0.1.3** tagged, pushed, installed locally to `~/.local`, and GitHub Actions release workflow triggered (`linux-x86_64`, `macos-arm64`, `windows-x86_64`, `SHA256SUMS.txt`).
- Milestone: **M10 Post-release optimizations** — **M10.1**, **M10.2**, and **M10.3** complete and visually verified by the user.
- Build and tests: green (`./scripts/check.sh` passes — `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --workspace`).

## What v0.1.3 shipped (M10.3)
- **Automatic `UCI_Chess960` synchronization (`crates/engine/src/search.rs`, `crates/engine/src/batch.rs`):**
  - `SearchRequest` carries `castling_mode: CastlingMode` (interactive + batch analysis).
  - `SearchMachine` automatically sends `setoption name UCI_Chess960 value true|false` before `ucinewgame`/`position` when switching between Standard and Chess960 games and after engine crashes/restarts.
- **Alpha-beta arrows always respect `MultiPV` (`crates/app/src/arrows.rs`, `config.rs`, `main.rs`, `ui/preferences.slint`):**
  - Removed the alpha-beta E-loss hide threshold from arrow filtering and Preferences → Analysis so classical engines like Stockfish never hide lines below `MultiPV` as depth increases.
  - Alpha-beta arrows are capped only by active `MultiPV` and colour/width-coded by loss; MCTS (Lc0) keeps its `MCTS minimum visit share` filter; legacy `arrow_max_loss` config keys are ignored cleanly.

## Next
- Ask the user what post-v0.1.3 task to tackle next (e.g., macOS `Ctrl+C`/`Cmd+C` shortcut test + Windows clippy fix in `ci.yml`, Chess960 UI game generator/indicator, M9.5 move sounds, or narrow-panel stats elision).

## Open issues and gotchas
- Earlier GitHub Actions CI run (`ci.yml`) showed `menubar_and_keyboard_shortcuts_dispatch_once_and_sync_menu_state` failing on `macos-latest` (`Ctrl+C` vs `Cmd+C`) and a `windows-latest` clippy issue.
- Deferred post-v1 ideas: Chess960 UI generator/badge, M9.5 move sounds, narrow-panel stats elision.

## How to run
- `./scripts/check.sh`
- `cargo run --release`
- `./scripts/install-linux.sh` (after `cargo build --release`)

# Handoff: 2026-12-18, after M10.2 & v0.1.2 release

## State
- Release: **v0.1.2** tagged, pushed, and published via GitHub Actions (`linux-x86_64`, `macos-arm64`, `windows-x86_64`, `SHA256SUMS.txt`), and installed locally to `~/.local`.
- Milestone: **M10 Post-release optimizations** — **M10.1** and **M10.2** complete and visually verified by the user.
- Build and tests: green (`./scripts/check.sh` passes — `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --workspace`).

## What v0.1.2 shipped (M10.1 + M10.2)
- **M10.1 UX & startup polish:** persistent main window size/maximized state (`[window]`), Lichess `/game/{id}[/white|/black]` import, cleaner UCI option labels (`Analysis defaults`), right-pane engine selector dropdown, mouse scroll-wheel move navigation (`[general].scroll_wheel_navigation`, default on), and background Preferences board-asset catalog loading.
- **M10.2 Engine arrow styles & knight routing (`crates/app/src/arrows.rs`, `[analysis]`):**
  - Three curated `arrow_style` presets: **Minimal** (`minimal`, default — ultra-slim tapered barbed arrows, inset tails, opacity hierarchy, hairline dark halo, top-right target badges), **Nibbler Pins** (`nibbler` — compact circular target heads with centred labels), and **Classic** (`classic` — original translucent arrows & solid head-base pills).
  - Two `knight_arrows` modes: **Straight** (`straight`, default, leftmost) and **L-Elbow** (`elbow` — crisp Chess.com-style 90° L-bend).
  - Live 4×4 mini-board preview in Preferences → Analysis + session-only **View → Arrow Style** submenu.

## Next
- Ask the user what post-release milestone or task to tackle next (e.g., fixing the macOS `Ctrl+C`/`Cmd+C` shortcut test and Windows clippy issue in `ci.yml`, M9.5 move sounds, Chess960 UI, or narrow-panel stats elision).

## Open issues and gotchas
- Earlier GitHub Actions CI run (`ci.yml`) showed `menubar_and_keyboard_shortcuts_dispatch_once_and_sync_menu_state` failing on `macos-latest` (`Ctrl+C` vs `Cmd+C`) and a `windows-latest` clippy issue.
- Deferred post-v1 ideas: M9.5 move sounds, Chess960 UI, narrow-panel stats elision.

## How to run
- `./scripts/check.sh`
- `cargo run --release`
- `./scripts/package-linux.sh`
- `./scripts/install-linux.sh` (after `cargo build --release`)

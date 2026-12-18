# Handoff: 2026-12-18, after v0.1.3 release & M11 planning

## State
- Release: **v0.1.3** tagged, pushed, installed locally to `~/.local`, and GitHub Actions release workflow published/running (`linux-x86_64`, `macos-arm64`, `windows-x86_64`, `SHA256SUMS.txt`).
- Milestone: **M10** complete (M10.1–M10.3). Next milestone **M11: Position setup / Board editor** is scoped and locked in `ROADMAP.md` (`M11.1`–`M11.3`).
- Build and tests: green (`./scripts/check.sh` passes — `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --workspace`).

## Locked M11 design decisions (confirmed with user)
- **Window:** Standalone `BoardEditorWindow` (`crates/app/ui/board_editor.slint`) so editing never interferes with the main window, game tree, or active engine until explicitly loaded.
- **Entry & shortcut:** `File -> Setup Position...` with remappable default shortcut `Ctrl+E`.
- **Initial state:** Pre-populated with the currently displayed board position, with `Start Position`, `Clear`, `Current Board`, and `Flip` (`F`) buttons one click away.
- **Chess960:** Include a `Standard | Chess960` mode toggle (auto-selected when the main board is in Chess960), with a `Random 960` button + SP `0–959` input and dynamic rank-1/8 castling checkboxes when Chess960 is active.
- **Commit actions:** Two buttons — **Load Position** (loads into the main board with engine analysis stopped, for spoiler-free puzzles) and **Load & Analyze** (loads and immediately starts engine analysis).

## Next
- Start **M11.1**: implement the pure, UI-free `PositionDraft` builder, castling/EP helpers, Scharnagl Chess960 SP `0–959` generator, live FEN serialization, and live legality validation in `crates/core` with thorough unit tests.

## Open issues and gotchas
- Earlier GitHub Actions CI run (`ci.yml`) showed `menubar_and_keyboard_shortcuts_dispatch_once_and_sync_menu_state` failing on `macos-latest` (`Ctrl+C` vs `Cmd+C`) and a `windows-latest` clippy issue.
- Deferred post-v1 ideas: M9.5 move sounds, narrow-panel stats elision.

## How to run
- `./scripts/check.sh`
- `cargo run --release`
- `./scripts/install-linux.sh` (after `cargo build --release`)

# Handoff: 2026-12-18, after M10.2 refinement (M10 milestone gate — awaiting visual review)

## State
- Release: **v0.1.1** published on GitHub (`linux-x86_64`, `macos-arm64`, `windows-x86_64`, `SHA256SUMS.txt`).
- Milestone: **M10 Post-release optimizations** — **M10.1** and **M10.2** complete (refined per user visual review); stopped at the M10 milestone gate for final visual check.
- Build and tests: green (`./scripts/check.sh` passes — `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --workspace`).

## What M10.2 includes
- **Three engine arrow style presets (`crates/app/src/arrows.rs`, `[analysis].arrow_style`):**
  - **Minimal (`minimal`, default):** ultra-slim tapered shafts, inset tails, swept-back barbed chevron heads, strong secondary opacity fade, hairline dark halo (`stroke-line-join: round`), and compact dark badges tucked in the target square's top-right corner.
  - **Nibbler Pins (`nibbler`):** inset tails and slimmer shafts seamlessly unioned into compact circular target pins (`r = 17.5` best, `15.5` secondary, `8.0` non-head) with bare bold labels centred inside.
  - **Classic (`classic`):** Luft's original slim 70%-alpha Nibbler-coloured outline arrows and solid coloured head-base pills.
- **Knight-move arrow routing (`[analysis].knight_arrows`):**
  - **L-Elbow (`elbow`, default):** crisp Chess.com-style 90° L-shape — two dead-straight perpendicular legs meeting right at the elbow square centre with a sharp 90° inner bend and tight quarter-circle outer elbow.
  - **Straight (`straight`):** direct line from origin to destination.
- **UI & live preview (`crates/app/ui/preferences.slint`, `crates/app/ui/main.slint`, `crates/app/src/main.rs`):**
  - **Arrow appearance** card at the top of Preferences → Analysis with a live 4×4 mini-board preview (`e4..h1`, using active theme & piece set) plus style and knight-routing selectors, live-patched to `config.toml` via `toml_edit` (with serde aliases for legacy `sleek`/`bold`/`curved` values).
  - Session-only **View → Arrow Style** submenu alongside **View → Arrow Labels**.

## Next
- Wait for user visual review of the refined styles (Minimal default, smaller Nibbler pins, crisp 90° Chess.com L-Elbow knight arrows).
- Potential follow-up items once approved: fix the macOS `Ctrl+C`/`Cmd+C` shortcut test and Windows clippy warning seen in earlier `ci.yml` runs, or cut `v0.1.2`.

## Open issues and gotchas
- Earlier GitHub Actions CI run (`ci.yml`) showed `menubar_and_keyboard_shortcuts_dispatch_once_and_sync_menu_state` failing on `macos-latest` (`Ctrl+C` vs `Cmd+C`) and a `windows-latest` clippy issue.
- Deferred post-v1 ideas: M9.5 move sounds, Chess960 UI, narrow-panel stats elision.

## How to run
- `./scripts/check.sh`
- `cargo run --release`
- `./scripts/package-linux.sh`
- `./scripts/install-linux.sh` (after `cargo build --release`)

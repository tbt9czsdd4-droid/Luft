# Handoff: 2026-12-18, after M10.2 (M10 milestone gate — awaiting visual review)

## State
- Release: **v0.1.1** published on GitHub (`linux-x86_64`, `macos-arm64`, `windows-x86_64`, `SHA256SUMS.txt`).
- Milestone: **M10 Post-release optimizations** — **M10.1** and **M10.2** complete; stopped at the M10 milestone gate for user visual review.
- Build and tests: green (`./scripts/check.sh` passes — `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --workspace`).

## What M10.2 added
- **Five engine arrow style presets (`crates/app/src/arrows.rs`, `[analysis].arrow_style`):**
  - **Modern Sleek (`sleek`, default):** inset tails, gently tapered shafts, barbed chevron heads, subtle dark halo outline (`stroke-line-join: round`), opacity hierarchy (`Best` crisp → weaker moves softer), and high-contrast dark slate label pills with class-coloured borders.
  - **Nibbler Pins (`nibbler`):** inset tails, clean shafts seamlessly unioned into circular target heads (`r = 24`/`21.5`, compact `r = 11` for non-head arrows) with bare bold labels centred inside the circle.
  - **Classic Bold (`bold`):** wider vivid high-contrast shafts, inset tails, subtle dark outlines, and dark-rimmed coloured pills.
  - **Minimal (`minimal`):** ultra-slim tapered shafts, strong secondary opacity fade, hairline dark halo, and compact dark badges tucked in the target square's top-right corner (clamped inside board bounds).
  - **Classic (`classic`):** Luft's original slim 70%-alpha Nibbler-coloured outline arrows and solid coloured head-base pills.
- **Knight-move arrow routing (`[analysis].knight_arrows`):** `Curved` (default quadratic Bézier arc), `L-Elbow` (rounded 90° corner), and `Straight`, composing cleanly with all five arrow styles.
- **UI & live preview (`crates/app/ui/preferences.slint`, `crates/app/ui/main.slint`, `crates/app/src/main.rs`):**
  - Added an **Arrow appearance** card at the top of Preferences → Analysis with a live 4×4 mini-board preview (`e4..h1`, using the active theme and piece set) alongside style and knight-routing selectors, live-patched to `config.toml` via `toml_edit`.
  - Added a session-only **View → Arrow Style** submenu mirroring **View → Arrow Labels**.

## Next
- Wait for user visual review of the new arrow styles and knight routing (M10 milestone gate).
- Potential follow-up items once approved: tweak any style proportions/colours per feedback, fix the macOS `Ctrl+C`/`Cmd+C` shortcut test and Windows clippy warning seen in earlier `ci.yml` runs, or cut `v0.1.2`.

## Open issues and gotchas
- Earlier GitHub Actions CI run (`ci.yml`) showed `menubar_and_keyboard_shortcuts_dispatch_once_and_sync_menu_state` failing on `macos-latest` (`Ctrl+C` vs `Cmd+C`) and a `windows-latest` clippy issue.
- Deferred post-v1 ideas: M9.5 move sounds, Chess960 UI, narrow-panel stats elision.

## How to run
- `./scripts/check.sh`
- `cargo run --release`
- `./scripts/package-linux.sh`
- `./scripts/install-linux.sh` (after `cargo build --release`)

# Handoff: 2026-12-18, after M10.1 (v0.1.1 released; post-release optimizations)

## State
- Release: **v0.1.1** published on GitHub (`linux-x86_64`, `macos-arm64`, `windows-x86_64`, `SHA256SUMS.txt`).
- Milestone: **M10 Post-release optimizations** — **M10.1** complete; next task is **M10.2** (explore and implement new engine arrow styles).
- Build and tests: green (`./scripts/check.sh` passes — `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --workspace`).

## What M10.1 added
- **Lichess `/game/` links (`crates/app/src/link_import.rs`):** Added support for `/game/{id}[/white|/black]` URLs (8- or 12-char IDs) alongside `/game/export/{id}` and `/{id}`.
- **Release publish fix (`.github/workflows/release.yml`):** Added `actions/checkout@v4`, `GH_REPO`, and `--verify-tag` to the `publish` job; cut and published `v0.1.1`.
- **Persistent window size (`crates/app/src/config.rs`, `crates/app/ui/main.slint`, `crates/app/src/main.rs`):** Added optional `[window]` (`width`, `height`, `maximized`) config, restored before `MainWindow` shows and saved on close + 800 ms resize debounce (never overwriting broken configs).
- **Cleaner engine options (`crates/app/src/preferences.rs`, `crates/app/ui/preferences.slint`, `crates/app/src/main.rs`):** Removed `"Nibbler: ..."` suffixes from UCI option subtitles/meta labels and renamed the toggle title to `"Analysis defaults"` (preserving `nibbler_defaults` in TOML).
- **Right-pane engine selector dropdown (`crates/app/ui/main.slint`, `crates/app/src/main.rs`):** Replaced the `"Start position"` header and `"Start"` button with a compact engine selector dropdown (+ `"Configure engines…"` jumping to Preferences → Engines; multi-game badge retained).
- **Scroll-wheel move navigation (`crates/app/src/config.rs`, `crates/app/ui/main.slint`, `crates/app/ui/preferences.slint`, `crates/app/src/main.rs`):** Scrolling down/up over the board pane steps to next/previous move (20 px accumulator for discrete wheels and smooth trackpads), controlled by `[general].scroll_wheel_navigation` (default `true`, toggle in Preferences → General).
- **Instant Preferences open (`crates/app/src/main.rs`, `crates/app/ui/preferences.slint`):** Moved `AssetCatalog` board texture decoding and swatch downsampling to a background thread (`luft-asset-catalog`) polled on the timer, eliminating the ~3 s UI freeze on first Preferences open.

## Next
- Start **M10.2** in `ROADMAP.md`: explore new engine arrow styles with the user before implementing. Current arrow geometry, ranking, colours, and head-pill rendering live in `crates/app/src/arrows.rs`, `crates/app/ui/main.slint` (`engine-arrows` / `engine-arrow-labels`), and `crates/app/ui/preferences.slint` (Analysis tab).

## Open issues and gotchas
- Earlier GitHub Actions CI run (`ci.yml`) showed `menubar_and_keyboard_shortcuts_dispatch_once_and_sync_menu_state` failing on `macos-latest` (`Ctrl+C` vs `Cmd+C`) and a `windows-latest` clippy issue; worth investigating in a later M10 task.
- Deferred post-v1 ideas: M9.5 move sounds, Chess960 UI, narrow-panel stats elision.

## How to run
- `./scripts/check.sh`
- `cargo run --release`
- `./scripts/package-linux.sh`
- `./scripts/install-linux.sh` (after `cargo build --release`)

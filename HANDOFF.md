# Handoff: 2026-12-18, after M9.6 (M9 milestone gate)

## State
- Milestone: **M9 Polish and release** — all v1 tasks complete (**M0**–**M9.4** and **M9.6** done; **M9.5** move sounds deferred to post-v1). Awaiting user review at the **M9 milestone gate** before tagging v0.1.0 or planning post-v1 work.
- Build and tests: green (`./scripts/check.sh` — 269 offline tests passing, 5 `#[ignore]` live/stress tests; `desktop-file-validate` passes; GitHub Actions YAML parses cleanly).
- Local Linux release packaging verified: `./scripts/package-linux.sh` built `dist/luft-0.1.0-linux-x86_64.tar.gz` (18 MB); extracted tarball and repo-mode `scripts/install-linux.sh` both passed install, `desktop-file-validate`, asset/icon checks, and `--uninstall`.

## What M9.6 added
- **Runtime asset discovery (`crates/app/src/themes.rs`):** `locate_bundled_assets()` now searches `LUFT_ASSETS_DIR`, `./assets`, `<exe_dir>/assets` (portable), `<exe_dir>/../Resources/assets` (macOS `Luft.app`), `<exe_dir>/../share/luft/assets` (Unix prefix installs, following symlinks), XDG data directories (`$XDG_DATA_HOME`, `$XDG_DATA_DIRS`), and the source checkout, with unit test coverage.
- **Windows release subsystem (`crates/app/src/main.rs`):** Added `#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]` so Windows release builds launch without an extra console window.
- **Packaging & install scripts (`scripts/`):**
  - `scripts/install-linux.sh` (install/uninstall from either extracted tarball or repo checkout into `$PREFIX`, default `~/.local`)
  - `scripts/package-linux.sh` (`dist/luft-<ver>-linux-<arch>.tar.gz`)
  - `scripts/package-macos.sh` (ad-hoc-signed `Luft.app` in `dist/luft-<ver>-macos-<arch>.zip`)
  - `scripts/package-windows.ps1` (`dist/luft-<ver>-windows-<arch>.zip`)
- **GitHub Actions (`.github/workflows/`):**
  - `ci.yml`: Linux/macOS/Windows checks (`fmt`, `clippy`, `cargo test`, `desktop-file-validate`) on push/PR.
  - `release.yml`: builds `linux-x86_64` (`ubuntu-22.04`), `macos-arm64` & `macos-x86_64` (`macos-latest`), and `windows-x86_64` (`windows-latest`) on `v*` tags or manual `workflow_dispatch`, generates `SHA256SUMS.txt`, and publishes GitHub Releases on tags.
- **User docs (`README.md`):** Updated features, release install guides for Linux/macOS/Windows, clone-and-run Cargo manual (with note on `cargo install`), local packaging commands, engine setup, and full shortcuts table.

## Next
- User review of the **M9 milestone gate** (optionally dry-run the `Release` workflow via `workflow_dispatch` on GitHub to verify macOS and Windows bundles on clean runners, and test the local Linux tarball/install).
- Decide next steps: cut `v0.1.0` tag or plan post-v1 backlog (e.g. M9.5 move sounds, Chess960 UI, narrow-panel stats elision).

## Open issues and gotchas
- macOS and Windows packages could not be executed locally on this Linux host; verify via GitHub Actions `Release` (`workflow_dispatch`) and clean-machine smoke tests before tagging `v0.1.0`.
- Panel stats rows elide on narrow panels; revisit post-v1 if needed.

## How to run
- `./scripts/check.sh`
- `cargo run --release`
- `./scripts/package-linux.sh`
- `./scripts/install-linux.sh` (after `cargo build --release`)

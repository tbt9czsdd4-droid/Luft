# Handoff: 2026-12-18, before M9.6

## State
- Milestone: **M9 Polish and release** (**M9.1**–**M9.4** done; **M9.5** move sounds reverted and deferred to post-v1; next & final task: **M9.6**).
- Build and tests: green (`./scripts/check.sh`, 267 offline tests passing, 5 `#[ignore]` live/stress tests; `dev-mcp` builds cleanly; `desktop-file-validate` and `xmllint`/`plistlib` pass).

## Done in M9.4
- **Icons & desktop targets (`assets/icons/`, `scripts/generate-icons.py`, `assets/{desktop,macos,windows}/`):** Designed original `assets/icons/luft.svg`, generated hicolor PNGs (16–512 px), `luft.ico`, and `luft.icns`, wired window icons + `Help -> About Luft` icon + `slint::set_xdg_app_id("luft")`, and added `luft.desktop`, `Info.plist`, and Windows `luft.rc` embedding in `crates/app/build.rs` with unit tests.

## Next
- Confirm **M9.6** packaging scope with the user (target archive/installer formats for Linux/macOS/Windows, GitHub Actions release workflow vs local packaging scripts, and `README.md` screenshots), then implement **M9.6** and run the M9 milestone gate.

## Open issues and gotchas
- Panel stats rows elide on narrow panels; revisit if needed.
- On Linux Wayland, the taskbar icon resolves via `luft.desktop` + hicolor icons once installed in XDG paths (covered by M9.6 packaging/install instructions).

## How to run
- `./scripts/check.sh`
- `cargo run -p luft`
- `python3 scripts/generate-icons.py`

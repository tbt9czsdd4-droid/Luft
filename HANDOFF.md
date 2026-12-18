# Handoff: 2026-12-18, before M9.6

## State
- Milestone: **M9 Polish and release** (**M9.1**–**M9.4** done; **M9.5** move sounds reverted and deferred to post-v1; next & final task: **M9.6**).
- Build and tests: green (`./scripts/check.sh`, 268 offline tests passing, 5 `#[ignore]` live/stress tests; `desktop-file-validate` passes).

## Recent Fixes (after M9.4)
- **UCI-first framing:** Updated `Help -> About Luft` (`crates/app/ui/main.slint`), `assets/desktop/luft.desktop`, and `README.md` to frame Luft as a fast analysis GUI for any UCI engine with first-class Lc0/MCTS comfort features (not Stockfish/Lc0-only).
- **Engine-pane MultiPV stepper & `+`/`-` shortcuts:** Added a compact `PV  −  N  +` stepper on the engine pane header when an alpha-beta engine advertising `MultiPV` is active (hidden for MCTS/Lc0), plus remappable `+` / `-` shortcuts (`Action::IncreaseMultiPv` / `Action::DecreaseMultiPv`, persisted to the active profile's `uci_options.MultiPV` in `config.toml`, updating Preferences and restarting search live).

## Next
- Confirm **M9.6** packaging scope with the user (target archive/installer formats for Linux/macOS/Windows, GitHub Actions release workflow vs local packaging scripts, and `README.md` screenshots), then implement **M9.6** and run the M9 milestone gate.

## Open issues and gotchas
- Panel stats rows elide on narrow panels; revisit if needed.
- On Linux Wayland, the taskbar icon resolves via `luft.desktop` + hicolor icons once installed in XDG paths (covered by M9.6 packaging/install instructions).

## How to run
- `./scripts/check.sh`
- `cargo run -p luft`
- `python3 scripts/generate-icons.py`

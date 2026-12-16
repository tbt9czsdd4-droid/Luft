# Handoff: 2026-12-16, after M3.1

## State
- Milestone: **M3 Engine core (1/6 tasks done)**
- Last task commit: `M3.1` Minimal TOML config loader/saver (`serde`, `toml`, `directories`) with safe default fallback + warning banner on broken config, `.bak` backup on later save, and `EngineProfile` structs
- Build and tests: green (`./scripts/check.sh` and `cargo check --features dev-mcp -p luft` pass with zero warnings; 78/78 offline tests green, 1 `#[ignore]` live engine test)

## Done in M3.1
- Confirmed persisted TOML config design with the user: OS config dir (`directories::ProjectDirs::from("", "", "luft")/config.toml`) + `LUFT_CONFIG` env override; native TOML values in `[engines.uci_options]` (`bool`/`i64`/`String`); broken config files left untouched at startup with a warning, and backed up to `config.toml.bak` before any later save.
- Added `serde` (`derive`), `toml` (`1`), and `directories` (`6`) to `crates/app/Cargo.toml` and implemented `crates/app/src/config.rs` (`AppConfig`, `EngineProfile`, `EngineKindOverride`, `UciOptionValue`, `ConfigLoadResult`, `ConfigStore`, `resolve_config_path`, `load_config_from_path`, `save_config_to_path`).
- Wired `ConfigStore::load()` into `UiController` in `crates/app/src/main.rs` so startup warnings from broken or repaired configs surface via the dismissible status banner and `stderr` without crashing.
- Added offline unit tests in `crates/app/src/config.rs` and `crates/app/src/main.rs` covering path resolution, Stockfish/Lc0 TOML round-trip, partial/future-section hand-edited configs with ID normalization, broken-file non-destructive fallback + `.bak` backup on save, and headless `MainWindow` warning banner display.

## Next
- Task: **M3.2** Implement unified `Eval` type in `crates/core` (White POV, `cp`/`mate` + bound, optional WDL permille, optional Q, derived expected score `E`) and engine kind detection (`AlphaBeta` vs `Mcts` from `id name` + override) with unit tests.
- First step: Add `crates/core/src/eval.rs` (zero UI/thread deps) with `Score` (`Cp(i32)` / `Mate(i32)`), `ScoreBound` (`Exact` / `Lower` / `Upper`), `Wdl` (`win`/`draw`/`loss` permille), `Eval` (White POV normalization helper from side-to-move UCI scores + expected score `E` priority: WDL `(W + D/2)/1000` -> `(Q + 1)/2` -> logistic curve over `cp`, mate -> `1.0`/`0.0`), and `EngineKind` (`AlphaBeta` / `Mcts`) + `detect_engine_kind(id_name, override)` matching `Lc0`/`Leela`/`Ceres` case-insensitively.

## Open issues and gotchas
- Keep `--spike-draw` and `--spike-engine` compiling/working until superseded in M3.6/M4/M6.
- Provisional shortcuts (`Home`, `End`, `Backspace`, etc.) will be reviewed/refined in `M9.1`; re-verify Slint `MenuItem.shortcut` interaction with `TextInput` focus when text inputs land in M5/M6.

## Waiting on the user
- None; no blockers for **M3.2**.

## How to run
- `./scripts/check.sh`
- `cargo run -p luft`
- `cargo run --features dev-mcp -p luft`

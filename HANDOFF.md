# Handoff: 2026-12-20, after M14.1 (M14 complete)

## State
- Milestone: **M14: Zero-idle wakeups & lazy secondary windows** — **complete** (`M14.1` implemented and verified).
- Next milestone: **M15: Interactive Search Controls (`searchmoves` Focus/Exclude & Show Threat)** — ready to start at **`M15.1`** after user review of M14.
- Release baseline: **v0.1.8** (M14.1 changes on top of v0.1.8).
- Build and tests: green (`./scripts/check.sh` passes across `luft`, `luft-core`, `luft-engine`, and `luft-vision`).

## What landed in M14.1
- **On-demand background, engine & resize timers:** Replaced the permanent 60 ms `file_io_timer` and 150 ms `engine_timer` loops in [crates/app/src/main.rs](file:///home/patrick/projects/Luft/crates/app/src/main.rs) with strictly on-demand `background_poll_timer`, `engine_poll_timer` (including single-tick idle command flush for idle `setoption`/`ucinewgame`/`PressEngineButton`), and one-shot `window_geometry_timer` triggered by Slint `changed width`/`height` callbacks in [crates/app/ui/main.slint](file:///home/patrick/projects/Luft/crates/app/ui/main.slint). Added `FileIoWorker::has_pending_work()` in [crates/app/src/file_io.rs](file:///home/patrick/projects/Luft/crates/app/src/file_io.rs).
- **Lazy secondary windows:** Removed eager startup construction of `PreferencesWindow`, `EngineLogWindow`, and `BoardEditorWindow` in `main()`. Each secondary window is now lazily instantiated and wired on first open via `SecondaryWindows` and `UiHost` with zero reference cycles, and cleanly hidden on main-window close.
- **Tests:** Added headless tests covering lazy window creation/wiring (`headless_secondary_windows_are_created_lazily_and_wired_on_first_open`), on-demand background/geometry timers (`headless_background_and_geometry_timers_run_strictly_on_demand`), on-demand engine poll timer + idle command flush (`headless_engine_poll_timer_stops_when_idle_and_flushes_idle_commands`), and `FileIoWorker::has_pending_work()`.
- **Roadmap:** Appended **M14** (complete) and **M15: Interactive Search Controls (`searchmoves` Focus/Exclude & Show Threat)** (`M15.1`–`M15.4`) to [ROADMAP.md](file:///home/patrick/projects/Luft/ROADMAP.md).

## Next
- Wait for user review of M14 (optional visual smoke check: launch `cargo run`, open Preferences / Engine I/O Log / Board Editor, resize window, toggle analysis on/off), then begin **`M15.1`**.

## Open issues and gotchas
- Deferred post-v1 ideas: M9.5 move sounds, narrow-panel stats elision, 3D physical-board homography, scoresheet text OCR, CLI file arg, unsaved-changes close guard, undo/redo.

## How to run
- `./scripts/check.sh`
- `cargo run --release`

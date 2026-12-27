# Handoff: 2026-12-27, M22 planned

## Next task
**M22.1** (find chess in any text), the first of ten tasks of "M22: Paste Anything" in `ROADMAP.md`. Nothing of M22 is built yet; the user has accepted the plan. No blockers for M22.1 to M22.4. M22.5 needs about 30 real screenshots from the user (Chess.com, ChessBase, books, videos, phone); the user was asked on 2026-12-27 and has not answered yet, so remind them.

## State
- Release 0.2.0 is on GitHub for all three systems (2026-12-23). The user tried the Windows version and it worked fine (2026-12-27). `~/.local/bin/luft` is the same build.
- Tests at the last code change: 526 passed, 8 ignored. The commit of the plan has no code, only documents and `tests/fixtures/paste`.
- `target/` is empty: the first check takes 1.5 minutes.
- For the next release, the version is in `Cargo.toml`, `Cargo.lock`, and `assets/macos/Info.plist`. Push `main`, wait for CI, then push the tag. GitHub sometimes has no free macOS runner; then start the job again (`gh run rerun <id> --failed`).

## Start of M22.1
- `parse_smart_paste` (`crates/app/src/paste.rs`) decides by the whole text; `apply_smart_paste` (`state.rs`) and `handle_smart_paste_from_clipboard` (`controller/import.rs`) use it. If text fails, a picture in the clipboard is tried; keep that.
- "M22 plan" and "M22 baseline" in `DECISIONS.md` have the user's choices and all measurements.

## Tools
- `scripts/check-fast.sh`: formatting, Clippy, and all tests side by side, with the assets of the project. For `check.sh` and plain `cargo test`, set `LUFT_ASSETS_DIR=$PWD/assets`; otherwise the installed copy is used.
- `tools/ui` (see its `README.md`): drive the app without a display, compare two builds, make the README pictures. Buttons have no labels there: `press_at` in `drive.py` finds them by position.

## Gotchas
- `target/` grows fast (5 GB per full check). Delete what you put there, but not `target/` itself and not with `cargo clean`: it is a Btrfs subvolume. Keep scripts in `tools/`, without personal paths (public repository).
- The user works in the terminal: put plans and summaries into the reply. For checks by eye, have a release build ready (3 minutes).
- `scripts/install-linux.sh` first deletes the installed `assets` folder. Ask before deleting anything outside the project.
- After a Slint update, check the menu keys (M20.15 in `DECISIONS.md`).
- Tests that open or save a file need a config in a temporary folder and must not search for real engines (`NoEngineFinder`).
- UI scripts must open copies of `tests/fixtures`: Ctrl+S overwrites the opened file.
- Not tried by hand on macOS: engine search, saving, native menu and its arrow keys.
- `/tmp` is a RAM disk: put large builds into `target/`.
- Deferred: narrow-panel stats elision, Polyglot opening books (M16).

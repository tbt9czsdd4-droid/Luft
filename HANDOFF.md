# Handoff: 2026-12-27, M22.1 done

## Next task
**M22.2** (forgiving moves) of "M22: Paste Anything" in `ROADMAP.md`. No blockers for M22.2 to M22.4. M22.5 needs about 30 real screenshots from the user (Chess.com, ChessBase, books, videos, phone); asked on 2026-12-27, no answer yet, so remind them.

## State
- M22.1 is committed but not pushed. The user has been asked to try it by eye; no answer yet.
- 27 of the 42 cases in `tests/fixtures/paste/cases.txt` open. `NOT_YET` in `crates/app/src/text_search.rs` lists the others with their task. When one starts to work, the test fails until it is removed there.
- Tests: 542 passed, 8 ignored.
- Release 0.2.0 is on GitHub for all three systems. `~/.local/bin/luft` is the same build, without M22.1.
- For the next release, the version is in `Cargo.toml`, `Cargo.lock`, and `assets/macos/Info.plist`. Push `main`, wait for CI, then push the tag. If GitHub has no free macOS runner: `gh run rerun <id> --failed`.

## Start of M22.2
- `search_text` (`text_search.rs`) decides what a text is; "M22.1" in `DECISIONS.md` has the rules. `read_pgn` there is the place for a forgiving reader of pasted text; files and link import use `parse_pgn_bytes` directly and stay strict.
- `is_san` (`crates/core/src/find.rs`) decides what counts as a move, so German moves and figurines are not seen as a game yet.
- "Stopped at ...: not a legal move" is already used for `position` commands (`pasted_positions_message` in `state.rs`).

## Tools
- `scripts/check-fast.sh`: formatting, Clippy, and all tests side by side, with the assets of the project. For `check.sh` and plain `cargo test`, set `LUFT_ASSETS_DIR=$PWD/assets`; otherwise the installed copy is used.
- `tools/ui` (see its `README.md`): drive the app without a display, compare two builds, make the README pictures. Buttons have no labels there: `press_at` in `drive.py` finds them by position. To try real pasting, run a script in `nested.sh` and give the app its `WAYLAND_DISPLAY`; wait until `wl-paste` returns the text.

## Gotchas
- `headless_low_nibbler_area_shows_moves_instead_of_the_graph` often fails when all tests run at once, also before M22.1, and passes alone. Not examined yet.
- `target/` grows fast (5 GB per full check). Delete what you put there, but not `target/` itself and not with `cargo clean`: it is a Btrfs subvolume. Keep scripts in `tools/`, without personal paths (public repository).
- The user works in the terminal: put plans and summaries into the reply. For checks by eye, have a release build ready (3 minutes).
- Ask before deleting anything outside the project (`scripts/install-linux.sh` deletes the installed `assets`).
- After a Slint update, check the menu keys (M20.15 in `DECISIONS.md`).
- Tests that open or save a file need a config in a temporary folder and must not search for real engines (`NoEngineFinder`).
- UI scripts must open copies of `tests/fixtures`: Ctrl+S overwrites the opened file.
- Not tried by hand on macOS: engine search, saving, native menu and its arrow keys.
- `/tmp` is a RAM disk: put large builds into `target/`.
- Deferred: narrow-panel stats elision, Polyglot opening books (M16).

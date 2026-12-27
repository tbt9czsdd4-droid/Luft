# Handoff: 2026-12-27, M22.2 done

## Next task
**M22.3** (more links) of "M22: Paste Anything" in `ROADMAP.md`. No blockers for M22.3 and M22.4. M22.5 needs about 30 real screenshots from the user (Chess.com, ChessBase, books, videos, phone); asked on 2026-12-27, no answer yet, so remind them.

## State
- M22.1 and M22.2 are committed but not pushed. M22.2 still needs the user's check by eye (texts are in the last reply of that session); pasting was tried in the real app without a display.
- 32 of the 42 cases in `tests/fixtures/paste/cases.txt` open. `NOT_YET` in `crates/app/src/text_search.rs` lists the others with their task. When one starts to work, the test fails until it is removed there.
- Tests: 551 passed, 8 ignored.
- Release 0.2.0 is on GitHub for all three systems. `~/.local/bin/luft` is the same build, without M22.
- For the next release, the version is in `Cargo.toml`, `Cargo.lock`, and `assets/macos/Info.plist`. Push `main`, wait for CI, then push the tag. If GitHub has no free macOS runner: `gh run rerun <id> --failed`.

## Start of M22.3
- Links: `link_import.rs` (which link is what), `link_fetch.rs` (download), `link_list.rs` (several). `parse_smart_paste` in `paste.rs` decides on a text that is only a link, `take_links` in `text_search.rs` on links inside text.
- `take_links` blanks out addresses, so a FEN inside a link is not found yet. `find_positions` already reads FENs with underscores.
- Endpoints: "Link import endpoints" in `ROADMAP.md`. Downloaded games stay strict (`parse_pgn_bytes`).

## Tools
- `scripts/check-fast.sh`: formatting, Clippy, and all tests side by side, with the assets of the project. For `check.sh` and plain `cargo test`, set `LUFT_ASSETS_DIR=$PWD/assets`; otherwise the installed copy is used.
- `tools/ui` (see its `README.md`): drive the app without a display, compare two builds, make the README pictures. To try real pasting, run a script in `nested.sh`, give the app its `WAYLAND_DISPLAY`, and wait until `wl-paste` returns the text.

## Gotchas
- `headless_low_nibbler_area_shows_moves_instead_of_the_graph` often fails when all tests run at once, and passes alone. Not examined yet.
- `target/` grows fast (5 GB per full check). Delete what you put there, but not `target/` itself and not with `cargo clean`: it is a Btrfs subvolume. Keep scripts in `tools/`, without personal paths (public repository).
- The user works in the terminal: put plans and summaries into the reply. For checks by eye, have a release build ready (3 minutes).
- Ask before deleting anything outside the project (`scripts/install-linux.sh` deletes the installed `assets`).
- After a Slint update, check the menu keys (M20.15 in `DECISIONS.md`).
- Tests that open or save a file need a config in a temporary folder and must not search for real engines (`NoEngineFinder`).
- UI scripts must open copies of `tests/fixtures`: Ctrl+S overwrites the opened file.
- Not tried by hand on macOS: engine search, saving, native menu and its arrow keys.
- `/tmp` is a RAM disk: put large builds into `target/`.
- Deferred: narrow-panel stats elision, Polyglot opening books (M16).

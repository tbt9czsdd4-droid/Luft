# Handoff: 2026-12-27, M22.3 done

## Next task
**M22.4** (copied files) of "M22: Paste Anything" in `ROADMAP.md`. No blockers. It ends with a try on Windows by the user and the offer of a release. M22.5 needs about 30 real screenshots from the user (Chess.com, ChessBase, books, videos, phone); asked on 2026-12-27, no answer yet, so remind them.

## State
- M22.1 to M22.3 are committed but not pushed. The user checked M22.1 and M22.2 by eye. In M22.3 the user found that a picture link copied with a `:` behind it was refused; fixed, check not finished. Open question: should the import dialog accept picture links too?
- 39 of the 42 cases in `tests/fixtures/paste/cases.txt` give the expected result. `NOT_YET` in `crates/app/src/text_search.rs` lists the other 3, all for M22.4. When one starts to work, the test fails until it is removed there.
- Tests: 562 passed, 10 ignored. The 4 live tests (`live_smoke`) passed on 2026-12-27.
- Release 0.2.0 is on GitHub for all three systems. `~/.local/bin/luft` is the same build, without M22.
- For the next release, the version is in `Cargo.toml`, `Cargo.lock`, and `assets/macos/Info.plist`. Push `main`, wait for CI, then push the tag. If GitHub has no free macOS runner: `gh run rerun <id> --failed`.

## Start of M22.4
- `handle_smart_paste_from_clipboard` (`controller/import.rs`) decides between text and bitmap; `parse_smart_paste` (`paste.rs`) already reads paths and `file://` addresses of pictures. `ClipboardSink` in `main.rs` is the fake clipboard's trait.
- File -> Open is `Effect::ReadPgnFile`; the command line does the same (M18.7).
- `RgbaImage::from_encoded_bytes` decodes a `data:` picture.

## Tools
- `scripts/check-fast.sh`: formatting, Clippy, and all tests side by side, with the assets of the project. For `check.sh` and plain `cargo test`, set `LUFT_ASSETS_DIR=$PWD/assets`.
- `tools/ui` (see its `README.md`): drive the app without a display. To try real pasting, run a script in `nested.sh`, give the app its `WAYLAND_DISPLAY`, and wait until `wl-paste` returns the text.

## Gotchas
- `headless_low_nibbler_area_shows_moves_instead_of_the_graph` often fails when all tests run at once, and passes alone. Not examined yet.
- `target/` grows fast. Delete what you put there, but not `target/` itself and not with `cargo clean`: it is a Btrfs subvolume. Keep scripts in `tools/`, without personal paths (public repository).
- The user works in the terminal: put plans and summaries into the reply. For checks by eye, have a release build ready (3 minutes).
- Ask before deleting anything outside the project (`scripts/install-linux.sh` deletes the installed `assets`).
- After a Slint update, check the menu keys (M20.15 in `DECISIONS.md`).
- Tests that open or save a file need a config in a temporary folder and must not search for real engines (`NoEngineFinder`).
- UI scripts must open copies of `tests/fixtures`: Ctrl+S overwrites the opened file.
- Not tried by hand on macOS: engine search, saving, native menu and its arrow keys.
- `/tmp` is a RAM disk: put large builds into `target/`.
- Deferred: narrow-panel stats elision, Polyglot opening books (M16).

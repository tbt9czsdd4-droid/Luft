# Handoff: 2026-12-17, after M5.1

## State
- Milestone: **M5 Preferences, engine settings, themes**: M5.1 done (1/5). Next: **M5.2**.
- Last commit: `M5.1: Load piece sets and board themes at runtime; bundle lichess assets`.
- Build and tests: green (`./scripts/check.sh`, 172 offline tests, 3 `#[ignore]` live tests).

## Done in M5.1
- User decisions: bundle as many sets/boards as licences allow (user is relaxed about licences); ~5 featured boards; Minimal theme format; also load from the config folder; config `[board] pieces = "cburnett"`, `theme = "brown"`.
- Licences checked against lila `COPYING.md`. Bundled piece sets (14): cburnett, merida, chessnut, letter, pirouetti, pixel, shapes, rhosgfx, fantasy, spatial, celtic, kiwen-suwi, mpchess, firi. Excluded: NC/freeware/no licence, unlisted (governor, kosal), totoy/papercut (CC-BY but listed under "non-free"), mono (one glyph for both colours).
- Boards (23): flat brown, blue, green, ic, purple + 18 lichess textures (AGPL-3.0-or-later, `assets/boards/textures/LICENSE`). Texture themes carry sampled average `light`/`dark` colours for coordinates/fallback. Skipped: horsey, ncf-board, chessboart (NC), newspaper (blurry SVG).
- Full texts in `assets/licenses/` (AGPL, Apache, GPL-2); per-set `LICENSE` files.
- `crates/app/src/themes.rs`: `AssetRoots` (bundled `assets/`, then config-file folder; user ids override), `find_piece_sets`, `find_board_themes` (featured first: `FEATURED_BOARD_THEMES` = brown, blue, green, wood4, maple, then by id), `resolve_piece_set`/`resolve_board_theme` with fallback warnings, `Rgb`. Format documented in the module doc.
- `config.rs`: `BoardConfig` (`[board]`), blank ids normalised to defaults.
- `main.rs`: `load_configured_pieces`, `apply_board_theme` (texture `Image` under transparent squares; `board-textured`/`board-texture` in `main.slint`), `show_startup_warnings` appends to the config banner.
- Checked via headless Slint MCP screenshots: merida + wood4; user theme `mine.toml` + pixel from a scratch `LUFT_CONFIG` folder; unknown set -> cburnett + banner.

## Manual check for the user (M5.1)
Add to `~/.config/luft/config.toml`:
```
[board]
pieces = "fantasy"
theme = "wood4"
```
Run `cargo run -p luft`: wood board, fantasy pieces, coordinates readable. Try a few other ids from `assets/pieces/` and `assets/boards/`; a bad id shows a red banner and falls back.

## Next: M5.2
Preferences window (`Ctrl+,`) with tabs; implement General and Analysis tabs (score POV, eval bar placement, arrow labels/thresholds, default node limit) with live TOML persistence via `patch_config_file`. Ask the user about new config keys (persisted schema) before writing them. Every setting must be written to `config.toml` by the app (users never hand-edit it); the user's `[board]` entry (`fantasy`/`wood4`) was added by hand only until M5.3.

## Open issues and gotchas
- Featured board list is a code constant; revisit visually in M5.3 (live preview). Switching sets at runtime (M5.3) needs `UiController.pieces` replaced and the board re-synced.
- `./scripts/check.sh` once failed (exit 101) without output; reruns green.
- Keep `--spike-draw`/`--spike-engine` until M6.
- Panel stats rows elide on narrow panels; revisit with M5 layout.
- `AGENTS.md` ~1,196 words: condense the Decisions log before adding more.

## How to run
- `./scripts/check.sh`
- `cargo run -p luft`
- `cargo run --features dev-mcp -p luft` with `SLINT_MCP_PORT=<port>` (optionally `SLINT_BACKEND=headless`); MCP is JSON-RPC at `http://127.0.0.1:<port>/mcp` (`list_windows`, `take_screenshot`).

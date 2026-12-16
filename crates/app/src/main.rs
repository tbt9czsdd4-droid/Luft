//! Luft desktop chess analysis GUI.

#[cfg(all(feature = "dev-mcp", not(debug_assertions)))]
compile_error!("The `dev-mcp` feature is debug-only and must not be enabled in release builds.");

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use anyhow::{Context, Result};
use luft::{
    Action, AppState, BoardPointerController, Effect, Key, KeyChord, Keymap, Modifiers,
    PointerMoveUpdate, piece_asset_code, project_promotion_choices, project_squares,
    promotion_role_from_index,
};
use slint::platform::Key as SlintKey;
use slint::{ComponentHandle, Image, ModelRc, SharedString, VecModel};

mod spike_draw;
mod spike_engine;

#[allow(clippy::unwrap_used, clippy::expect_used)]
mod ui {
    slint::include_modules!();
}

use ui::{BoardSquare, MainWindow, PromotionChoice};

const DEFAULT_PIECE_SET: &str = "cburnett";

const PIECE_CODES: [&str; 12] = [
    "wK", "wQ", "wR", "wB", "wN", "wP", "bK", "bQ", "bR", "bB", "bN", "bP",
];

type PieceAtlas = HashMap<&'static str, Image>;

fn locate_piece_set_dir(set_name: &str) -> Result<PathBuf> {
    let relative = Path::new("assets").join("pieces").join(set_name);
    if relative.is_dir() {
        return Ok(relative);
    }

    if let Ok(exe) = std::env::current_exe()
        && let Some(exe_dir) = exe.parent()
    {
        let beside_exe = exe_dir.join(&relative);
        if beside_exe.is_dir() {
            return Ok(beside_exe);
        }
    }

    let workspace_assets = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(&relative);
    if workspace_assets.is_dir() {
        return Ok(workspace_assets);
    }

    anyhow::bail!(
        "Could not locate bundled piece set directory `{}`",
        relative.display()
    );
}

fn load_piece_images(dir: &Path) -> Result<PieceAtlas> {
    let mut images = HashMap::with_capacity(PIECE_CODES.len());
    for code in PIECE_CODES {
        let svg_path = dir.join(format!("{code}.svg"));
        let image = Image::load_from_path(&svg_path)
            .with_context(|| format!("failed to load piece SVG `{}`", svg_path.display()))?;
        images.insert(code, image);
    }
    Ok(images)
}

fn build_board_squares(
    state: &AppState,
    pointer: &BoardPointerController,
    pieces: &PieceAtlas,
) -> Vec<BoardSquare> {
    project_squares(state, pointer)
        .into_iter()
        .map(|sq| {
            let piece_image = sq
                .piece
                .and_then(|piece| pieces.get(piece_asset_code(piece)).cloned());
            BoardSquare {
                col: i32::from(sq.col),
                row: i32::from(sq.row),
                is_light: sq.is_light,
                is_last_move: sq.is_last_move,
                is_selected: sq.is_selected,
                is_check: sq.is_check,
                is_legal_target: sq.is_legal_target,
                is_drag_target: sq.is_drag_target,
                has_piece: piece_image.is_some(),
                hide_piece: sq.hide_piece,
                piece: piece_image.unwrap_or_default(),
                rank_label: sq
                    .rank_label
                    .map_or_else(SharedString::new, |ch| SharedString::from(ch.to_string())),
                file_label: sq
                    .file_label
                    .map_or_else(SharedString::new, |ch| SharedString::from(ch.to_string())),
            }
        })
        .collect()
}

fn sync_drag_ghost(window: &MainWindow, pointer: &BoardPointerController, pieces: &PieceAtlas) {
    if let Some(ghost) = pointer.drag_ghost() {
        if let Some(img) = pieces.get(piece_asset_code(ghost.piece)) {
            window.set_drag_piece(img.clone());
        }
        window.set_drag_x(ghost.x_norm);
        window.set_drag_y(ghost.y_norm);
        window.set_drag_active(true);
    } else {
        window.set_drag_active(false);
    }
}

fn sync_board(
    window: &MainWindow,
    state: &AppState,
    pointer: &BoardPointerController,
    pieces: &PieceAtlas,
) {
    let squares = build_board_squares(state, pointer, pieces);
    window.set_squares(ModelRc::from(Rc::new(VecModel::from(squares))));
    sync_drag_ghost(window, pointer, pieces);

    if let Some(pending) = state.pending_promotion() {
        let choices: Vec<PromotionChoice> =
            project_promotion_choices(pending, state.board_flipped())
                .into_iter()
                .enumerate()
                .map(|(idx, choice)| PromotionChoice {
                    col: i32::from(choice.col),
                    row: i32::from(choice.row),
                    role_index: idx as i32,
                    piece: pieces
                        .get(piece_asset_code(choice.piece))
                        .cloned()
                        .unwrap_or_default(),
                })
                .collect();
        window.set_promotion_choices(ModelRc::from(Rc::new(VecModel::from(choices))));
        window.set_promotion_active(true);
    } else {
        window.set_promotion_active(false);
    }
}

fn apply_effects(
    effects: &[Effect],
    window: &MainWindow,
    state: &AppState,
    pointer: &BoardPointerController,
    pieces: &PieceAtlas,
) {
    let mut needs_board_sync = false;
    for effect in effects {
        match effect {
            Effect::SyncBoard | Effect::PositionChanged(_) | Effect::GameReplaced => {
                needs_board_sync = true;
            }
            Effect::SyncMoveList => {
                // Move list panel arrives in M1.4.
            }
            Effect::ShowError(msg) => {
                eprintln!("luft: {msg}");
            }
        }
    }
    if needs_board_sync {
        sync_board(window, state, pointer, pieces);
    }
}

/// Translate Slint's `KeyEvent.text` into our platform-neutral [`Key`].
fn slint_text_to_key(text: &str) -> Option<Key> {
    let mut chars = text.chars();
    let ch = chars.next()?;
    if chars.next().is_some() {
        return None;
    }

    if ch == char::from(SlintKey::LeftArrow) {
        Some(Key::Left)
    } else if ch == char::from(SlintKey::RightArrow) {
        Some(Key::Right)
    } else if ch == char::from(SlintKey::UpArrow) {
        Some(Key::Up)
    } else if ch == char::from(SlintKey::DownArrow) {
        Some(Key::Down)
    } else if ch == char::from(SlintKey::Home) {
        Some(Key::Home)
    } else if ch == char::from(SlintKey::End) {
        Some(Key::End)
    } else if ch == char::from(SlintKey::Backspace) {
        Some(Key::Backspace)
    } else if ch == char::from(SlintKey::Return) {
        Some(Key::Enter)
    } else if ch == char::from(SlintKey::Escape) {
        Some(Key::Escape)
    } else if ch == char::from(SlintKey::Space) || ch == ' ' {
        Some(Key::Space)
    } else if ch == char::from(SlintKey::F1) {
        Some(Key::F(1))
    } else if ch == char::from(SlintKey::F2) {
        Some(Key::F(2))
    } else if ch == char::from(SlintKey::F3) {
        Some(Key::F(3))
    } else if ch == char::from(SlintKey::F4) {
        Some(Key::F(4))
    } else if ch == char::from(SlintKey::F5) {
        Some(Key::F(5))
    } else if ch == char::from(SlintKey::F6) {
        Some(Key::F(6))
    } else if ch == char::from(SlintKey::F7) {
        Some(Key::F(7))
    } else if ch == char::from(SlintKey::F8) {
        Some(Key::F(8))
    } else if ch == char::from(SlintKey::F9) {
        Some(Key::F(9))
    } else if ch == char::from(SlintKey::F10) {
        Some(Key::F(10))
    } else if ch == char::from(SlintKey::F11) {
        Some(Key::F(11))
    } else if ch == char::from(SlintKey::F12) {
        Some(Key::F(12))
    } else if !ch.is_control() {
        Some(Key::char(ch))
    } else {
        None
    }
}

fn wire_interactive_board(
    window: &MainWindow,
    state: Rc<RefCell<AppState>>,
    pointer: Rc<RefCell<BoardPointerController>>,
    keymap: Rc<Keymap>,
    pieces: Rc<PieceAtlas>,
) {
    {
        let win_weak = window.as_weak();
        let state = Rc::clone(&state);
        let pointer = Rc::clone(&pointer);
        let pieces = Rc::clone(&pieces);
        window.on_board_left_down(move |nx, ny| {
            let Some(win) = win_weak.upgrade() else {
                return;
            };
            let mut st = state.borrow_mut();
            let mut ptr = pointer.borrow_mut();
            let effects = ptr.on_left_down(nx, ny, &mut st);
            apply_effects(&effects, &win, &st, &ptr, &pieces);
        });
    }

    {
        let win_weak = window.as_weak();
        let state = Rc::clone(&state);
        let pointer = Rc::clone(&pointer);
        let pieces = Rc::clone(&pieces);
        window.on_board_pointer_move(move |nx, ny| {
            let Some(win) = win_weak.upgrade() else {
                return;
            };
            let st = state.borrow();
            let mut ptr = pointer.borrow_mut();
            match ptr.on_pointer_move(nx, ny, st.board_flipped()) {
                PointerMoveUpdate::None => {}
                PointerMoveUpdate::GhostOnly => sync_drag_ghost(&win, &ptr, &pieces),
                PointerMoveUpdate::BoardAndGhost => sync_board(&win, &st, &ptr, &pieces),
            }
        });
    }

    {
        let win_weak = window.as_weak();
        let state = Rc::clone(&state);
        let pointer = Rc::clone(&pointer);
        let pieces = Rc::clone(&pieces);
        window.on_board_left_up(move |nx, ny| {
            let Some(win) = win_weak.upgrade() else {
                return;
            };
            let mut st = state.borrow_mut();
            let mut ptr = pointer.borrow_mut();
            let effects = ptr.on_left_up(nx, ny, &mut st);
            apply_effects(&effects, &win, &st, &ptr, &pieces);
        });
    }

    {
        let win_weak = window.as_weak();
        let state = Rc::clone(&state);
        let pointer = Rc::clone(&pointer);
        let pieces = Rc::clone(&pieces);
        window.on_board_left_cancel(move || {
            let Some(win) = win_weak.upgrade() else {
                return;
            };
            let st = state.borrow();
            let mut ptr = pointer.borrow_mut();
            if ptr.on_cancel() {
                sync_board(&win, &st, &ptr, &pieces);
            }
        });
    }

    {
        let win_weak = window.as_weak();
        let state = Rc::clone(&state);
        let pointer = Rc::clone(&pointer);
        let pieces = Rc::clone(&pieces);
        window.on_promotion_chosen(move |role_index| {
            let Some(win) = win_weak.upgrade() else {
                return;
            };
            let Some(role) = promotion_role_from_index(role_index) else {
                return;
            };
            let mut st = state.borrow_mut();
            let mut ptr = pointer.borrow_mut();
            ptr.reset();
            let effects = st.apply(Action::ChoosePromotion(role));
            apply_effects(&effects, &win, &st, &ptr, &pieces);
        });
    }

    {
        let win_weak = window.as_weak();
        let state = Rc::clone(&state);
        let pointer = Rc::clone(&pointer);
        let pieces = Rc::clone(&pieces);
        window.on_promotion_cancelled(move || {
            let Some(win) = win_weak.upgrade() else {
                return;
            };
            let mut st = state.borrow_mut();
            let mut ptr = pointer.borrow_mut();
            ptr.reset();
            let effects = st.apply(Action::CancelInteraction);
            apply_effects(&effects, &win, &st, &ptr, &pieces);
        });
    }

    {
        let win_weak = window.as_weak();
        let state = Rc::clone(&state);
        let pointer = Rc::clone(&pointer);
        let keymap = Rc::clone(&keymap);
        let pieces = Rc::clone(&pieces);
        window.on_key_pressed_event(move |text, ctrl, meta, alt, shift| {
            let Some(key) = slint_text_to_key(text.as_str()) else {
                return false;
            };
            let chord = KeyChord::new(Modifiers::from_host_raw(ctrl, meta, alt, shift), key);
            let Some(action) = keymap.lookup(chord, false).cloned() else {
                return false;
            };
            let Some(win) = win_weak.upgrade() else {
                return false;
            };

            let mut st = state.borrow_mut();
            let mut ptr = pointer.borrow_mut();
            let reset_drag = ptr.reset();
            let effects = st.apply(action);
            if effects.is_empty() && reset_drag {
                sync_board(&win, &st, &ptr, &pieces);
            } else {
                apply_effects(&effects, &win, &st, &ptr, &pieces);
            }
            true
        });
    }
}

fn main() -> Result<()> {
    let _core = luft_core::CRATE_NAME;
    let _engine_core = luft_engine::core_crate_name();

    let cli = spike_engine::parse_cli_args(std::env::args().skip(1))?;

    let piece_dir = locate_piece_set_dir(DEFAULT_PIECE_SET)?;
    let pieces = Rc::new(load_piece_images(&piece_dir)?);
    let state = Rc::new(RefCell::new(AppState::new()));
    let pointer = Rc::new(RefCell::new(BoardPointerController::new()));
    let keymap = Rc::new(Keymap::default());

    let window = MainWindow::new().context("failed to create Slint main window")?;
    sync_board(&window, &state.borrow(), &pointer.borrow(), &pieces);

    // Keep temporary M0.3/M0.4 guards alive for the duration of `window.run()`.
    let _spike_draw_timer = if cli.spike_draw {
        Some(spike_draw::attach(&window))
    } else {
        wire_interactive_board(&window, state, pointer, keymap, pieces);
        None
    };
    let _spike_engine_guard = if let Some(ref engine_cli) = cli.spike_engine {
        Some(spike_engine::attach(&window, engine_cli)?)
    } else {
        None
    };

    window.run().context("Slint event loop exited with error")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_links() {
        assert_eq!(luft_core::CRATE_NAME, luft_engine::core_crate_name());
    }

    #[test]
    fn bundled_cburnett_assets_and_licence_exist() {
        let dir = locate_piece_set_dir(DEFAULT_PIECE_SET).expect("cburnett directory must exist");
        assert!(dir.join("LICENSE").is_file(), "missing cburnett LICENSE");

        let images = load_piece_images(&dir).expect("all 12 cburnett SVGs must load");
        assert_eq!(images.len(), 12);
    }

    #[test]
    fn initial_board_has_64_squares_and_32_pieces() {
        let dir = locate_piece_set_dir(DEFAULT_PIECE_SET).expect("cburnett directory must exist");
        let images = load_piece_images(&dir).expect("all 12 cburnett SVGs must load");
        let state = AppState::new();
        let pointer = BoardPointerController::new();
        let squares = build_board_squares(&state, &pointer, &images);

        assert_eq!(squares.len(), 64);
        assert_eq!(squares.iter().filter(|sq| sq.has_piece).count(), 32);

        // a8 (col 0, row 0) is a light square with rank label "8"; h8 (col 7, row 0) is dark.
        assert!(squares[0].is_light);
        assert_eq!(squares[0].rank_label.as_str(), "8");
        assert!(!squares[7].is_light);
        // a1 (col 0, row 7) is dark with rank "1" and file "a"; h1 (col 7, row 7) is light with file "h".
        assert!(!squares[56].is_light);
        assert_eq!(squares[56].rank_label.as_str(), "1");
        assert_eq!(squares[56].file_label.as_str(), "a");
        assert!(squares[63].is_light);
        assert_eq!(squares[63].file_label.as_str(), "h");
    }

    #[test]
    fn slint_key_translation_maps_arrows_specials_and_chars() {
        assert_eq!(
            slint_text_to_key(&SharedString::from(SlintKey::LeftArrow)),
            Some(Key::Left)
        );
        assert_eq!(
            slint_text_to_key(&SharedString::from(SlintKey::RightArrow)),
            Some(Key::Right)
        );
        assert_eq!(
            slint_text_to_key(&SharedString::from(SlintKey::UpArrow)),
            Some(Key::Up)
        );
        assert_eq!(
            slint_text_to_key(&SharedString::from(SlintKey::DownArrow)),
            Some(Key::Down)
        );
        assert_eq!(
            slint_text_to_key(&SharedString::from(SlintKey::Home)),
            Some(Key::Home)
        );
        assert_eq!(
            slint_text_to_key(&SharedString::from(SlintKey::End)),
            Some(Key::End)
        );
        assert_eq!(
            slint_text_to_key(&SharedString::from(SlintKey::Backspace)),
            Some(Key::Backspace)
        );
        assert_eq!(
            slint_text_to_key(&SharedString::from(SlintKey::Escape)),
            Some(Key::Escape)
        );
        assert_eq!(slint_text_to_key(" "), Some(Key::Space));
        assert_eq!(
            slint_text_to_key(&SharedString::from(SlintKey::F2)),
            Some(Key::F(2))
        );
        assert_eq!(slint_text_to_key("F"), Some(Key::char('f')));
        assert_eq!(slint_text_to_key("r"), Some(Key::char('r')));
        assert_eq!(slint_text_to_key(""), None);
    }
}

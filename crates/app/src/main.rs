//! Luft desktop chess analysis GUI.

#[cfg(all(feature = "dev-mcp", not(debug_assertions)))]
compile_error!("The `dev-mcp` feature is debug-only and must not be enabled in release builds.");

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use anyhow::{Context, Result};
use luft::{
    Action, AppState, BoardPointerController, Effect, Key, KeyChord, Keymap, MenuCommand,
    Modifiers, MoveListView, MoveRowKind, PointerMoveUpdate, piece_asset_code, project_menu_state,
    project_move_list, project_promotion_choices, project_squares, promotion_role_from_index,
};
use slint::platform::Key as SlintKey;
use slint::{ComponentHandle, Image, ModelRc, SharedString, VecModel};

mod spike_draw;
mod spike_engine;

#[allow(clippy::unwrap_used, clippy::expect_used)]
mod ui {
    slint::include_modules!();
}

use ui::{BoardSquare, MainWindow, MoveListRow, MoveToken, PromotionChoice};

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

fn build_move_list_rows(view: &MoveListView) -> Vec<MoveListRow> {
    let mut main_pair_idx = 0usize;
    view.rows
        .iter()
        .map(|row| match &row.kind {
            MoveRowKind::MainPair {
                move_number,
                white_text,
                white_node,
                white_active,
                black_text,
                black_node,
                black_active,
            } => {
                let zebra = main_pair_idx % 2 == 1;
                main_pair_idx += 1;
                MoveListRow {
                    is_variation: false,
                    y_px: row.y_px,
                    height_px: row.height_px,
                    zebra,
                    move_number: SharedString::from(move_number.as_str()),
                    white_text: SharedString::from(white_text.as_str()),
                    white_node_id: white_node
                        .and_then(|id| i32::try_from(id.raw()).ok())
                        .unwrap_or(-1),
                    white_active: *white_active,
                    black_text: SharedString::from(black_text.as_str()),
                    black_node_id: black_node
                        .and_then(|id| i32::try_from(id.raw()).ok())
                        .unwrap_or(-1),
                    black_active: *black_active,
                    indent_level: 0,
                    tokens: ModelRc::default(),
                }
            }
            MoveRowKind::VariationLine {
                indent_level,
                tokens,
            } => {
                let slint_tokens: Vec<MoveToken> = tokens
                    .iter()
                    .map(|tok| MoveToken {
                        node_id: tok.raw_id,
                        text: SharedString::from(tok.text.as_str()),
                        is_active: tok.is_active,
                    })
                    .collect();
                MoveListRow {
                    is_variation: true,
                    y_px: row.y_px,
                    height_px: row.height_px,
                    zebra: false,
                    move_number: SharedString::new(),
                    white_text: SharedString::new(),
                    white_node_id: -1,
                    white_active: false,
                    black_text: SharedString::new(),
                    black_node_id: -1,
                    black_active: false,
                    indent_level: i32::from(*indent_level),
                    tokens: ModelRc::from(Rc::new(VecModel::from(slint_tokens))),
                }
            }
        })
        .collect()
}

/// Clipboard write sink abstracted for deterministic headless testing.
trait ClipboardSink {
    fn set_text(&mut self, text: &str) -> Result<()>;
}

/// Lazily initialized system clipboard kept alive for the window lifetime so Linux X11/Wayland
/// selection ownership persists after copying.
struct SystemClipboard {
    inner: Option<arboard::Clipboard>,
}

impl SystemClipboard {
    const fn new() -> Self {
        Self { inner: None }
    }
}

impl ClipboardSink for SystemClipboard {
    fn set_text(&mut self, text: &str) -> Result<()> {
        if self.inner.is_none() {
            let clipboard =
                arboard::Clipboard::new().context("failed to initialize system clipboard")?;
            self.inner = Some(clipboard);
        }
        if let Some(clipboard) = self.inner.as_mut() {
            clipboard
                .set_text(text.to_owned())
                .context("failed to write text to system clipboard")?;
        }
        Ok(())
    }
}

/// UI-thread controller owning `AppState`, drag state, `Keymap`, clipboard handle, and cached move-list lookup.
struct UiController {
    state: AppState,
    pointer: BoardPointerController,
    keymap: Keymap,
    pieces: PieceAtlas,
    move_list: MoveListView,
    clipboard: Box<dyn ClipboardSink>,
}

impl UiController {
    fn new(pieces: PieceAtlas) -> Self {
        Self::with_clipboard(pieces, Box::new(SystemClipboard::new()))
    }

    fn with_clipboard(pieces: PieceAtlas, clipboard: Box<dyn ClipboardSink>) -> Self {
        let state = AppState::new();
        let move_list = project_move_list(&state);
        Self {
            state,
            pointer: BoardPointerController::new(),
            keymap: Keymap::default(),
            pieces,
            move_list,
            clipboard,
        }
    }

    fn sync_all(&mut self, window: &MainWindow) {
        self.sync_board(window);
        self.sync_move_list(window);
        self.sync_menu(window);
    }

    fn sync_menu(&self, window: &MainWindow) {
        let menu = project_menu_state(&self.state);
        window.set_menu_board_flipped(menu.board_flipped);
        window.set_menu_can_go_back(menu.can_go_back);
        window.set_menu_can_go_forward(menu.can_go_forward);
        window.set_menu_can_prev_variation(menu.can_prev_variation);
        window.set_menu_can_next_variation(menu.can_next_variation);
        window.set_menu_is_in_variation(menu.is_in_variation);
        window.set_menu_can_delete_from_here(menu.can_delete_from_here);
    }

    fn sync_drag_ghost(&self, window: &MainWindow) {
        if let Some(ghost) = self.pointer.drag_ghost() {
            if let Some(img) = self.pieces.get(piece_asset_code(ghost.piece)) {
                window.set_drag_piece(img.clone());
            }
            window.set_drag_x(ghost.x_norm);
            window.set_drag_y(ghost.y_norm);
            window.set_drag_active(true);
        } else {
            window.set_drag_active(false);
        }
    }

    fn sync_board(&self, window: &MainWindow) {
        let squares = build_board_squares(&self.state, &self.pointer, &self.pieces);
        window.set_squares(ModelRc::from(Rc::new(VecModel::from(squares))));
        self.sync_drag_ghost(window);

        if let Some(pending) = self.state.pending_promotion() {
            let choices: Vec<PromotionChoice> =
                project_promotion_choices(pending, self.state.board_flipped())
                    .into_iter()
                    .enumerate()
                    .map(|(idx, choice)| PromotionChoice {
                        col: i32::from(choice.col),
                        row: i32::from(choice.row),
                        role_index: idx as i32,
                        piece: self
                            .pieces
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

    fn sync_move_list(&mut self, window: &MainWindow) {
        let view = project_move_list(&self.state);
        let rows = build_move_list_rows(&view);
        let (scroll_y, scroll_h) = view.active_scroll_target();

        window.set_move_rows(ModelRc::from(Rc::new(VecModel::from(rows))));
        window.set_move_list_content_height(view.total_height_px);
        window.set_move_status_title(SharedString::from(view.status_title.as_str()));
        window.set_move_status_subtitle(SharedString::from(view.status_subtitle.as_str()));
        window.set_move_is_at_root(view.is_at_root);
        window.set_move_can_go_back(view.can_go_back);
        window.set_move_can_go_forward(view.can_go_forward);
        window.invoke_ensure_move_visible(scroll_y, scroll_h);

        self.move_list = view;
    }

    fn apply_effects(&mut self, effects: &[Effect], window: &MainWindow) {
        let mut needs_board = false;
        let mut needs_move_list = false;

        for effect in effects {
            match effect {
                Effect::SyncBoard => needs_board = true,
                Effect::SyncMoveList => needs_move_list = true,
                Effect::PositionChanged(_) | Effect::GameReplaced => {
                    needs_board = true;
                    needs_move_list = true;
                }
                Effect::CopyToClipboard(text) => {
                    if let Err(err) = self.clipboard.set_text(text) {
                        eprintln!("luft: {err:#}");
                    }
                }
                Effect::ShowError(msg) => {
                    eprintln!("luft: {msg}");
                }
            }
        }

        if needs_board {
            self.sync_board(window);
        }
        if needs_move_list {
            self.sync_move_list(window);
        }
        if needs_board || needs_move_list {
            self.sync_menu(window);
        }
    }

    fn dispatch(&mut self, window: &MainWindow, action: Action) {
        let reset_drag = self.pointer.reset();
        let effects = self.state.apply(action);
        if effects.is_empty() && reset_drag {
            self.sync_board(window);
        } else {
            self.apply_effects(&effects, window);
        }
    }
}

/// Translate Slint's `KeyEvent.text` into our platform-neutral [`Key`].
///
/// Checks special keys before printable chars and falls back to ASCII control-letter
/// decoding (`0x01`..=`0x1a`) when `ctrl_or_meta` is held (for X11/Wayland/Qt backends).
fn slint_text_to_key(text: &str, ctrl_or_meta: bool) -> Option<Key> {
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
    } else if ctrl_or_meta && (1..=26).contains(&(ch as u32)) {
        Some(Key::char((b'a' + (ch as u8) - 1) as char))
    } else {
        None
    }
}

fn wire_ui_callbacks(
    window: &MainWindow,
    controller: Rc<RefCell<UiController>>,
    wire_board_pointer: bool,
) {
    if wire_board_pointer {
        {
            let win_weak = window.as_weak();
            let controller = Rc::clone(&controller);
            window.on_board_left_down(move |nx, ny| {
                let Some(win) = win_weak.upgrade() else {
                    return;
                };
                let mut ctrl = controller.borrow_mut();
                let UiController {
                    ref mut state,
                    ref mut pointer,
                    ..
                } = *ctrl;
                let effects = pointer.on_left_down(nx, ny, state);
                ctrl.apply_effects(&effects, &win);
            });
        }

        {
            let win_weak = window.as_weak();
            let controller = Rc::clone(&controller);
            window.on_board_pointer_move(move |nx, ny| {
                let Some(win) = win_weak.upgrade() else {
                    return;
                };
                let mut ctrl = controller.borrow_mut();
                let flipped = ctrl.state.board_flipped();
                match ctrl.pointer.on_pointer_move(nx, ny, flipped) {
                    PointerMoveUpdate::None => {}
                    PointerMoveUpdate::GhostOnly => ctrl.sync_drag_ghost(&win),
                    PointerMoveUpdate::BoardAndGhost => ctrl.sync_board(&win),
                }
            });
        }

        {
            let win_weak = window.as_weak();
            let controller = Rc::clone(&controller);
            window.on_board_left_up(move |nx, ny| {
                let Some(win) = win_weak.upgrade() else {
                    return;
                };
                let mut ctrl = controller.borrow_mut();
                let UiController {
                    ref mut state,
                    ref mut pointer,
                    ..
                } = *ctrl;
                let effects = pointer.on_left_up(nx, ny, state);
                ctrl.apply_effects(&effects, &win);
            });
        }

        {
            let win_weak = window.as_weak();
            let controller = Rc::clone(&controller);
            window.on_board_left_cancel(move || {
                let Some(win) = win_weak.upgrade() else {
                    return;
                };
                let mut ctrl = controller.borrow_mut();
                if ctrl.pointer.on_cancel() {
                    ctrl.sync_board(&win);
                }
            });
        }
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_promotion_chosen(move |role_index| {
            let Some(win) = win_weak.upgrade() else {
                return;
            };
            if let Some(role) = promotion_role_from_index(role_index) {
                controller
                    .borrow_mut()
                    .dispatch(&win, Action::ChoosePromotion(role));
            }
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_promotion_cancelled(move || {
            let Some(win) = win_weak.upgrade() else {
                return;
            };
            controller
                .borrow_mut()
                .dispatch(&win, Action::CancelInteraction);
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_move_selected(move |raw_id| {
            let Some(win) = win_weak.upgrade() else {
                return;
            };
            let mut ctrl = controller.borrow_mut();
            if let Some(node_id) = ctrl.move_list.resolve_raw_id(raw_id) {
                ctrl.dispatch(&win, Action::SelectNode(node_id));
            }
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_nav_first(move || {
            if let Some(win) = win_weak.upgrade() {
                controller.borrow_mut().dispatch(&win, Action::FirstMove);
            }
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_nav_prev(move || {
            if let Some(win) = win_weak.upgrade() {
                controller.borrow_mut().dispatch(&win, Action::PrevMove);
            }
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_nav_next(move || {
            if let Some(win) = win_weak.upgrade() {
                controller.borrow_mut().dispatch(&win, Action::NextMove);
            }
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_nav_last(move || {
            if let Some(win) = win_weak.upgrade() {
                controller.borrow_mut().dispatch(&win, Action::LastMove);
            }
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_nav_flip(move || {
            if let Some(win) = win_weak.upgrade() {
                controller.borrow_mut().dispatch(&win, Action::FlipBoard);
            }
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_menu_action(move |command_id| {
            let Some(win) = win_weak.upgrade() else {
                return;
            };
            if let Some(cmd) = MenuCommand::from_id(command_id.as_str()) {
                controller.borrow_mut().dispatch(&win, cmd.to_action());
            }
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_key_pressed_event(move |text, ctrl_mod, meta, alt, shift| {
            let Some(key) = slint_text_to_key(text.as_str(), ctrl_mod || meta) else {
                return false;
            };
            let chord = KeyChord::new(Modifiers::from_host_raw(ctrl_mod, meta, alt, shift), key);
            let mut ctrl = controller.borrow_mut();
            let Some(action) = ctrl.keymap.lookup(chord, false).cloned() else {
                return false;
            };
            let Some(win) = win_weak.upgrade() else {
                return false;
            };

            ctrl.dispatch(&win, action);
            true
        });
    }
}

fn main() -> Result<()> {
    let _core = luft_core::CRATE_NAME;
    let _engine_core = luft_engine::core_crate_name();

    let cli = spike_engine::parse_cli_args(std::env::args().skip(1))?;

    let piece_dir = locate_piece_set_dir(DEFAULT_PIECE_SET)?;
    let pieces = load_piece_images(&piece_dir)?;
    let controller = Rc::new(RefCell::new(UiController::new(pieces)));

    let window = MainWindow::new().context("failed to create Slint main window")?;
    controller.borrow_mut().sync_all(&window);

    // Keep temporary M0.3/M0.4 guards alive for the duration of `window.run()`.
    wire_ui_callbacks(&window, Rc::clone(&controller), !cli.spike_draw);
    let _spike_draw_timer = if cli.spike_draw {
        Some(spike_draw::attach(&window))
    } else {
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
    fn slint_key_translation_maps_arrows_specials_chars_and_ctrl_codes() {
        assert_eq!(
            slint_text_to_key(&SharedString::from(SlintKey::LeftArrow), false),
            Some(Key::Left)
        );
        assert_eq!(
            slint_text_to_key(&SharedString::from(SlintKey::RightArrow), false),
            Some(Key::Right)
        );
        assert_eq!(
            slint_text_to_key(&SharedString::from(SlintKey::UpArrow), false),
            Some(Key::Up)
        );
        assert_eq!(
            slint_text_to_key(&SharedString::from(SlintKey::DownArrow), false),
            Some(Key::Down)
        );
        assert_eq!(
            slint_text_to_key(&SharedString::from(SlintKey::Home), false),
            Some(Key::Home)
        );
        assert_eq!(
            slint_text_to_key(&SharedString::from(SlintKey::End), false),
            Some(Key::End)
        );
        assert_eq!(
            slint_text_to_key(&SharedString::from(SlintKey::Backspace), true),
            Some(Key::Backspace)
        );
        assert_eq!(
            slint_text_to_key(&SharedString::from(SlintKey::Escape), false),
            Some(Key::Escape)
        );
        assert_eq!(slint_text_to_key(" ", false), Some(Key::Space));
        assert_eq!(
            slint_text_to_key(&SharedString::from(SlintKey::F2), false),
            Some(Key::F(2))
        );
        assert_eq!(slint_text_to_key("F", false), Some(Key::char('f')));
        assert_eq!(slint_text_to_key("r", true), Some(Key::char('r')));
        // ASCII control codes emitted for Ctrl+C (\x03), Ctrl+R (\x12), Ctrl+L (\x0c), Ctrl+N (\x0e) on some X11 setups.
        assert_eq!(slint_text_to_key("\u{0003}", true), Some(Key::char('c')));
        assert_eq!(slint_text_to_key("\u{0012}", true), Some(Key::char('r')));
        assert_eq!(slint_text_to_key("\u{000c}", true), Some(Key::char('l')));
        assert_eq!(slint_text_to_key("\u{000e}", true), Some(Key::char('n')));
        assert_eq!(slint_text_to_key("\u{0012}", false), None);
        assert_eq!(slint_text_to_key("", false), None);
    }

    struct HeadlessPlatform {
        window: Rc<slint::platform::software_renderer::MinimalSoftwareWindow>,
    }

    impl slint::platform::Platform for HeadlessPlatform {
        fn create_window_adapter(
            &self,
        ) -> std::result::Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError>
        {
            Ok(Rc::clone(&self.window) as Rc<dyn slint::platform::WindowAdapter>)
        }
    }

    struct RecordingClipboard {
        writes: Rc<RefCell<Vec<String>>>,
    }

    impl ClipboardSink for RecordingClipboard {
        fn set_text(&mut self, text: &str) -> Result<()> {
            self.writes.borrow_mut().push(text.to_string());
            Ok(())
        }
    }

    #[test]
    fn menubar_and_keyboard_shortcuts_dispatch_once_and_sync_menu_state() {
        use slint::platform::WindowEvent;
        use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};

        let sw_window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        sw_window.set_size(slint::PhysicalSize::new(1020, 700));
        let _ = slint::platform::set_platform(Box::new(HeadlessPlatform {
            window: Rc::clone(&sw_window),
        }));

        let dir = locate_piece_set_dir(DEFAULT_PIECE_SET).expect("cburnett directory must exist");
        let pieces = load_piece_images(&dir).expect("cburnett SVGs must load");
        let copied = Rc::new(RefCell::new(Vec::new()));
        let controller = Rc::new(RefCell::new(UiController::with_clipboard(
            pieces,
            Box::new(RecordingClipboard {
                writes: Rc::clone(&copied),
            }),
        )));
        let window = MainWindow::new().expect("MainWindow must instantiate headlessly");
        controller.borrow_mut().sync_all(&window);
        wire_ui_callbacks(&window, Rc::clone(&controller), true);

        // Pressing Ctrl+C at root must copy the starting FEN EXACTLY ONCE (no double-fire with MenuBar shortcut).
        sw_window.dispatch_event(WindowEvent::KeyPressed {
            text: SharedString::from(SlintKey::Control),
        });
        sw_window.dispatch_event(WindowEvent::KeyPressed {
            text: SharedString::from("c"),
        });
        sw_window.dispatch_event(WindowEvent::KeyReleased {
            text: SharedString::from(SlintKey::Control),
        });
        assert_eq!(
            copied.borrow().as_slice(),
            ["rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1"],
            "Ctrl+C must copy the current FEN exactly once"
        );

        // Initial menu state at root.
        assert!(!window.get_menu_board_flipped());
        assert!(!window.get_menu_can_go_back());
        assert!(!window.get_menu_can_go_forward());
        assert!(!window.get_menu_is_in_variation());

        // Pressing 'f' must flip the board EXACTLY ONCE (no double-fire between MenuBar shortcut and FocusScope).
        sw_window.dispatch_event(WindowEvent::KeyPressed {
            text: SharedString::from("f"),
        });
        assert!(
            controller.borrow().state.board_flipped(),
            "pressing 'f' must flip the board once, not toggle twice"
        );
        assert!(window.get_menu_board_flipped());

        // Invoking the menu callback flips it back via the exact same UiController::dispatch path.
        window.invoke_menu_action(SharedString::from(MenuCommand::FlipBoard.as_id()));
        assert!(!controller.borrow().state.board_flipped());
        assert!(!window.get_menu_board_flipped());

        // Play 1. e4 e5 (1... c5 2. Nf3) (1... e6) to exercise Navigate and Variations menu items.
        {
            let mut ctrl = controller.borrow_mut();
            ctrl.dispatch(&window, Action::PlaySanMove("e4".to_string()));
            let e4 = ctrl.state.current_node_id();
            ctrl.dispatch(&window, Action::PlaySanMove("e5".to_string()));
            ctrl.dispatch(&window, Action::SelectNode(e4));
            ctrl.dispatch(&window, Action::PlaySanMove("c5".to_string()));
            ctrl.dispatch(&window, Action::PlaySanMove("Nf3".to_string()));
            ctrl.dispatch(&window, Action::SelectNode(e4));
            ctrl.dispatch(&window, Action::PlaySanMove("e6".to_string()));
            // Jump back to 2. Nf3 in the Sicilian variation.
            ctrl.dispatch(&window, Action::PrevVariation);
            ctrl.dispatch(&window, Action::NextMove);
        }
        assert!(window.get_menu_can_go_back());
        assert!(!window.get_menu_can_go_forward());
        assert!(window.get_menu_is_in_variation());
        assert!(window.get_menu_can_delete_from_here());

        // LeftArrow must step back ONCE (from 2. Nf3 to 1... c5), not twice!
        sw_window.dispatch_event(WindowEvent::KeyPressed {
            text: SharedString::from(SlintKey::LeftArrow),
        });
        assert_eq!(
            controller
                .borrow()
                .state
                .current_node()
                .incoming()
                .map(|m| m.san.as_str()),
            Some("c5"),
            "LeftArrow must move back exactly one ply, not double-fire"
        );
        assert!(window.get_menu_can_go_forward());
        assert!(window.get_menu_can_prev_variation());
        assert!(window.get_menu_can_next_variation());

        // DownArrow moves to 1... e6 (last variation); then Ctrl+Up promotes it ONE level (to middle, not main line!).
        sw_window.dispatch_event(WindowEvent::KeyPressed {
            text: SharedString::from(SlintKey::DownArrow),
        });
        assert_eq!(
            controller
                .borrow()
                .state
                .current_node()
                .incoming()
                .map(|m| m.san.as_str()),
            Some("e6")
        );
        assert!(window.get_menu_can_prev_variation());
        assert!(!window.get_menu_can_next_variation());

        sw_window.dispatch_event(WindowEvent::KeyPressed {
            text: SharedString::from(SlintKey::Control),
        });
        sw_window.dispatch_event(WindowEvent::KeyPressed {
            text: SharedString::from(SlintKey::UpArrow),
        });
        sw_window.dispatch_event(WindowEvent::KeyReleased {
            text: SharedString::from(SlintKey::Control),
        });
        // If Ctrl+Up double-fired, 1... e6 would have jumped two slots all the way to the main line!
        assert!(
            window.get_menu_is_in_variation(),
            "Ctrl+Up must promote exactly one slot (not double-fire to main line)"
        );
        assert!(window.get_menu_can_prev_variation());
        assert!(window.get_menu_can_next_variation());

        // Promote to Main Line via MenuBar callback.
        window.invoke_menu_action(SharedString::from(MenuCommand::PromoteToMainLine.as_id()));
        assert!(!window.get_menu_is_in_variation());
        assert!(!window.get_menu_can_prev_variation());
        assert!(window.get_menu_can_next_variation());

        // Copy FEN via Edit -> Copy FEN menu callback after 1. e4 e6.
        let expected_e6_fen = controller.borrow().state.current_position().to_fen();
        window.invoke_menu_action(SharedString::from(MenuCommand::CopyFen.as_id()));
        assert_eq!(copied.borrow().len(), 2);
        assert_eq!(
            copied.borrow().last().map(String::as_str),
            Some(expected_e6_fen.as_str())
        );
        assert_eq!(
            expected_e6_fen,
            "rnbqkbnr/pppp1ppp/4p3/8/4P3/8/PPPP1PPP/RNBQKBNR w KQkq - 0 2"
        );

        // Copy PGN via Ctrl+Shift+C must fire EXACTLY ONCE (no double-fire with MenuBar)
        // and serialize the full game tree including nested variations.
        let expected_pgn = controller.borrow().state.tree().to_pgn();
        assert_eq!(expected_pgn, "1. e4 e6 (1... e5) (1... c5 2. Nf3) *");
        sw_window.dispatch_event(WindowEvent::KeyPressed {
            text: SharedString::from(SlintKey::Control),
        });
        sw_window.dispatch_event(WindowEvent::KeyPressed {
            text: SharedString::from(SlintKey::Shift),
        });
        sw_window.dispatch_event(WindowEvent::KeyPressed {
            text: SharedString::from("C"),
        });
        sw_window.dispatch_event(WindowEvent::KeyReleased {
            text: SharedString::from(SlintKey::Shift),
        });
        sw_window.dispatch_event(WindowEvent::KeyReleased {
            text: SharedString::from(SlintKey::Control),
        });
        assert_eq!(
            copied.borrow().len(),
            3,
            "Ctrl+Shift+C must copy PGN exactly once, not double-fire"
        );
        assert_eq!(
            copied.borrow().last().map(String::as_str),
            Some(expected_pgn.as_str())
        );

        // Edit -> Copy PGN menu callback copies the identical PGN.
        window.invoke_menu_action(SharedString::from(MenuCommand::CopyPgn.as_id()));
        assert_eq!(copied.borrow().len(), 4);
        assert_eq!(
            copied.borrow().last().map(String::as_str),
            Some(expected_pgn.as_str())
        );

        // New Game via MenuBar callback resets tree and menu enabled states.
        window.invoke_menu_action(SharedString::from(MenuCommand::NewGame.as_id()));
        assert_eq!(controller.borrow().state.tree().len(), 1);
        assert!(!window.get_menu_can_go_back());
        assert!(!window.get_menu_can_go_forward());
        assert!(!window.get_menu_can_delete_from_here());
    }
}

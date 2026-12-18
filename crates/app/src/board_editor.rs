//! Pure-Rust headless state, board projection, and pointer interaction state machine
//! for the standalone Board Editor window.
//!
//! Kept independent of Slint window creation so every drag, stamp, delete, flip,
//! and preset transition can be unit-tested deterministically without a GUI.

use luft_core::{Color, Piece, PositionDraft, PositionState, Role, Square};

use crate::board::{grid_to_square, normalized_to_square, piece_asset_code};
use crate::config::BoardCoordinates;

/// Normalized pointer movement distance (fraction of board size) before a press becomes a drag.
const EDITOR_DRAG_THRESHOLD_NORM: f32 = 0.02;

/// Canonical piece order shown in the White and Black editor palettes.
pub const PALETTE_ROLES: [Role; 6] = [
    Role::King,
    Role::Queen,
    Role::Rook,
    Role::Bishop,
    Role::Knight,
    Role::Pawn,
];

/// Active tool in the Board Editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EditorTool {
    /// Drag pieces on the board to move them, or drag them off-board to delete.
    #[default]
    Pointer,
    /// Left-click any square to delete its piece.
    Trash,
    /// Left-click any square to stamp this piece (clicking an identical piece removes it).
    Piece(Piece),
}

/// Convert a bundled SVG piece asset code (`"wK"` .. `"bP"`) back into a [`Piece`].
pub fn piece_from_asset_code(code: &str) -> Option<Piece> {
    let bytes = code.as_bytes();
    if bytes.len() != 2 {
        return None;
    }
    let color = match bytes[0] {
        b'w' => Color::White,
        b'b' => Color::Black,
        _ => return None,
    };
    let role = match bytes[1] {
        b'K' => Role::King,
        b'Q' => Role::Queen,
        b'R' => Role::Rook,
        b'B' => Role::Bishop,
        b'N' => Role::Knight,
        b'P' => Role::Pawn,
        _ => return None,
    };
    Some(Piece { color, role })
}

/// One projected square of the Board Editor's 8x8 board.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditorSquareView {
    pub square: Square,
    pub col: u8,
    pub row: u8,
    pub is_light: bool,
    pub is_drag_target: bool,
    pub piece: Option<Piece>,
    pub hide_piece: bool,
    pub rank_label: Option<char>,
    pub file_label: Option<char>,
}

/// One tile in the White or Black piece palette strip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PaletteItemView {
    pub piece: Piece,
    pub code: &'static str,
    pub is_selected: bool,
}

/// Projected drag ghost for an active palette or board drag.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EditorDragGhostView {
    pub active: bool,
    /// Board-normalized x coordinate (may lie outside `0.0..1.0` while over palettes or off-board).
    pub x: f32,
    /// Board-normalized y coordinate (may lie outside `0.0..1.0` while over palettes or off-board).
    pub y: f32,
    pub piece: Option<Piece>,
}

impl Default for EditorDragGhostView {
    fn default() -> Self {
        Self {
            active: false,
            x: 0.0,
            y: 0.0,
            piece: None,
        }
    }
}

/// Change flags returned by pointer move/up/cancel transitions so the UI shell only
/// re-projects what actually changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct EditorPointerUpdate {
    pub board_changed: bool,
    pub ghost_changed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EditorDragSource {
    Palette(Piece),
    BoardSquare {
        square: Square,
        existing_piece: Option<Piece>,
        stamp_piece: Option<Piece>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct EditorDrag {
    source: EditorDragSource,
    start_nx: f32,
    start_ny: f32,
    current_nx: f32,
    current_ny: f32,
    dragged: bool,
}

impl EditorDrag {
    const fn ghost_piece(&self) -> Option<Piece> {
        match self.source {
            EditorDragSource::Palette(piece) => Some(piece),
            EditorDragSource::BoardSquare {
                existing_piece: Some(piece),
                ..
            } => Some(piece),
            EditorDragSource::BoardSquare {
                existing_piece: None,
                stamp_piece,
                ..
            } => stamp_piece,
        }
    }

    const fn hidden_board_square(&self) -> Option<Square> {
        if !self.dragged {
            return None;
        }
        match self.source {
            EditorDragSource::BoardSquare {
                square,
                existing_piece: Some(_),
                ..
            } => Some(square),
            _ => None,
        }
    }
}

/// Headless controller state for the standalone Board Editor window.
#[derive(Debug, Clone, PartialEq)]
pub struct BoardEditorState {
    draft: PositionDraft,
    flipped: bool,
    tool: EditorTool,
    drag: Option<EditorDrag>,
}

impl Default for BoardEditorState {
    fn default() -> Self {
        Self {
            draft: PositionDraft::startpos(),
            flipped: false,
            tool: EditorTool::Pointer,
            drag: None,
        }
    }
}

impl BoardEditorState {
    /// Initialize an editor session pre-populated with `position` and `flipped` orientation.
    pub fn from_position(position: &PositionState, flipped: bool) -> Self {
        Self {
            draft: PositionDraft::from_position(position),
            flipped,
            tool: EditorTool::Pointer,
            drag: None,
        }
    }

    pub const fn draft(&self) -> &PositionDraft {
        &self.draft
    }

    pub const fn draft_mut(&mut self) -> &mut PositionDraft {
        &mut self.draft
    }

    pub const fn flipped(&self) -> bool {
        self.flipped
    }

    pub const fn tool(&self) -> EditorTool {
        self.tool
    }

    pub const fn is_dragging(&self) -> bool {
        match self.drag {
            Some(drag) => drag.dragged,
            None => false,
        }
    }

    /// Replace the draft with `position` (`Current Board` button), cancelling any drag.
    pub fn load_position(&mut self, position: &PositionState) {
        self.drag = None;
        self.draft = PositionDraft::from_position(position);
    }

    /// Reset the draft to the standard starting position (`Start Position` button).
    pub fn reset_startpos(&mut self) {
        self.drag = None;
        self.draft.reset_to_startpos();
    }

    /// Clear all pieces from the editor board (`Clear` button).
    pub fn clear_board(&mut self) {
        self.drag = None;
        self.draft.clear_board();
    }

    /// Flip the editor board orientation (`F` or `Flip` button), cancelling any drag.
    pub fn flip(&mut self) {
        self.drag = None;
        self.flipped = !self.flipped;
    }

    /// Switch the active editor tool (Pointer, Trash, or a specific Piece stamp).
    pub fn select_tool(&mut self, tool: EditorTool) {
        self.drag = None;
        self.tool = tool;
    }

    /// Handle left-button press on a piece palette tile at board-normalized `(nx, ny)`.
    ///
    /// Immediately selects `EditorTool::Piece(piece)` and begins a pending drag-from-palette.
    pub fn palette_pointer_down(&mut self, piece: Piece, nx: f32, ny: f32) {
        self.tool = EditorTool::Piece(piece);
        self.drag = Some(EditorDrag {
            source: EditorDragSource::Palette(piece),
            start_nx: nx,
            start_ny: ny,
            current_nx: nx,
            current_ny: ny,
            dragged: false,
        });
    }

    /// Handle left-button press on the editor board at board-normalized `(nx, ny)`.
    ///
    /// Returns `true` if the board changed immediately (e.g. Trash delete).
    pub fn board_left_down(&mut self, nx: f32, ny: f32) -> bool {
        let Some(square) = normalized_to_square(nx, ny, self.flipped) else {
            self.drag = None;
            return false;
        };

        match self.tool {
            EditorTool::Trash => {
                self.drag = None;
                self.draft.remove_piece(square).is_some()
            }
            EditorTool::Pointer => {
                if let Some(existing) = self.draft.piece_at(square) {
                    self.drag = Some(EditorDrag {
                        source: EditorDragSource::BoardSquare {
                            square,
                            existing_piece: Some(existing),
                            stamp_piece: None,
                        },
                        start_nx: nx,
                        start_ny: ny,
                        current_nx: nx,
                        current_ny: ny,
                        dragged: false,
                    });
                } else {
                    self.drag = None;
                }
                false
            }
            EditorTool::Piece(stamp_piece) => {
                let existing_piece = self.draft.piece_at(square);
                self.drag = Some(EditorDrag {
                    source: EditorDragSource::BoardSquare {
                        square,
                        existing_piece,
                        stamp_piece: Some(stamp_piece),
                    },
                    start_nx: nx,
                    start_ny: ny,
                    current_nx: nx,
                    current_ny: ny,
                    dragged: false,
                });
                false
            }
        }
    }

    /// Handle right-button press on the editor board at board-normalized `(nx, ny)`.
    ///
    /// Always deletes the piece on the clicked square regardless of active tool.
    pub fn board_right_down(&mut self, nx: f32, ny: f32) -> EditorPointerUpdate {
        let had_active_drag = self.drag.take().is_some_and(|d| d.dragged);
        let removed = normalized_to_square(nx, ny, self.flipped)
            .and_then(|sq| self.draft.remove_piece(sq))
            .is_some();
        EditorPointerUpdate {
            board_changed: removed || had_active_drag,
            ghost_changed: had_active_drag,
        }
    }

    /// Handle pointer motion (from either the board or a grabbed palette tile) in
    /// board-normalized coordinates `(nx, ny)`.
    pub fn pointer_move(&mut self, nx: f32, ny: f32) -> EditorPointerUpdate {
        let Some(drag) = self.drag.as_mut() else {
            return EditorPointerUpdate::default();
        };
        if drag.ghost_piece().is_none() {
            return EditorPointerUpdate::default();
        }

        let prev_hover = drag
            .dragged
            .then(|| normalized_to_square(drag.current_nx, drag.current_ny, self.flipped))
            .flatten();

        drag.current_nx = nx;
        drag.current_ny = ny;

        let mut board_changed = false;
        if !drag.dragged {
            let dx = nx - drag.start_nx;
            let dy = ny - drag.start_ny;
            if dx * dx + dy * dy >= EDITOR_DRAG_THRESHOLD_NORM * EDITOR_DRAG_THRESHOLD_NORM {
                drag.dragged = true;
                board_changed = true;
            }
        }

        if drag.dragged {
            let new_hover = normalized_to_square(nx, ny, self.flipped);
            if new_hover != prev_hover {
                board_changed = true;
            }
            EditorPointerUpdate {
                board_changed,
                ghost_changed: true,
            }
        } else {
            EditorPointerUpdate::default()
        }
    }

    /// Handle left-button release in board-normalized coordinates `(nx, ny)`.
    pub fn pointer_up(&mut self, nx: f32, ny: f32) -> EditorPointerUpdate {
        let Some(drag) = self.drag.take() else {
            return EditorPointerUpdate::default();
        };

        let target = normalized_to_square(nx, ny, self.flipped);

        match (drag.source, drag.dragged) {
            (EditorDragSource::Palette(piece), true) => {
                if let Some(to) = target {
                    self.draft.place_piece(to, piece);
                }
                EditorPointerUpdate {
                    board_changed: true,
                    ghost_changed: true,
                }
            }
            (EditorDragSource::Palette(_), false) => EditorPointerUpdate::default(),
            (
                EditorDragSource::BoardSquare {
                    square: from,
                    existing_piece: Some(_),
                    ..
                },
                true,
            ) => {
                match target {
                    Some(to) if to != from => {
                        self.draft.move_piece(from, to);
                    }
                    Some(_) => {}
                    None => {
                        // Dragged off the board -> delete the piece.
                        self.draft.remove_piece(from);
                    }
                }
                EditorPointerUpdate {
                    board_changed: true,
                    ghost_changed: true,
                }
            }
            (
                EditorDragSource::BoardSquare {
                    existing_piece: None,
                    stamp_piece: Some(stamp),
                    ..
                },
                true,
            ) => {
                if let Some(to) = target {
                    self.draft.place_piece(to, stamp);
                }
                EditorPointerUpdate {
                    board_changed: true,
                    ghost_changed: true,
                }
            }
            (
                EditorDragSource::BoardSquare {
                    square,
                    existing_piece,
                    stamp_piece: Some(stamp),
                },
                false,
            ) => {
                if existing_piece == Some(stamp) {
                    self.draft.remove_piece(square);
                } else {
                    self.draft.place_piece(square, stamp);
                }
                EditorPointerUpdate {
                    board_changed: true,
                    ghost_changed: false,
                }
            }
            (
                EditorDragSource::BoardSquare {
                    stamp_piece: None, ..
                },
                false,
            ) => EditorPointerUpdate::default(),
            (
                EditorDragSource::BoardSquare {
                    existing_piece: None,
                    stamp_piece: None,
                    ..
                },
                true,
            ) => EditorPointerUpdate {
                board_changed: false,
                ghost_changed: true,
            },
        }
    }

    /// Cancel any in-progress pointer drag without applying a drop.
    pub fn pointer_cancel(&mut self) -> EditorPointerUpdate {
        let was_dragged = self.drag.take().is_some_and(|d| d.dragged);
        EditorPointerUpdate {
            board_changed: was_dragged,
            ghost_changed: was_dragged,
        }
    }

    /// Project the 64 display squares in row-major order (`row 0..8`, `col 0..8`).
    pub fn project_squares(&self, coordinates: BoardCoordinates) -> Vec<EditorSquareView> {
        let show_inside_coords = coordinates == BoardCoordinates::Inside;
        let hidden_sq = self.drag.and_then(|d| d.hidden_board_square());
        let hover_sq = self
            .drag
            .filter(|d| d.dragged)
            .and_then(|d| normalized_to_square(d.current_nx, d.current_ny, self.flipped));

        let mut out = Vec::with_capacity(64);
        for row in 0..8_u8 {
            for col in 0..8_u8 {
                let Some(square) = grid_to_square(col, row, self.flipped) else {
                    continue;
                };
                let is_light = (col + row).is_multiple_of(2);
                let piece = self.draft.piece_at(square);
                let hide_piece = hidden_sq == Some(square);
                let is_drag_target = hover_sq == Some(square) && hidden_sq != Some(square);
                let rank_label = if show_inside_coords && col == 0 {
                    Some(square.rank().char())
                } else {
                    None
                };
                let file_label = if show_inside_coords && row == 7 {
                    Some(square.file().char())
                } else {
                    None
                };

                out.push(EditorSquareView {
                    square,
                    col,
                    row,
                    is_light,
                    is_drag_target,
                    piece,
                    hide_piece,
                    rank_label,
                    file_label,
                });
            }
        }
        out
    }

    /// Project the 6-piece palette for `color` (`K, Q, R, B, N, P`).
    pub fn project_palette(&self, color: Color) -> Vec<PaletteItemView> {
        PALETTE_ROLES
            .into_iter()
            .map(|role| {
                let piece = Piece { color, role };
                PaletteItemView {
                    piece,
                    code: piece_asset_code(piece),
                    is_selected: self.tool == EditorTool::Piece(piece),
                }
            })
            .collect()
    }

    /// Current drag ghost projection for the UI overlay.
    pub fn drag_ghost(&self) -> EditorDragGhostView {
        match self.drag {
            Some(drag) if drag.dragged => EditorDragGhostView {
                active: true,
                x: drag.current_nx,
                y: drag.current_ny,
                piece: drag.ghost_piece(),
            },
            _ => EditorDragGhostView::default(),
        }
    }

    /// Concise human-readable description of the active tool for the editor sidebar.
    pub fn active_tool_label(&self) -> String {
        match self.tool {
            EditorTool::Pointer => "Move pieces (drag off board to delete)".to_string(),
            EditorTool::Trash => "Delete piece (click any square)".to_string(),
            EditorTool::Piece(piece) => {
                let color = match piece.color {
                    Color::White => "White",
                    Color::Black => "Black",
                };
                let role = match piece.role {
                    Role::King => "King",
                    Role::Queen => "Queen",
                    Role::Rook => "Rook",
                    Role::Bishop => "Bishop",
                    Role::Knight => "Knight",
                    Role::Pawn => "Pawn",
                };
                format!("Place {color} {role} (click to stamp)")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use luft_core::CastlingMode;

    use super::*;
    use crate::board::square_to_grid;

    fn square_center(square: Square, flipped: bool) -> (f32, f32) {
        let (col, row) = square_to_grid(square, flipped);
        ((f32::from(col) + 0.5) / 8.0, (f32::from(row) + 0.5) / 8.0)
    }

    #[test]
    fn piece_asset_codes_round_trip_all_twelve_pieces() {
        for color in [Color::White, Color::Black] {
            for role in PALETTE_ROLES {
                let piece = Piece { color, role };
                let code = piece_asset_code(piece);
                assert_eq!(piece_from_asset_code(code), Some(piece));
            }
        }
        assert_eq!(piece_from_asset_code(""), None);
        assert_eq!(piece_from_asset_code("wX"), None);
        assert_eq!(piece_from_asset_code("gK"), None);
    }

    #[test]
    fn palette_click_stamps_and_toggles_and_drag_from_palette_places_piece() {
        let mut editor = BoardEditorState::default();
        editor.clear_board();
        let wq = Piece {
            color: Color::White,
            role: Role::Queen,
        };

        // Plain click on palette tile selects the piece stamp tool without activating ghost.
        editor.palette_pointer_down(wq, 0.25, 1.08);
        assert_eq!(editor.tool(), EditorTool::Piece(wq));
        assert!(!editor.drag_ghost().active);
        let up = editor.pointer_up(0.25, 1.08);
        assert!(!up.board_changed);
        assert!(!up.ghost_changed);
        assert!(
            editor
                .project_palette(Color::White)
                .iter()
                .find(|item| item.piece == wq)
                .expect("wQ tile")
                .is_selected
        );

        // Click-to-stamp on d4 places White Queen.
        let (d4x, d4y) = square_center(Square::D4, false);
        assert!(!editor.board_left_down(d4x, d4y));
        let up = editor.pointer_up(d4x, d4y);
        assert!(up.board_changed);
        assert_eq!(editor.draft().piece_at(Square::D4), Some(wq));

        // Clicking d4 again with the same stamp toggles it off.
        assert!(!editor.board_left_down(d4x, d4y));
        let up = editor.pointer_up(d4x, d4y);
        assert!(up.board_changed);
        assert_eq!(editor.draft().piece_at(Square::D4), None);

        // Drag-from-palette onto e5 shows drag ghost, highlights target, and places piece on drop.
        let bn = Piece {
            color: Color::Black,
            role: Role::Knight,
        };
        let (e5x, e5y) = square_center(Square::E5, false);
        editor.palette_pointer_down(bn, 0.65, -0.08);
        let mv = editor.pointer_move(e5x, e5y);
        assert!(mv.board_changed);
        assert!(mv.ghost_changed);
        let ghost = editor.drag_ghost();
        assert!(ghost.active);
        assert_eq!(ghost.piece, Some(bn));
        let squares = editor.project_squares(BoardCoordinates::Inside);
        assert!(
            squares
                .iter()
                .find(|s| s.square == Square::E5)
                .expect("e5")
                .is_drag_target
        );

        let drop = editor.pointer_up(e5x, e5y);
        assert!(drop.board_changed);
        assert!(drop.ghost_changed);
        assert!(!editor.drag_ghost().active);
        assert_eq!(editor.draft().piece_at(Square::E5), Some(bn));

        // Dragging from palette and releasing off-board leaves board unchanged.
        editor.palette_pointer_down(wq, 0.25, 1.08);
        let _ = editor.pointer_move(0.25, 1.25);
        assert!(editor.drag_ghost().active);
        let _ = editor.pointer_up(0.25, 1.25);
        assert!(!editor.drag_ghost().active);
        assert_eq!(editor.draft().piece_at(Square::E5), Some(bn));
    }

    #[test]
    fn pointer_drag_moves_pieces_and_drag_off_board_deletes() {
        let mut editor = BoardEditorState::default();
        let (e2x, e2y) = square_center(Square::E2, false);
        let (e4x, e4y) = square_center(Square::E4, false);

        // Plain click in Pointer mode does not move or delete.
        assert!(!editor.board_left_down(e2x, e2y));
        let up = editor.pointer_up(e2x, e2y);
        assert!(!up.board_changed);
        assert_eq!(
            editor.draft().piece_at(Square::E2),
            Some(Piece {
                color: Color::White,
                role: Role::Pawn
            })
        );

        // Drag e2 -> e4 hides origin during drag and moves piece on release.
        assert!(!editor.board_left_down(e2x, e2y));
        let mv = editor.pointer_move(e4x, e4y);
        assert!(mv.board_changed);
        assert!(mv.ghost_changed);
        let squares = editor.project_squares(BoardCoordinates::None);
        assert!(
            squares
                .iter()
                .find(|s| s.square == Square::E2)
                .expect("e2")
                .hide_piece
        );
        assert!(
            squares
                .iter()
                .find(|s| s.square == Square::E4)
                .expect("e4")
                .is_drag_target
        );

        let drop = editor.pointer_up(e4x, e4y);
        assert!(drop.board_changed);
        assert_eq!(editor.draft().piece_at(Square::E2), None);
        assert_eq!(
            editor.draft().piece_at(Square::E4),
            Some(Piece {
                color: Color::White,
                role: Role::Pawn
            })
        );

        // Drag e4 off the right edge of the board (nx = 1.15) deletes the pawn.
        assert!(!editor.board_left_down(e4x, e4y));
        let _ = editor.pointer_move(1.15, e4y);
        assert!(editor.drag_ghost().active);
        let drop = editor.pointer_up(1.15, e4y);
        assert!(drop.board_changed);
        assert_eq!(editor.draft().piece_at(Square::E4), None);
    }

    #[test]
    fn trash_tool_right_click_flip_and_presets_work_cleanly() {
        let custom =
            PositionState::from_fen("4k3/8/8/8/3Q4/8/8/4K3 w - - 0 1", CastlingMode::Standard)
                .expect("custom fen");
        let mut editor = BoardEditorState::from_position(&custom, false);
        assert_eq!(editor.draft().to_fen(), custom.to_fen());

        // Right-click deletes regardless of active tool.
        let (d4x, d4y) = square_center(Square::D4, false);
        let right = editor.board_right_down(d4x, d4y);
        assert!(right.board_changed);
        assert_eq!(editor.draft().piece_at(Square::D4), None);

        // Current Board restores the position.
        editor.load_position(&custom);
        assert_eq!(
            editor.draft().piece_at(Square::D4),
            Some(Piece {
                color: Color::White,
                role: Role::Queen
            })
        );

        // Flip changes coordinate mapping and Trash tool deletes clicked square in flipped orientation.
        editor.flip();
        assert!(editor.flipped());
        editor.select_tool(EditorTool::Trash);
        let (d4x_f, d4y_f) = square_center(Square::D4, true);
        assert!(editor.board_left_down(d4x_f, d4y_f));
        assert_eq!(editor.draft().piece_at(Square::D4), None);

        // Start Position & Clear presets.
        editor.reset_startpos();
        assert_eq!(editor.draft().to_fen(), PositionState::initial().to_fen());
        editor.clear_board();
        assert_eq!(editor.draft().to_fen(), "8/8/8/8/8/8/8/8 w - - 0 1");

        // pointer_cancel clears an active drag without modifying the board.
        editor.reset_startpos();
        editor.select_tool(EditorTool::Pointer);
        let (e2x, e2y) = square_center(Square::E2, true);
        let _ = editor.board_left_down(e2x, e2y);
        let _ = editor.pointer_move(1.2, 0.5);
        assert!(editor.is_dragging());
        let cancel = editor.pointer_cancel();
        assert!(cancel.board_changed && cancel.ghost_changed);
        assert!(!editor.is_dragging());
        assert!(editor.draft().piece_at(Square::E2).is_some());
    }
}

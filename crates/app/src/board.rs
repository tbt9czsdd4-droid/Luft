//! Pure-Rust chess board projection, coordinate conversion, promotion picker layout,
//! and click-click + drag-drop pointer state machine.
//!
//! Kept headless inside `luft` lib so all board geometry and pointer transitions
//! are unit-tested without opening a Slint window.

use luft_core::{BoardDrawing, Color, DrawingColor, File, Piece, Rank, Role, Square};

use crate::action::Action;
use crate::animation::BoardAnimationState;
use crate::config::BoardCoordinates;
use crate::drawings::drawing_color_from_modifiers;
use crate::preview::BoardPreview;
use crate::state::{AppState, Effect, PendingPromotion};

/// Normalized board pointer movement distance (fraction of board width) before a press becomes a drag.
const DRAG_THRESHOLD_NORM: f32 = 0.015;

/// Canonical promotion piece order (Queen first so it sits directly on the landing square).
pub const PROMOTION_ROLES: [Role; 4] = [Role::Queen, Role::Knight, Role::Rook, Role::Bishop];

/// Convert a chess [`Square`] to display grid coordinates `(col, row)` in `0..8`.
///
/// `col = 0` is the left edge, `row = 0` is the top edge.
pub fn square_to_grid(square: Square, flipped: bool) -> (u8, u8) {
    let file = u8::from(square.file());
    let rank = u8::from(square.rank());
    if flipped {
        (7 - file, rank)
    } else {
        (file, 7 - rank)
    }
}

/// Convert display grid coordinates `(col, row)` in `0..8` to a chess [`Square`].
pub fn grid_to_square(col: u8, row: u8, flipped: bool) -> Option<Square> {
    if col >= 8 || row >= 8 {
        return None;
    }
    let file_idx = if flipped { 7 - col } else { col };
    let rank_idx = if flipped { row } else { 7 - row };
    let file = File::new(u32::from(file_idx));
    let rank = Rank::new(u32::from(rank_idx));
    Some(Square::from_coords(file, rank))
}

/// Map normalized board pointer coordinates `(nx, ny)` in `[0.0, 1.0)` to a [`Square`].
pub fn normalized_to_square(nx: f32, ny: f32, flipped: bool) -> Option<Square> {
    if !(0.0..1.0).contains(&nx) || !(0.0..1.0).contains(&ny) {
        return None;
    }
    let col = (nx * 8.0).floor().clamp(0.0, 7.0) as u8;
    let row = (ny * 8.0).floor().clamp(0.0, 7.0) as u8;
    grid_to_square(col, row, flipped)
}

/// Map a [`Piece`] to its bundled SVG asset code (`"wK"` .. `"bP"`).
pub const fn piece_asset_code(piece: Piece) -> &'static str {
    match (piece.color, piece.role) {
        (Color::White, Role::King) => "wK",
        (Color::White, Role::Queen) => "wQ",
        (Color::White, Role::Rook) => "wR",
        (Color::White, Role::Bishop) => "wB",
        (Color::White, Role::Knight) => "wN",
        (Color::White, Role::Pawn) => "wP",
        (Color::Black, Role::King) => "bK",
        (Color::Black, Role::Queen) => "bQ",
        (Color::Black, Role::Rook) => "bR",
        (Color::Black, Role::Bishop) => "bB",
        (Color::Black, Role::Knight) => "bN",
        (Color::Black, Role::Pawn) => "bP",
    }
}

/// One projected square ready to render in Slint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SquareView {
    pub square: Square,
    pub col: u8,
    pub row: u8,
    pub is_light: bool,
    pub is_last_move: bool,
    pub is_selected: bool,
    pub is_check: bool,
    pub is_legal_target: bool,
    pub is_drag_target: bool,
    pub piece: Option<Piece>,
    pub hide_piece: bool,
    pub rank_label: Option<char>,
    pub file_label: Option<char>,
}

/// One tile in the promotion picker overlay.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PromotionChoiceView {
    pub col: u8,
    pub row: u8,
    pub role: Role,
    pub piece: Piece,
}

/// Rank (top-to-bottom) and file (left-to-right) labels for the outer board rim.
#[must_use]
pub const fn outside_coordinate_labels(flipped: bool) -> ([char; 8], [char; 8]) {
    if flipped {
        (
            ['1', '2', '3', '4', '5', '6', '7', '8'],
            ['h', 'g', 'f', 'e', 'd', 'c', 'b', 'a'],
        )
    } else {
        (
            ['8', '7', '6', '5', '4', '3', '2', '1'],
            ['a', 'b', 'c', 'd', 'e', 'f', 'g', 'h'],
        )
    }
}

/// Build the 64 display squares in row-major order (`row 0..8`, `col 0..8`) from [`AppState`],
/// the current [`BoardPointerController`] drag state, and an optional in-flight
/// [`BoardAnimationState`].
///
/// With a line `preview`, the board shows the previewed position and its last move instead,
/// without selection, legal-move, drag, or piece-animation hiding marks of the real position.
pub fn project_squares(
    state: &AppState,
    pointer: &BoardPointerController,
    preview: Option<&BoardPreview>,
    animation: Option<&BoardAnimationState>,
) -> Vec<SquareView> {
    let flipped = state.board_flipped();
    let show_inside_coords = state.board_config().coordinates == BoardCoordinates::Inside;
    let highlight_last_move = state.board_config().highlight_last_move;
    let highlight_check = state.board_config().highlight_check;
    let show_legal_moves = state.board_config().show_legal_moves;
    let (position, last_move, selected, legal_targets, drag_origin, drag_hover, active_animation) =
        match preview {
            Some(preview) => (
                &preview.position,
                Some(preview.last_move),
                None,
                Vec::new(),
                None,
                None,
                None,
            ),
            None => (
                state.current_position(),
                state.last_move_squares(),
                state.selected_square(),
                state.legal_targets_for_selection(),
                pointer.dragging_from(),
                pointer.dragging_hover_square(flipped),
                animation,
            ),
        };
    let checked_king = position.checked_king_square();

    let mut out = Vec::with_capacity(64);
    for row in 0..8_u8 {
        for col in 0..8_u8 {
            let Some(square) = grid_to_square(col, row, flipped) else {
                continue;
            };
            let is_light = (col + row).is_multiple_of(2);
            let is_last_move = highlight_last_move
                && last_move.is_some_and(|(from, to)| square == from || square == to);
            let is_selected = selected == Some(square);
            let is_check = highlight_check && checked_king == Some(square);
            let is_legal_target = show_legal_moves && legal_targets.contains(&square);
            let is_drag_target = drag_hover == Some(square) && drag_origin != Some(square);
            let piece = position.piece_at(square);
            let hide_piece = drag_origin == Some(square)
                || active_animation.is_some_and(|anim| anim.hides_square(square));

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

            out.push(SquareView {
                square,
                col,
                row,
                is_light,
                is_last_move,
                is_selected,
                is_check,
                is_legal_target,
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

/// Compute the 4 promotion picker tiles anchored at `pending.to`, expanding inward so Queen
/// is always placed directly on the landing square and all 4 choices remain inside the board.
pub fn project_promotion_choices(
    pending: PendingPromotion,
    flipped: bool,
) -> [PromotionChoiceView; 4] {
    let (col, to_row) = square_to_grid(pending.to, flipped);
    let step: i8 = if to_row <= 3 { 1 } else { -1 };

    std::array::from_fn(|idx| {
        let row = (i8::try_from(to_row).unwrap_or(0) + step * (idx as i8)).clamp(0, 7) as u8;
        let role = PROMOTION_ROLES[idx];
        PromotionChoiceView {
            col,
            row,
            role,
            piece: Piece {
                color: pending.color,
                role,
            },
        }
    })
}

/// Convert a promotion tile index (`0..4`) back to a [`Role`].
pub fn promotion_role_from_index(index: i32) -> Option<Role> {
    usize::try_from(index)
        .ok()
        .and_then(|i| PROMOTION_ROLES.get(i).copied())
}

/// Snapshot of an active piece drag ghost for Slint rendering.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DragGhostView {
    pub piece: Piece,
    pub x_norm: f32,
    pub y_norm: f32,
}

#[derive(Debug, Clone, Copy)]
struct ActivePress {
    from: Square,
    piece: Piece,
    start_x: f32,
    start_y: f32,
    current_x: f32,
    current_y: f32,
    is_dragging: bool,
    was_already_selected: bool,
}

#[derive(Debug, Clone, Copy)]
struct ActiveRightDrag {
    start: Square,
    current: Option<Square>,
    color: DrawingColor,
}

/// Result of a pointer move event so the UI shell knows whether to update only the drag ghost
/// position (fast scalar path), only the user-drawings layer, or also re-sync the 64-square model
/// (when drag starts or hover square changes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointerMoveUpdate {
    None,
    GhostOnly,
    BoardAndGhost,
    DrawingsOnly,
}

/// Coordinates left-button click-click/drag-drop move input and right-button board drawings,
/// dispatching all chess state mutations through [`AppState::apply`].
#[derive(Debug, Default, Clone)]
pub struct BoardPointerController {
    press: Option<ActivePress>,
    right_drag: Option<ActiveRightDrag>,
}

impl BoardPointerController {
    pub const fn new() -> Self {
        Self {
            press: None,
            right_drag: None,
        }
    }

    /// Live user drawing preview while right-dragging on the board, if the pointer is over a square.
    pub fn active_drawing_preview(&self) -> Option<BoardDrawing> {
        let drag = self.right_drag?;
        let current = drag.current?;
        Some(BoardDrawing::from_squares(drag.color, drag.start, current))
    }

    /// Square whose piece is actively being dragged off the board (should be hidden on its square).
    pub fn dragging_from(&self) -> Option<Square> {
        self.press.filter(|p| p.is_dragging).map(|p| p.from)
    }

    /// Square currently hovered under an active drag, if inside the board.
    pub fn dragging_hover_square(&self, flipped: bool) -> Option<Square> {
        let press = self.press.filter(|p| p.is_dragging)?;
        normalized_to_square(press.current_x, press.current_y, flipped)
    }

    /// Active drag ghost overlay state, if the pointer has passed the drag threshold.
    pub fn drag_ghost(&self) -> Option<DragGhostView> {
        let press = self.press.filter(|p| p.is_dragging)?;
        Some(DragGhostView {
            piece: press.piece,
            x_norm: press.current_x,
            y_norm: press.current_y,
        })
    }

    /// Reset any in-flight left or right drag (e.g. when a keyboard action changes the position).
    pub fn reset(&mut self) -> bool {
        let left = self.press.take().is_some();
        let right = self.right_drag.take().is_some();
        left || right
    }

    /// Handle left mouse button press at normalized board coordinates `(nx, ny)`.
    ///
    /// `plain_click` is `true` when no keyboard modifiers are held; a plain non-move click on an
    /// empty or opponent square (not an engine arrowhead or legal move) clears user drawings on
    /// the current node while piece selection, moves, and arrowhead clicks preserve them.
    ///
    /// `head_moves` maps engine arrowhead squares to their moves (UCI): with nothing selected,
    /// pressing a head square that holds no side-to-move piece plays that move.
    pub fn on_left_down(
        &mut self,
        nx: f32,
        ny: f32,
        plain_click: bool,
        state: &mut AppState,
        head_moves: &[(Square, String)],
    ) -> Vec<Effect> {
        self.press = None;
        let had_right_drag = self.right_drag.take().is_some();
        let finalize = |mut effects: Vec<Effect>| {
            if had_right_drag && !effects.contains(&Effect::SyncBoard) {
                effects.push(Effect::SyncBoard);
            }
            effects
        };
        let flipped = state.board_flipped();
        let Some(square) = normalized_to_square(nx, ny, flipped) else {
            return finalize(state.apply(Action::Deselect));
        };
        if !state.board_accepts_moves() {
            return finalize(Vec::new());
        }

        // Clicking the board while a promotion picker is open dismisses it.
        if state.pending_promotion().is_some() {
            return finalize(state.apply(Action::ClickSquare(square)));
        }

        if state.selected_square().is_none()
            && state
                .current_position()
                .piece_at(square)
                .is_none_or(|piece| piece.color != state.current_position().turn())
            && let Some((_, uci)) = head_moves.iter().find(|(head, _)| *head == square)
        {
            return finalize(state.apply(Action::PlayUciMove(uci.clone())));
        }

        // If a square is already selected and this square is a legal move (including castling
        // king-onto-rook or pawn promotion), execute immediately on click-down.
        if let Some(selected) = state.selected_square() {
            if selected == square {
                if let Some(piece) = state.current_position().piece_at(square) {
                    // Defer deselection to mouse-up so the user can still drag an already-selected piece.
                    self.press = Some(ActivePress {
                        from: square,
                        piece,
                        start_x: nx,
                        start_y: ny,
                        current_x: nx,
                        current_y: ny,
                        is_dragging: false,
                        was_already_selected: true,
                    });
                }
                return finalize(Vec::new());
            }

            let pos = state.current_position();
            if pos.needs_promotion(selected, square)
                || pos.resolve_ui_move(selected, square, None).is_ok()
            {
                return finalize(state.apply(Action::ClickSquare(square)));
            }
        }

        // Otherwise, if pressing on a side-to-move piece, select it and arm potential drag.
        let side_to_move = state.current_position().turn();
        if let Some(piece) = state.current_position().piece_at(square)
            && piece.color == side_to_move
        {
            self.press = Some(ActivePress {
                from: square,
                piece,
                start_x: nx,
                start_y: ny,
                current_x: nx,
                current_y: ny,
                is_dragging: false,
                was_already_selected: false,
            });
            return finalize(state.apply(Action::ClickSquare(square)));
        }

        // Pressing on an empty or opponent square with no legal move clears selection;
        // a plain left-click also clears user drawings on the current node.
        let mut effects = state.apply(Action::ClickSquare(square));
        if plain_click && !state.current_annotations().drawings.is_empty() {
            for effect in state.apply(Action::ClearDrawings) {
                if !effects.contains(&effect) {
                    effects.push(effect);
                }
            }
        }
        finalize(effects)
    }

    /// Handle right mouse button press at normalized board coordinates `(nx, ny)` with active
    /// keyboard modifiers. Returns `true` if the user-drawings layer should be re-synced.
    #[allow(clippy::too_many_arguments)]
    pub fn on_right_down(
        &mut self,
        nx: f32,
        ny: f32,
        ctrl: bool,
        meta: bool,
        alt: bool,
        shift: bool,
        state: &AppState,
    ) -> bool {
        // Drawings are saved in the game, which a retry session leaves alone.
        if state.pending_promotion().is_some() || state.retry().is_some() {
            return self.right_drag.take().is_some();
        }
        let Some(square) = normalized_to_square(nx, ny, state.board_flipped()) else {
            return self.right_drag.take().is_some();
        };
        let color = drawing_color_from_modifiers(ctrl, meta, alt, shift);
        self.right_drag = Some(ActiveRightDrag {
            start: square,
            current: Some(square),
            color,
        });
        true
    }

    /// Handle pointer movement at normalized board coordinates `(nx, ny)`.
    pub fn on_pointer_move(&mut self, nx: f32, ny: f32, flipped: bool) -> PointerMoveUpdate {
        if let Some(drag) = self.right_drag.as_mut() {
            let next = normalized_to_square(nx, ny, flipped);
            if next != drag.current {
                drag.current = next;
                return PointerMoveUpdate::DrawingsOnly;
            }
            return PointerMoveUpdate::None;
        }

        let Some(press) = self.press.as_mut() else {
            return PointerMoveUpdate::None;
        };

        let prev_hover = if press.is_dragging {
            normalized_to_square(press.current_x, press.current_y, flipped)
        } else {
            None
        };

        press.current_x = nx;
        press.current_y = ny;

        if !press.is_dragging {
            let moved_dist = (nx - press.start_x).hypot(ny - press.start_y);
            let left_origin_square = normalized_to_square(nx, ny, flipped) != Some(press.from);
            if moved_dist >= DRAG_THRESHOLD_NORM || left_origin_square {
                press.is_dragging = true;
                return PointerMoveUpdate::BoardAndGhost;
            }
            return PointerMoveUpdate::None;
        }

        let new_hover = normalized_to_square(nx, ny, flipped);
        if new_hover != prev_hover {
            PointerMoveUpdate::BoardAndGhost
        } else {
            PointerMoveUpdate::GhostOnly
        }
    }

    /// Handle right mouse button release at normalized board coordinates `(nx, ny)`.
    ///
    /// Commits a circle (when released on the starting square) or an arrow (when released on
    /// another square) via [`Action::ToggleDrawing`]. Releasing outside the board cancels the
    /// preview without modifying node drawings.
    pub fn on_right_up(&mut self, nx: f32, ny: f32, state: &mut AppState) -> Vec<Effect> {
        let Some(drag) = self.right_drag.take() else {
            return Vec::new();
        };
        let Some(end) = normalized_to_square(nx, ny, state.board_flipped()) else {
            return vec![Effect::SyncBoard];
        };
        let drawing = BoardDrawing::from_squares(drag.color, drag.start, end);
        state.apply(Action::ToggleDrawing(drawing))
    }

    /// Handle right pointer cancel (e.g. window lost focus mid-drag).
    pub fn on_right_cancel(&mut self) -> bool {
        self.right_drag.take().is_some()
    }

    /// Handle left mouse button release at normalized board coordinates `(nx, ny)`.
    pub fn on_left_up(&mut self, nx: f32, ny: f32, state: &mut AppState) -> Vec<Effect> {
        let Some(press) = self.press.take() else {
            return Vec::new();
        };

        if !press.is_dragging {
            // Simple click without dragging: toggle off if the piece was already selected before down.
            if press.was_already_selected {
                return state.apply(Action::ClickSquare(press.from));
            }
            return Vec::new();
        }

        let flipped = state.board_flipped();
        let target = normalized_to_square(nx, ny, flipped);

        match target {
            Some(to) if to == press.from => {
                // Dropped back onto origin square: keep selected, just snap piece back onto square.
                vec![Effect::SyncBoard]
            }
            Some(to) => {
                let pos = state.current_position();
                if pos.needs_promotion(press.from, to)
                    || pos.resolve_ui_move(press.from, to, None).is_ok()
                {
                    state.apply(Action::PlayMove {
                        from: press.from,
                        to,
                        promotion: None,
                    })
                } else {
                    // Dropped onto an illegal square: snap piece back and clear selection.
                    let mut effects = state.apply(Action::Deselect);
                    if !effects.contains(&Effect::SyncBoard) {
                        effects.push(Effect::SyncBoard);
                    }
                    effects
                }
            }
            None => {
                // Released outside the board: cancel drag and clear selection.
                let mut effects = state.apply(Action::Deselect);
                if !effects.contains(&Effect::SyncBoard) {
                    effects.push(Effect::SyncBoard);
                }
                effects
            }
        }
    }

    /// Handle pointer cancel (e.g. window lost focus mid-drag).
    pub fn on_cancel(&mut self) -> bool {
        self.press.take().is_some_and(|p| p.is_dragging)
    }
}

#[cfg(test)]
mod tests {
    use luft_core::CastlingMode;

    use super::*;

    fn square_center_norm(sq: Square, flipped: bool) -> (f32, f32) {
        let (col, row) = square_to_grid(sq, flipped);
        ((f32::from(col) + 0.5) / 8.0, (f32::from(row) + 0.5) / 8.0)
    }

    #[test]
    fn grid_and_normalized_coordinates_round_trip_both_orientations() {
        for flipped in [false, true] {
            for row in 0..8_u8 {
                for col in 0..8_u8 {
                    let sq = grid_to_square(col, row, flipped).expect("valid grid coord");
                    assert_eq!(square_to_grid(sq, flipped), (col, row));

                    let (nx, ny) = square_center_norm(sq, flipped);
                    assert_eq!(normalized_to_square(nx, ny, flipped), Some(sq));
                }
            }
        }

        // Verify corner anchors and flip symmetry.
        assert_eq!(square_to_grid(Square::A8, false), (0, 0));
        assert_eq!(square_to_grid(Square::H1, false), (7, 7));
        assert_eq!(square_to_grid(Square::A8, true), (7, 7));
        assert_eq!(square_to_grid(Square::H1, true), (0, 0));

        // Out-of-bounds normalized coordinates return None.
        assert_eq!(normalized_to_square(-0.01, 0.5, false), None);
        assert_eq!(normalized_to_square(1.0, 0.5, false), None);
        assert_eq!(normalized_to_square(0.5, -0.01, true), None);
        assert_eq!(normalized_to_square(0.5, 1.0, true), None);
    }

    #[test]
    fn projection_sets_coordinates_highlights_legal_targets_and_flip() {
        let mut state = AppState::new();
        let pointer = BoardPointerController::new();

        // Initial unflipped coordinates: left edge 8..1, bottom edge a..h.
        let squares = project_squares(&state, &pointer, None, None);
        assert_eq!(squares.len(), 64);
        assert_eq!(squares[0].square, Square::A8);
        assert!(squares[0].is_light);
        assert_eq!(squares[0].rank_label, Some('8'));
        assert_eq!(squares[0].file_label, None);
        assert_eq!(squares[56].square, Square::A1);
        assert!(!squares[56].is_light);
        assert_eq!(squares[56].rank_label, Some('1'));
        assert_eq!(squares[56].file_label, Some('a'));
        assert_eq!(squares[63].square, Square::H1);
        assert!(squares[63].is_light);
        assert_eq!(squares[63].file_label, Some('h'));

        // Flip board: top-left becomes h1 (rank 1), bottom-left becomes h8 (rank 8, file h),
        // bottom-right becomes a8 (file a).
        state.apply(Action::FlipBoard);
        let flipped_squares = project_squares(&state, &pointer, None, None);
        assert_eq!(flipped_squares[0].square, Square::H1);
        assert!(flipped_squares[0].is_light);
        assert_eq!(flipped_squares[0].rank_label, Some('1'));
        assert_eq!(flipped_squares[56].square, Square::H8);
        assert_eq!(flipped_squares[56].rank_label, Some('8'));
        assert_eq!(flipped_squares[56].file_label, Some('h'));
        assert_eq!(flipped_squares[63].square, Square::A8);
        assert_eq!(flipped_squares[63].file_label, Some('a'));

        // Play Fool's Mate to verify last-move and check highlights.
        state.apply(Action::FlipBoard); // back to White at bottom
        for san in ["f3", "e5", "g4", "Qh4#"] {
            state.apply(Action::PlaySanMove(san.to_string()));
        }
        let checkmate_squares = project_squares(&state, &pointer, None, None);
        let d8 = checkmate_squares
            .iter()
            .find(|s| s.square == Square::D8)
            .expect("d8");
        let h4 = checkmate_squares
            .iter()
            .find(|s| s.square == Square::H4)
            .expect("h4");
        let e1 = checkmate_squares
            .iter()
            .find(|s| s.square == Square::E1)
            .expect("e1");
        assert!(d8.is_last_move);
        assert!(h4.is_last_move);
        assert!(e1.is_check);
    }

    #[test]
    fn line_preview_replaces_position_last_move_and_marks() {
        let mut state = AppState::new();
        state.apply(Action::ClickSquare(Square::E2));
        let pointer = BoardPointerController::new();
        let preview = crate::preview::preview_after(
            state.current_position(),
            state.tree().castling_mode(),
            &["e2e4".to_owned(), "f7f6".to_owned(), "d1h5".to_owned()],
        )
        .expect("legal line");
        let squares = project_squares(&state, &pointer, Some(&preview), None);
        let at = |sq: Square| squares.iter().find(|s| s.square == sq).expect("square");
        assert_eq!(at(Square::E2).piece, None);
        assert_eq!(at(Square::H5).piece.map(|p| p.role), Some(Role::Queen));
        assert!(at(Square::D1).is_last_move && at(Square::H5).is_last_move);
        assert!(at(Square::E8).is_check);
        // The real position's selection and legal targets are hidden.
        assert!(squares.iter().all(|s| !s.is_selected && !s.is_legal_target));
        // Without a preview the selection is back.
        assert!(project_squares(&state, &pointer, None, None)[52].is_selected);
    }

    #[test]
    fn projection_hides_only_animated_landing_squares_and_ignores_animation_during_preview() {
        use std::time::{Duration, Instant};

        use crate::animation::{AnimationChange, AnimationPolicy};

        let mut state = AppState::new();
        let pointer = BoardPointerController::new();
        let mut anim = BoardAnimationState::new();
        let now = Instant::now();
        let dur = Duration::from_millis(100);

        // Play 1. e4 and start a 1-ply forward animation: only e4 is hidden.
        let prev = state.current_node().id();
        state.apply(Action::PlaySanMove("e4".to_owned()));
        let next = state.current_node().id();
        assert_eq!(
            anim.sync_transition(
                state.tree(),
                prev,
                next,
                AnimationPolicy::AnimateSinglePly,
                dur,
                now,
            ),
            AnimationChange::Started
        );

        let squares = project_squares(&state, &pointer, None, Some(&anim));
        let hidden: Vec<Square> = squares
            .iter()
            .filter(|s| s.hide_piece)
            .map(|s| s.square)
            .collect();
        assert_eq!(hidden, vec![Square::E4]);

        // During a hover preview, real-board animation hiding must not apply.
        let preview = crate::preview::preview_after(
            state.current_position(),
            state.tree().castling_mode(),
            &["e7e5".to_owned()],
        )
        .expect("legal preview");
        let preview_squares = project_squares(&state, &pointer, Some(&preview), Some(&anim));
        assert!(preview_squares.iter().all(|s| !s.hide_piece));

        // Castling hides both landing squares (f1 and g1) and leaves the remaining 62 visible.
        state.apply(Action::LoadFen {
            fen: "r3k2r/8/8/8/8/8/8/R3K2R w KQkq - 0 1".to_owned(),
            castling_mode: CastlingMode::Standard,
        });
        let before_castle = state.current_node().id();
        state.apply(Action::PlaySanMove("O-O".to_owned()));
        let after_castle = state.current_node().id();
        assert_eq!(
            anim.sync_transition(
                state.tree(),
                before_castle,
                after_castle,
                AnimationPolicy::AnimateSinglePly,
                dur,
                now,
            ),
            AnimationChange::Started
        );

        let castle_squares = project_squares(&state, &pointer, None, Some(&anim));
        let mut castle_hidden: Vec<Square> = castle_squares
            .iter()
            .filter(|s| s.hide_piece)
            .map(|s| s.square)
            .collect();
        castle_hidden.sort();
        assert_eq!(castle_hidden, vec![Square::F1, Square::G1]);

        // After cancelling/finishing, no squares remain hidden.
        assert!(anim.cancel());
        assert!(
            project_squares(&state, &pointer, None, Some(&anim))
                .iter()
                .all(|s| !s.hide_piece)
        );
    }

    #[test]
    fn promotion_picker_places_queen_on_landing_square_and_expands_inward() {
        // White promotes on a8 (unflipped: row 0 -> expands downward 0, 1, 2, 3).
        let white_promo = PendingPromotion {
            from: Square::A7,
            to: Square::A8,
            color: Color::White,
        };
        let unflipped = project_promotion_choices(white_promo, false);
        assert_eq!(
            unflipped.map(|c| (c.col, c.row)),
            [(0, 0), (0, 1), (0, 2), (0, 3)]
        );
        assert_eq!(unflipped.map(|c| c.role), PROMOTION_ROLES);

        // Same promotion while board is flipped (a8 is at col 7, row 7 -> expands upward 7, 6, 5, 4).
        let flipped = project_promotion_choices(white_promo, true);
        assert_eq!(
            flipped.map(|c| (c.col, c.row)),
            [(7, 7), (7, 6), (7, 5), (7, 4)]
        );
        assert_eq!(flipped[0].role, Role::Queen);

        // Black promotes on h1 (unflipped: col 7, row 7 -> expands upward 7, 6, 5, 4).
        let black_promo = PendingPromotion {
            from: Square::H2,
            to: Square::H1,
            color: Color::Black,
        };
        let black_unflipped = project_promotion_choices(black_promo, false);
        assert_eq!(
            black_unflipped.map(|c| (c.col, c.row)),
            [(7, 7), (7, 6), (7, 5), (7, 4)]
        );
        assert_eq!(black_unflipped[0].piece.color, Color::Black);
    }

    #[test]
    fn pressing_an_arrowhead_square_plays_its_move_unless_a_piece_is_selected() {
        let heads = [
            (Square::E4, "e2e4".to_owned()),
            (Square::F3, "g1f3".to_owned()),
        ];
        let mut state = AppState::new();
        let mut pointer = BoardPointerController::new();
        let (f3x, f3y) = square_center_norm(Square::F3, false);

        // A selected piece keeps click-click semantics: f3 is no target of b1, so it deselects.
        let (b1x, b1y) = square_center_norm(Square::B1, false);
        pointer.on_left_down(b1x, b1y, true, &mut state, &heads);
        pointer.on_left_up(b1x, b1y, &mut state);
        assert_eq!(state.selected_square(), Some(Square::B1));
        pointer.on_left_down(f3x, f3y, true, &mut state, &heads);
        assert_eq!(state.selected_square(), None);
        assert_eq!(state.current_node_id(), state.tree().root());

        // Nothing selected: the head plays its arrow's move.
        let effects = pointer.on_left_down(f3x, f3y, true, &mut state, &heads);
        assert!(matches!(effects.first(), Some(Effect::PositionChanged(_))));
        assert_eq!(
            state.current_node().incoming().map(|m| m.san.as_str()),
            Some("Nf3")
        );
        // The press is consumed: releasing does nothing more.
        assert!(pointer.on_left_up(f3x, f3y, &mut state).is_empty());

        // A side-to-move piece on a head square is selected, not played over.
        let (g8x, g8y) = square_center_norm(Square::G8, false);
        pointer.on_left_down(
            g8x,
            g8y,
            true,
            &mut state,
            &[(Square::G8, "e2e4".to_owned())],
        );
        assert_eq!(state.selected_square(), Some(Square::G8));
    }

    #[test]
    fn pointer_controller_supports_click_click_drag_drop_and_re_click_deselect() {
        let mut state = AppState::new();
        let mut pointer = BoardPointerController::new();

        // Click e2 down + up without moving -> e2 stays selected.
        let (e2x, e2y) = square_center_norm(Square::E2, false);
        assert_eq!(
            pointer.on_left_down(e2x, e2y, true, &mut state, &[]),
            vec![Effect::SyncBoard]
        );
        assert_eq!(state.selected_square(), Some(Square::E2));
        assert!(pointer.on_left_up(e2x, e2y, &mut state).is_empty());
        assert_eq!(state.selected_square(), Some(Square::E2));

        // Second click on e2 down + up without dragging -> deselects e2.
        assert!(
            pointer
                .on_left_down(e2x, e2y, true, &mut state, &[])
                .is_empty()
        );
        assert_eq!(
            pointer.on_left_up(e2x, e2y, &mut state),
            vec![Effect::SyncBoard]
        );
        assert_eq!(state.selected_square(), None);

        // Drag e2 -> e4: crossing threshold activates ghost and hides e2 piece.
        pointer.on_left_down(e2x, e2y, true, &mut state, &[]);
        let (e4x, e4y) = square_center_norm(Square::E4, false);
        assert_eq!(
            pointer.on_pointer_move(e4x, e4y, false),
            PointerMoveUpdate::BoardAndGhost
        );
        assert_eq!(pointer.dragging_from(), Some(Square::E2));
        assert_eq!(pointer.dragging_hover_square(false), Some(Square::E4));
        assert!(pointer.drag_ghost().is_some());

        let squares = project_squares(&state, &pointer, None, None);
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

        let effects = pointer.on_left_up(e4x, e4y, &mut state);
        assert!(matches!(effects.first(), Some(Effect::PositionChanged(_))));
        assert_eq!(
            state.current_node().incoming().map(|m| m.san.as_str()),
            Some("e4")
        );
        assert!(pointer.drag_ghost().is_none());

        // Drag Black pawn e7 to an illegal square e4 -> snaps back and clears selection without error.
        let (e7x, e7y) = square_center_norm(Square::E7, false);
        pointer.on_left_down(e7x, e7y, true, &mut state, &[]);
        pointer.on_pointer_move(e4x, e4y, false);
        let effects = pointer.on_left_up(e4x, e4y, &mut state);
        assert_eq!(effects, vec![Effect::SyncBoard]);
        assert_eq!(state.selected_square(), None);
        assert_eq!(state.current_node().ply(), 1);
    }

    #[test]
    fn drag_drop_promotion_and_flipped_castling_work() {
        let mut state = AppState::new();
        let mut pointer = BoardPointerController::new();

        // Load promotion position, flip board, drag a7 -> a8.
        state.apply(Action::LoadFen {
            fen: "7k/P7/8/8/8/8/8/7K w - - 0 1".to_string(),
            castling_mode: CastlingMode::Standard,
        });
        state.apply(Action::FlipBoard);

        let (a7x, a7y) = square_center_norm(Square::A7, true);
        let (a8x, a8y) = square_center_norm(Square::A8, true);
        pointer.on_left_down(a7x, a7y, true, &mut state, &[]);
        pointer.on_pointer_move(a8x, a8y, true);
        let effects = pointer.on_left_up(a8x, a8y, &mut state);
        assert_eq!(effects, vec![Effect::SyncBoard]);
        assert_eq!(
            state.pending_promotion(),
            Some(PendingPromotion {
                from: Square::A7,
                to: Square::A8,
                color: Color::White,
            })
        );

        // Complete promotion via role index 0 (Queen).
        let role = promotion_role_from_index(0).expect("queen index");
        state.apply(Action::ChoosePromotion(role));
        assert_eq!(
            state.current_node().incoming().map(|m| m.san.as_str()),
            Some("a8=Q+")
        );
    }

    #[test]
    fn projection_respects_coordinate_mode_and_highlight_toggles() {
        use crate::preferences::PreferenceUpdate;

        let mut state = AppState::new();
        let pointer = BoardPointerController::new();
        // Play Fool's Mate (1. f3 e5 2. g4 Qh4#), then step back one ply to select a piece too.
        for san in ["f3", "e5", "g4", "Qh4#"] {
            state.apply(Action::PlaySanMove(san.to_string()));
        }

        // Outside & None hide inside square coordinate labels; outside labels flip with the board.
        assert_eq!(
            outside_coordinate_labels(false),
            (
                ['8', '7', '6', '5', '4', '3', '2', '1'],
                ['a', 'b', 'c', 'd', 'e', 'f', 'g', 'h']
            )
        );
        assert_eq!(
            outside_coordinate_labels(true),
            (
                ['1', '2', '3', '4', '5', '6', '7', '8'],
                ['h', 'g', 'f', 'e', 'd', 'c', 'b', 'a']
            )
        );

        for mode in [BoardCoordinates::Outside, BoardCoordinates::None] {
            state.apply(Action::UpdatePreference(
                PreferenceUpdate::BoardCoordinates(mode),
            ));
            let squares = project_squares(&state, &pointer, None, None);
            assert!(
                squares
                    .iter()
                    .all(|s| s.rank_label.is_none() && s.file_label.is_none()),
                "inside labels must be hidden in {mode:?} mode"
            );
        }

        // Disabling last-move and check highlights hides them on the projected squares.
        state.apply(Action::UpdatePreference(
            PreferenceUpdate::HighlightLastMove(false),
        ));
        state.apply(Action::UpdatePreference(PreferenceUpdate::HighlightCheck(
            false,
        )));
        let squares = project_squares(&state, &pointer, None, None);
        assert!(squares.iter().all(|s| !s.is_last_move && !s.is_check));

        // Disabling legal-move indicators hides legal target dots/rings while keeping selection.
        state.apply(Action::PrevMove);
        state.apply(Action::ClickSquare(Square::D8));
        assert!(
            project_squares(&state, &pointer, None, None)
                .iter()
                .any(|s| s.is_legal_target)
        );
        state.apply(Action::UpdatePreference(PreferenceUpdate::ShowLegalMoves(
            false,
        )));
        let squares = project_squares(&state, &pointer, None, None);
        assert!(squares.iter().all(|s| !s.is_legal_target));
        assert!(
            squares
                .iter()
                .any(|s| s.square == Square::D8 && s.is_selected)
        );
    }

    #[test]
    fn right_drag_draws_toggles_recolours_and_previews_with_lichess_modifiers() {
        let mut state = AppState::new();
        let mut pointer = BoardPointerController::new();

        let (e2x, e2y) = square_center_norm(Square::E2, false);
        let (e4x, e4y) = square_center_norm(Square::E4, false);
        let (d4x, d4y) = square_center_norm(Square::D4, false);

        // Plain right-drag e2 -> e4 produces a green arrow preview while dragging and commits on up.
        assert!(pointer.on_right_down(e2x, e2y, false, false, false, false, &state));
        assert_eq!(
            pointer.active_drawing_preview(),
            Some(BoardDrawing::Circle {
                color: DrawingColor::Green,
                square: Square::E2,
            })
        );
        assert_eq!(
            pointer.on_pointer_move(e2x + 0.01, e2y, false),
            PointerMoveUpdate::None
        );
        assert_eq!(
            pointer.on_pointer_move(e4x, e4y, false),
            PointerMoveUpdate::DrawingsOnly
        );
        assert_eq!(
            pointer.active_drawing_preview(),
            Some(BoardDrawing::Arrow {
                color: DrawingColor::Green,
                from: Square::E2,
                to: Square::E4,
            })
        );
        assert_eq!(
            pointer.on_right_up(e4x, e4y, &mut state),
            vec![Effect::SyncBoard]
        );
        assert_eq!(pointer.active_drawing_preview(), None);
        assert_eq!(
            state.current_annotations().drawings,
            vec![BoardDrawing::Arrow {
                color: DrawingColor::Green,
                from: Square::E2,
                to: Square::E4,
            }]
        );

        // Shift+right-drag e2 -> e4 recolours the arrow in place to Red.
        assert!(pointer.on_right_down(e2x, e2y, false, false, false, true, &state));
        assert_eq!(
            pointer.on_right_up(e4x, e4y, &mut state),
            vec![Effect::SyncBoard]
        );
        assert_eq!(
            state.current_annotations().drawings,
            vec![BoardDrawing::Arrow {
                color: DrawingColor::Red,
                from: Square::E2,
                to: Square::E4,
            }]
        );

        // Redrawing the identical red arrow toggles it off.
        assert!(pointer.on_right_down(e2x, e2y, true, false, false, false, &state));
        assert_eq!(
            pointer.on_right_up(e4x, e4y, &mut state),
            vec![Effect::SyncBoard]
        );
        assert!(state.current_annotations().drawings.is_empty());

        // Alt+right-click on d4 draws a Blue circle; Shift+Alt+right-click recolours it Yellow.
        assert!(pointer.on_right_down(d4x, d4y, false, false, true, false, &state));
        assert_eq!(
            pointer.on_right_up(d4x, d4y, &mut state),
            vec![Effect::SyncBoard]
        );
        assert_eq!(
            state.current_annotations().drawings,
            vec![BoardDrawing::Circle {
                color: DrawingColor::Blue,
                square: Square::D4,
            }]
        );

        assert!(pointer.on_right_down(d4x, d4y, false, false, true, true, &state));
        assert_eq!(
            pointer.on_right_up(d4x, d4y, &mut state),
            vec![Effect::SyncBoard]
        );
        assert_eq!(
            state.current_annotations().drawings,
            vec![BoardDrawing::Circle {
                color: DrawingColor::Yellow,
                square: Square::D4,
            }]
        );

        // Releasing outside the board or cancelling leaves committed drawings untouched.
        assert!(pointer.on_right_down(e2x, e2y, false, false, false, false, &state));
        assert_eq!(
            pointer.on_pointer_move(-0.1, 0.5, false),
            PointerMoveUpdate::DrawingsOnly
        );
        assert_eq!(pointer.active_drawing_preview(), None);
        assert_eq!(
            pointer.on_right_up(-0.1, 0.5, &mut state),
            vec![Effect::SyncBoard]
        );
        assert_eq!(state.current_annotations().drawings.len(), 1);

        assert!(pointer.on_right_down(e2x, e2y, false, false, false, false, &state));
        assert!(pointer.on_right_cancel());
        assert!(!pointer.on_right_cancel());
        assert_eq!(pointer.active_drawing_preview(), None);
        assert_eq!(state.current_annotations().drawings.len(), 1);
    }

    #[test]
    fn plain_non_move_left_click_clears_drawings_while_moves_and_selection_preserve_them() {
        let mut state = AppState::new();
        let mut pointer = BoardPointerController::new();
        let drawing = BoardDrawing::Arrow {
            color: DrawingColor::Green,
            from: Square::E2,
            to: Square::E4,
        };
        state.apply(Action::ToggleDrawing(drawing));

        // Selecting a friendly piece (e2) preserves drawings on the current node.
        let (e2x, e2y) = square_center_norm(Square::E2, false);
        pointer.on_left_down(e2x, e2y, true, &mut state, &[]);
        pointer.on_left_up(e2x, e2y, &mut state);
        assert_eq!(state.selected_square(), Some(Square::E2));
        assert_eq!(state.current_annotations().drawings, vec![drawing]);

        // Playing a move via click-click (e2 -> e4) preserves the parent node's drawings.
        let root = state.tree().root();
        let (e4x, e4y) = square_center_norm(Square::E4, false);
        pointer.on_left_down(e4x, e4y, true, &mut state, &[]);
        assert_eq!(
            state.tree().annotations(root).expect("root ann").drawings,
            vec![drawing]
        );
        assert!(state.current_annotations().drawings.is_empty());

        // Step back to root and click an engine arrowhead (f3 -> g1f3): root's drawings survive.
        state.apply(Action::PrevMove);
        assert_eq!(state.current_annotations().drawings, vec![drawing]);
        let (f3x, f3y) = square_center_norm(Square::F3, false);
        let heads = [(Square::F3, "g1f3".to_owned())];
        pointer.on_left_down(f3x, f3y, true, &mut state, &heads);
        assert_eq!(
            state.tree().annotations(root).expect("root ann").drawings,
            vec![drawing]
        );

        // Step back to root: modified left-click on empty square a4 does NOT clear drawings.
        state.apply(Action::PrevMove);
        let (a4x, a4y) = square_center_norm(Square::A4, false);
        assert!(
            pointer
                .on_left_down(a4x, a4y, false, &mut state, &[])
                .is_empty()
        );
        assert_eq!(state.current_annotations().drawings, vec![drawing]);

        // Plain left-click on empty square a4 clears drawings on the current node.
        assert_eq!(
            pointer.on_left_down(a4x, a4y, true, &mut state, &[]),
            vec![Effect::SyncBoard]
        );
        assert!(state.current_annotations().drawings.is_empty());

        // Re-add drawing, click opponent piece e7 (non-move plain click) -> also clears drawings.
        state.apply(Action::ToggleDrawing(drawing));
        let (e7x, e7y) = square_center_norm(Square::E7, false);
        assert_eq!(
            pointer.on_left_down(e7x, e7y, true, &mut state, &[]),
            vec![Effect::SyncBoard]
        );
        assert!(state.current_annotations().drawings.is_empty());
    }
}

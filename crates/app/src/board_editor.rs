//! Pure-Rust headless state, board projection, and pointer interaction state machine
//! for the standalone Board Editor window.
//!
//! Kept independent of Slint window creation so every drag, stamp, delete, flip,
//! and preset transition can be unit-tested deterministically without a GUI.

use std::collections::hash_map::RandomState;
use std::hash::BuildHasher;

use luft_core::{
    CHESS960_POSITION_COUNT, CastlingMode, CastlingOption, CastlingSide, Color, DraftError, Piece,
    PositionDraft, PositionState, Role, Square,
};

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
    pub metadata_changed: bool,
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

/// One projected castling right checkbox for the Board Editor sidebar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditorCastlingOptionView {
    pub is_white: bool,
    pub rook_square: String,
    pub label: String,
    pub available: bool,
    pub enabled: bool,
}

/// Live legality/notice status banner projection for the Board Editor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditorValidationView {
    /// Whether the current draft & FEN input represent a legal position that can be loaded.
    pub is_valid: bool,
    /// True when the banner should render in error styling (illegal position, invalid FEN, or error notice).
    pub is_error: bool,
    /// True when showing a non-error transient notice (e.g. "Copied FEN to clipboard").
    pub is_notice: bool,
    pub message: String,
}

/// Complete metadata, Chess960, FEN bar, and validation projection for `BoardEditorWindow`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditorMetadataView {
    pub turn_is_white: bool,
    pub is_chess960: bool,
    pub sp_text: String,
    pub sp_error: String,
    pub white_castling: Vec<EditorCastlingOptionView>,
    pub black_castling: Vec<EditorCastlingOptionView>,
    pub ep_options: Vec<String>,
    pub ep_current_index: usize,
    pub ep_current_label: String,
    pub halfmove_text: String,
    pub fullmove_text: String,
    pub fen_text: String,
    pub fen_has_error: bool,
    pub validation: EditorValidationView,
}

/// Headless controller state for the standalone Board Editor window.
#[derive(Debug, Clone, PartialEq)]
pub struct BoardEditorState {
    draft: PositionDraft,
    flipped: bool,
    tool: EditorTool,
    drag: Option<EditorDrag>,
    fen_text: String,
    fen_parse_error: Option<String>,
    sp_text: String,
    sp_error: Option<String>,
    halfmove_text: String,
    fullmove_text: String,
    notice: Option<(String, bool)>,
    random_counter: u64,
}

impl Default for BoardEditorState {
    fn default() -> Self {
        Self::from_draft(PositionDraft::startpos(), false)
    }
}

impl BoardEditorState {
    /// Initialize an editor session directly from a [`PositionDraft`] and `flipped` orientation.
    pub fn from_draft(draft: PositionDraft, flipped: bool) -> Self {
        let mut state = Self {
            draft,
            flipped,
            tool: EditorTool::Pointer,
            drag: None,
            fen_text: String::new(),
            fen_parse_error: None,
            sp_text: String::new(),
            sp_error: None,
            halfmove_text: String::new(),
            fullmove_text: String::new(),
            notice: None,
            random_counter: 0,
        };
        state.sync_fields_from_draft();
        state
    }

    /// Initialize an editor session pre-populated with `position` and `flipped` orientation.
    pub fn from_position(position: &PositionState, flipped: bool) -> Self {
        Self::from_draft(PositionDraft::from_position(position), flipped)
    }

    fn sync_fields_from_draft(&mut self) {
        self.fen_text = self.draft.to_fen();
        self.fen_parse_error = None;
        self.sp_text = self
            .draft
            .chess960_sp()
            .map(|sp| sp.to_string())
            .unwrap_or_default();
        self.sp_error = None;
        self.halfmove_text = self.draft.halfmoves().to_string();
        self.fullmove_text = self.draft.fullmoves().to_string();
        self.notice = None;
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
        self.sync_fields_from_draft();
    }

    /// Reset the draft to the standard starting position (`Start Position` button).
    pub fn reset_startpos(&mut self) {
        self.drag = None;
        self.draft.reset_to_startpos();
        self.sync_fields_from_draft();
    }

    /// Clear all pieces from the editor board (`Clear` button).
    pub fn clear_board(&mut self) {
        self.drag = None;
        self.draft.clear_board();
        self.sync_fields_from_draft();
    }

    /// Flip the editor board orientation (`F` or `Flip` button), cancelling any drag.
    pub fn flip(&mut self) {
        self.drag = None;
        self.flipped = !self.flipped;
    }

    /// Switch the side to move (`White` / `Black`), updating EP candidates and live FEN.
    pub fn set_turn(&mut self, turn: Color) {
        self.draft.set_turn(turn);
        self.sync_fields_from_draft();
    }

    /// Switch between [`CastlingMode::Standard`] and [`CastlingMode::Chess960`].
    pub fn set_castling_mode(&mut self, mode: CastlingMode) {
        self.draft.set_castling_mode(mode);
        self.sync_fields_from_draft();
    }

    /// Enable or disable a castling right for `color` and `rook_square`.
    pub fn set_castling_right(&mut self, color: Color, rook_square: Square, enabled: bool) -> bool {
        let ok = self.draft.set_castling_right(color, rook_square, enabled);
        self.sync_fields_from_draft();
        ok
    }

    /// Enable or disable a castling right identified by color flag and ASCII square name (`"a1"`..`"h8"`).
    pub fn set_castling_right_by_name(
        &mut self,
        is_white: bool,
        rook_square: &str,
        enabled: bool,
    ) -> bool {
        let Ok(sq) = Square::from_ascii(rook_square.as_bytes()) else {
            return false;
        };
        let color = if is_white { Color::White } else { Color::Black };
        self.set_castling_right(color, sq, enabled)
    }

    /// Load a specific Chess960 starting position (`0..=959`).
    pub fn load_chess960_sp(&mut self, sp: u16) -> Result<(), DraftError> {
        let draft = PositionDraft::chess960(sp)?;
        self.drag = None;
        self.draft = draft;
        self.sync_fields_from_draft();
        Ok(())
    }

    /// Generate and load a random Chess960 starting position distinct from the current SP.
    pub fn load_random_chess960(&mut self) -> u16 {
        self.random_counter = self.random_counter.wrapping_add(1);
        let current = self.draft.chess960_sp();
        let hash = RandomState::new().hash_one(self.random_counter);
        let mut sp = (hash % u64::from(CHESS960_POSITION_COUNT)) as u16;
        if current == Some(sp) {
            sp = (sp + 1) % CHESS960_POSITION_COUNT;
        }
        let _ = self.load_chess960_sp(sp);
        sp
    }

    /// Live-edit the Chess960 SP (`0–959`) input field.
    ///
    /// Returns `true` when the board position changed.
    pub fn set_chess960_sp_input(&mut self, text: &str) -> bool {
        self.sp_text = text.to_owned();
        self.notice = None;
        let trimmed = text.trim();
        if trimmed.is_empty() {
            self.sp_error = None;
            return false;
        }
        match trimmed.parse::<u16>() {
            Ok(sp) if sp < CHESS960_POSITION_COUNT => {
                if let Ok(draft) = PositionDraft::chess960(sp) {
                    self.drag = None;
                    self.draft = draft;
                    self.fen_text = self.draft.to_fen();
                    self.fen_parse_error = None;
                    self.sp_error = None;
                    self.halfmove_text = self.draft.halfmoves().to_string();
                    self.fullmove_text = self.draft.fullmoves().to_string();
                    return true;
                }
                self.sp_error = Some("Enter an SP number from 0 to 959".to_owned());
                false
            }
            _ => {
                self.sp_error = Some("Enter an SP number from 0 to 959".to_owned());
                false
            }
        }
    }

    /// Normalize the Chess960 SP text field on Enter or focus loss when valid.
    pub fn commit_chess960_sp_input(&mut self) {
        if self.sp_error.is_none() {
            self.sp_text = self
                .draft
                .chess960_sp()
                .map(|sp| sp.to_string())
                .unwrap_or_default();
        }
    }

    /// Apply an en passant selection (`"None"`, `"-"`, or a candidate square like `"e3"`).
    pub fn set_ep_choice(&mut self, choice: &str) -> bool {
        let trimmed = choice.trim();
        let target = if trimmed.is_empty() || trimmed == "-" || trimmed.eq_ignore_ascii_case("none")
        {
            None
        } else {
            let Ok(sq) = Square::from_ascii(trimmed.as_bytes()) else {
                return false;
            };
            Some(sq)
        };
        let ok = self.draft.set_ep_square(target);
        self.sync_fields_from_draft();
        ok
    }

    /// Increment or decrement the halfmove clock (clamped at `0`).
    pub fn step_halfmoves(&mut self, delta: i32) {
        let next = if delta < 0 {
            self.draft.halfmoves().saturating_sub(delta.unsigned_abs())
        } else {
            self.draft.halfmoves().saturating_add(delta as u32)
        };
        self.draft.set_halfmoves(next);
        self.sync_fields_from_draft();
    }

    /// Live-edit the halfmove clock text field without yanking the user's cursor.
    pub fn set_halfmoves_input(&mut self, text: &str) {
        self.halfmove_text = text.to_owned();
        self.notice = None;
        if let Ok(value) = text.trim().parse::<u32>() {
            self.draft.set_halfmoves(value);
            self.fen_text = self.draft.to_fen();
            self.fen_parse_error = None;
        }
    }

    /// Normalize the halfmove text field on Enter or focus loss.
    pub fn commit_halfmoves_input(&mut self) {
        self.halfmove_text = self.draft.halfmoves().to_string();
    }

    /// Increment or decrement the fullmove number (clamped at `>= 1`).
    pub fn step_fullmoves(&mut self, delta: i32) {
        let next = if delta < 0 {
            self.draft
                .fullmoves()
                .saturating_sub(delta.unsigned_abs())
                .max(1)
        } else {
            self.draft.fullmoves().saturating_add(delta as u32).max(1)
        };
        self.draft.set_fullmoves(next);
        self.sync_fields_from_draft();
    }

    /// Live-edit the fullmove number text field without yanking the user's cursor.
    pub fn set_fullmoves_input(&mut self, text: &str) {
        self.fullmove_text = text.to_owned();
        self.notice = None;
        if let Ok(value) = text.trim().parse::<u32>()
            && value >= 1
        {
            self.draft.set_fullmoves(value);
            self.fen_text = self.draft.to_fen();
            self.fen_parse_error = None;
        }
    }

    /// Normalize the fullmove text field on Enter or focus loss.
    pub fn commit_fullmoves_input(&mut self) {
        self.fullmove_text = self.draft.fullmoves().to_string();
    }

    /// Live-edit the bidirectional FEN input box.
    ///
    /// Preserves the typed `text` so the cursor never jumps; updates the board and metadata
    /// whenever `text` parses as a syntactically valid FEN (automatically enabling Chess960
    /// mode for Shredder / Chess960 castling rights). Returns `true` if the draft changed.
    pub fn set_fen_input(&mut self, text: &str) -> bool {
        self.fen_text = text.to_owned();
        self.notice = None;
        let trimmed = text.trim();
        if trimmed.is_empty() {
            self.fen_parse_error = Some("Enter a FEN string".to_owned());
            return false;
        }
        match PositionDraft::from_fen_smart(trimmed, self.draft.castling_mode()) {
            Ok(draft) => {
                self.drag = None;
                self.draft = draft;
                self.fen_parse_error = None;
                self.sp_text = self
                    .draft
                    .chess960_sp()
                    .map(|sp| sp.to_string())
                    .unwrap_or_default();
                self.sp_error = None;
                self.halfmove_text = self.draft.halfmoves().to_string();
                self.fullmove_text = self.draft.fullmoves().to_string();
                true
            }
            Err(err) => {
                self.fen_parse_error = Some(err.to_string());
                false
            }
        }
    }

    /// Normalize the FEN input box to the canonical draft FEN on Enter or focus loss if valid.
    pub fn commit_fen_input(&mut self) {
        if self.fen_parse_error.is_none() {
            self.fen_text = self.draft.to_fen();
        }
    }

    /// Paste a FEN string from the clipboard (`Ctrl+V` outside text fields).
    pub fn paste_fen(&mut self, raw: &str) -> Result<(), String> {
        let candidate = raw
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .unwrap_or("");
        if candidate.is_empty() {
            let msg = "Clipboard is empty".to_owned();
            self.notice = Some((msg.clone(), true));
            return Err(msg);
        }
        match PositionDraft::from_fen_smart(candidate, self.draft.castling_mode()) {
            Ok(draft) => {
                self.drag = None;
                self.draft = draft;
                self.sync_fields_from_draft();
                self.notice = Some(("Pasted FEN from clipboard".to_owned(), false));
                Ok(())
            }
            Err(err) => {
                let msg = format!("Clipboard is not a valid FEN: {err}");
                self.notice = Some((msg.clone(), true));
                Err(msg)
            }
        }
    }

    /// Canonical live FEN of the draft for Copy FEN (`Ctrl+C` or button).
    pub fn fen_for_copy(&self) -> String {
        self.draft.to_fen()
    }

    /// Set a transient feedback notice inside the editor status banner.
    pub fn set_notice(&mut self, message: impl Into<String>, is_error: bool) {
        self.notice = Some((message.into(), is_error));
    }

    /// Validate the current editor state and return a playable [`PositionState`] ready to load.
    pub fn validate_for_load(&self) -> Result<PositionState, String> {
        if let Some(err) = &self.fen_parse_error {
            return Err(format!("Invalid FEN: {err}"));
        }
        self.draft.validate().map_err(|err| err.to_string())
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
                let removed = self.draft.remove_piece(square).is_some();
                if removed {
                    self.sync_fields_from_draft();
                }
                removed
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
        if removed {
            self.sync_fields_from_draft();
        }
        EditorPointerUpdate {
            board_changed: removed || had_active_drag,
            ghost_changed: had_active_drag,
            metadata_changed: removed,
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
                metadata_changed: false,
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
                let mut mutated = false;
                if let Some(to) = target {
                    self.draft.place_piece(to, piece);
                    self.sync_fields_from_draft();
                    mutated = true;
                }
                EditorPointerUpdate {
                    board_changed: true,
                    ghost_changed: true,
                    metadata_changed: mutated,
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
                let mutated = match target {
                    Some(to) if to != from => self.draft.move_piece(from, to),
                    Some(_) => false,
                    None => {
                        // Dragged off the board -> delete the piece.
                        self.draft.remove_piece(from).is_some()
                    }
                };
                if mutated {
                    self.sync_fields_from_draft();
                }
                EditorPointerUpdate {
                    board_changed: true,
                    ghost_changed: true,
                    metadata_changed: mutated,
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
                let mut mutated = false;
                if let Some(to) = target {
                    self.draft.place_piece(to, stamp);
                    self.sync_fields_from_draft();
                    mutated = true;
                }
                EditorPointerUpdate {
                    board_changed: true,
                    ghost_changed: true,
                    metadata_changed: mutated,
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
                self.sync_fields_from_draft();
                EditorPointerUpdate {
                    board_changed: true,
                    ghost_changed: false,
                    metadata_changed: true,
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
                metadata_changed: false,
            },
        }
    }

    /// Cancel any in-progress pointer drag without applying a drop.
    pub fn pointer_cancel(&mut self) -> EditorPointerUpdate {
        let was_dragged = self.drag.take().is_some_and(|d| d.dragged);
        EditorPointerUpdate {
            board_changed: was_dragged,
            ghost_changed: was_dragged,
            metadata_changed: false,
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

    /// Project metadata controls, Chess960 state, FEN input, and live validation status.
    pub fn project_metadata(&self) -> EditorMetadataView {
        let mode = self.draft.castling_mode();
        let mut white_castling = Vec::new();
        let mut black_castling = Vec::new();
        for option in self.draft.castling_options() {
            let item = project_castling_option(option, mode);
            if item.is_white {
                white_castling.push(item);
            } else {
                black_castling.push(item);
            }
        }

        let mut ep_options = vec!["None".to_owned()];
        for sq in self.draft.ep_candidates() {
            ep_options.push(sq.to_string());
        }
        let ep_current_label = self
            .draft
            .ep_square()
            .map_or_else(|| "None".to_owned(), |sq| sq.to_string());
        let ep_current_index = ep_options
            .iter()
            .position(|opt| opt == &ep_current_label)
            .unwrap_or(0);

        let validation = self.project_validation();

        EditorMetadataView {
            turn_is_white: self.draft.turn() == Color::White,
            is_chess960: mode == CastlingMode::Chess960,
            sp_text: self.sp_text.clone(),
            sp_error: self.sp_error.clone().unwrap_or_default(),
            white_castling,
            black_castling,
            ep_options,
            ep_current_index,
            ep_current_label,
            halfmove_text: self.halfmove_text.clone(),
            fullmove_text: self.fullmove_text.clone(),
            fen_text: self.fen_text.clone(),
            fen_has_error: self.fen_parse_error.is_some(),
            validation,
        }
    }

    fn project_validation(&self) -> EditorValidationView {
        if let Some(fen_err) = &self.fen_parse_error {
            return EditorValidationView {
                is_valid: false,
                is_error: true,
                is_notice: false,
                message: format!("Invalid FEN: {fen_err}"),
            };
        }

        match self.draft.validate() {
            Ok(pos) => {
                if let Some((msg, is_error)) = &self.notice {
                    return EditorValidationView {
                        is_valid: true,
                        is_error: *is_error,
                        is_notice: !*is_error,
                        message: msg.clone(),
                    };
                }
                let message = if pos.is_checkmate() {
                    "Valid position — Checkmate".to_owned()
                } else if pos.is_stalemate() {
                    "Valid position — Stalemate".to_owned()
                } else if pos.is_insufficient_material() {
                    "Valid position — Insufficient material".to_owned()
                } else if pos.castling_mode() == CastlingMode::Chess960 {
                    if let Some(sp) = self.draft.chess960_sp() {
                        format!("Valid Chess960 position (SP #{sp})")
                    } else {
                        "Valid Chess960 position".to_owned()
                    }
                } else {
                    "Valid position".to_owned()
                };
                EditorValidationView {
                    is_valid: true,
                    is_error: false,
                    is_notice: false,
                    message,
                }
            }
            Err(err) => {
                let message = match &self.notice {
                    Some((msg, true)) => msg.clone(),
                    _ => err.to_string(),
                };
                EditorValidationView {
                    is_valid: false,
                    is_error: true,
                    is_notice: false,
                    message,
                }
            }
        }
    }
}

fn project_castling_option(option: CastlingOption, mode: CastlingMode) -> EditorCastlingOptionView {
    let side_label = match option.side {
        CastlingSide::KingSide => "O-O",
        CastlingSide::QueenSide => "O-O-O",
    };
    let label = match mode {
        CastlingMode::Standard => side_label.to_owned(),
        CastlingMode::Chess960 => format!("{} ({side_label})", option.fen_char(mode)),
    };
    EditorCastlingOptionView {
        is_white: option.color == Color::White,
        rook_square: option.rook_square.to_string(),
        label,
        available: option.available,
        enabled: option.enabled,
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

    #[test]
    fn metadata_controls_update_draft_and_fen_bidirectionally() {
        let mut editor = BoardEditorState::default();
        let meta = editor.project_metadata();
        assert!(meta.turn_is_white);
        assert!(!meta.is_chess960);
        assert_eq!(meta.white_castling.len(), 2);
        assert_eq!(meta.black_castling.len(), 2);
        assert!(meta.white_castling.iter().all(|c| c.available && c.enabled));
        assert_eq!(meta.ep_options, vec!["None"]);
        assert_eq!(meta.halfmove_text, "0");
        assert_eq!(meta.fullmove_text, "1");
        assert!(meta.validation.is_valid);

        // Toggle side to move, disable White O-O, step counters.
        editor.set_turn(Color::Black);
        assert!(editor.set_castling_right_by_name(true, "h1", false));
        editor.step_halfmoves(3);
        editor.step_halfmoves(-1);
        editor.step_fullmoves(4);
        editor.step_fullmoves(-10); // clamps at >= 1
        let meta = editor.project_metadata();
        assert!(!meta.turn_is_white);
        assert_eq!(meta.halfmove_text, "2");
        assert_eq!(meta.fullmove_text, "1");
        assert_eq!(
            meta.fen_text,
            "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR b Qkq - 2 1"
        );

        // Live numeric editing updates FEN without clobbering partial input, normalizes on commit.
        editor.set_halfmoves_input("12");
        editor.set_fullmoves_input("25");
        assert_eq!(
            editor.draft().to_fen(),
            "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR b Qkq - 12 25"
        );
        editor.set_fullmoves_input("0");
        editor.commit_fullmoves_input();
        assert_eq!(editor.project_metadata().fullmove_text, "25");

        // En passant selector offers plausible candidate squares and applies selection.
        assert!(
            editor.set_fen_input("rnbqkbnr/ppppp1pp/8/4Pp2/8/8/PPPP1PPP/RNBQKBNR w KQkq - 0 3")
        );
        let meta = editor.project_metadata();
        assert_eq!(meta.ep_options, vec!["None", "f6"]);
        assert_eq!(meta.ep_current_label, "None");
        assert!(editor.set_ep_choice("f6"));
        let meta = editor.project_metadata();
        assert_eq!(meta.ep_current_label, "f6");
        assert_eq!(meta.ep_current_index, 1);
        assert!(meta.fen_text.contains(" f6 "));
        assert!(editor.set_ep_choice("None"));
        assert_eq!(editor.draft().ep_square(), None);
    }

    #[test]
    fn chess960_mode_random_sp_input_and_dynamic_castling() {
        let mut editor = BoardEditorState::default();
        editor.set_castling_mode(CastlingMode::Chess960);
        let meta = editor.project_metadata();
        assert!(meta.is_chess960);
        assert_eq!(meta.sp_text, "518");
        assert!(meta.sp_error.is_empty());
        assert_eq!(meta.white_castling.len(), 2);
        assert_eq!(meta.white_castling[0].label, "A (O-O-O)");
        assert_eq!(meta.white_castling[1].label, "H (O-O)");
        assert_eq!(meta.black_castling[0].label, "a (O-O-O)");
        assert_eq!(meta.black_castling[1].label, "h (O-O)");

        // Live SP input loads SP 0 (BBQNNRKR -> rooks on f1/h1, king on g1).
        assert!(editor.set_chess960_sp_input("0"));
        let meta = editor.project_metadata();
        assert_eq!(meta.sp_text, "0");
        assert!(meta.sp_error.is_empty());
        assert!(meta.validation.is_valid);
        assert!(meta.validation.message.contains("SP #0"));
        assert_eq!(meta.white_castling[0].rook_square, "f1");
        assert_eq!(meta.white_castling[0].label, "F (O-O-O)");
        assert_eq!(meta.white_castling[1].rook_square, "h1");
        assert_eq!(meta.white_castling[1].label, "H (O-O)");

        // Out-of-range SP input surfaces inline error without changing the board.
        assert!(!editor.set_chess960_sp_input("960"));
        let meta = editor.project_metadata();
        assert!(!meta.sp_error.is_empty());
        assert_eq!(editor.draft().chess960_sp(), Some(0));

        // Random 960 picks a valid Chess960 SP distinct from current SP 0.
        let sp = editor.load_random_chess960();
        assert_ne!(sp, 0);
        assert_eq!(editor.draft().chess960_sp(), Some(sp));
        assert!(editor.validate_for_load().is_ok());
    }

    #[test]
    fn bidirectional_fen_paste_and_live_validation_states() {
        let mut editor = BoardEditorState::default();

        // Invalid FEN syntax sets error, keeps board intact, and blocks load.
        assert!(!editor.set_fen_input("not-a-valid-fen"));
        let meta = editor.project_metadata();
        assert!(meta.fen_has_error);
        assert!(!meta.validation.is_valid);
        assert!(meta.validation.is_error);
        assert!(editor.validate_for_load().is_err());

        // Shredder Chess960 FEN auto-switches to Chess960 mode and re-enables load.
        assert!(editor.set_fen_input("bbqnnrkr/pppppppp/8/8/8/8/PPPPPPPP/BBQNNRKR w FHfh - 0 1"));
        let meta = editor.project_metadata();
        assert!(!meta.fen_has_error);
        assert!(meta.is_chess960);
        assert!(meta.validation.is_valid);
        assert!(editor.validate_for_load().is_ok());

        // Clearing board triggers specific legality error.
        editor.clear_board();
        let meta = editor.project_metadata();
        assert!(!meta.validation.is_valid);
        assert!(meta.validation.is_error);
        assert!(meta.validation.message.contains("no pieces"));
        assert!(editor.validate_for_load().is_err());

        // Paste valid FEN restores a legal checkmate position and shows positive notice.
        let mate_fen = "rnb1kbnr/pppp1ppp/8/4p3/6Pq/5P2/PPPPP2P/RNBQKBNR w KQkq - 1 3";
        assert!(editor.paste_fen(mate_fen).is_ok());
        let meta = editor.project_metadata();
        assert!(meta.validation.is_valid);
        assert!(meta.validation.is_notice);
        assert!(meta.validation.message.contains("Pasted FEN"));

        // Invalid paste leaves the already-valid position loadable while displaying error notice.
        assert!(editor.paste_fen("garbage clipboard").is_err());
        let meta = editor.project_metadata();
        assert!(meta.validation.is_valid);
        assert!(meta.validation.is_error);
        assert!(meta.validation.message.contains("not a valid FEN"));
        assert!(editor.validate_for_load().is_ok());
    }
}

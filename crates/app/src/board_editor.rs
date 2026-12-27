//! Pure-Rust headless state, board projection, and pointer interaction state machine
//! for the standalone Board Editor window.
//!
//! Kept independent of Slint window creation so every drag, stamp, delete, flip,
//! and preset transition can be unit-tested deterministically without a GUI.

use std::collections::hash_map::RandomState;
use std::hash::BuildHasher;
use std::sync::Arc;

use luft_core::{
    CHESS960_POSITION_COUNT, CastlingMode, CastlingOption, CastlingSide, Color, DraftError, Piece,
    PositionDraft, PositionState, Role, Square,
};
use luft_vision::{
    BoardOrientation, BoardRect, PostprocessOptions, RecognitionResult, RgbaImage,
    SideToMoveInference,
};

use crate::board::{grid_to_square, normalized_to_square, piece_asset_code};
use crate::config::BoardCoordinates;
use crate::picture_list::PictureEntryId;
use crate::vision_worker::{VisionImageSource, VisionRequest, format_recognition_summary};

/// Normalized pointer movement distance (fraction of board size) before a press becomes a drag.
const EDITOR_DRAG_THRESHOLD_NORM: f32 = 0.02;

/// Minimum pixel width and height accepted for a manual **Adjust Crop** selection.
pub const MIN_CROP_SIDE_PX: u32 = 16;

/// Normalized hit radius around each corner of an existing crop selection box.
const CROP_CORNER_HIT_RADIUS_NORM: f32 = 0.035;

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
    pub is_low_confidence: bool,
    pub is_repaired: bool,
    pub piece: Option<Piece>,
    pub hide_piece: bool,
    pub rank_label: Option<char>,
    pub file_label: Option<char>,
}

/// Projected offline image-recognition review summary shown in the Board Editor sidebar.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EditorVisionReviewView {
    pub active: bool,
    pub source_label: String,
    pub board_not_found: bool,
    pub orientation_label: String,
    pub orientation_ambiguous: bool,
    pub summary_line: String,
    pub detail_line: String,
    /// Where the side to move comes from, or empty if the user has chosen it.
    pub turn_source: String,
    pub low_confidence_count: usize,
    pub repaired_count: usize,
    pub can_rotate: bool,
    pub can_adjust_crop: bool,
    pub busy: bool,
    pub busy_message: String,
}

/// Projected interactive **Adjust Crop** overlay state (normalized `[0.0, 1.0]` image coords).
#[derive(Debug, Clone, PartialEq)]
pub struct EditorCropOverlayView {
    pub active: bool,
    pub source_label: String,
    pub image_width: u32,
    pub image_height: u32,
    pub has_selection: bool,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub can_recognize: bool,
    pub status_text: String,
    pub is_warning: bool,
}

impl Default for EditorCropOverlayView {
    fn default() -> Self {
        Self {
            active: false,
            source_label: String::new(),
            image_width: 0,
            image_height: 0,
            has_selection: false,
            x: 0.0,
            y: 0.0,
            width: 0.0,
            height: 0.0,
            can_recognize: false,
            status_text: String::new(),
            is_warning: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct SquareReviewFlag {
    low_confidence: bool,
    repaired: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct NormalizedRect {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
}

impl NormalizedRect {
    fn from_points(ax: f32, ay: f32, bx: f32, by: f32) -> Self {
        let ax = ax.clamp(0.0, 1.0);
        let ay = ay.clamp(0.0, 1.0);
        let bx = bx.clamp(0.0, 1.0);
        let by = by.clamp(0.0, 1.0);
        Self {
            x0: ax.min(bx),
            y0: ay.min(by),
            x1: ax.max(bx),
            y1: ay.max(by),
        }
    }

    fn from_board_rect(rect: BoardRect, img_w: u32, img_h: u32) -> Option<Self> {
        if img_w == 0 || img_h == 0 {
            return None;
        }
        let wf = img_w as f32;
        let hf = img_h as f32;
        Some(Self::from_points(
            rect.x as f32 / wf,
            rect.y as f32 / hf,
            rect.right() as f32 / wf,
            rect.bottom() as f32 / hf,
        ))
    }

    fn to_board_rect(self, img_w: u32, img_h: u32) -> Option<BoardRect> {
        if img_w < MIN_CROP_SIDE_PX || img_h < MIN_CROP_SIDE_PX {
            return None;
        }
        let wf = img_w as f32;
        let hf = img_h as f32;
        let x0 = (self.x0 * wf).round().clamp(0.0, wf) as u32;
        let y0 = (self.y0 * hf).round().clamp(0.0, hf) as u32;
        let x1 = (self.x1 * wf).round().clamp(0.0, wf) as u32;
        let y1 = (self.y1 * hf).round().clamp(0.0, hf) as u32;
        let width = x1.saturating_sub(x0);
        let height = y1.saturating_sub(y0);
        if width < MIN_CROP_SIDE_PX || height < MIN_CROP_SIDE_PX {
            return None;
        }
        let rect = BoardRect {
            x: x0,
            y: y0,
            width,
            height,
        };
        rect.validate_in(img_w, img_h).ok().map(|()| rect)
    }

    fn width(self) -> f32 {
        (self.x1 - self.x0).max(0.0)
    }

    fn height(self) -> f32 {
        (self.y1 - self.y0).max(0.0)
    }

    fn contains(self, nx: f32, ny: f32) -> bool {
        nx >= self.x0 && nx <= self.x1 && ny >= self.y0 && ny <= self.y1
    }

    fn translated_clamped(self, dx: f32, dy: f32) -> Self {
        let w = self.width();
        let h = self.height();
        let x0 = (self.x0 + dx).clamp(0.0, (1.0 - w).max(0.0));
        let y0 = (self.y0 + dy).clamp(0.0, (1.0 - h).max(0.0));
        Self {
            x0,
            y0,
            x1: (x0 + w).min(1.0),
            y1: (y0 + h).min(1.0),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum CropDragMode {
    Draw {
        anchor_x: f32,
        anchor_y: f32,
    },
    Move {
        start_nx: f32,
        start_ny: f32,
        orig: NormalizedRect,
    },
}

#[derive(Debug, Clone, PartialEq)]
struct EditorVisionReview {
    source: VisionImageSource,
    source_image: Arc<RgbaImage>,
    board_rect: Option<BoardRect>,
    board_not_found: bool,
    orientation: Option<BoardOrientation>,
    orientation_ambiguous: bool,
    overall_confidence: Option<f32>,
    side_to_move: Option<SideToMoveInference>,
    square_flags: [SquareReviewFlag; 64],
}

impl EditorVisionReview {
    fn from_result(
        source: VisionImageSource,
        source_image: Arc<RgbaImage>,
        result: &RecognitionResult,
    ) -> Self {
        let square_flags = std::array::from_fn(|idx| {
            let sq_rec = &result.squares[idx];
            SquareReviewFlag {
                low_confidence: sq_rec.low_confidence,
                repaired: sq_rec.repaired,
            }
        });
        Self {
            source,
            source_image,
            board_rect: result.board_rect,
            board_not_found: false,
            orientation: Some(result.orientation.orientation),
            orientation_ambiguous: result.orientation.ambiguous,
            overall_confidence: Some(result.overall_confidence),
            side_to_move: Some(result.side_to_move),
            square_flags,
        }
    }

    fn from_board_not_found(source: VisionImageSource, source_image: Arc<RgbaImage>) -> Self {
        Self {
            source,
            source_image,
            board_rect: None,
            board_not_found: true,
            orientation: None,
            orientation_ambiguous: false,
            overall_confidence: None,
            side_to_move: None,
            square_flags: [SquareReviewFlag::default(); 64],
        }
    }

    fn rotate_flags_180(&mut self) {
        let prev = self.square_flags;
        for sq in Square::ALL {
            let rotated_sq = sq.flip_horizontal().flip_vertical();
            self.square_flags[rotated_sq as usize] = prev[sq as usize];
        }
    }

    fn clear_square(&mut self, sq: Square) {
        self.square_flags[sq as usize] = SquareReviewFlag::default();
    }

    fn counts(&self) -> (usize, usize) {
        let mut low_conf = 0usize;
        let mut repaired = 0usize;
        for flag in &self.square_flags {
            if flag.repaired {
                repaired += 1;
            } else if flag.low_confidence {
                low_conf += 1;
            }
        }
        (low_conf, repaired)
    }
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
    vision_review: Option<EditorVisionReview>,
    /// The position of a picture list that this one replaces when it is loaded.
    picture_entry: Option<PictureEntryId>,
    vision_busy: Option<String>,
    vision_image_generation: u64,
    crop_overlay_open: bool,
    crop_selection: Option<NormalizedRect>,
    crop_drag: Option<CropDragMode>,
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
            vision_review: None,
            picture_entry: None,
            vision_busy: None,
            vision_image_generation: 0,
            crop_overlay_open: false,
            crop_selection: None,
            crop_drag: None,
        };
        state.sync_fields_from_draft();
        state
    }

    /// Initialize an editor session pre-populated with `position` and `flipped` orientation.
    pub fn from_position(position: &PositionState, flipped: bool) -> Self {
        Self::from_draft(PositionDraft::from_position(position), flipped)
    }

    /// Initialize an editor session from a completed offline board-vision recognition result.
    pub fn from_recognition(
        source: VisionImageSource,
        source_image: Arc<RgbaImage>,
        result: &RecognitionResult,
    ) -> Self {
        let flipped = result.orientation.orientation == BoardOrientation::BlackBottom;
        let mut state = Self::from_draft(result.draft.clone(), flipped);
        state.apply_recognition(source, source_image, result);
        state
    }

    /// Initialize an editor session in interactive **Adjust Crop** mode after auto-localization
    /// could not detect an 8×8 chessboard (`BoardNotFound`).
    pub fn from_board_not_found(
        source: VisionImageSource,
        source_image: Arc<RgbaImage>,
        error: impl Into<String>,
    ) -> Self {
        let mut state = Self::from_draft(PositionDraft::empty(), false);
        state.apply_board_not_found(source, source_image, error);
        state
    }

    /// Load a completed offline board-vision recognition result into the current editor session.
    pub fn apply_recognition(
        &mut self,
        source: VisionImageSource,
        source_image: Arc<RgbaImage>,
        result: &RecognitionResult,
    ) {
        self.drag = None;
        self.crop_drag = None;
        self.crop_overlay_open = false;
        self.vision_busy = None;
        self.flipped = result.orientation.orientation == BoardOrientation::BlackBottom;
        self.draft = result.draft.clone();
        self.crop_selection = result.board_rect.and_then(|rect| {
            NormalizedRect::from_board_rect(rect, source_image.width(), source_image.height())
        });
        let summary = format_recognition_summary(&source, result);
        self.vision_review = Some(EditorVisionReview::from_result(
            source,
            source_image,
            result,
        ));
        self.vision_image_generation = self.vision_image_generation.wrapping_add(1).max(1);
        self.sync_fields_from_draft();
        self.notice = Some((summary, false));
    }

    /// Load a decoded image whose board could not be auto-localized and open **Adjust Crop** mode.
    pub fn apply_board_not_found(
        &mut self,
        source: VisionImageSource,
        source_image: Arc<RgbaImage>,
        error: impl Into<String>,
    ) {
        self.drag = None;
        self.crop_drag = None;
        self.vision_busy = None;
        self.picture_entry = None;
        self.flipped = false;
        self.draft.clear_board();
        self.vision_review = Some(EditorVisionReview::from_board_not_found(
            source,
            source_image,
        ));
        self.vision_image_generation = self.vision_image_generation.wrapping_add(1).max(1);
        self.crop_selection = None;
        self.crop_overlay_open = true;
        self.sync_fields_from_draft();
        self.notice = Some((error.into(), true));
    }

    /// Set which position of a picture list the loaded position replaces, if any.
    pub const fn set_picture_entry(&mut self, entry: Option<PictureEntryId>) {
        self.picture_entry = entry;
    }

    /// The position of a picture list that the loaded position replaces.
    pub const fn picture_entry(&self) -> Option<PictureEntryId> {
        self.picture_entry
    }

    /// Update or clear the non-blocking recognition-in-progress indicator inside the editor.
    pub fn set_vision_busy(&mut self, message: Option<String>) {
        self.vision_busy = message;
    }

    /// True if a vision recognition request is currently running for the editor.
    pub const fn is_vision_busy(&self) -> bool {
        self.vision_busy.is_some()
    }

    /// True if the interactive **Adjust Crop** overlay is currently active.
    pub const fn is_crop_overlay_open(&self) -> bool {
        self.crop_overlay_open && self.vision_review.is_some()
    }

    /// Monotonic generation incremented whenever the attached source image or detected crop changes.
    pub const fn vision_image_generation(&self) -> u64 {
        self.vision_image_generation
    }

    /// Attached source image and detected/active crop rectangle for thumbnail & crop preview rendering.
    pub fn vision_source_image(&self) -> Option<(&Arc<RgbaImage>, Option<BoardRect>)> {
        self.vision_review
            .as_ref()
            .map(|review| (&review.source_image, review.board_rect))
    }

    fn clear_vision_review(&mut self) {
        if self.vision_review.take().is_some() {
            self.vision_image_generation = self.vision_image_generation.wrapping_add(1).max(1);
        }
        self.crop_overlay_open = false;
        self.crop_selection = None;
        self.crop_drag = None;
    }

    fn clear_square_review_flag(&mut self, square: Square) {
        if let Some(review) = self.vision_review.as_mut() {
            review.clear_square(square);
        }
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
        self.clear_vision_review();
        self.draft = PositionDraft::from_position(position);
        self.sync_fields_from_draft();
    }

    /// Reset the draft to the standard starting position (`Start Position` button).
    pub fn reset_startpos(&mut self) {
        self.drag = None;
        self.clear_vision_review();
        self.draft.reset_to_startpos();
        self.sync_fields_from_draft();
    }

    /// Clear all pieces from the editor board (`Clear` button).
    pub fn clear_board(&mut self) {
        self.drag = None;
        self.clear_vision_review();
        self.draft.clear_board();
        self.sync_fields_from_draft();
    }

    /// Flip the editor board orientation (`F` or `Flip` button), cancelling any drag.
    pub fn flip(&mut self) {
        self.drag = None;
        self.flipped = !self.flipped;
    }

    /// Invert chess coordinates 180 degrees (`a1 <-> h8`, preserving piece colors).
    ///
    /// Distinct from visual board flipping (`F`): this mutates the underlying square coordinates
    /// and FEN. When reviewing a recognized image, square review flags rotate alongside the pieces
    /// and the visual orientation updates to keep the editor board aligned with the detected-board
    /// thumbnail and preserve the corrected perspective on load.
    pub fn rotate_180(&mut self) {
        self.drag = None;
        self.draft.rotate_180();
        let notice_msg = if let Some(review) = self.vision_review.as_mut() {
            review.rotate_flags_180();
            let next_orientation = match review.orientation {
                Some(orientation) => orientation.flipped(),
                None if self.flipped => BoardOrientation::WhiteBottom,
                None => BoardOrientation::BlackBottom,
            };
            review.orientation = Some(next_orientation);
            review.orientation_ambiguous = false;
            if let Some(SideToMoveInference::AssumedFromBottom(color)) = review.side_to_move {
                // The other side is at the bottom now.
                self.draft.set_turn(!color);
                review.side_to_move = Some(SideToMoveInference::AssumedFromBottom(!color));
            }
            self.flipped = next_orientation == BoardOrientation::BlackBottom;
            match next_orientation {
                BoardOrientation::WhiteBottom => "Rotated 180° — White at bottom".to_owned(),
                BoardOrientation::BlackBottom => "Rotated 180° — Black at bottom".to_owned(),
            }
        } else {
            "Rotated position 180°".to_owned()
        };
        self.sync_fields_from_draft();
        self.notice = Some((notice_msg, false));
    }

    /// Open the interactive **Adjust Crop** overlay for the attached vision image.
    ///
    /// Returns `true` if the overlay opened (requires an attached vision image).
    pub fn open_crop_overlay(&mut self) -> bool {
        let Some(review) = &self.vision_review else {
            return false;
        };
        self.drag = None;
        self.crop_drag = None;
        self.crop_selection = review.board_rect.and_then(|rect| {
            NormalizedRect::from_board_rect(
                rect,
                review.source_image.width(),
                review.source_image.height(),
            )
        });
        self.crop_overlay_open = true;
        true
    }

    /// Close the interactive **Adjust Crop** overlay without submitting a new recognition request.
    pub fn close_crop_overlay(&mut self) {
        self.crop_drag = None;
        self.crop_overlay_open = false;
    }

    /// Handle left-button press inside the **Adjust Crop** image stage (normalized `0.0..=1.0`).
    pub fn crop_pointer_down(&mut self, nx: f32, ny: f32) -> bool {
        if !self.is_crop_overlay_open() {
            return false;
        }
        let nx = nx.clamp(0.0, 1.0);
        let ny = ny.clamp(0.0, 1.0);

        if let Some(sel) = self.crop_selection {
            // 1. Check the four corners for resize drag (anchor at the opposite corner).
            let corners = [
                (sel.x0, sel.y0, sel.x1, sel.y1),
                (sel.x1, sel.y0, sel.x0, sel.y1),
                (sel.x0, sel.y1, sel.x1, sel.y0),
                (sel.x1, sel.y1, sel.x0, sel.y0),
            ];
            let r2 = CROP_CORNER_HIT_RADIUS_NORM * CROP_CORNER_HIT_RADIUS_NORM;
            for (cx, cy, ax, ay) in corners {
                let dx = nx - cx;
                let dy = ny - cy;
                if dx * dx + dy * dy <= r2 {
                    self.crop_drag = Some(CropDragMode::Draw {
                        anchor_x: ax,
                        anchor_y: ay,
                    });
                    self.crop_selection = Some(NormalizedRect::from_points(ax, ay, nx, ny));
                    return true;
                }
            }

            // 2. Press inside existing box moves it without resizing.
            if sel.contains(nx, ny) {
                self.crop_drag = Some(CropDragMode::Move {
                    start_nx: nx,
                    start_ny: ny,
                    orig: sel,
                });
                return true;
            }
        }

        // 3. Otherwise start drawing a brand-new crop box from `(nx, ny)`.
        self.crop_drag = Some(CropDragMode::Draw {
            anchor_x: nx,
            anchor_y: ny,
        });
        self.crop_selection = Some(NormalizedRect::from_points(nx, ny, nx, ny));
        true
    }

    /// Handle pointer movement during an active **Adjust Crop** drag (normalized `0.0..=1.0`).
    pub fn crop_pointer_move(&mut self, nx: f32, ny: f32) -> bool {
        let Some(mode) = self.crop_drag else {
            return false;
        };
        let nx = nx.clamp(0.0, 1.0);
        let ny = ny.clamp(0.0, 1.0);
        let next = match mode {
            CropDragMode::Draw { anchor_x, anchor_y } => {
                NormalizedRect::from_points(anchor_x, anchor_y, nx, ny)
            }
            CropDragMode::Move {
                start_nx,
                start_ny,
                orig,
            } => orig.translated_clamped(nx - start_nx, ny - start_ny),
        };
        if self.crop_selection != Some(next) {
            self.crop_selection = Some(next);
            true
        } else {
            false
        }
    }

    /// Handle left-button release inside the **Adjust Crop** image stage (normalized `0.0..=1.0`).
    pub fn crop_pointer_up(&mut self, nx: f32, ny: f32) -> bool {
        let Some(mode) = self.crop_drag.take() else {
            return false;
        };
        let nx = nx.clamp(0.0, 1.0);
        let ny = ny.clamp(0.0, 1.0);
        let final_rect = match mode {
            CropDragMode::Draw { anchor_x, anchor_y } => {
                NormalizedRect::from_points(anchor_x, anchor_y, nx, ny)
            }
            CropDragMode::Move {
                start_nx,
                start_ny,
                orig,
            } => orig.translated_clamped(nx - start_nx, ny - start_ny),
        };

        // Ignore zero-area click drafts so a stray click doesn't leave an invisible hairline box.
        if final_rect.width() < 0.002 && final_rect.height() < 0.002 {
            self.crop_selection = None;
        } else {
            self.crop_selection = Some(final_rect);
        }
        true
    }

    /// Cancel an active **Adjust Crop** pointer drag.
    pub fn crop_pointer_cancel(&mut self) -> bool {
        self.crop_drag.take().is_some()
    }

    /// Convert the current normalized crop selection into a validated source-image pixel [`BoardRect`].
    pub fn crop_board_rect(&self) -> Option<BoardRect> {
        let review = self.vision_review.as_ref()?;
        let sel = self.crop_selection?;
        sel.to_board_rect(review.source_image.width(), review.source_image.height())
    }

    /// Build a [`VisionRequest::RecognizeCrop`] for the current **Adjust Crop** selection.
    pub fn build_crop_request(&self) -> Option<VisionRequest> {
        let review = self.vision_review.as_ref()?;
        let rect = self.crop_board_rect()?;
        Some(VisionRequest::RecognizeCrop {
            source: review.source.clone(),
            image: Arc::clone(&review.source_image),
            rect,
            options: PostprocessOptions::default(),
        })
    }

    /// Switch the side to move (`White` / `Black`), updating EP candidates and live FEN.
    pub fn set_turn(&mut self, turn: Color) {
        self.draft.set_turn(turn);
        if let Some(review) = self.vision_review.as_mut() {
            review.side_to_move = None;
        }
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
        self.clear_vision_review();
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
                    self.clear_vision_review();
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
                self.clear_vision_review();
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
                self.clear_vision_review();
                self.picture_entry = None;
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

    /// Add a remark to the notice on display.
    pub fn extend_notice(&mut self, remark: &str) {
        if let Some((message, _)) = &mut self.notice {
            message.push_str(" — ");
            message.push_str(remark);
        }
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
                    self.clear_square_review_flag(square);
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
        let target_sq = normalized_to_square(nx, ny, self.flipped);
        let removed = target_sq
            .and_then(|sq| self.draft.remove_piece(sq))
            .is_some();
        if let Some(sq) = target_sq
            && removed
        {
            self.clear_square_review_flag(sq);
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
                    self.clear_square_review_flag(to);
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
                    Some(to) if to != from => {
                        let moved = self.draft.move_piece(from, to);
                        if moved {
                            self.clear_square_review_flag(from);
                            self.clear_square_review_flag(to);
                        }
                        moved
                    }
                    Some(_) => false,
                    None => {
                        // Dragged off the board -> delete the piece.
                        let removed = self.draft.remove_piece(from).is_some();
                        if removed {
                            self.clear_square_review_flag(from);
                        }
                        removed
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
                    self.clear_square_review_flag(to);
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
                self.clear_square_review_flag(square);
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

                let flag = self
                    .vision_review
                    .as_ref()
                    .map(|r| r.square_flags[square as usize])
                    .unwrap_or_default();

                out.push(EditorSquareView {
                    square,
                    col,
                    row,
                    is_light,
                    is_drag_target,
                    is_low_confidence: flag.low_confidence && !flag.repaired,
                    is_repaired: flag.repaired,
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

    /// Project the offline image-recognition review card shown in the Board Editor sidebar.
    pub fn project_vision_review(&self) -> EditorVisionReviewView {
        let busy = self.vision_busy.is_some();
        let busy_message = self.vision_busy.clone().unwrap_or_default();

        let Some(review) = &self.vision_review else {
            return EditorVisionReviewView {
                busy,
                busy_message,
                ..EditorVisionReviewView::default()
            };
        };

        let source_label = review.source.display_label();
        let orientation_label = match review.orientation {
            Some(BoardOrientation::WhiteBottom) => "White at bottom".to_owned(),
            Some(BoardOrientation::BlackBottom) => "Black at bottom".to_owned(),
            None => "Board not detected".to_owned(),
        };

        let (low_confidence_count, repaired_count) = review.counts();
        let summary_line = if review.board_not_found {
            "Auto-detection missed — drag a crop box".to_owned()
        } else if let Some(conf) = review.overall_confidence {
            let pct = (conf * 100.0).round().clamp(0.0, 100.0) as u32;
            if review.orientation_ambiguous {
                format!("{pct}% confidence · verify orientation")
            } else {
                format!("{pct}% confidence")
            }
        } else {
            "Recognized position".to_owned()
        };

        let mut detail_parts = Vec::new();
        if low_confidence_count > 0 {
            detail_parts.push(format!("{low_confidence_count} low-conf"));
        }
        if repaired_count > 0 {
            detail_parts.push(format!("{repaired_count} repaired"));
        }
        let turn_source = match review.side_to_move {
            Some(SideToMoveInference::DeducedFromCheck(Color::White)) => "White is in check",
            Some(SideToMoveInference::DeducedFromCheck(Color::Black)) => "Black is in check",
            Some(SideToMoveInference::DeducedFromLastMove(_)) => {
                "From the last move, marked in the picture"
            }
            Some(SideToMoveInference::AssumedFromBottom(_)) => {
                "Only assumed: the side at the bottom"
            }
            Some(SideToMoveInference::BothKingsInCheck) => {
                detail_parts.push("Both kings in check".to_owned());
                ""
            }
            None => "",
        }
        .to_owned();
        let detail_line = if detail_parts.is_empty() && !review.board_not_found {
            "All squares high confidence".to_owned()
        } else {
            detail_parts.join(" · ")
        };

        EditorVisionReviewView {
            active: true,
            source_label,
            board_not_found: review.board_not_found,
            orientation_label,
            orientation_ambiguous: review.orientation_ambiguous,
            summary_line,
            detail_line,
            turn_source,
            low_confidence_count,
            repaired_count,
            can_rotate: !review.board_not_found && !busy,
            can_adjust_crop: !busy,
            busy,
            busy_message,
        }
    }

    /// Project the interactive **Adjust Crop** overlay state.
    pub fn project_crop_overlay(&self) -> EditorCropOverlayView {
        let Some(review) = &self.vision_review else {
            return EditorCropOverlayView::default();
        };
        let img_w = review.source_image.width();
        let img_h = review.source_image.height();
        let (has_selection, x, y, width, height) = match self.crop_selection {
            Some(sel) => (true, sel.x0, sel.y0, sel.width(), sel.height()),
            None => (false, 0.0, 0.0, 0.0, 0.0),
        };

        let pixel_rect = self.crop_board_rect();
        let (can_recognize, status_text, is_warning) = if let Some(rect) = pixel_rect {
            let ratio = rect.aspect_ratio();
            if !(0.75..=1.35).contains(&ratio) {
                (
                    !self.is_vision_busy(),
                    format!(
                        "Selection: {} × {} px (aspect {:.2} — chessboards are nearly square)",
                        rect.width, rect.height, ratio
                    ),
                    true,
                )
            } else {
                (
                    !self.is_vision_busy(),
                    format!(
                        "Selection: {} × {} px — align the 8×8 grid with the board squares",
                        rect.width, rect.height
                    ),
                    false,
                )
            }
        } else if has_selection {
            (
                false,
                format!(
                    "Selection too small — drag at least {MIN_CROP_SIDE_PX}×{MIN_CROP_SIDE_PX} px around the board"
                ),
                true,
            )
        } else {
            (
                false,
                "Drag a rectangle around the 8×8 chessboard (exclude outer borders)".to_owned(),
                false,
            )
        };

        EditorCropOverlayView {
            active: self.crop_overlay_open,
            source_label: review.source.display_label(),
            image_width: img_w,
            image_height: img_h,
            has_selection,
            x,
            y,
            width,
            height,
            can_recognize,
            status_text,
            is_warning,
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

    fn make_sample_recognition(
        fen: &str,
        orientation: BoardOrientation,
        ambiguous: bool,
        low_conf_squares: &[Square],
        repaired_squares: &[Square],
        side_to_move: SideToMoveInference,
        board_rect: Option<BoardRect>,
    ) -> RecognitionResult {
        use luft_vision::{OrientationEstimate, PieceClass, RepairReason, SquareRecognition};

        let draft = PositionDraft::from_fen_smart(fen, CastlingMode::Standard).expect("sample fen");
        let squares = Box::new(std::array::from_fn(|i| {
            let sq = Square::ALL[i];
            let cls = PieceClass::from_piece(draft.piece_at(sq));
            let is_repaired = repaired_squares.contains(&sq);
            let is_low = low_conf_squares.contains(&sq);
            SquareRecognition {
                square: sq,
                raw_class: cls,
                raw_confidence: if is_low { 0.62 } else { 0.98 },
                final_class: cls,
                confidence: if is_low { 0.62 } else { 0.98 },
                margin: if is_low { 0.2 } else { 0.95 },
                repaired: is_repaired,
                repair_reason: is_repaired.then_some(RepairReason::MissingKingAdded),
                low_confidence: is_low,
            }
        }));
        RecognitionResult {
            draft,
            orientation: OrientationEstimate {
                orientation,
                white_bottom_score: 2.0,
                black_bottom_score: 1.5,
                confidence: 0.72,
                ambiguous,
            },
            side_to_move,
            light_on_right: true,
            squares,
            overall_confidence: 0.91,
            localization: None,
            board_rect,
        }
    }

    #[test]
    fn vision_review_highlights_rotate_180_and_clears_flags_on_manual_edit() {
        let image = Arc::new(
            RgbaImage::from_rgba(320, 320, vec![180u8; 320 * 320 * 4]).expect("320x320 image"),
        );
        let fen = "4k3/8/8/8/3Q4/8/8/4K3 b - - 0 1";
        let result = make_sample_recognition(
            fen,
            BoardOrientation::WhiteBottom,
            true,
            &[Square::D4],
            &[Square::E8],
            SideToMoveInference::DeducedFromCheck(Color::Black),
            Some(BoardRect {
                x: 20,
                y: 20,
                width: 280,
                height: 280,
            }),
        );

        let mut editor =
            BoardEditorState::from_recognition(VisionImageSource::Clipboard, image, &result);
        assert!(editor.vision_review.is_some());
        assert!(!editor.flipped());
        assert!(!editor.is_crop_overlay_open());

        let review = editor.project_vision_review();
        assert!(review.active);
        assert_eq!(review.source_label, "clipboard image");
        assert_eq!(review.orientation_label, "White at bottom");
        assert!(review.orientation_ambiguous);
        assert_eq!(review.low_confidence_count, 1);
        assert_eq!(review.repaired_count, 1);
        assert_eq!(review.turn_source, "Black is in check");
        assert!(review.can_rotate);
        assert!(review.can_adjust_crop);

        let squares = editor.project_squares(BoardCoordinates::Inside);
        let d4 = squares.iter().find(|s| s.square == Square::D4).expect("d4");
        let e8 = squares.iter().find(|s| s.square == Square::E8).expect("e8");
        assert!(d4.is_low_confidence && !d4.is_repaired);
        assert!(e8.is_repaired);

        // Visual flip (`F`) does NOT mutate FEN or square review coordinates.
        editor.flip();
        assert!(editor.flipped());
        assert_eq!(editor.draft().to_fen(), fen);
        editor.flip();
        assert!(!editor.flipped());

        // Rotate 180° mutates coordinates (`d4 -> e5`, `e8 -> d1`, `e1 -> d8`), rotates flags,
        // clears ambiguity, and aligns `flipped` to `BlackBottom`.
        editor.rotate_180();
        assert!(editor.flipped());
        assert_eq!(editor.draft().to_fen(), "3K4/8/8/4Q3/8/8/8/3k4 b - - 0 1");
        let review_after = editor.project_vision_review();
        assert_eq!(review_after.orientation_label, "Black at bottom");
        assert!(!review_after.orientation_ambiguous);
        assert_eq!(review_after.low_confidence_count, 1);
        assert_eq!(review_after.repaired_count, 1);

        let squares_after = editor.project_squares(BoardCoordinates::Inside);
        assert!(
            squares_after
                .iter()
                .find(|s| s.square == Square::E5)
                .expect("e5")
                .is_low_confidence
        );
        assert!(
            squares_after
                .iter()
                .find(|s| s.square == Square::D1)
                .expect("d1")
                .is_repaired
        );

        // Manually editing `e5` clears its low-confidence flag while keeping `d1`'s repaired flag.
        let (e5x, e5y) = square_center(Square::E5, editor.flipped());
        let right = editor.board_right_down(e5x, e5y);
        assert!(right.board_changed);
        let review_edited = editor.project_vision_review();
        assert_eq!(review_edited.low_confidence_count, 0);
        assert_eq!(review_edited.repaired_count, 1);

        // Standalone Rotate 180° (without vision review) keeps `flipped` unchanged.
        let mut manual = BoardEditorState::from_draft(
            PositionDraft::from_fen_smart(fen, CastlingMode::Standard).expect("fen"),
            false,
        );
        manual.rotate_180();
        assert!(!manual.flipped());
        assert_eq!(manual.draft().to_fen(), "3K4/8/8/4Q3/8/8/8/3k4 b - - 0 1");
    }

    #[test]
    fn vision_review_says_where_the_side_to_move_comes_from() {
        let image = Arc::new(RgbaImage::from_rgba(64, 64, vec![180; 64 * 64 * 4]).expect("image"));
        let editor_for = |side_to_move, turn: char| {
            let result = make_sample_recognition(
                &format!("4k3/8/8/8/3P4/8/8/4K3 {turn} - - 0 1"),
                BoardOrientation::WhiteBottom,
                false,
                &[],
                &[],
                side_to_move,
                None,
            );
            BoardEditorState::from_recognition(
                VisionImageSource::Clipboard,
                Arc::clone(&image),
                &result,
            )
        };

        // Read from the picture: turning the board does not change it.
        let mut marked = editor_for(SideToMoveInference::DeducedFromLastMove(Color::Black), 'b');
        assert!(
            marked
                .project_vision_review()
                .turn_source
                .contains("last move")
        );
        marked.rotate_180();
        assert_eq!(marked.draft().turn(), Color::Black);
        assert!(
            marked
                .project_vision_review()
                .turn_source
                .contains("last move")
        );

        // Assumed: it stays the side at the bottom.
        let mut assumed = editor_for(SideToMoveInference::AssumedFromBottom(Color::White), 'w');
        assert!(
            assumed
                .project_vision_review()
                .turn_source
                .contains("assumed")
        );
        assumed.rotate_180();
        assert_eq!(assumed.draft().turn(), Color::Black);
        assert!(assumed.fen_text.contains(" b "));
        assert!(
            assumed
                .project_vision_review()
                .turn_source
                .contains("assumed")
        );
        assumed.rotate_180();
        assert_eq!(assumed.draft().turn(), Color::White);

        // Chosen by the user: no note, and turning the board keeps it.
        assumed.set_turn(Color::Black);
        assert_eq!(assumed.project_vision_review().turn_source, "");
        assumed.rotate_180();
        assert_eq!(assumed.draft().turn(), Color::Black);
    }

    #[test]
    fn board_not_found_and_adjust_crop_pointer_interactions() {
        let image = Arc::new(
            RgbaImage::from_rgba(400, 300, vec![120u8; 400 * 300 * 4]).expect("400x300 image"),
        );
        let mut editor = BoardEditorState::from_board_not_found(
            VisionImageSource::File(std::path::PathBuf::from("/tmp/screen.png")),
            Arc::clone(&image),
            "No chessboard detected in screen.png",
        );

        assert!(editor.is_crop_overlay_open());
        let review = editor.project_vision_review();
        assert!(review.active);
        assert!(review.board_not_found);
        assert!(!review.can_rotate);
        assert!(review.can_adjust_crop);

        let initial_crop = editor.project_crop_overlay();
        assert!(initial_crop.active);
        assert!(!initial_crop.has_selection);
        assert!(!initial_crop.can_recognize);

        // Tiny accidental drag (< 16px) is rejected with a warning.
        assert!(editor.crop_pointer_down(0.10, 0.10));
        assert!(editor.crop_pointer_move(0.11, 0.11));
        assert!(editor.crop_pointer_up(0.11, 0.11));
        let tiny = editor.project_crop_overlay();
        assert!(tiny.has_selection);
        assert!(!tiny.can_recognize);
        assert!(tiny.is_warning);

        // Drag a valid crop box `(0.2, 0.1) -> (0.7, 0.8)` -> pixel rect (80, 30, 200, 210).
        assert!(editor.crop_pointer_down(0.20, 0.10));
        assert!(editor.crop_pointer_move(0.70, 0.80));
        assert!(editor.crop_pointer_up(0.70, 0.80));
        let rect = editor.crop_board_rect().expect("valid crop rect");
        assert_eq!(
            rect,
            BoardRect {
                x: 80,
                y: 30,
                width: 200,
                height: 210,
            }
        );
        let valid_crop = editor.project_crop_overlay();
        assert!(valid_crop.can_recognize);
        assert!(!valid_crop.is_warning);

        // Dragging inside the selection translates the box while keeping size.
        assert!(editor.crop_pointer_down(0.45, 0.45));
        assert!(editor.crop_pointer_move(0.55, 0.50));
        assert!(editor.crop_pointer_up(0.55, 0.50));
        let moved = editor.crop_board_rect().expect("moved crop rect");
        assert_eq!(moved.width, 200);
        assert_eq!(moved.height, 210);
        assert_eq!(moved.x, 120);
        assert_eq!(moved.y, 45);

        // Dragging the bottom-right corner resizes while keeping top-left anchored.
        let br_x = (moved.right() as f32) / 400.0;
        let br_y = (moved.bottom() as f32) / 300.0;
        assert!(editor.crop_pointer_down(br_x, br_y));
        assert!(editor.crop_pointer_move(0.90, 0.90));
        assert!(editor.crop_pointer_up(0.90, 0.90));
        let resized = editor.crop_board_rect().expect("resized crop rect");
        assert_eq!(resized.x, 120);
        assert_eq!(resized.y, 45);
        assert_eq!(resized.right(), 360);
        assert_eq!(resized.bottom(), 270);

        // `build_crop_request` produces a `VisionRequest::RecognizeCrop` with the exact rect.
        assert_eq!(
            editor.build_crop_request(),
            Some(VisionRequest::RecognizeCrop {
                source: VisionImageSource::File(std::path::PathBuf::from("/tmp/screen.png")),
                image,
                rect: resized,
                options: PostprocessOptions::default(),
            })
        );

        editor.close_crop_overlay();
        assert!(!editor.is_crop_overlay_open());
        assert!(editor.open_crop_overlay());
        assert!(editor.is_crop_overlay_open());
    }
}

//! Stage 3: Chess priors, orientation inference, constrained legality repair,
//! side to move from a check or the marked last move, and castling candidate pruning.
//!
//! Turns a Stage 2 [`BoardClassification`] (`64 × 13` softmax probabilities in image
//! row-major order) into a [`RecognitionResult`] containing a ready-to-edit
//! [`PositionDraft`], orientation diagnostics, and per-square confidence/repair flags.

use luft_core::{Color, File, PositionDraft, Rank, Square};

use crate::VisionError;
use crate::classify::{BoardClassification, PieceClass, PieceClassifier, SquarePredictions};
use crate::cnn::NUM_PIECE_CLASSES;
use crate::image_buf::{BoardRect, RgbaImage};
use crate::last_move::{last_mover, marked_squares};
use crate::localize::{LocalizationResult, localize_board, localize_boards};
use crate::tiles::{RgbTile, extract_64_tiles};
use crate::visible::look_at_ground;

/// Default per-square confidence threshold below which a square is flagged `low_confidence`.
///
/// The network never gives more than about 0.977. Swapped kings and queens of unknown piece sets
/// reach 0.94, so this is as low as possible without such boards being rated as sure.
pub const DEFAULT_LOW_CONFIDENCE_THRESHOLD: f32 = 0.95;

/// Minimum probability clamp before taking logarithms during constrained repair.
const LOG_PROB_EPS: f32 = 1e-7;

/// Minimum orientation score margin `|white - black|` for confident orientation when pawns exist.
const ORIENTATION_AMBIGUOUS_MARGIN: f32 = 2.5;

/// Stricter orientation score margin when the board appears to be a pawnless endgame.
const PAWNLESS_AMBIGUOUS_MARGIN: f32 = 4.5;

/// Near-tie margin below which we default to `WhiteBottom`.
const ORIENTATION_TIE_EPS: f32 = 0.25;

/// Detected or chosen perspective of the 2D chessboard image.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BoardOrientation {
    /// White pieces at the bottom (`a8` at top-left, `h1` at bottom-right).
    WhiteBottom,
    /// Black pieces at the bottom (`h1` at top-left, `a8` at bottom-right).
    BlackBottom,
}

impl BoardOrientation {
    /// Return the opposite 180-degree board perspective.
    #[must_use]
    pub const fn flipped(self) -> Self {
        match self {
            Self::WhiteBottom => Self::BlackBottom,
            Self::BlackBottom => Self::WhiteBottom,
        }
    }

    /// Map an image grid coordinate `(row, col)` (each in `0..8`, `row 0` = top, `col 0` = left)
    /// to its chess [`Square`] under this orientation.
    #[must_use]
    pub const fn square_for_grid(self, row: usize, col: usize) -> Option<Square> {
        if row >= 8 || col >= 8 {
            return None;
        }
        let (file_idx, rank_idx) = match self {
            Self::WhiteBottom => (col, 7 - row),
            Self::BlackBottom => (7 - col, row),
        };
        let file = File::ALL[file_idx];
        let rank = Rank::ALL[rank_idx];
        Some(Square::from_coords(file, rank))
    }
}

/// Orientation scoring diagnostics for White-bottom vs Black-bottom perspective inference.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OrientationEstimate {
    /// Selected board perspective.
    pub orientation: BoardOrientation,
    /// Chess-prior plausibility score assuming White is at the bottom.
    pub white_bottom_score: f32,
    /// Chess-prior plausibility score assuming Black is at the bottom.
    pub black_bottom_score: f32,
    /// Calibrated confidence in `[0.0, 1.0]` (`0.5` = complete tie, approaching `1.0` when clear).
    pub confidence: f32,
    /// True when chess priors cannot confidently distinguish White-bottom from Black-bottom
    /// (for example, sparse pawnless endgames or symmetrical central positions).
    pub ambiguous: bool,
}

/// Where the side to move comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SideToMoveInference {
    /// Exactly one king is in check, so that side must be to move.
    DeducedFromCheck(Color),
    /// The squares of the last move are marked, so the other side is to move.
    DeducedFromLastMove(Color),
    /// The picture does not tell; assumed to be the side at the bottom, as in puzzles.
    AssumedFromBottom(Color),
    /// Both kings are simultaneously in check (illegal configuration; defaulted to White).
    BothKingsInCheck,
}

/// Reason why Stage 3 constrained legality repair overrode a square's raw CNN prediction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RepairReason {
    /// A pawn predicted on rank 1 or rank 8 was replaced with the best legal class.
    BackrankPawn,
    /// A missing king was placed here by global maximum-likelihood king assignment.
    MissingKingAdded,
    /// A duplicate or adjacent king was demoted to its best legal non-king class.
    ExtraKingRemoved,
    /// More than 8 pawns of one color were predicted; lowest-margin excess pawn was demoted.
    ExcessPawnRemoved,
}

/// Per-square Stage 3 recognition result, including raw vs repaired classes and review flags.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SquareRecognition {
    /// Chess square after applying the chosen [`BoardOrientation`].
    pub square: Square,
    /// Raw argmax class predicted by the Stage 2 CNN.
    pub raw_class: PieceClass,
    /// Softmax probability of `raw_class`.
    pub raw_confidence: f32,
    /// Final class after Stage 3 constrained legality repair.
    pub final_class: PieceClass,
    /// Softmax probability that the CNN assigned to `final_class`.
    pub confidence: f32,
    /// Top-1 minus top-2 probability margin on this square (measures raw classifier certainty).
    pub margin: f32,
    /// True if constrained legality repair changed this square from `raw_class` to `final_class`.
    pub repaired: bool,
    /// Specific reason why the square was repaired, if `repaired` is true.
    pub repair_reason: Option<RepairReason>,
    /// True if `confidence < low_confidence_threshold`, or if something covers the square.
    pub low_confidence: bool,
}

impl SquareRecognition {
    /// True if this square should be highlighted for user review in the Board Editor.
    #[must_use]
    pub const fn needs_review(&self) -> bool {
        self.low_confidence || self.repaired
    }
}

/// Configurable knobs for Stage 3 post-processing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PostprocessOptions {
    /// Optional forced board orientation (overrides automatic orientation inference).
    pub orientation_override: Option<BoardOrientation>,
    /// Per-square probability threshold below which `low_confidence` is set.
    pub low_confidence_threshold: f32,
}

impl Default for PostprocessOptions {
    fn default() -> Self {
        Self {
            orientation_override: None,
            low_confidence_threshold: DEFAULT_LOW_CONFIDENCE_THRESHOLD,
        }
    }
}

/// Complete output of Stage 3 post-processing (and full Stages 1–3 image recognition).
#[derive(Debug, Clone, PartialEq)]
pub struct RecognitionResult {
    /// Recognized position draft (Standard castling mode, auto-pruned castling rights,
    /// side to move as in `side_to_move`, ready for live editing in `BoardEditorWindow`).
    pub draft: PositionDraft,
    /// Inferred (or overridden) board perspective and ambiguity metadata.
    pub orientation: OrientationEstimate,
    /// Where the side to move comes from.
    pub side_to_move: SideToMoveInference,
    /// The square at the bottom right is a light one. If not, the board was cut out in the wrong
    /// place, mostly one square off.
    pub light_on_right: bool,
    /// Per-square predictions, confidences, and repair flags indexed by `sq as usize`.
    pub squares: Box<[SquareRecognition; 64]>,
    /// Aggregate recognition confidence in `[0.0, 1.0]`.
    pub overall_confidence: f32,
    /// Stage 1 auto-localization diagnostics when run via [`recognize_image`].
    pub localization: Option<LocalizationResult>,
    /// Board crop rectangle in source image pixel coordinates when run on an image.
    pub board_rect: Option<BoardRect>,
}

impl RecognitionResult {
    /// All squares that need user review (`low_confidence || repaired`), sorted in `Square::ALL` order.
    #[must_use]
    pub fn flagged_squares(&self) -> Vec<Square> {
        self.squares
            .iter()
            .filter(|sq| sq.needs_review())
            .map(|sq| sq.square)
            .collect()
    }

    /// True if `self.draft` passes full chess legality validation.
    #[must_use]
    pub fn is_legal(&self) -> bool {
        self.draft.validate().is_ok()
    }

    /// True when the recognized position is legal, has zero low-confidence, covered, or
    /// legality-repaired squares, and has unambiguous board orientation and a light square on the
    /// right.
    ///
    /// Used by **Fast image paste** to decide whether a pasted screenshot can be loaded straight
    /// onto the main board or should fall back to the Board Editor for manual review.
    #[must_use]
    pub fn is_high_confidence(&self) -> bool {
        self.is_legal()
            && self.flagged_squares().is_empty()
            && !self.orientation.ambiguous
            && self.light_on_right
            && self.side_to_move != SideToMoveInference::BothKingsInCheck
    }
}

/// Run Stage 3 post-processing with explicit [`PostprocessOptions`].
#[must_use]
pub fn postprocess_classification_with_options(
    classification: &BoardClassification,
    options: PostprocessOptions,
) -> RecognitionResult {
    let orientation = estimate_orientation(classification, options.orientation_override);

    // Re-index image-space `(row, col)` predictions into chess `Square` order.
    let mut by_square = [SquarePredictions {
        probs: [0.0; NUM_PIECE_CLASSES],
    }; 64];
    for row in 0..8_usize {
        for col in 0..8_usize {
            if let Some(sq) = orientation.orientation.square_for_grid(row, col) {
                by_square[sq as usize] = classification.squares[row * 8 + col];
            }
        }
    }

    // Constrained maximum-likelihood repair:
    // 1. No pawns on rank 1 or rank 8.
    // 2. Exact 1 White King and 1 Black King on distinct, non-adjacent squares.
    // 3. At most 8 pawns per color.
    let (final_classes, repair_reasons, white_king_sq, black_king_sq) =
        repair_board_constrained(&by_square);

    // Build PositionDraft (Standard mode, auto-pruned castling, check-deduced turn).
    let mut draft = PositionDraft::empty();
    for sq in Square::ALL {
        if let Some(piece) = final_classes[sq as usize].to_piece() {
            draft.place_piece(sq, piece);
        }
    }

    let side_to_move = deduce_side_to_move(
        &mut draft,
        white_king_sq,
        black_king_sq,
        orientation.orientation,
    );
    draft.enable_available_castling();

    // Assemble per-square recognition metadata.
    let threshold = options.low_confidence_threshold.clamp(0.0, 1.0);
    let mut squares = Box::new(
        [SquareRecognition {
            square: Square::A1,
            raw_class: PieceClass::Empty,
            raw_confidence: 0.0,
            final_class: PieceClass::Empty,
            confidence: 0.0,
            margin: 0.0,
            repaired: false,
            repair_reason: None,
            low_confidence: false,
        }; 64],
    );

    let mut conf_sum = 0.0_f32;
    let mut conf_min = 1.0_f32;

    for sq in Square::ALL {
        let idx = sq as usize;
        let pred = &by_square[idx];
        let raw_class = pred.top_class();
        let raw_confidence = pred.prob(raw_class).clamp(0.0, 1.0);
        let (_, second_prob) = pred.second_best();
        let margin = (raw_confidence - second_prob.clamp(0.0, 1.0)).max(0.0);

        let final_class = final_classes[idx];
        let confidence = pred.prob(final_class).clamp(0.0, 1.0);
        let repaired = final_class != raw_class;
        let repair_reason = if repaired { repair_reasons[idx] } else { None };
        let low_confidence = confidence < threshold;

        conf_sum += confidence;
        if confidence < conf_min {
            conf_min = confidence;
        }

        squares[idx] = SquareRecognition {
            square: sq,
            raw_class,
            raw_confidence,
            final_class,
            confidence,
            margin,
            repaired,
            repair_reason,
            low_confidence,
        };
    }

    let mean_conf = conf_sum / 64.0;
    let overall_confidence = (0.60 * mean_conf + 0.40 * conf_min).clamp(0.0, 1.0);

    RecognitionResult {
        draft,
        orientation,
        side_to_move,
        light_on_right: true,
        squares,
        overall_confidence,
        localization: None,
        board_rect: None,
    }
}

/// Run the full offline 3-stage pipeline (Stage 1 localization -> Stage 2 CNN -> Stage 3 repair)
/// on an input RGBA image.
pub fn recognize_image(
    image: &RgbaImage,
    classifier: &PieceClassifier,
) -> Result<RecognitionResult, VisionError> {
    recognize_image_with_options(image, classifier, PostprocessOptions::default())
}

/// Run the full offline 3-stage pipeline with explicit Stage 3 [`PostprocessOptions`].
pub fn recognize_image_with_options(
    image: &RgbaImage,
    classifier: &PieceClassifier,
    options: PostprocessOptions,
) -> Result<RecognitionResult, VisionError> {
    let loc = localize_board(image)?;
    let mut result = recognize_crop(image, loc.rect, classifier, options)?;
    result.localization = Some(loc);
    Ok(result)
}

/// Recognize every chessboard in `image`, in reading order (see [`localize_boards`]).
pub fn recognize_boards(
    image: &RgbaImage,
    classifier: &PieceClassifier,
) -> Result<Vec<RecognitionResult>, VisionError> {
    localize_boards(image)?
        .into_iter()
        .map(|board| recognize_crop(image, board.rect, classifier, PostprocessOptions::default()))
        .collect()
}

/// Run Stages 2 and 3 directly on a user-specified board rectangle (used by the manual
/// **Adjust Crop** fallback when auto-localization misses heavily cluttered screenshots).
pub fn recognize_crop(
    image: &RgbaImage,
    rect: BoardRect,
    classifier: &PieceClassifier,
    options: PostprocessOptions,
) -> Result<RecognitionResult, VisionError> {
    let tiles = extract_64_tiles(image, rect, classifier.tile_size())?;
    let classification = classifier.classify_64_tiles(&tiles)?;
    let mut result = postprocess_classification_with_options(&classification, options);
    check_ground(&mut result, &tiles);
    use_last_move(&mut result, image, rect);
    result.board_rect = Some(rect);
    Ok(result)
}

/// Flag squares that were read as empty, but are covered, and boards that are one square off.
fn check_ground(result: &mut RecognitionResult, tiles: &[RgbTile]) {
    let orientation = result.orientation.orientation;
    let squares: [Option<Square>; 64] =
        std::array::from_fn(|index| orientation.square_for_grid(index / 8, index % 8));
    let empty = squares
        .map(|square| square.is_some_and(|sq| result.squares[sq as usize].raw_class.is_empty()));
    let ground = look_at_ground(tiles, &empty);
    result.light_on_right = ground.light_on_right;
    for (square, covered) in std::iter::zip(squares, ground.covered) {
        if let (Some(square), true) = (square, covered) {
            result.squares[square as usize].low_confidence = true;
        }
    }
}

/// Replace an assumed side to move by the answer of the marked last move, if there is one.
fn use_last_move(result: &mut RecognitionResult, image: &RgbaImage, rect: BoardRect) {
    if !matches!(
        result.side_to_move,
        SideToMoveInference::AssumedFromBottom(_)
    ) {
        return;
    }
    let orientation = result.orientation.orientation;
    let marked: Vec<Square> = marked_squares(image, rect)
        .into_iter()
        .enumerate()
        .filter(|(_, marked)| *marked)
        .filter_map(|(index, _)| orientation.square_for_grid(index / 8, index % 8))
        .collect();
    if let Some(mover) = last_mover(result.draft.board(), &marked) {
        result.draft.set_turn(!mover);
        result.side_to_move = SideToMoveInference::DeducedFromLastMove(!mover);
    }
}

/// Score White-bottom vs Black-bottom perspectives using chess pawn-rank and back-rank priors.
fn estimate_orientation(
    classification: &BoardClassification,
    override_orientation: Option<BoardOrientation>,
) -> OrientationEstimate {
    let mut white_score = 0.0_f32;
    let mut black_score = 0.0_f32;
    let mut expected_pawns = 0.0_f32;

    for row in 0..8_usize {
        for col in 0..8_usize {
            let pred = &classification.squares[row * 8 + col];
            expected_pawns += pred.prob(PieceClass::WhitePawn) + pred.prob(PieceClass::BlackPawn);

            let Some(sq_white) = BoardOrientation::WhiteBottom.square_for_grid(row, col) else {
                continue;
            };
            let Some(sq_black) = BoardOrientation::BlackBottom.square_for_grid(row, col) else {
                continue;
            };

            for &cls in &PieceClass::ALL {
                if cls.is_empty() {
                    continue;
                }
                let p = pred.prob(cls);
                if p <= 1e-5 {
                    continue;
                }
                white_score += p * orientation_prior(cls, sq_white);
                black_score += p * orientation_prior(cls, sq_black);
            }
        }
    }

    let diff = white_score - black_score;
    let abs_diff = diff.abs();

    let (orientation, ambiguous, chosen_advantage) = match override_orientation {
        Some(forced) => {
            let adv = match forced {
                BoardOrientation::WhiteBottom => white_score - black_score,
                BoardOrientation::BlackBottom => black_score - white_score,
            };
            (forced, false, adv)
        }
        None => {
            let chosen = if abs_diff < ORIENTATION_TIE_EPS || diff >= 0.0 {
                BoardOrientation::WhiteBottom
            } else {
                BoardOrientation::BlackBottom
            };
            let threshold = if expected_pawns < 0.5 {
                PAWNLESS_AMBIGUOUS_MARGIN
            } else {
                ORIENTATION_AMBIGUOUS_MARGIN
            };
            let is_ambiguous = abs_diff < threshold;
            let adv = match chosen {
                BoardOrientation::WhiteBottom => white_score - black_score,
                BoardOrientation::BlackBottom => black_score - white_score,
            };
            (chosen, is_ambiguous, adv)
        }
    };

    // Smooth logistic calibration: 0.50 at tie, ~0.78 at margin 2.5, ~0.95 at margin 6.0.
    let confidence = (1.0 / (1.0 + (-0.5 * chosen_advantage).exp())).clamp(0.0, 1.0);

    OrientationEstimate {
        orientation,
        white_bottom_score: white_score,
        black_bottom_score: black_score,
        confidence,
        ambiguous,
    }
}

/// Per-piece chess prior for a square in standard White-bottom coordinates (`rank 0` = Rank 1).
///
/// Positive values indicate a piece sits on its natural side of the board; negative values
/// indicate it sits deep on the opponent's home ranks. White and Black weights are exact
/// rank mirrors so White-bottom and Black-bottom scoring has zero directional bias.
fn orientation_prior(class: PieceClass, sq: Square) -> f32 {
    let rank_idx = sq.rank() as usize; // 0 = Rank 1 .. 7 = Rank 8
    let home_rank = if class.is_white() {
        rank_idx
    } else {
        7 - rank_idx
    };

    match class {
        PieceClass::Empty => 0.0,
        PieceClass::WhitePawn | PieceClass::BlackPawn => {
            // Rank 1 and Rank 8 pawns are equally illegal in both orientations (0.0).
            const PAWN_RANK_WEIGHTS: [f32; 8] = [0.0, 1.6, 1.0, 0.4, -0.4, -1.0, -1.6, 0.0];
            PAWN_RANK_WEIGHTS[home_rank]
        }
        PieceClass::WhiteKing | PieceClass::BlackKing => {
            const KING_RANK_WEIGHTS: [f32; 8] = [1.1, 0.5, 0.15, 0.0, 0.0, -0.15, -0.5, -1.1];
            let mut w = KING_RANK_WEIGHTS[home_rank];
            // Home/castled king squares (e1/g1/c1 for White, e8/g8/c8 for Black) break
            // rotational symmetry because e1 rotates to d8 and g1 rotates to b8.
            if home_rank == 0 && matches!(sq.file(), File::E | File::G | File::C) {
                w += 0.35;
            }
            w
        }
        PieceClass::WhiteRook | PieceClass::BlackRook => {
            const ROOK_RANK_WEIGHTS: [f32; 8] = [0.55, 0.15, 0.0, 0.0, 0.0, 0.0, -0.15, -0.55];
            ROOK_RANK_WEIGHTS[home_rank]
        }
        PieceClass::WhiteQueen | PieceClass::BlackQueen => {
            const QUEEN_RANK_WEIGHTS: [f32; 8] = [0.45, 0.15, 0.0, 0.0, 0.0, 0.0, -0.15, -0.45];
            let mut w = QUEEN_RANK_WEIGHTS[home_rank];
            if home_rank == 0 && sq.file() == File::D {
                w += 0.25;
            }
            w
        }
        PieceClass::WhiteKnight
        | PieceClass::BlackKnight
        | PieceClass::WhiteBishop
        | PieceClass::BlackBishop => {
            const MINOR_RANK_WEIGHTS: [f32; 8] = [0.45, 0.15, 0.0, 0.0, 0.0, 0.0, -0.15, -0.45];
            MINOR_RANK_WEIGHTS[home_rank]
        }
    }
}

#[inline]
fn log_prob(pred: &SquarePredictions, class: PieceClass) -> f32 {
    pred.prob(class).clamp(LOG_PROB_EPS, 1.0).ln()
}

#[inline]
const fn is_backrank(sq: Square) -> bool {
    matches!(sq.rank(), Rank::First | Rank::Eighth)
}

#[inline]
const fn is_king_class(class: PieceClass) -> bool {
    matches!(class, PieceClass::WhiteKing | PieceClass::BlackKing)
}

#[inline]
const fn is_pawn_class(class: PieceClass) -> bool {
    matches!(class, PieceClass::WhitePawn | PieceClass::BlackPawn)
}

#[inline]
const fn squares_adjacent_or_equal(a: Square, b: Square) -> bool {
    let df = (a.file() as u8).abs_diff(b.file() as u8);
    let dr = (a.rank() as u8).abs_diff(b.rank() as u8);
    df <= 1 && dr <= 1
}

/// Best allowed non-king class on `sq` (excluding pawns on ranks 1 and 8, and optionally
/// excluding one extra class when demoting excess pawns).
fn best_allowed_non_king(
    pred: &SquarePredictions,
    sq: Square,
    exclude: Option<PieceClass>,
) -> (PieceClass, f32) {
    let backrank = is_backrank(sq);
    let mut best_cls = PieceClass::Empty;
    let mut best_lp = f32::NEG_INFINITY;

    for &cls in &PieceClass::ALL {
        if is_king_class(cls) {
            continue;
        }
        if backrank && is_pawn_class(cls) {
            continue;
        }
        if exclude == Some(cls) {
            continue;
        }
        let lp = log_prob(pred, cls);
        if lp > best_lp {
            best_lp = lp;
            best_cls = cls;
        }
    }

    (best_cls, best_lp)
}

/// Globally optimal constrained log-probability assignment for:
/// - No pawns on ranks 1 or 8
/// - Exact 1 White King and 1 Black King on distinct, non-adjacent squares
/// - At most 8 pawns per color
fn repair_board_constrained(
    by_square: &[SquarePredictions; 64],
) -> ([PieceClass; 64], [Option<RepairReason>; 64], Square, Square) {
    let mut best_non_king = [PieceClass::Empty; 64];
    let mut delta_wk = [0.0_f32; 64];
    let mut delta_bk = [0.0_f32; 64];

    for sq in Square::ALL {
        let idx = sq as usize;
        let pred = &by_square[idx];
        let (cls, lp) = best_allowed_non_king(pred, sq, None);
        best_non_king[idx] = cls;
        delta_wk[idx] = log_prob(pred, PieceClass::WhiteKing) - lp;
        delta_bk[idx] = log_prob(pred, PieceClass::BlackKing) - lp;
    }

    // Exact global search over all non-adjacent king square pairs `(wk, bk)` (64 * 64 = 4096).
    let mut best_wk = Square::E1;
    let mut best_bk = Square::E8;
    let mut best_pair_delta = f32::NEG_INFINITY;

    for wk in Square::ALL {
        let dw = delta_wk[wk as usize];
        for bk in Square::ALL {
            if squares_adjacent_or_equal(wk, bk) {
                continue;
            }
            let total_delta = dw + delta_bk[bk as usize];
            if total_delta > best_pair_delta {
                best_pair_delta = total_delta;
                best_wk = wk;
                best_bk = bk;
            }
        }
    }

    let mut assigned = best_non_king;
    assigned[best_wk as usize] = PieceClass::WhiteKing;
    assigned[best_bk as usize] = PieceClass::BlackKing;

    let mut reasons = [None; 64];
    for sq in Square::ALL {
        let idx = sq as usize;
        let raw = by_square[idx].top_class();
        let fin = assigned[idx];
        if fin != raw {
            reasons[idx] = Some(if is_king_class(fin) {
                RepairReason::MissingKingAdded
            } else if is_king_class(raw) {
                RepairReason::ExtraKingRemoved
            } else {
                // Only backrank pawns are excluded from `best_allowed_non_king`.
                RepairReason::BackrankPawn
            });
        }
    }

    // Enforce at most 8 pawns per color by demoting the lowest-margin excess pawns.
    for pawn_cls in [PieceClass::WhitePawn, PieceClass::BlackPawn] {
        loop {
            let mut pawn_squares = Vec::new();
            for sq in Square::ALL {
                if assigned[sq as usize] == pawn_cls {
                    pawn_squares.push(sq);
                }
            }
            if pawn_squares.len() <= 8 {
                break;
            }

            let mut best_demote: Option<(Square, PieceClass, f32)> = None;
            for sq in pawn_squares {
                let idx = sq as usize;
                let pred = &by_square[idx];
                let (alt_cls, alt_lp) = best_allowed_non_king(pred, sq, Some(pawn_cls));
                let loss = log_prob(pred, pawn_cls) - alt_lp;
                match best_demote {
                    None => best_demote = Some((sq, alt_cls, loss)),
                    Some((_, _, best_loss)) if loss < best_loss => {
                        best_demote = Some((sq, alt_cls, loss));
                    }
                    _ => {}
                }
            }

            if let Some((sq, alt_cls, _)) = best_demote {
                assigned[sq as usize] = alt_cls;
                if alt_cls != by_square[sq as usize].top_class() {
                    reasons[sq as usize] = Some(RepairReason::ExcessPawnRemoved);
                } else {
                    reasons[sq as usize] = None;
                }
            } else {
                break;
            }
        }
    }

    (assigned, reasons, best_wk, best_bk)
}

/// Deduce side to move from check geometry: if exactly one king is in check, that color
/// must be to move (otherwise the position would be illegal with `OppositeCheck`). Without a
/// check, assume the side at the bottom.
fn deduce_side_to_move(
    draft: &mut PositionDraft,
    white_king_sq: Square,
    black_king_sq: Square,
    orientation: BoardOrientation,
) -> SideToMoveInference {
    let board = draft.board();
    let occupied = board.occupied();
    let white_in_check = !board
        .attacks_to(white_king_sq, Color::Black, occupied)
        .is_empty();
    let black_in_check = !board
        .attacks_to(black_king_sq, Color::White, occupied)
        .is_empty();

    match (white_in_check, black_in_check) {
        (true, false) => {
            draft.set_turn(Color::White);
            SideToMoveInference::DeducedFromCheck(Color::White)
        }
        (false, true) => {
            draft.set_turn(Color::Black);
            SideToMoveInference::DeducedFromCheck(Color::Black)
        }
        (false, false) => {
            let bottom = match orientation {
                BoardOrientation::WhiteBottom => Color::White,
                BoardOrientation::BlackBottom => Color::Black,
            };
            draft.set_turn(bottom);
            SideToMoveInference::AssumedFromBottom(bottom)
        }
        (true, true) => {
            draft.set_turn(Color::White);
            SideToMoveInference::BothKingsInCheck
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::last_move::tests::drawn_board;

    /// The side to move for a board that is read without mistakes, from a picture with `marked`.
    fn side_to_move(pieces: &str, marked: &str, white_below: bool) -> SideToMoveInference {
        let draft = PositionDraft::from_fen_smart(
            &format!("{pieces} w - - 0 1"),
            luft_core::CastlingMode::Standard,
        )
        .expect("position");
        let orientation = if white_below {
            BoardOrientation::WhiteBottom
        } else {
            BoardOrientation::BlackBottom
        };
        let squares = std::array::from_fn(|index| {
            let square = orientation
                .square_for_grid(index / 8, index % 8)
                .expect("square");
            let mut probs = [0.0; NUM_PIECE_CLASSES];
            probs[PieceClass::from_piece(draft.piece_at(square)).index()] = 1.0;
            SquarePredictions { probs }
        });
        let classification = BoardClassification {
            squares: Box::new(squares),
            tile_size: 48,
        };
        let options = PostprocessOptions {
            orientation_override: Some(orientation),
            ..PostprocessOptions::default()
        };
        let mut result = postprocess_classification_with_options(&classification, options);
        let (image, rect) = drawn_board(pieces, marked, white_below);
        use_last_move(&mut result, &image, rect);
        let turn = match result.side_to_move {
            SideToMoveInference::DeducedFromCheck(color)
            | SideToMoveInference::DeducedFromLastMove(color)
            | SideToMoveInference::AssumedFromBottom(color) => color,
            SideToMoveInference::BothKingsInCheck => Color::White,
        };
        assert_eq!(result.draft.turn(), turn);
        result.side_to_move
    }

    #[test]
    fn a_check_counts_more_than_the_last_move_and_the_last_move_more_than_the_bottom() {
        use SideToMoveInference::{AssumedFromBottom, DeducedFromCheck, DeducedFromLastMove};
        let quiet = "rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR";
        // The marks say that Black has moved the rook, but Black is in check.
        let check = "4k2r/8/8/8/8/8/4Q3/4K3";
        for (white_below, bottom) in [(true, Color::White), (false, Color::Black)] {
            assert_eq!(
                side_to_move(quiet, "", white_below),
                AssumedFromBottom(bottom)
            );
            assert_eq!(
                side_to_move(quiet, "e4", white_below),
                AssumedFromBottom(bottom)
            );
            assert_eq!(
                side_to_move(quiet, "e2 e4", white_below),
                DeducedFromLastMove(Color::Black)
            );
            assert_eq!(
                side_to_move(check, "h1 h8", white_below),
                DeducedFromCheck(Color::Black)
            );
        }
    }
}

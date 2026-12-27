//! Stage 3 post-processing unit tests and full Stages 1–3 end-to-end fixture tests.
//!
//! Covers orientation scoring (White-bottom, Black-bottom, ambiguous endgames, forced override),
//! constrained log-probability legality repair (back-rank pawns, missing/extra/adjacent/colliding
//! kings, excess pawns, zero-probability empty boards), check-based side-to-move deduction,
//! auto-pruned castling candidates, per-square confidence/repaired flags, and real fixture runs.

use std::path::{Path, PathBuf};

use luft_core::{CastlingMode, CastlingSide, Color, Piece, PositionDraft, Square};
use luft_vision::{
    BoardClassification, BoardOrientation, LazyPieceClassifier, NUM_PIECE_CLASSES, PieceClass,
    PieceClassifier, PostprocessOptions, RecognitionResult, RepairReason, RgbaImage,
    SideToMoveInference, SquarePredictions, SquareRecognition, localize_board,
    postprocess_classification_with_options, recognize_crop, recognize_image,
};

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .to_path_buf()
}

fn bundled_model_path() -> PathBuf {
    workspace_root().join("assets/models/chess_piece_cnn_v1.lvis")
}

fn fixture_path(name: &str) -> PathBuf {
    workspace_root().join("tests/fixtures/vision").join(name)
}

/// Build a normalized `SquarePredictions` from explicit `(PieceClass, weight)` pairs,
/// distributing a tiny floor across unspecified classes if needed.
fn make_pred(entries: &[(PieceClass, f32)]) -> SquarePredictions {
    let mut probs = [0.0_f32; NUM_PIECE_CLASSES];
    for &(cls, p) in entries {
        probs[cls.index()] = p;
    }
    let sum: f32 = probs.iter().sum();
    if sum > 0.0 {
        for p in &mut probs {
            *p /= sum;
        }
    }
    SquarePredictions { probs }
}

/// Sharp confident prediction (`prob` on `cls`, remainder spread uniformly across other classes).
fn sharp(cls: PieceClass, prob: f32) -> SquarePredictions {
    let rem = (1.0 - prob).max(0.0) / (NUM_PIECE_CLASSES - 1) as f32;
    let mut probs = [rem; NUM_PIECE_CLASSES];
    probs[cls.index()] = prob;
    SquarePredictions { probs }
}

/// Construct a clean `BoardClassification` from a piece-placement FEN (first field or full FEN),
/// rendered in either `WhiteBottom` or `BlackBottom` image orientation.
fn classification_from_fen(
    fen: &str,
    orientation: BoardOrientation,
    conf: f32,
) -> BoardClassification {
    let placement = fen.split_whitespace().next().unwrap_or(fen);
    let mut white_grid = [[PieceClass::Empty; 8]; 8];
    for (row, rank_str) in placement.split('/').enumerate() {
        let mut col = 0_usize;
        for ch in rank_str.chars() {
            if let Some(digit) = ch.to_digit(10) {
                col += digit as usize;
            } else {
                white_grid[row][col] = PieceClass::from_piece(Piece::from_char(ch));
                col += 1;
            }
        }
    }

    let mut squares = Box::new([sharp(PieceClass::Empty, conf); 64]);
    for row in 0..8_usize {
        for col in 0..8_usize {
            let cls = match orientation {
                BoardOrientation::WhiteBottom => white_grid[row][col],
                BoardOrientation::BlackBottom => white_grid[7 - row][7 - col],
            };
            squares[row * 8 + col] = sharp(cls, conf);
        }
    }

    BoardClassification {
        squares,
        tile_size: 48,
    }
}

fn postprocess_classification(classification: &BoardClassification) -> RecognitionResult {
    postprocess_classification_with_options(classification, PostprocessOptions::default())
}

fn squares_where(
    result: &RecognitionResult,
    condition: impl Fn(&SquareRecognition) -> bool,
) -> Vec<Square> {
    let matching = result.squares.iter().filter(|sq| condition(sq));
    matching.map(|sq| sq.square).collect()
}

/// Set a specific chess square's prediction inside a `WhiteBottom`-oriented `BoardClassification`.
fn set_white_bottom_sq(board: &mut BoardClassification, sq: Square, pred: SquarePredictions) {
    let row = 7 - sq.rank() as usize;
    let col = sq.file() as usize;
    board.squares[row * 8 + col] = pred;
}

/// Synthesize an authentic Black-perspective screenshot from a White-perspective fixture by
/// moving each of the 64 board square cells `(row, col) -> (7 - row, 7 - col)` while keeping
/// every piece sprite upright (matching how Lichess/Chess.com flip the board).
#[allow(clippy::expect_used)] // Clippy knows only `#[test]` functions as tests.
fn flip_board_perspective_rgba(img: &RgbaImage, rect: luft_vision::BoardRect) -> RgbaImage {
    let w = img.width() as usize;
    let src = img.as_rgba();
    let mut dst = src.to_vec();

    let cell_w = rect.width as f32 / 8.0;
    let cell_h = rect.height as f32 / 8.0;
    for row in 0..8_usize {
        let sy0 = (rect.y as f32 + row as f32 * cell_h).round() as usize;
        let sy1 = (rect.y as f32 + (row + 1) as f32 * cell_h).round() as usize;
        let dy0 = (rect.y as f32 + (7 - row) as f32 * cell_h).round() as usize;
        let dy1 = (rect.y as f32 + (8 - row) as f32 * cell_h).round() as usize;
        let copy_h = (sy1 - sy0).min(dy1 - dy0);
        for col in 0..8_usize {
            let sx0 = (rect.x as f32 + col as f32 * cell_w).round() as usize;
            let sx1 = (rect.x as f32 + (col + 1) as f32 * cell_w).round() as usize;
            let dx0 = (rect.x as f32 + (7 - col) as f32 * cell_w).round() as usize;
            let dx1 = (rect.x as f32 + (8 - col) as f32 * cell_w).round() as usize;
            let copy_w = (sx1 - sx0).min(dx1 - dx0);
            for py in 0..copy_h {
                let s_off = ((sy0 + py) * w + sx0) * 4;
                let d_off = ((dy0 + py) * w + dx0) * 4;
                dst[d_off..d_off + copy_w * 4].copy_from_slice(&src[s_off..s_off + copy_w * 4]);
            }
        }
    }

    RgbaImage::from_rgba(img.width(), img.height(), dst).expect("flipped perspective image")
}

#[test]
fn orientation_scoring_detects_white_bottom_black_bottom_and_ambiguous_endgames() {
    // 1. Opening / middlegame in White-bottom vs Black-bottom yields identical FEN.
    let sicilian = "r1bqk2r/pp2bppp/2nppn2/8/3NP3/2N1B3/PPP1BPPP/R2QK2R";
    let white_res = postprocess_classification(&classification_from_fen(
        sicilian,
        BoardOrientation::WhiteBottom,
        0.98,
    ));
    let black_res = postprocess_classification(&classification_from_fen(
        sicilian,
        BoardOrientation::BlackBottom,
        0.98,
    ));

    assert_eq!(
        white_res.orientation.orientation,
        BoardOrientation::WhiteBottom
    );
    assert!(!white_res.orientation.ambiguous);
    assert!(white_res.orientation.confidence > 0.99);
    assert!(white_res.orientation.white_bottom_score > white_res.orientation.black_bottom_score);

    assert_eq!(
        black_res.orientation.orientation,
        BoardOrientation::BlackBottom
    );
    assert!(!black_res.orientation.ambiguous);
    assert!(black_res.orientation.confidence > 0.99);
    assert!(black_res.orientation.black_bottom_score > black_res.orientation.white_bottom_score);

    assert_eq!(white_res.draft.board(), black_res.draft.board());
    assert_eq!(black_res.draft.turn(), Color::Black);
    assert_eq!(
        white_res.draft.to_fen(),
        "r1bqk2r/pp2bppp/2nppn2/8/3NP3/2N1B3/PPP1BPPP/R2QK2R w KQkq - 0 1"
    );

    // 2. Pawn endgame (White pawns near rank 2-3, Black pawns near rank 6-7) still detects both sides.
    let pawn_eg = "8/5pk1/6p1/3P3p/2Q4P/6P1/5PK1/4q3";
    let eg_w = postprocess_classification(&classification_from_fen(
        pawn_eg,
        BoardOrientation::WhiteBottom,
        0.96,
    ));
    let eg_b = postprocess_classification(&classification_from_fen(
        pawn_eg,
        BoardOrientation::BlackBottom,
        0.96,
    ));
    assert_eq!(eg_w.orientation.orientation, BoardOrientation::WhiteBottom);
    assert!(!eg_w.orientation.ambiguous);
    assert_eq!(eg_b.orientation.orientation, BoardOrientation::BlackBottom);
    assert!(!eg_b.orientation.ambiguous);
    assert_eq!(eg_w.draft.board(), eg_b.draft.board());

    // 3. Symmetrical central K vs K endgame is flagged ambiguous and defaults to WhiteBottom.
    let central_kk = postprocess_classification(&classification_from_fen(
        "8/8/3k4/8/8/4K3/8/8",
        BoardOrientation::WhiteBottom,
        0.97,
    ));
    assert_eq!(
        central_kk.orientation.orientation,
        BoardOrientation::WhiteBottom
    );
    assert!(central_kk.orientation.ambiguous);
    assert!(central_kk.is_legal());

    // 4. Pawnless endgame with kings on ranks 2 & 7 + rook is flagged ambiguous (pawnless gate).
    let pawnless_krk = postprocess_classification(&classification_from_fen(
        "8/4k3/8/8/8/8/4K3/7R",
        BoardOrientation::WhiteBottom,
        0.97,
    ));
    assert!(pawnless_krk.orientation.ambiguous);

    // 5. Forced orientation_override matches PositionDraft::rotate_180() on piece placement.
    let forced_black = postprocess_classification_with_options(
        &classification_from_fen(sicilian, BoardOrientation::WhiteBottom, 0.98),
        PostprocessOptions {
            orientation_override: Some(BoardOrientation::BlackBottom),
            ..PostprocessOptions::default()
        },
    );
    assert_eq!(
        forced_black.orientation.orientation,
        BoardOrientation::BlackBottom
    );
    assert!(!forced_black.orientation.ambiguous);

    let mut rotated_draft = white_res.draft.clone();
    rotated_draft.rotate_180();
    assert_eq!(forced_black.draft.board(), rotated_draft.board());
}

#[test]
fn legality_repair_fixes_backrank_pawns_without_touching_valid_squares() {
    let mut cls = classification_from_fen(
        "4k3/pppp1ppp/8/8/8/8/PPPP1PPP/4K3",
        BoardOrientation::WhiteBottom,
        0.97,
    );
    // Inject an illegal White pawn on a8 (runner-up WhiteBishop) and Black pawn on h1 (runner-up Empty).
    set_white_bottom_sq(
        &mut cls,
        Square::A8,
        make_pred(&[
            (PieceClass::WhitePawn, 0.70),
            (PieceClass::WhiteBishop, 0.25),
            (PieceClass::Empty, 0.05),
        ]),
    );
    set_white_bottom_sq(
        &mut cls,
        Square::H1,
        make_pred(&[
            (PieceClass::BlackPawn, 0.62),
            (PieceClass::Empty, 0.34),
            (PieceClass::BlackRook, 0.04),
        ]),
    );

    let res = postprocess_classification(&cls);
    assert!(res.is_legal());
    assert_eq!(
        squares_where(&res, |sq| sq.repaired),
        vec![Square::H1, Square::A8]
    );

    let a8 = res.squares[Square::A8 as usize];
    assert_eq!(a8.raw_class, PieceClass::WhitePawn);
    assert_eq!(a8.final_class, PieceClass::WhiteBishop);
    assert!(a8.repaired);
    assert_eq!(a8.repair_reason, Some(RepairReason::BackrankPawn));
    assert!(a8.low_confidence);
    assert!(a8.needs_review());

    let h1 = res.squares[Square::H1 as usize];
    assert_eq!(h1.raw_class, PieceClass::BlackPawn);
    assert_eq!(h1.final_class, PieceClass::Empty);
    assert!(h1.repaired);
    assert_eq!(h1.repair_reason, Some(RepairReason::BackrankPawn));
    assert!(h1.low_confidence);
}

#[test]
fn legality_repair_restores_missing_kings_and_demotes_extra_kings_optimally() {
    // 1. Missing both kings: White King on g1 confused with White Queen; Black King on g8 confused with Black Queen.
    let mut missing = classification_from_fen(
        "5rk1/5ppp/8/8/8/8/5PPP/5RK1",
        BoardOrientation::WhiteBottom,
        0.98,
    );
    set_white_bottom_sq(
        &mut missing,
        Square::G1,
        make_pred(&[
            (PieceClass::WhiteQueen, 0.56),
            (PieceClass::WhiteKing, 0.42),
            (PieceClass::Empty, 0.02),
        ]),
    );
    set_white_bottom_sq(
        &mut missing,
        Square::G8,
        make_pred(&[
            (PieceClass::BlackQueen, 0.58),
            (PieceClass::BlackKing, 0.40),
            (PieceClass::Empty, 0.02),
        ]),
    );

    let res_missing = postprocess_classification(&missing);
    assert!(res_missing.is_legal());
    assert_eq!(
        squares_where(&res_missing, |sq| sq.repaired),
        vec![Square::G1, Square::G8]
    );
    assert_eq!(
        res_missing.squares[Square::G1 as usize].final_class,
        PieceClass::WhiteKing
    );
    assert_eq!(
        res_missing.squares[Square::G1 as usize].repair_reason,
        Some(RepairReason::MissingKingAdded)
    );
    assert_eq!(
        res_missing.squares[Square::G8 as usize].final_class,
        PieceClass::BlackKing
    );
    assert_eq!(
        res_missing.squares[Square::G8 as usize].repair_reason,
        Some(RepairReason::MissingKingAdded)
    );

    // 2. Duplicate White kings: strong wK on e1 vs weaker wK on d1 (runner-up wQ).
    let mut dup = classification_from_fen(
        "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR",
        BoardOrientation::WhiteBottom,
        0.98,
    );
    set_white_bottom_sq(
        &mut dup,
        Square::D1,
        make_pred(&[
            (PieceClass::WhiteKing, 0.54),
            (PieceClass::WhiteQueen, 0.44),
            (PieceClass::Empty, 0.02),
        ]),
    );

    let res_dup = postprocess_classification(&dup);
    assert!(res_dup.is_legal());
    assert_eq!(squares_where(&res_dup, |sq| sq.repaired), vec![Square::D1]);
    assert_eq!(
        res_dup.squares[Square::E1 as usize].final_class,
        PieceClass::WhiteKing
    );
    assert!(!res_dup.squares[Square::E1 as usize].repaired);
    assert_eq!(
        res_dup.squares[Square::D1 as usize].final_class,
        PieceClass::WhiteQueen
    );
    assert_eq!(
        res_dup.squares[Square::D1 as usize].repair_reason,
        Some(RepairReason::ExtraKingRemoved)
    );
    assert_eq!(
        res_dup.draft.to_fen(),
        "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1"
    );
}

#[test]
fn legality_repair_resolves_adjacent_and_same_square_king_collisions_and_excess_pawns() {
    // 1. Adjacent kings: e4 has strong wK, e5 (adjacent) has noisy bK vs bQ, e8 has runner-up bK.
    let mut adj = classification_from_fen(
        "4q3/pppp1ppp/8/8/4K3/8/PPPP1PPP/8",
        BoardOrientation::WhiteBottom,
        0.97,
    );
    set_white_bottom_sq(
        &mut adj,
        Square::E5,
        make_pred(&[
            (PieceClass::BlackKing, 0.55),
            (PieceClass::BlackQueen, 0.43),
            (PieceClass::Empty, 0.02),
        ]),
    );
    set_white_bottom_sq(
        &mut adj,
        Square::E8,
        make_pred(&[
            (PieceClass::BlackQueen, 0.52),
            (PieceClass::BlackKing, 0.46),
            (PieceClass::Empty, 0.02),
        ]),
    );

    let res_adj = postprocess_classification(&adj);
    assert!(res_adj.is_legal());
    assert_eq!(
        res_adj.squares[Square::E4 as usize].final_class,
        PieceClass::WhiteKing
    );
    assert_eq!(
        res_adj.squares[Square::E5 as usize].final_class,
        PieceClass::BlackQueen
    );
    assert_eq!(
        res_adj.squares[Square::E5 as usize].repair_reason,
        Some(RepairReason::ExtraKingRemoved)
    );
    assert_eq!(
        res_adj.squares[Square::E8 as usize].final_class,
        PieceClass::BlackKing
    );
    assert_eq!(
        res_adj.squares[Square::E8 as usize].repair_reason,
        Some(RepairReason::MissingKingAdded)
    );

    // 1b. Same-square king collision: d4 has both wK (0.49) and bK (0.48), g8 has runner-up bK (0.40).
    let mut same_sq = classification_from_fen(
        "8/pppp1ppp/8/8/8/8/PPPP1PPP/8",
        BoardOrientation::WhiteBottom,
        0.97,
    );
    set_white_bottom_sq(
        &mut same_sq,
        Square::D4,
        make_pred(&[
            (PieceClass::WhiteKing, 0.49),
            (PieceClass::BlackKing, 0.48),
            (PieceClass::Empty, 0.03),
        ]),
    );
    set_white_bottom_sq(
        &mut same_sq,
        Square::G8,
        make_pred(&[
            (PieceClass::Empty, 0.56),
            (PieceClass::BlackKing, 0.41),
            (PieceClass::BlackRook, 0.03),
        ]),
    );
    let res_same = postprocess_classification(&same_sq);
    assert!(res_same.is_legal());
    assert_eq!(
        res_same.squares[Square::D4 as usize].final_class,
        PieceClass::WhiteKing
    );
    assert!(!res_same.squares[Square::D4 as usize].repaired);
    assert_eq!(
        res_same.squares[Square::G8 as usize].final_class,
        PieceClass::BlackKing
    );
    assert_eq!(
        res_same.squares[Square::G8 as usize].repair_reason,
        Some(RepairReason::MissingKingAdded)
    );

    // 2. Excess pawns (9 White pawns): lowest-margin pawn on c4 is demoted to WhiteBishop.
    let mut extra_pawns = classification_from_fen(
        "4k3/pppppppp/8/8/2P5/8/PPPPPPPP/4K3",
        BoardOrientation::WhiteBottom,
        0.98,
    );
    set_white_bottom_sq(
        &mut extra_pawns,
        Square::C4,
        make_pred(&[
            (PieceClass::WhitePawn, 0.56),
            (PieceClass::WhiteBishop, 0.42),
            (PieceClass::Empty, 0.02),
        ]),
    );
    let res_pawns = postprocess_classification(&extra_pawns);
    assert!(res_pawns.is_legal());
    assert_eq!(
        squares_where(&res_pawns, |sq| sq.repaired),
        vec![Square::C4]
    );
    assert_eq!(
        res_pawns.squares[Square::C4 as usize].final_class,
        PieceClass::WhiteBishop
    );
    assert_eq!(
        res_pawns.squares[Square::C4 as usize].repair_reason,
        Some(RepairReason::ExcessPawnRemoved)
    );

    // 3. Hard one-hot empty board (exact 0.0 on all piece classes): never produces NaN/panic,
    //    places 2 non-adjacent kings and flags both as repaired + low-confidence.
    let empty_one_hot = BoardClassification {
        squares: Box::new([make_pred(&[(PieceClass::Empty, 1.0)]); 64]),
        tile_size: 48,
    };
    let res_empty = postprocess_classification(&empty_one_hot);
    assert!(res_empty.is_legal());
    assert!(res_empty.orientation.ambiguous);
    assert_eq!(squares_where(&res_empty, |sq| sq.repaired).len(), 2);
    assert_eq!(squares_where(&res_empty, |sq| sq.low_confidence).len(), 2);
    assert!(res_empty.overall_confidence.is_finite());
}

#[test]
fn check_based_side_to_move_deduction_and_castling_pruning() {
    // 1. Neither king in check -> the side at the bottom.
    let quiet = postprocess_classification(&classification_from_fen(
        "r3k2r/pppppppp/8/8/8/8/PPPPPPPP/R3K2R",
        BoardOrientation::WhiteBottom,
        0.98,
    ));
    assert_eq!(
        quiet.side_to_move,
        SideToMoveInference::AssumedFromBottom(Color::White)
    );
    assert_eq!(quiet.draft.turn(), Color::White);
    assert!(quiet.is_legal());

    // 2. Black king on e8 in check from White Queen on e7 -> Black to move.
    let black_checked = postprocess_classification(&classification_from_fen(
        "r3k2r/ppppQppp/8/8/8/8/PPPP1PPP/4K2R",
        BoardOrientation::WhiteBottom,
        0.98,
    ));
    assert_eq!(
        black_checked.side_to_move,
        SideToMoveInference::DeducedFromCheck(Color::Black)
    );
    assert_eq!(black_checked.draft.turn(), Color::Black);
    assert!(black_checked.is_legal());
    // White lost a1 rook -> only K; Black has both a8 & h8 -> kq.
    assert!(
        black_checked
            .draft
            .to_setup()
            .castling_rights
            .contains(Square::H1)
    );
    assert!(
        !black_checked
            .draft
            .to_setup()
            .castling_rights
            .contains(Square::A1)
    );
    assert!(
        black_checked
            .draft
            .to_setup()
            .castling_rights
            .contains(Square::H8)
    );
    assert!(
        black_checked
            .draft
            .to_setup()
            .castling_rights
            .contains(Square::A8)
    );
    assert_eq!(
        black_checked.draft.to_fen(),
        "r3k2r/ppppQppp/8/8/8/8/PPPP1PPP/4K2R b Kkq - 0 1"
    );

    // 3. White king on e1 in check from Black Rook on e4 -> White to move.
    let white_checked = postprocess_classification(&classification_from_fen(
        "r3k3/pppp1ppp/8/8/4r3/8/PPPP1PPP/R3K3",
        BoardOrientation::WhiteBottom,
        0.98,
    ));
    assert_eq!(
        white_checked.side_to_move,
        SideToMoveInference::DeducedFromCheck(Color::White)
    );
    assert_eq!(white_checked.draft.turn(), Color::White);
    assert!(white_checked.is_legal());
    assert!(
        !white_checked
            .draft
            .to_setup()
            .castling_rights
            .contains(Square::H1)
    );
    assert!(
        white_checked
            .draft
            .to_setup()
            .castling_rights
            .contains(Square::A1)
    );
    assert!(
        !white_checked
            .draft
            .to_setup()
            .castling_rights
            .contains(Square::H8)
    );
    assert!(
        white_checked
            .draft
            .to_setup()
            .castling_rights
            .contains(Square::A8)
    );
    assert_eq!(
        white_checked.draft.to_fen(),
        "r3k3/pppp1ppp/8/8/4r3/8/PPPP1PPP/R3K3 w Qq - 0 1"
    );

    // 4. Both kings simultaneously in check -> BothKingsInCheck warning & draft fails validation.
    let both_in_check = postprocess_classification(&classification_from_fen(
        "Q3k3/pppp1ppp/8/8/8/8/PPPP1PPP/r3K3",
        BoardOrientation::WhiteBottom,
        0.98,
    ));
    assert_eq!(
        both_in_check.side_to_move,
        SideToMoveInference::BothKingsInCheck
    );
    assert_eq!(both_in_check.draft.turn(), Color::White);
    assert!(!both_in_check.is_legal());

    // 5. Kings off home squares prune all castling even when all four corner rooks remain.
    let moved_kings = postprocess_classification(&classification_from_fen(
        "r2k3r/pppppppp/8/8/8/8/PPPPPPPP/R2K3R",
        BoardOrientation::WhiteBottom,
        0.98,
    ));
    assert_eq!(moved_kings.draft.castling_mode(), CastlingMode::Standard);
    for color in [Color::White, Color::Black] {
        for side in [CastlingSide::KingSide, CastlingSide::QueenSide] {
            let opt = moved_kings
                .draft
                .castling_options()
                .into_iter()
                .find(|o| o.color == color && o.side == side)
                .expect("standard slot");
            assert!(!opt.available);
            assert!(!opt.enabled);
        }
    }
    assert!(moved_kings.draft.to_fen().contains(" - - "));
}

#[test]
fn per_square_confidence_threshold_and_flagged_squares_reporting() {
    let mut cls = classification_from_fen(
        "rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR",
        BoardOrientation::WhiteBottom,
        0.97,
    );
    set_white_bottom_sq(
        &mut cls,
        Square::E4,
        make_pred(&[
            (PieceClass::WhitePawn, 0.72),
            (PieceClass::WhiteBishop, 0.23),
            (PieceClass::Empty, 0.05),
        ]),
    );

    let res = postprocess_classification_with_options(
        &cls,
        PostprocessOptions {
            orientation_override: None,
            low_confidence_threshold: 0.80,
        },
    );
    assert!(squares_where(&res, |sq| sq.repaired).is_empty());
    assert_eq!(
        squares_where(&res, |sq| sq.low_confidence),
        vec![Square::E4]
    );
    assert_eq!(res.flagged_squares(), vec![Square::E4]);
    let e4 = res.squares[Square::E4 as usize];
    assert!((e4.confidence - 0.72).abs() < 1e-4);
    assert!((e4.margin - 0.49).abs() < 1e-4);
    assert!(e4.low_confidence);
    assert!(!e4.repaired);
    assert!(e4.needs_review());
    assert!(res.overall_confidence > 0.70 && res.overall_confidence < 0.96);

    // Lowering the threshold below 0.70 clears the low_confidence flag.
    let permissive = postprocess_classification_with_options(
        &cls,
        PostprocessOptions {
            orientation_override: None,
            low_confidence_threshold: 0.65,
        },
    );
    assert!(squares_where(&permissive, |sq| sq.low_confidence).is_empty());
    assert!(permissive.flagged_squares().is_empty());
}

#[test]
fn full_three_stage_pipeline_recognizes_all_five_fixtures_in_both_orientations() {
    let classifier = PieceClassifier::from_file(bundled_model_path()).expect("load classifier");
    let cases = [
        (
            "cropped_brown_startpos.png",
            "rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR b KQkq - 0 1",
            SideToMoveInference::DeducedFromLastMove(Color::Black),
        ),
        (
            "cluttered_fullscreen_green.png",
            "r1bqk2r/pppp1ppp/2n2n2/2b1p3/2B1P3/5N2/PPPP1PPP/RNBQ1RK1 w kq - 0 1",
            SideToMoveInference::DeducedFromLastMove(Color::White),
        ),
        (
            "textured_wood_embedded.jpg",
            "2r2rk1/pp2qppp/2n1pn2/3p4/3P4/2NBPN2/PP3PPP/R2Q1RK1 w - - 0 1",
            SideToMoveInference::AssumedFromBottom(Color::White),
        ),
        (
            "book_diagram_hatched.png",
            "8/5pk1/6p1/3P3p/2Q4P/6P1/5PK1/4q3 w - - 0 1",
            SideToMoveInference::AssumedFromBottom(Color::White),
        ),
        (
            "small_board_corner.png",
            "r2q1rk1/ppp2ppp/2np1n2/2b1p3/2B1P1b1/2NP1N2/PPP2PPP/R1BQ1RK1 w - - 0 1",
            SideToMoveInference::AssumedFromBottom(Color::White),
        ),
    ];

    let check = |name: &str, expected_fen: &str, expected_stm: SideToMoveInference| {
        let img = RgbaImage::from_file(fixture_path(name))
            .unwrap_or_else(|err| panic!("failed to load {name}: {err}"));

        // 1. Original White-bottom image.
        let res = recognize_image(&img, &classifier)
            .unwrap_or_else(|err| panic!("recognize_image failed on {name}: {err}"));
        assert_eq!(res.orientation.orientation, BoardOrientation::WhiteBottom);
        assert!(!res.orientation.ambiguous, "{name} should not be ambiguous");
        assert_eq!(res.side_to_move, expected_stm);
        assert!(res.is_legal(), "{name} should produce a legal draft");
        assert!(
            squares_where(&res, |sq| sq.repaired).is_empty(),
            "{name} should need zero legality repairs"
        );
        assert!(res.localization.is_some());
        assert!(res.board_rect.is_some());
        assert!(
            res.is_high_confidence(),
            "{name} should qualify as high-confidence for fast paste (overall={:.3}, loc={:?})",
            res.overall_confidence,
            res.localization.as_ref().map(|l| l.confidence)
        );
        assert_eq!(res.draft.to_fen(), expected_fen, "fixture {name}");

        // 2. Genuine Black-bottom perspective (squares rotated 180°, pieces upright) recovers the same
        //    FEN, except for a side to move that is only assumed from the side at the bottom.
        let (expected_fen, expected_stm) = match expected_stm {
            SideToMoveInference::AssumedFromBottom(_) => (
                expected_fen.replace(" w ", " b "),
                SideToMoveInference::AssumedFromBottom(Color::Black),
            ),
            told => (expected_fen.to_owned(), told),
        };
        let rect = res.board_rect.expect("board rect");
        let black_pov = flip_board_perspective_rgba(&img, rect);
        let res_black = recognize_image(&black_pov, &classifier)
            .unwrap_or_else(|err| panic!("recognize_image failed on Black-POV {name}: {err}"));
        assert_eq!(
            res_black.orientation.orientation,
            BoardOrientation::BlackBottom,
            "Black-POV {name} should detect BlackBottom"
        );
        assert!(
            !res_black.orientation.ambiguous,
            "Black-POV {name} should not be ambiguous"
        );
        assert_eq!(res_black.side_to_move, expected_stm, "Black-POV {name}");
        assert!(res_black.is_legal());
        assert!(
            squares_where(&res_black, |sq| sq.repaired).is_empty(),
            "Black-POV {name} should need zero legality repairs"
        );
        assert!(
            res_black.is_high_confidence(),
            "Black-POV {name} should qualify as high-confidence for fast paste (overall={:.3})",
            res_black.overall_confidence
        );
        assert_eq!(
            res_black.draft.to_fen(),
            expected_fen,
            "Black-POV fixture {name}"
        );
    };
    // All at once, because each picture takes seconds without optimisation.
    std::thread::scope(|scope| {
        for (name, expected_fen, expected_stm) in cases {
            let check = &check;
            scope.spawn(move || check(name, expected_fen, expected_stm));
        }
    });

    // 3. Verify manual crop entry point (`recognize_crop`) and `LazyPieceClassifier::recognize_image`.
    let img = RgbaImage::from_file(fixture_path("cropped_brown_startpos.png")).expect("fixture");
    let loc = localize_board(&img).expect("localize");
    let crop_res = recognize_crop(&img, loc.rect, &classifier, PostprocessOptions::default())
        .expect("recognize_crop");
    assert!(crop_res.localization.is_none());
    assert_eq!(crop_res.board_rect, Some(loc.rect));
    assert_eq!(
        crop_res.draft.to_fen(),
        "rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR b KQkq - 0 1"
    );

    let mut lazy = LazyPieceClassifier::new(bundled_model_path());
    assert!(!lazy.is_loaded());
    let lazy_res = lazy.recognize_image(&img).expect("lazy recognize_image");
    assert!(lazy.is_loaded());
    assert_eq!(lazy_res.draft, crop_res.draft);

    // Confirm PositionDraft::from_fen round-trip matches.
    let parsed = PositionDraft::from_fen_smart(&lazy_res.draft.to_fen(), CastlingMode::Standard)
        .expect("parse recognized FEN");
    assert_eq!(parsed, lazy_res.draft);

    // Confirm PieceClass <-> luft_core::Piece and BoardOrientation helpers.
    for cls in PieceClass::ALL {
        assert_eq!(PieceClass::from_piece(cls.to_piece()), cls);
    }
    assert_eq!(
        BoardOrientation::WhiteBottom.flipped(),
        BoardOrientation::BlackBottom
    );
    assert_eq!(
        BoardOrientation::BlackBottom.flipped(),
        BoardOrientation::WhiteBottom
    );
    assert_eq!(
        BoardOrientation::WhiteBottom.square_for_grid(0, 0),
        Some(Square::A8)
    );
    assert_eq!(
        BoardOrientation::BlackBottom.square_for_grid(0, 0),
        Some(Square::H1)
    );
    assert_eq!(BoardOrientation::WhiteBottom.square_for_grid(8, 0), None);
    assert_eq!(BoardOrientation::BlackBottom.square_for_grid(0, 8), None);
}

#[test]
fn is_high_confidence_needs_a_legal_position_sure_squares_and_a_clear_place() {
    // 1. Clean high-confidence opening position passes fast-paste gate.
    let clean = classification_from_fen(
        "rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR",
        BoardOrientation::WhiteBottom,
        0.97,
    );
    let clean_res = postprocess_classification(&clean);
    assert!(clean_res.is_high_confidence());

    // 2. Single low-confidence square fails fast-paste gate.
    let mut one_low = clean.clone();
    set_white_bottom_sq(
        &mut one_low,
        Square::E4,
        make_pred(&[
            (PieceClass::WhitePawn, 0.72),
            (PieceClass::WhiteBishop, 0.28),
        ]),
    );
    let one_low_res = postprocess_classification(&one_low);
    assert!(!squares_where(&one_low_res, |sq| sq.low_confidence).is_empty());
    assert!(!one_low_res.is_high_confidence());

    // 3. Legality-repaired square (e.g. back-rank pawn) fails fast-paste gate.
    let mut repaired = clean.clone();
    set_white_bottom_sq(
        &mut repaired,
        Square::A8,
        make_pred(&[(PieceClass::BlackPawn, 0.90), (PieceClass::BlackRook, 0.10)]),
    );
    let repaired_res = postprocess_classification(&repaired);
    assert!(!squares_where(&repaired_res, |sq| sq.repaired).is_empty());
    assert!(!repaired_res.is_high_confidence());

    // 4. Ambiguous orientation (symmetric pawnless endgame) fails fast-paste gate even at 0.99 conf.
    let ambiguous =
        classification_from_fen("8/8/3k4/8/8/4K3/8/8", BoardOrientation::WhiteBottom, 0.99);
    let ambiguous_res = postprocess_classification(&ambiguous);
    assert!(ambiguous_res.orientation.ambiguous);
    assert!(ambiguous_res.flagged_squares().is_empty());
    assert!(!ambiguous_res.is_high_confidence());

    // 5. Swapped kings and queens of unknown piece sets reach 0.94, so that is not enough.
    let borderline = classification_from_fen(
        "rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR",
        BoardOrientation::WhiteBottom,
        0.94,
    );
    let borderline_res = postprocess_classification(&borderline);
    assert_eq!(borderline_res.flagged_squares().len(), 64);
    assert!(!borderline_res.is_high_confidence());

    // 6. A board that was cut out one square off has a dark square on the right.
    let mut shifted_res = clean_res;
    shifted_res.light_on_right = false;
    assert!(!shifted_res.is_high_confidence());
}

#[test]
fn a_window_over_the_board_is_not_sure_and_its_squares_are_flagged() {
    let classifier = PieceClassifier::from_file(bundled_model_path()).expect("load classifier");
    let img = RgbaImage::from_file(fixture_path("cropped_brown_startpos.png")).expect("fixture");
    let rect = localize_board(&img).expect("localize").rect;
    // Hides the pieces on c1 to e2, and the empty squares c3 to e3.
    let (square_w, square_h) = (rect.width / 8, rect.height / 8);
    let (left, right) = (rect.x + 2 * square_w, rect.x + 5 * square_w);
    let mut rgba = img.as_rgba().to_vec();
    for y in rect.y + 5 * square_h..rect.bottom() {
        for x in left..right {
            let at = ((y * img.width() + x) * 4) as usize;
            rgba[at..at + 4].copy_from_slice(&[45, 45, 48, 255]);
        }
    }
    let covered = RgbaImage::from_rgba(img.width(), img.height(), rgba).expect("picture");
    let res = recognize_crop(&covered, rect, &classifier, PostprocessOptions::default())
        .expect("recognize_crop");
    assert!(!res.is_high_confidence());
    let flagged = res.flagged_squares();
    for square in [Square::C2, Square::D2, Square::E2, Square::C3, Square::D3] {
        assert!(flagged.contains(&square), "{square} in {flagged:?}");
    }
}

#[test]
#[ignore = "benchmark test; run with `cargo test -p luft-vision --release -- --ignored --nocapture`"]
fn benchmark_full_three_stage_recognition_latency() {
    use std::time::Instant;

    let t_load = Instant::now();
    let classifier = PieceClassifier::from_file(bundled_model_path()).expect("load classifier");
    let load_ms = t_load.elapsed().as_secs_f64() * 1000.0;

    let fixtures = [
        "cropped_brown_startpos.png",
        "cluttered_fullscreen_green.png",
        "textured_wood_embedded.jpg",
        "book_diagram_hatched.png",
        "small_board_corner.png",
    ];

    println!("Bundled LVIS model load: {load_ms:.2} ms");
    let mut total_sum_ms = 0.0_f64;
    let iters = 10_u32;

    for name in fixtures {
        let img = RgbaImage::from_file(fixture_path(name)).expect("load fixture");
        // Warmup
        let warm = recognize_image(&img, &classifier).expect("warmup recognize_image");
        assert!(warm.is_legal());

        let mut s1_ms = 0.0_f64;
        let mut s2_ms = 0.0_f64;
        let mut s3_ms = 0.0_f64;
        for _ in 0..iters {
            let t0 = Instant::now();
            let loc = localize_board(&img).expect("stage 1");
            let t1 = Instant::now();
            let cls = classifier.classify_board(&img, loc.rect).expect("stage 2");
            let t2 = Instant::now();
            let res = postprocess_classification(&cls);
            let t3 = Instant::now();
            assert!(res.is_legal());

            s1_ms += (t1 - t0).as_secs_f64() * 1000.0;
            s2_ms += (t2 - t1).as_secs_f64() * 1000.0;
            s3_ms += (t3 - t2).as_secs_f64() * 1000.0;
        }
        let n = f64::from(iters);
        let avg_s1 = s1_ms / n;
        let avg_s2 = s2_ms / n;
        let avg_s3 = s3_ms / n;
        let avg_total = avg_s1 + avg_s2 + avg_s3;
        total_sum_ms += avg_total;
        println!(
            "  {name:<32} ({}x{}): Stage1={avg_s1:5.2}ms  Stage2={avg_s2:6.2}ms  Stage3={avg_s3:4.2}ms  Total={avg_total:6.2}ms",
            img.width(),
            img.height(),
        );
    }

    let mean_ms = total_sum_ms / fixtures.len() as f64;
    println!("Mean full 3-stage recognition latency: {mean_ms:.2} ms (target < 250 ms)");
    if !cfg!(debug_assertions) {
        assert!(
            mean_ms < 250.0,
            "expected mean 3-stage release recognition latency < 250 ms, got {mean_ms:.2} ms"
        );
    }
}

//! Chess domain model, game tree, PGN/FEN, annotations, `Eval`, and move classification.
//!
//! This crate intentionally has no UI or threading dependencies.

pub mod annotate;
pub mod annotations;
pub mod chess;
pub mod draft;
pub mod error;
pub mod eval;
pub mod fen;
pub mod openings;
pub mod pgn;
pub mod report;
pub mod tree;

pub use annotate::{
    AUTO_TAG_COMMAND, AutoAnnotateOptions, AutoAnnotateSummary, ClassificationThresholds,
    DEFAULT_MAX_VARIATION_PLIES, MoveAnnotationOutcome, MoveAssessment, MoveClassification,
    PositionAnalysis, StripAutoAnnotationsSummary, annotate_move, annotate_nodes, classify_loss,
    classify_move, eval_for_terminal_position, expected_score_loss, format_auto_note,
    has_auto_annotations, saved_best_line, strip_auto_annotations,
};
pub use annotations::{BoardDrawing, CommentCommand, DrawingColor, Nag, NodeAnnotations};
pub use chess::{MoveRecord, NullMoveError, PositionState, standard_castle_king_dest};
pub use draft::{
    CHESS960_POSITION_COUNT, CastlingOption, DraftError, DraftValidationError, PositionDraft,
    PositionIssue, STANDARD_CHESS960_SP, scharnagl_backrank, scharnagl_sp_from_backrank,
};
pub use error::CoreError;
pub use eval::{
    CP_LOGISTIC_SLOPE, EngineKind, Eval, Score, ScoreBound, UciEval, UciScore, Wdl,
    cp_to_expected_score, detect_engine_kind, expected_score_to_cp,
};
pub use fen::{FenError, parse_fen, serialize_fen, serialize_fen_with_ep_mode};
pub use openings::{OpeningError, OpeningIndex, OpeningInfo, OpeningLoadStats, position_zobrist};
pub use pgn::{
    ParsedGames, PgnError, SkippedGames, apply_comment_to_annotations, parse_pgn, parse_pgn_bytes,
    parse_pgn_games, serialize_pgn, serialize_pgn_games,
};
pub use report::{GameReport, SideReport, game_report, move_accuracy};
pub use shakmaty::zobrist::Zobrist64;
pub use shakmaty::{
    Bitboard, Board, CastlingMode, CastlingSide, Color, EnPassantMode, File, KnownOutcome, Move,
    Outcome, Piece, Rank, Role, Square,
};
pub use tree::{GameNode, GameTree, NodeId};

/// Crate name identifier used for workspace linkage checks.
pub const CRATE_NAME: &str = "luft-core";

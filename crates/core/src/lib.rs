//! Chess domain model, game tree, PGN/FEN, annotations, `Eval`, and move classification.
//!
//! This crate intentionally has no UI or threading dependencies.

pub mod annotations;
pub mod chess;
pub mod error;
pub mod eval;
pub mod fen;
pub mod pgn;
pub mod tree;

pub use annotations::{BoardDrawing, CommentCommand, DrawingColor, Nag, NodeAnnotations};
pub use chess::{MoveRecord, PositionState, standard_castle_king_dest};
pub use error::CoreError;
pub use eval::{
    CP_LOGISTIC_SLOPE, EngineKind, Eval, Score, ScoreBound, UciEval, UciScore, Wdl,
    cp_to_expected_score, detect_engine_kind,
};
pub use fen::{FenError, parse_fen, serialize_fen, serialize_fen_with_ep_mode};
pub use pgn::{
    PgnError, apply_comment_to_annotations, parse_pgn, parse_pgn_bytes, parse_pgn_games,
    serialize_pgn, serialize_pgn_games,
};
pub use shakmaty::{
    CastlingMode, Color, EnPassantMode, File, KnownOutcome, Move, Outcome, Piece, Rank, Role,
    Square,
};
pub use tree::{GameNode, GameTree, NodeId};

/// Crate name identifier used for workspace linkage checks.
pub const CRATE_NAME: &str = "luft-core";

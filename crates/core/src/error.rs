//! Typed error definitions for `luft-core`.

use shakmaty::{Role, Square};
use thiserror::Error;

use crate::fen::FenError;
use crate::pgn::PgnError;
use crate::tree::NodeId;

/// Errors returned by chess rule validation, FEN/PGN parsing, and game-tree operations.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum CoreError {
    #[error("game-tree node `{0}` does not exist")]
    InvalidNodeId(NodeId),

    #[error("cannot delete the root node of a game tree")]
    CannotDeleteRoot,

    #[error("illegal move from {from} to {to}{}", format_promotion(*.promotion))]
    IllegalMove {
        from: Square,
        to: Square,
        promotion: Option<Role>,
    },

    #[error("illegal or malformed UCI move `{0}`")]
    IllegalUciMove(String),

    #[error("illegal or malformed SAN move `{0}`")]
    IllegalSanMove(String),

    #[error("invalid FEN: {0}")]
    InvalidFen(#[from] FenError),

    #[error("invalid PGN: {0}")]
    InvalidPgn(#[from] PgnError),
}

fn format_promotion(promotion: Option<Role>) -> String {
    match promotion {
        Some(role) => format!(" (promotion={})", role.char()),
        None => String::new(),
    }
}

//! Offline 2D chessboard vision crate for Luft.
//!
//! Pure, UI-free, thread-free library providing:
//! - Stage 1: Classical 2D board localization and 64-square tile extraction.
//! - Stage 2: Minimal pure-Rust CPU CNN piece classification (`64 × 13` softmax probabilities).
//! - Stage 3: Chess priors, orientation inference, constrained legality repair, side to move from
//!   a check or the marked last move, and auto-pruned castling candidates into a
//!   [`luft_core::PositionDraft`].

mod board_layer;
mod classify;
mod cnn;
mod error;
mod image_buf;
mod last_move;
mod localize;
mod postprocess;
mod tiles;

pub use classify::{
    BoardClassification, LazyPieceClassifier, PieceClass, PieceClassifier, SquarePredictions,
};
pub use cnn::{LvisModel, NUM_PIECE_CLASSES, softmax_13};
pub use error::VisionError;
pub use image_buf::{BoardRect, MIN_IMAGE_SIDE, RgbaImage};
pub use localize::{
    BoardCandidate, CheckerboardPolarity, LocalizationResult, localize_board, localize_boards,
};
pub use postprocess::{
    BoardOrientation, DEFAULT_LOW_CONFIDENCE_THRESHOLD, FAST_PASTE_MIN_OVERALL_CONFIDENCE,
    OrientationEstimate, PostprocessOptions, RecognitionResult, RepairReason, SideToMoveInference,
    SquareRecognition, postprocess_classification_with_options, recognize_boards, recognize_crop,
    recognize_image, recognize_image_with_options,
};
pub use tiles::{RgbTile, extract_64_tiles};

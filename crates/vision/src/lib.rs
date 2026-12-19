//! Offline 2D chessboard vision crate for Luft.
//!
//! Pure, UI-free, thread-free library providing Stage 1 2D board localization,
//! 64-square tile extraction, and Stage 2 pure-Rust CPU CNN piece classification
//! (with Stage 3 chess-prior orientation & legality repair arriving in M12.4).

mod classify;
mod cnn;
mod error;
mod image_buf;
mod localize;
mod tiles;

pub use classify::{
    BoardClassification, DEFAULT_MODEL_FILENAME, DEFAULT_MODEL_REL_PATH, LazyPieceClassifier,
    PieceClass, PieceClassifier, SquarePredictions,
};
pub use cnn::{LvisModel, NUM_PIECE_CLASSES, softmax_13};
pub use error::VisionError;
pub use image_buf::{BoardRect, MIN_IMAGE_SIDE, RgbaImage};
pub use localize::{BoardCandidate, CheckerboardPolarity, LocalizationResult, localize_board};
pub use tiles::{RgbTile, extract_64_tiles};

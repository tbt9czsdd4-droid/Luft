//! Offline 2D chessboard vision crate for Luft.
//!
//! Pure, UI-free, thread-free library providing Stage 1 2D board localization
//! and 64-square tile extraction (with CNN piece inference and chess-prior
//! post-processing arriving in subsequent M12 tasks).

mod error;
mod image_buf;
mod localize;
mod tiles;

pub use error::VisionError;
pub use image_buf::{BoardRect, MIN_IMAGE_SIDE, RgbaImage};
pub use localize::{BoardCandidate, CheckerboardPolarity, LocalizationResult, localize_board};
pub use tiles::{RgbTile, extract_64_tiles};

//! Error types for offline chessboard vision.

use std::path::PathBuf;

use thiserror::Error;

/// Errors returned by image loading, board localization, tile extraction, and CNN inference.
#[derive(Debug, Error)]
pub enum VisionError {
    /// Image dimensions are zero or overflow pixel buffer arithmetic.
    #[error("invalid image dimensions {width}x{height}")]
    InvalidImageDimensions { width: u32, height: u32 },

    /// Raw RGBA buffer length does not match `width * height * 4`.
    #[error("RGBA buffer length mismatch: expected {expected} bytes, got {actual}")]
    BufferLengthMismatch { expected: usize, actual: usize },

    /// Image is too small to contain an 8x8 chessboard.
    #[error("image is too small ({width}x{height}); minimum side is {min_side} px")]
    ImageTooSmall {
        width: u32,
        height: u32,
        min_side: u32,
    },

    /// Requested crop or tile parameters are invalid.
    #[error("invalid board rectangle {x},{y} {width}x{height} for image {img_width}x{img_height}")]
    InvalidBoardRect {
        x: u32,
        y: u32,
        width: u32,
        height: u32,
        img_width: u32,
        img_height: u32,
    },

    /// Requested tile output dimension is zero.
    #[error("tile size must be greater than zero")]
    InvalidTileSize,

    /// Reading an image file from disk failed.
    #[error("failed to read image file {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    /// Decoding encoded image bytes (PNG/JPEG/WebP) failed.
    #[error("failed to decode image: {0}")]
    Decode(String),

    /// No plausible 8x8 chessboard could be localized in the image.
    #[error("no chessboard detected in image (best candidate score {best_score:.2})")]
    BoardNotFound { best_score: f32 },

    /// Reading a vision model file from disk failed (e.g. missing weights).
    #[error("failed to read vision model {path}: {source}")]
    ModelIo {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    /// The bundled or supplied vision model file is malformed, corrupt, or unsupported.
    #[error("invalid vision model: {0}")]
    InvalidModel(String),

    /// Tile count passed to 64-square classification did not equal 64.
    #[error("expected 64 square tiles for board classification, got {actual}")]
    Expected64Tiles { actual: usize },

    /// Tile resolution did not match what the loaded vision model requires.
    #[error("tile size mismatch: model expects {expected}x{expected}, got {actual}x{actual}")]
    TileSizeMismatch { expected: u32, actual: u32 },
}

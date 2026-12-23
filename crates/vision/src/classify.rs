//! 64-square chess piece classification and lazy model loading.

use std::path::{Path, PathBuf};

use luft_core::{Color, Piece, Role};

use crate::cnn::{LvisModel, NUM_PIECE_CLASSES, softmax_13};
use crate::{BoardRect, RgbTile, RgbaImage, VisionError, extract_64_tiles};

/// The 13 output classes predicted for every board square (`Empty` + 12 chess pieces).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum PieceClass {
    Empty = 0,
    WhitePawn = 1,
    WhiteKnight = 2,
    WhiteBishop = 3,
    WhiteRook = 4,
    WhiteQueen = 5,
    WhiteKing = 6,
    BlackPawn = 7,
    BlackKnight = 8,
    BlackBishop = 9,
    BlackRook = 10,
    BlackQueen = 11,
    BlackKing = 12,
}

impl PieceClass {
    /// All 13 classes in canonical model index order (`".PNBRQKpnbrqk"`).
    pub const ALL: [Self; NUM_PIECE_CLASSES] = [
        Self::Empty,
        Self::WhitePawn,
        Self::WhiteKnight,
        Self::WhiteBishop,
        Self::WhiteRook,
        Self::WhiteQueen,
        Self::WhiteKing,
        Self::BlackPawn,
        Self::BlackKnight,
        Self::BlackBishop,
        Self::BlackRook,
        Self::BlackQueen,
        Self::BlackKing,
    ];

    /// Canonical class index in `0..13`.
    #[must_use]
    pub const fn index(self) -> usize {
        self as usize
    }

    /// Whether this class represents an empty square.
    #[must_use]
    pub const fn is_empty(self) -> bool {
        matches!(self, Self::Empty)
    }

    /// Whether this class represents a White piece.
    #[must_use]
    pub const fn is_white(self) -> bool {
        matches!(
            self,
            Self::WhitePawn
                | Self::WhiteKnight
                | Self::WhiteBishop
                | Self::WhiteRook
                | Self::WhiteQueen
                | Self::WhiteKing
        )
    }

    /// Convert to a `luft_core::Piece` (`None` for [`Self::Empty`]).
    #[must_use]
    pub const fn to_piece(self) -> Option<Piece> {
        let role = match self {
            Self::Empty => return None,
            Self::WhitePawn | Self::BlackPawn => Role::Pawn,
            Self::WhiteKnight | Self::BlackKnight => Role::Knight,
            Self::WhiteBishop | Self::BlackBishop => Role::Bishop,
            Self::WhiteRook | Self::BlackRook => Role::Rook,
            Self::WhiteQueen | Self::BlackQueen => Role::Queen,
            Self::WhiteKing | Self::BlackKing => Role::King,
        };
        let color = if self.is_white() {
            Color::White
        } else {
            Color::Black
        };
        Some(Piece { color, role })
    }

    /// Class of an optional `luft_core::Piece`, the inverse of [`Self::to_piece`].
    #[must_use]
    pub fn from_piece(piece: Option<Piece>) -> Self {
        Self::ALL
            .into_iter()
            .find(|class| class.to_piece() == piece)
            .unwrap_or(Self::Empty)
    }
}

/// Softmax probability distribution over the 13 piece classes for a single square.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SquarePredictions {
    /// Softmax probabilities indexed by [`PieceClass::index`], summing to ~1.0.
    pub probs: [f32; NUM_PIECE_CLASSES],
}

impl SquarePredictions {
    /// Probability assigned to `class`.
    #[must_use]
    pub const fn prob(&self, class: PieceClass) -> f32 {
        self.probs[class.index()]
    }

    /// Highest-probability class (`argmax`).
    #[must_use]
    pub fn top_class(&self) -> PieceClass {
        let mut best_idx = 0_usize;
        let mut best_val = self.probs[0];
        for (idx, &val) in self.probs.iter().enumerate().skip(1) {
            if val > best_val {
                best_val = val;
                best_idx = idx;
            }
        }
        PieceClass::ALL[best_idx]
    }

    /// Second-highest class and its probability (useful for ambiguity/confidence scoring).
    #[must_use]
    pub fn second_best(&self) -> (PieceClass, f32) {
        let top = self.top_class().index();
        let mut best_idx = usize::from(top == 0);
        let mut best_val = f32::NEG_INFINITY;
        for (idx, &val) in self.probs.iter().enumerate() {
            if idx != top && val > best_val {
                best_val = val;
                best_idx = idx;
            }
        }
        (PieceClass::ALL[best_idx], best_val)
    }
}

/// `64 × 13` softmax probabilities for an 8x8 board in row-major image order
/// (`row 0` = top rank in image, `col 0` = left file in image).
#[derive(Debug, Clone, PartialEq)]
pub struct BoardClassification {
    /// Row-major predictions for all 64 squares (`idx = row * 8 + col`).
    pub squares: Box<[SquarePredictions; 64]>,
    /// Tile resolution used during classification.
    pub tile_size: u32,
}

/// Top-1 probability below which [`PieceClassifier::classify_64_tiles`] runs a second
/// horizontally-flipped forward pass and averages logits (selective flip-TTA).
const FLIP_TTA_CONFIDENCE_THRESHOLD: f32 = 0.92;

/// Loaded 64-square chess piece classifier backed by [`LvisModel`].
#[derive(Debug, Clone)]
pub struct PieceClassifier {
    model: LvisModel,
}

impl PieceClassifier {
    /// Load a classifier from an `.lvis` model file on disk.
    pub fn from_file(path: impl AsRef<Path>) -> Result<Self, VisionError> {
        Ok(Self {
            model: LvisModel::from_file(path)?,
        })
    }

    /// Square tile side required by the loaded model (e.g. `48`).
    #[must_use]
    pub const fn tile_size(&self) -> u32 {
        self.model.tile_size()
    }

    /// Run a 64-tile CPU forward pass (with selective horizontal-flip TTA on uncertain squares),
    /// returning `64 × 13` softmax probabilities.
    pub fn classify_64_tiles(&self, tiles: &[RgbTile]) -> Result<BoardClassification, VisionError> {
        if tiles.len() != 64 {
            return Err(VisionError::Expected64Tiles {
                actual: tiles.len(),
            });
        }
        let expected_size = self.model.tile_size();
        for tile in tiles {
            if tile.size() != expected_size {
                return Err(VisionError::TileSizeMismatch {
                    expected: expected_size,
                    actual: tile.size(),
                });
            }
        }

        let mut scratch = self.model.new_scratch();
        let mut squares = Box::new(
            [SquarePredictions {
                probs: [0.0; NUM_PIECE_CLASSES],
            }; 64],
        );

        for (slot, tile) in squares.iter_mut().zip(tiles.iter()) {
            let logits = self.model.forward_tile_logits(tile, &mut scratch)?;
            let mut probs = softmax_13(logits);
            let top_prob = probs.iter().copied().fold(0.0_f32, f32::max);
            if top_prob < FLIP_TTA_CONFIDENCE_THRESHOLD {
                let flipped = tile.flipped_horizontal();
                let flip_logits = self.model.forward_tile_logits(&flipped, &mut scratch)?;
                let mut avg_logits = [0.0_f32; NUM_PIECE_CLASSES];
                for i in 0..NUM_PIECE_CLASSES {
                    avg_logits[i] = 0.5 * (logits[i] + flip_logits[i]);
                }
                probs = softmax_13(avg_logits);
            }
            slot.probs = probs;
        }

        Ok(BoardClassification {
            squares,
            tile_size: expected_size,
        })
    }

    /// Extract 64 tiles from `rect` inside `image` and classify them in one call.
    pub fn classify_board(
        &self,
        image: &RgbaImage,
        rect: BoardRect,
    ) -> Result<BoardClassification, VisionError> {
        let tiles = extract_64_tiles(image, rect, self.tile_size())?;
        self.classify_64_tiles(&tiles)
    }
}

/// Lazily loaded piece classifier that defers reading and validating `.lvis` weights
/// from disk until the first classification request, keeping app startup fast.
#[derive(Debug, Clone)]
pub struct LazyPieceClassifier {
    model_path: PathBuf,
    loaded: Option<PieceClassifier>,
}

impl LazyPieceClassifier {
    /// Create a lazy classifier pointing at `model_path` without touching the filesystem.
    #[must_use]
    pub fn new(model_path: impl Into<PathBuf>) -> Self {
        Self {
            model_path: model_path.into(),
            loaded: None,
        }
    }

    /// Whether the weights have already been loaded into memory.
    #[must_use]
    pub const fn is_loaded(&self) -> bool {
        self.loaded.is_some()
    }

    /// Load weights on first call, returning a reference to the loaded classifier.
    pub fn ensure_loaded(&mut self) -> Result<&PieceClassifier, VisionError> {
        if self.loaded.is_none() {
            let classifier = PieceClassifier::from_file(&self.model_path)?;
            self.loaded = Some(classifier);
        }
        // INVARIANT: `self.loaded` was just populated above if it was `None`.
        self.loaded.as_ref().ok_or_else(|| {
            VisionError::InvalidModel("lazy classifier failed to retain loaded model".to_owned())
        })
    }

    /// Lazily load weights if needed and run the full Stages 1–3 recognition pipeline.
    pub fn recognize_image(
        &mut self,
        image: &RgbaImage,
    ) -> Result<crate::RecognitionResult, VisionError> {
        let classifier = self.ensure_loaded()?;
        crate::recognize_image(image, classifier)
    }

    /// Lazily load weights if needed and run Stages 2–3 recognition on an explicit crop rectangle.
    pub fn recognize_crop(
        &mut self,
        image: &RgbaImage,
        rect: BoardRect,
        options: crate::PostprocessOptions,
    ) -> Result<crate::RecognitionResult, VisionError> {
        let classifier = self.ensure_loaded()?;
        crate::recognize_crop(image, rect, classifier, options)
    }
}

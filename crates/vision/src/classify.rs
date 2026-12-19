//! 64-square chess piece classification and lazy model loading.

use std::path::{Path, PathBuf};

use luft_core::{Color, Piece, Role};

use crate::cnn::{LvisModel, NUM_PIECE_CLASSES, softmax_13};
use crate::{BoardRect, RgbTile, RgbaImage, VisionError, extract_64_tiles};

/// Default bundled vision model filename inside `assets/models/`.
pub const DEFAULT_MODEL_FILENAME: &str = "chess_piece_cnn_v1.lvis";

/// Default bundled vision model path relative to Luft's `assets/` root.
pub const DEFAULT_MODEL_REL_PATH: &str = "models/chess_piece_cnn_v1.lvis";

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

    /// Map a canonical class index in `0..13` back to `PieceClass`.
    #[must_use]
    pub const fn from_index(idx: usize) -> Option<Self> {
        if idx < NUM_PIECE_CLASSES {
            Some(Self::ALL[idx])
        } else {
            None
        }
    }

    /// FEN piece character (`'.'` for empty, uppercase for White, lowercase for Black).
    #[must_use]
    pub const fn fen_char(self) -> char {
        match self {
            Self::Empty => '.',
            Self::WhitePawn => 'P',
            Self::WhiteKnight => 'N',
            Self::WhiteBishop => 'B',
            Self::WhiteRook => 'R',
            Self::WhiteQueen => 'Q',
            Self::WhiteKing => 'K',
            Self::BlackPawn => 'p',
            Self::BlackKnight => 'n',
            Self::BlackBishop => 'b',
            Self::BlackRook => 'r',
            Self::BlackQueen => 'q',
            Self::BlackKing => 'k',
        }
    }

    /// Parse a single FEN piece character (`'.'` or `PNBRQKpnbrqk`).
    #[must_use]
    pub const fn from_fen_char(ch: char) -> Option<Self> {
        match ch {
            '.' => Some(Self::Empty),
            'P' => Some(Self::WhitePawn),
            'N' => Some(Self::WhiteKnight),
            'B' => Some(Self::WhiteBishop),
            'R' => Some(Self::WhiteRook),
            'Q' => Some(Self::WhiteQueen),
            'K' => Some(Self::WhiteKing),
            'p' => Some(Self::BlackPawn),
            'n' => Some(Self::BlackKnight),
            'b' => Some(Self::BlackBishop),
            'r' => Some(Self::BlackRook),
            'q' => Some(Self::BlackQueen),
            'k' => Some(Self::BlackKing),
            _ => None,
        }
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

    /// Whether this class represents a Black piece.
    #[must_use]
    pub const fn is_black(self) -> bool {
        matches!(
            self,
            Self::BlackPawn
                | Self::BlackKnight
                | Self::BlackBishop
                | Self::BlackRook
                | Self::BlackQueen
                | Self::BlackKing
        )
    }

    /// Convert to a `luft_core::Piece` (`None` for [`Self::Empty`]).
    #[must_use]
    pub const fn to_piece(self) -> Option<Piece> {
        match self {
            Self::Empty => None,
            Self::WhitePawn => Some(Piece {
                color: Color::White,
                role: Role::Pawn,
            }),
            Self::WhiteKnight => Some(Piece {
                color: Color::White,
                role: Role::Knight,
            }),
            Self::WhiteBishop => Some(Piece {
                color: Color::White,
                role: Role::Bishop,
            }),
            Self::WhiteRook => Some(Piece {
                color: Color::White,
                role: Role::Rook,
            }),
            Self::WhiteQueen => Some(Piece {
                color: Color::White,
                role: Role::Queen,
            }),
            Self::WhiteKing => Some(Piece {
                color: Color::White,
                role: Role::King,
            }),
            Self::BlackPawn => Some(Piece {
                color: Color::Black,
                role: Role::Pawn,
            }),
            Self::BlackKnight => Some(Piece {
                color: Color::Black,
                role: Role::Knight,
            }),
            Self::BlackBishop => Some(Piece {
                color: Color::Black,
                role: Role::Bishop,
            }),
            Self::BlackRook => Some(Piece {
                color: Color::Black,
                role: Role::Rook,
            }),
            Self::BlackQueen => Some(Piece {
                color: Color::Black,
                role: Role::Queen,
            }),
            Self::BlackKing => Some(Piece {
                color: Color::Black,
                role: Role::King,
            }),
        }
    }

    /// Convert an optional `luft_core::Piece` into its canonical [`PieceClass`].
    #[must_use]
    pub const fn from_piece(piece: Option<Piece>) -> Self {
        match piece {
            None => Self::Empty,
            Some(Piece {
                color: Color::White,
                role: Role::Pawn,
            }) => Self::WhitePawn,
            Some(Piece {
                color: Color::White,
                role: Role::Knight,
            }) => Self::WhiteKnight,
            Some(Piece {
                color: Color::White,
                role: Role::Bishop,
            }) => Self::WhiteBishop,
            Some(Piece {
                color: Color::White,
                role: Role::Rook,
            }) => Self::WhiteRook,
            Some(Piece {
                color: Color::White,
                role: Role::Queen,
            }) => Self::WhiteQueen,
            Some(Piece {
                color: Color::White,
                role: Role::King,
            }) => Self::WhiteKing,
            Some(Piece {
                color: Color::Black,
                role: Role::Pawn,
            }) => Self::BlackPawn,
            Some(Piece {
                color: Color::Black,
                role: Role::Knight,
            }) => Self::BlackKnight,
            Some(Piece {
                color: Color::Black,
                role: Role::Bishop,
            }) => Self::BlackBishop,
            Some(Piece {
                color: Color::Black,
                role: Role::Rook,
            }) => Self::BlackRook,
            Some(Piece {
                color: Color::Black,
                role: Role::Queen,
            }) => Self::BlackQueen,
            Some(Piece {
                color: Color::Black,
                role: Role::King,
            }) => Self::BlackKing,
        }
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

    /// Probability of the highest-ranked class.
    #[must_use]
    pub fn top_prob(&self) -> f32 {
        self.prob(self.top_class())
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

impl BoardClassification {
    /// Fetch predictions for `(row, col)` where `row` and `col` are in `0..8`.
    #[must_use]
    pub fn square(&self, row: usize, col: usize) -> Option<&SquarePredictions> {
        if row < 8 && col < 8 {
            Some(&self.squares[row * 8 + col])
        } else {
            None
        }
    }

    /// Raw argmax FEN piece-placement field (assuming top row = rank 8, left col = file a),
    /// prior to Stage 3 orientation inference and legality repair.
    #[must_use]
    pub fn naive_piece_placement_fen(&self) -> String {
        let mut out = String::with_capacity(71);
        for row in 0..8_usize {
            if row > 0 {
                out.push('/');
            }
            let mut empty_run = 0_u8;
            for col in 0..8_usize {
                let cls = self.squares[row * 8 + col].top_class();
                if cls.is_empty() {
                    empty_run += 1;
                } else {
                    if empty_run > 0 {
                        out.push(char::from(b'0' + empty_run));
                        empty_run = 0;
                    }
                    out.push(cls.fen_char());
                }
            }
            if empty_run > 0 {
                out.push(char::from(b'0' + empty_run));
            }
        }
        out
    }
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

    /// Load a classifier from in-memory `.lvis` bytes.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, VisionError> {
        Ok(Self {
            model: LvisModel::from_bytes(bytes)?,
        })
    }

    /// Underlying validated CNN model.
    #[must_use]
    pub const fn model(&self) -> &LvisModel {
        &self.model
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

    /// Configured `.lvis` model file path.
    #[must_use]
    pub fn model_path(&self) -> &Path {
        &self.model_path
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

    /// Lazily load weights if needed and classify 64 extracted square tiles.
    pub fn classify_64_tiles(
        &mut self,
        tiles: &[RgbTile],
    ) -> Result<BoardClassification, VisionError> {
        self.ensure_loaded()?.classify_64_tiles(tiles)
    }

    /// Lazily load weights if needed, extract 64 tiles from `rect`, and classify them.
    pub fn classify_board(
        &mut self,
        image: &RgbaImage,
        rect: BoardRect,
    ) -> Result<BoardClassification, VisionError> {
        self.ensure_loaded()?.classify_board(image, rect)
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

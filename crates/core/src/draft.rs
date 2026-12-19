//! Pure, UI-free mutable position builder, Chess960 Scharnagl generator,
//! live FEN serializer, and legality validator for the Board Editor.

use std::fmt;
use std::num::NonZeroU32;

use shakmaty::fen::Fen;
use shakmaty::{
    Bitboard, Board, CastlingMode, CastlingSide, Chess, Color, EnPassantMode, File, FromSetup,
    Piece, Position, PositionErrorKinds, Rank, Role, Setup, Square,
};
use thiserror::Error;

use crate::chess::PositionState;
use crate::fen::{FenError, parse_fen_setup};

/// Total number of Chess960 (Fischer Random) starting positions.
pub const CHESS960_POSITION_COUNT: u16 = 960;

/// Scharnagl starting position index of standard chess (`RNBQKBNR`).
pub const STANDARD_CHESS960_SP: u16 = 518;

/// Scharnagl knight placement table for the 10 combinations `C(5, 2)`.
const KNIGHT_PAIRS: [(usize, usize); 10] = [
    (0, 1),
    (0, 2),
    (0, 3),
    (0, 4),
    (1, 2),
    (1, 3),
    (1, 4),
    (2, 3),
    (2, 4),
    (3, 4),
];

/// Errors returned by [`PositionDraft`] constructors and Chess960 generators.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum DraftError {
    #[error("Chess960 starting position index {0} is out of range (expected 0..=959)")]
    InvalidChess960Sp(u16),

    #[error("invalid FEN: {0}")]
    InvalidFen(#[from] FenError),
}

/// Specific chess-rule violation detected when validating a [`PositionDraft`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PositionIssue {
    EmptyBoard,
    MissingKing { white: bool, black: bool },
    TooManyKings { white: u32, black: u32 },
    PawnsOnBackrank { squares: Vec<Square> },
    AdjacentKings,
    OppositeCheck { in_check: Color, turn: Color },
    InvalidCastlingRights { mode: CastlingMode },
    InvalidEnPassant { square: Square },
    ImpossibleCheck,
    TooMuchMaterial { detail: String },
    Other(String),
}

impl fmt::Display for PositionIssue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyBoard => f.write_str("board has no pieces"),
            Self::MissingKing {
                white: true,
                black: true,
            } => f.write_str("both White and Black are missing a king"),
            Self::MissingKing {
                white: true,
                black: false,
            } => f.write_str("White is missing a king"),
            Self::MissingKing {
                white: false,
                black: true,
            } => f.write_str("Black is missing a king"),
            Self::MissingKing {
                white: false,
                black: false,
            } => f.write_str("a king is missing"),
            Self::TooManyKings { white, black } => match (*white > 1, *black > 1) {
                (true, true) => write!(
                    f,
                    "both sides have too many kings (White: {white}, Black: {black})"
                ),
                (true, false) => write!(f, "White has {white} kings (must have exactly 1)"),
                (false, true) => write!(f, "Black has {black} kings (must have exactly 1)"),
                (false, false) => f.write_str("a player has too many kings"),
            },
            Self::PawnsOnBackrank { squares } => {
                if squares.is_empty() {
                    f.write_str("pawns cannot be placed on rank 1 or rank 8")
                } else {
                    let list: Vec<String> = squares.iter().map(ToString::to_string).collect();
                    write!(
                        f,
                        "pawns cannot be placed on rank 1 or rank 8 (found on {})",
                        list.join(", ")
                    )
                }
            }
            Self::AdjacentKings => f.write_str("kings cannot be on adjacent squares"),
            Self::OppositeCheck { in_check, turn } => write!(
                f,
                "{} king is in check, but it is {}'s turn to move",
                color_name(*in_check),
                color_name(*turn)
            ),
            Self::InvalidCastlingRights { mode } => {
                if *mode == CastlingMode::Standard {
                    f.write_str(
                        "castling rights do not match the king and rook positions \
                         (standard chess requires kings on e1/e8 and rooks on a1/h1/a8/h8)",
                    )
                } else {
                    f.write_str("castling rights do not match the king and rook positions")
                }
            }
            Self::InvalidEnPassant { square } => write!(
                f,
                "en passant square '{square}' is invalid for this position"
            ),
            Self::ImpossibleCheck => {
                f.write_str("check configuration is impossible in a legal chess position")
            }
            Self::TooMuchMaterial { detail } => f.write_str(detail),
            Self::Other(msg) => f.write_str(msg),
        }
    }
}

/// Legality validation failure for a [`PositionDraft`], containing one or more specific issues.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub struct DraftValidationError {
    issues: Vec<PositionIssue>,
}

impl DraftValidationError {
    /// All specific issues preventing this draft from being a legal chess position.
    pub fn issues(&self) -> &[PositionIssue] {
        &self.issues
    }

    /// The primary (first) human-readable issue message, suited for single-line UI banners.
    pub fn primary_message(&self) -> String {
        self.issues
            .first()
            .map(ToString::to_string)
            .unwrap_or_else(|| "position is not legal".to_string())
    }
}

impl fmt::Display for DraftValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.issues.is_empty() {
            return f.write_str("position is not legal");
        }
        for (idx, issue) in self.issues.iter().enumerate() {
            if idx > 0 {
                f.write_str("; ")?;
            }
            write!(f, "{issue}")?;
        }
        Ok(())
    }
}

/// A castling right option exposed by [`PositionDraft::castling_options`] for editor UI checkboxes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CastlingOption {
    pub color: Color,
    pub side: CastlingSide,
    pub rook_square: Square,
    /// Whether the current board layout permits toggling this castling right.
    pub available: bool,
    /// Whether this castling right is currently enabled on the draft.
    pub enabled: bool,
}

impl CastlingOption {
    /// FEN symbol representing this castling option (`K`/`Q`/`k`/`q` in Standard mode,
    /// or the rook's Shredder file letter `A`..`H`/`a`..`h` in Chess960 mode).
    pub fn fen_char(&self, mode: CastlingMode) -> char {
        match mode {
            CastlingMode::Standard => match (self.color, self.side) {
                (Color::White, CastlingSide::KingSide) => 'K',
                (Color::White, CastlingSide::QueenSide) => 'Q',
                (Color::Black, CastlingSide::KingSide) => 'k',
                (Color::Black, CastlingSide::QueenSide) => 'q',
            },
            CastlingMode::Chess960 => {
                let lower = self.rook_square.file().char();
                match self.color {
                    Color::White => lower.to_ascii_uppercase(),
                    Color::Black => lower,
                }
            }
        }
    }
}

/// Generate the back-rank piece order (`a`..`h`) for Scharnagl Chess960 index `sp` (`0..=959`).
pub fn scharnagl_backrank(sp: u16) -> Result<[Role; 8], DraftError> {
    if sp >= CHESS960_POSITION_COUNT {
        return Err(DraftError::InvalidChess960Sp(sp));
    }

    let mut backrank = [None; 8];

    // 1. Light-squared bishop (files b=1, d=3, f=5, h=7 on rank 1).
    let b1 = usize::from(sp % 4);
    let n2 = sp / 4;
    backrank[2 * b1 + 1] = Some(Role::Bishop);

    // 2. Dark-squared bishop (files a=0, c=2, e=4, g=6 on rank 1).
    let b2 = usize::from(n2 % 4);
    let n3 = n2 / 4;
    backrank[2 * b2] = Some(Role::Bishop);

    // 3. Queen on the q-th remaining empty square (0..6).
    let q = usize::from(n3 % 6);
    let n4 = usize::from(n3 / 6);
    place_in_nth_empty(&mut backrank, q, Role::Queen);

    // 4. Two knights on the remaining 5 empty squares according to Scharnagl's table.
    let (k1, k2) = KNIGHT_PAIRS[n4];
    // Place the higher index first so the lower index does not shift.
    place_in_nth_empty(&mut backrank, k2, Role::Knight);
    place_in_nth_empty(&mut backrank, k1, Role::Knight);

    // 5. Remaining 3 empty squares hold Rook, King, Rook from left to right.
    place_in_nth_empty(&mut backrank, 0, Role::Rook);
    place_in_nth_empty(&mut backrank, 0, Role::King);
    place_in_nth_empty(&mut backrank, 0, Role::Rook);

    let mut result = [Role::Pawn; 8];
    for (dst, src) in result.iter_mut().zip(backrank) {
        if let Some(role) = src {
            *dst = role;
        }
    }
    Ok(result)
}

/// Compute the Scharnagl Chess960 index (`0..=959`) for a valid Chess960 back-rank arrangement,
/// returning `None` if the back rank violates Chess960 starting rules.
pub fn scharnagl_sp_from_backrank(backrank: &[Role; 8]) -> Option<u16> {
    let mut light_bishop: Option<usize> = None;
    let mut dark_bishop: Option<usize> = None;
    let mut queen: Option<usize> = None;
    let mut knights = Vec::with_capacity(2);
    let mut rooks = Vec::with_capacity(2);
    let mut king: Option<usize> = None;

    for (file, &role) in backrank.iter().enumerate() {
        match role {
            Role::Bishop => {
                if file % 2 == 1 {
                    if light_bishop.is_some() {
                        return None;
                    }
                    light_bishop = Some(file);
                } else {
                    if dark_bishop.is_some() {
                        return None;
                    }
                    dark_bishop = Some(file);
                }
            }
            Role::Queen => {
                if queen.is_some() {
                    return None;
                }
                queen = Some(file);
            }
            Role::Knight => knights.push(file),
            Role::Rook => rooks.push(file),
            Role::King => {
                if king.is_some() {
                    return None;
                }
                king = Some(file);
            }
            Role::Pawn => return None,
        }
    }

    let b1_file = light_bishop?;
    let b2_file = dark_bishop?;
    let q_file = queen?;
    let king_file = king?;
    if knights.len() != 2 || rooks.len() != 2 {
        return None;
    }
    if !(rooks[0] < king_file && king_file < rooks[1]) {
        return None;
    }

    let b1 = (b1_file - 1) / 2;
    let b2 = b2_file / 2;

    // Queen's index among the 6 non-bishop squares.
    let mut q_idx = 0usize;
    for (file, &role) in backrank.iter().enumerate() {
        if role == Role::Bishop {
            continue;
        }
        if file == q_file {
            break;
        }
        q_idx += 1;
    }

    // Knight indices among the 5 non-bishop, non-queen squares.
    let mut non_bq_pos = 0usize;
    let mut k_indices = [0usize; 2];
    let mut k_found = 0usize;
    for &role in backrank {
        if matches!(role, Role::Bishop | Role::Queen) {
            continue;
        }
        if role == Role::Knight {
            k_indices[k_found] = non_bq_pos;
            k_found += 1;
        }
        non_bq_pos += 1;
    }

    let n4 = KNIGHT_PAIRS
        .iter()
        .position(|&pair| pair == (k_indices[0], k_indices[1]))?;

    let sp = b1 + 4 * (b2 + 4 * (q_idx + 6 * n4));
    u16::try_from(sp)
        .ok()
        .filter(|&v| v < CHESS960_POSITION_COUNT)
}

fn place_in_nth_empty(slots: &mut [Option<Role>; 8], target_empty_idx: usize, role: Role) {
    let mut seen_empty = 0usize;
    for slot in slots.iter_mut() {
        if slot.is_none() {
            if seen_empty == target_empty_idx {
                *slot = Some(role);
                return;
            }
            seen_empty += 1;
        }
    }
}

/// Mutable chess position draft for interactive board editing.
///
/// Unlike [`PositionState`], a `PositionDraft` may hold arbitrary (temporarily illegal)
/// piece configurations while the user edits the board. Castling rights and the en passant
/// target square are automatically pruned whenever board pieces, side to move, or
/// [`CastlingMode`] change so they never drift into hidden inconsistent states.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PositionDraft {
    board: Board,
    turn: Color,
    castling_mode: CastlingMode,
    castling_rights: Bitboard,
    ep_square: Option<Square>,
    halfmoves: u32,
    fullmoves: u32,
}

impl Default for PositionDraft {
    fn default() -> Self {
        Self::startpos()
    }
}

impl PositionDraft {
    /// Standard chess starting position (`CastlingMode::Standard`, `KQkq`).
    pub fn startpos() -> Self {
        Self::from_position(&PositionState::initial())
    }

    /// Empty 8x8 board (`CastlingMode::Standard`, White to move, no castling/EP, `0 1`).
    pub fn empty() -> Self {
        Self {
            board: Board::empty(),
            turn: Color::White,
            castling_mode: CastlingMode::Standard,
            castling_rights: Bitboard::EMPTY,
            ep_square: None,
            halfmoves: 0,
            fullmoves: 1,
        }
    }

    /// Create a draft pre-populated from an existing [`PositionState`].
    pub fn from_position(position: &PositionState) -> Self {
        let setup = position.as_chess().to_setup(EnPassantMode::Legal);
        let mut draft = Self {
            board: setup.board,
            turn: setup.turn,
            castling_mode: position.castling_mode(),
            castling_rights: setup.castling_rights,
            ep_square: setup.ep_square,
            halfmoves: setup.halfmoves,
            fullmoves: setup.fullmoves.get(),
        };
        draft.prune_castling_rights();
        draft.prune_ep_square();
        draft
    }

    /// Generate a Chess960 starting position from Scharnagl index `sp` (`0..=959`).
    pub fn chess960(sp: u16) -> Result<Self, DraftError> {
        let backrank = scharnagl_backrank(sp)?;
        let mut board = Board::empty();
        let mut castling_rights = Bitboard::EMPTY;

        for (file, role) in File::ALL.into_iter().zip(backrank) {
            let white_sq = Square::from_coords(file, Rank::First);
            let black_sq = Square::from_coords(file, Rank::Eighth);
            board.set_piece_at(
                white_sq,
                Piece {
                    color: Color::White,
                    role,
                },
            );
            board.set_piece_at(
                black_sq,
                Piece {
                    color: Color::Black,
                    role,
                },
            );
            board.set_piece_at(
                Square::from_coords(file, Rank::Second),
                Piece {
                    color: Color::White,
                    role: Role::Pawn,
                },
            );
            board.set_piece_at(
                Square::from_coords(file, Rank::Seventh),
                Piece {
                    color: Color::Black,
                    role: Role::Pawn,
                },
            );
            if role == Role::Rook {
                castling_rights.add(white_sq);
                castling_rights.add(black_sq);
            }
        }

        Ok(Self {
            board,
            turn: Color::White,
            castling_mode: CastlingMode::Chess960,
            castling_rights,
            ep_square: None,
            halfmoves: 0,
            fullmoves: 1,
        })
    }

    /// Parse any syntactically valid 4-field or 6-field FEN into a `PositionDraft`
    /// using the requested [`CastlingMode`].
    ///
    /// Unlike [`PositionState::from_fen`], chess-illegal positions (such as a missing king
    /// or opposite check) are accepted so the user can edit them live; call [`Self::validate`]
    /// to inspect legality errors. Castling rights and en passant are normalized and pruned
    /// to stay consistent with the parsed board, turn, and `castling_mode`.
    pub fn from_fen(fen: &str, castling_mode: CastlingMode) -> Result<Self, FenError> {
        let parsed = parse_fen_setup(fen)?;
        Ok(Self::from_parsed_fen(
            parsed.fen.into_setup(),
            &parsed.castling_str,
            castling_mode,
        ))
    }

    /// Parse a syntactically valid FEN into a `PositionDraft`, automatically upgrading
    /// `preferred_mode` from [`CastlingMode::Standard`] to [`CastlingMode::Chess960`]
    /// when the FEN uses Shredder castling letters (`A`–`H`/`a`–`h`) or X-FEN castling
    /// rights that only match non-standard king/rook placements.
    pub fn from_fen_smart(fen: &str, preferred_mode: CastlingMode) -> Result<Self, FenError> {
        let parsed = parse_fen_setup(fen)?;
        let has_shredder = parsed.has_shredder_castling();
        let castling_str = parsed.castling_str;
        let setup = parsed.fen.into_setup();

        let effective_mode = if preferred_mode == CastlingMode::Chess960 || has_shredder {
            CastlingMode::Chess960
        } else if castling_str != "-" {
            let std_rights =
                resolve_and_prune_castling(&setup.board, &castling_str, CastlingMode::Standard);
            let c960_rights =
                resolve_and_prune_castling(&setup.board, &castling_str, CastlingMode::Chess960);
            if c960_rights.count() > std_rights.count() {
                CastlingMode::Chess960
            } else {
                CastlingMode::Standard
            }
        } else {
            CastlingMode::Standard
        };

        Ok(Self::from_parsed_fen(setup, &castling_str, effective_mode))
    }

    fn from_parsed_fen(setup: Setup, castling_str: &str, castling_mode: CastlingMode) -> Self {
        let castling_rights = resolve_and_prune_castling(&setup.board, castling_str, castling_mode);
        let mut draft = Self {
            board: setup.board,
            turn: setup.turn,
            castling_mode,
            castling_rights,
            ep_square: setup.ep_square,
            halfmoves: setup.halfmoves,
            fullmoves: setup.fullmoves.get(),
        };
        draft.prune_ep_square();
        draft
    }

    /// Access the underlying mutable-style 64-square `shakmaty::Board`.
    pub const fn board(&self) -> &Board {
        &self.board
    }

    /// Piece currently occupying `square`, if any.
    pub fn piece_at(&self, square: Square) -> Option<Piece> {
        self.board.piece_at(square)
    }

    /// Set or clear the piece on `square`, pruning invalid castling rights and en passant state.
    pub fn set_piece(&mut self, square: Square, piece: Option<Piece>) {
        match piece {
            Some(p) => self.board.set_piece_at(square, p),
            None => self.board.discard_piece_at(square),
        }
        self.prune_castling_rights();
        self.prune_ep_square();
    }

    /// Place `piece` on `square`, replacing any existing piece.
    pub fn place_piece(&mut self, square: Square, piece: Piece) {
        self.set_piece(square, Some(piece));
    }

    /// Remove and return the piece on `square`, if any.
    pub fn remove_piece(&mut self, square: Square) -> Option<Piece> {
        let removed = self.board.remove_piece_at(square);
        if removed.is_some() {
            self.prune_castling_rights();
            self.prune_ep_square();
        }
        removed
    }

    /// Move the piece from `from` to `to` (replacing any piece on `to`).
    ///
    /// Returns `true` if a piece was moved, or `false` if `from == to` or `from` is empty.
    pub fn move_piece(&mut self, from: Square, to: Square) -> bool {
        if from == to {
            return false;
        }
        let Some(piece) = self.board.remove_piece_at(from) else {
            return false;
        };
        self.board.set_piece_at(to, piece);
        self.prune_castling_rights();
        self.prune_ep_square();
        true
    }

    /// Remove all pieces from the board while preserving `castling_mode` and `turn`.
    ///
    /// Castling rights and en passant are cleared and move counters reset to `0` / `1`.
    pub fn clear_board(&mut self) {
        self.board = Board::empty();
        self.castling_rights = Bitboard::EMPTY;
        self.ep_square = None;
        self.halfmoves = 0;
        self.fullmoves = 1;
    }

    /// Reset to the standard starting position (switching to [`CastlingMode::Standard`]).
    pub fn reset_to_startpos(&mut self) {
        *self = Self::startpos();
    }

    /// Rotate the board 180 degrees (`a1 <-> h8`, `e1 <-> d8`, preserving piece colors).
    ///
    /// Unlike visual board flipping, this changes the underlying chess coordinates of every piece
    /// (for example, correcting a board recognized from the wrong perspective). Invalid castling
    /// rights and en passant state are automatically pruned after rotation.
    pub fn rotate_180(&mut self) {
        let mut rotated = Board::empty();
        for sq in Square::ALL {
            if let Some(piece) = self.board.piece_at(sq) {
                rotated.set_piece_at(sq.flip_horizontal().flip_vertical(), piece);
            }
        }
        self.board = rotated;
        self.prune_castling_rights();
        self.prune_ep_square();
    }

    pub const fn turn(&self) -> Color {
        self.turn
    }

    /// Set the side to move, automatically clearing any en passant square on the wrong rank.
    pub fn set_turn(&mut self, turn: Color) {
        if self.turn != turn {
            self.turn = turn;
            self.prune_ep_square();
        }
    }

    /// Flip the side to move (`White <-> Black`).
    pub fn toggle_turn(&mut self) {
        self.set_turn(!self.turn);
    }

    pub const fn castling_mode(&self) -> CastlingMode {
        self.castling_mode
    }

    /// Switch between [`CastlingMode::Standard`] and [`CastlingMode::Chess960`],
    /// pruning any castling rights invalid in the target mode.
    pub fn set_castling_mode(&mut self, mode: CastlingMode) {
        if self.castling_mode != mode {
            self.castling_mode = mode;
            self.prune_castling_rights();
        }
    }

    /// Bitboard of rook squares currently holding castling rights.
    pub const fn castling_rights(&self) -> Bitboard {
        self.castling_rights
    }

    /// True if castling with the rook on `rook_square` is currently enabled.
    pub const fn has_castling_right(&self, rook_square: Square) -> bool {
        self.castling_rights.contains(rook_square)
    }

    /// Castling checkboxes to display for the current board and [`CastlingMode`].
    ///
    /// - In [`CastlingMode::Standard`], always returns the 4 fixed slots (`K`, `Q`, `k`, `q`)
    ///   with `available` reflecting whether the required king and rook occupy their home squares.
    /// - In [`CastlingMode::Chess960`], dynamically returns every back-rank rook on either side
    ///   of each color's unique back-rank king (`available: true`), ordered White then Black and
    ///   from file `a` to `h`.
    pub fn castling_options(&self) -> Vec<CastlingOption> {
        match self.castling_mode {
            CastlingMode::Standard => {
                let slots = [
                    (Color::White, CastlingSide::KingSide, Square::H1),
                    (Color::White, CastlingSide::QueenSide, Square::A1),
                    (Color::Black, CastlingSide::KingSide, Square::H8),
                    (Color::Black, CastlingSide::QueenSide, Square::A8),
                ];
                slots
                    .into_iter()
                    .map(|(color, side, rook_square)| {
                        let available = is_standard_castling_available(&self.board, color, side);
                        CastlingOption {
                            color,
                            side,
                            rook_square,
                            available,
                            enabled: available && self.castling_rights.contains(rook_square),
                        }
                    })
                    .collect()
            }
            CastlingMode::Chess960 => {
                let mut options = Vec::new();
                for color in [Color::White, Color::Black] {
                    let Some(king_sq) = unique_backrank_king(&self.board, color) else {
                        continue;
                    };
                    let backrank = color.backrank();
                    for file in File::ALL {
                        let sq = Square::from_coords(file, backrank);
                        if sq == king_sq {
                            continue;
                        }
                        if self.board.piece_at(sq)
                            == Some(Piece {
                                color,
                                role: Role::Rook,
                            })
                        {
                            let side = CastlingSide::from_queen_side(file < king_sq.file());
                            options.push(CastlingOption {
                                color,
                                side,
                                rook_square: sq,
                                available: true,
                                enabled: self.castling_rights.contains(sq),
                            });
                        }
                    }
                }
                options
            }
        }
    }

    /// Enable or disable castling with `rook_square` for `color`.
    ///
    /// In [`CastlingMode::Chess960`], enabling a rook automatically disables any other rook on
    /// the same side of the king for `color` (since at most one kingside and one queenside
    /// castling right may be active per color). Returns `false` if enabling an unavailable right.
    pub fn set_castling_right(&mut self, color: Color, rook_square: Square, enabled: bool) -> bool {
        if !enabled {
            self.castling_rights.discard(rook_square);
            return true;
        }

        let Some(option) = self
            .castling_options()
            .into_iter()
            .find(|opt| opt.color == color && opt.rook_square == rook_square && opt.available)
        else {
            return false;
        };

        // Ensure at most one rook per (color, side) is active.
        for other in self.castling_options() {
            if other.color == color && other.side == option.side && other.rook_square != rook_square
            {
                self.castling_rights.discard(other.rook_square);
            }
        }
        self.castling_rights.add(rook_square);
        true
    }

    /// Convenience helper for toggling a Standard castling right (`K`, `Q`, `k`, `q`).
    pub fn set_standard_castling(
        &mut self,
        color: Color,
        side: CastlingSide,
        enabled: bool,
    ) -> bool {
        let rook_square = standard_rook_square(color, side);
        self.set_castling_right(color, rook_square, enabled)
    }

    pub const fn ep_square(&self) -> Option<Square> {
        self.ep_square
    }

    /// Plausible en passant target squares for the current board and side to move,
    /// sorted from file `a` to `h`.
    ///
    /// A square is included when a double-pushed opponent pawn sits in front of two empty
    /// squares (origin + target) AND at least one adjacent friendly pawn stands ready to capture.
    /// If [`Self::ep_square`] is currently set to a structurally valid square without an
    /// adjacent capturing pawn (e.g. pasted directly from a FEN), it is also included so the UI
    /// selector can display the active selection cleanly.
    pub fn ep_candidates(&self) -> Vec<Square> {
        let mut candidates = Vec::new();
        let target_rank = ep_target_rank(self.turn);
        for file in File::ALL {
            let sq = Square::from_coords(file, target_rank);
            if !is_structurally_valid_ep(&self.board, self.turn, sq) {
                continue;
            }
            if has_adjacent_capturing_pawn(&self.board, self.turn, file)
                || self.ep_square == Some(sq)
            {
                candidates.push(sq);
            }
        }
        candidates
    }

    /// Set or clear the en passant target square.
    ///
    /// Returns `true` if updated, or `false` (leaving state unchanged) if `Some(square)` is not
    /// structurally valid for the current board and side to move.
    pub fn set_ep_square(&mut self, square: Option<Square>) -> bool {
        match square {
            None => {
                self.ep_square = None;
                true
            }
            Some(sq) => {
                if is_structurally_valid_ep(&self.board, self.turn, sq) {
                    self.ep_square = Some(sq);
                    true
                } else {
                    false
                }
            }
        }
    }

    pub const fn halfmoves(&self) -> u32 {
        self.halfmoves
    }

    pub fn set_halfmoves(&mut self, halfmoves: u32) {
        self.halfmoves = halfmoves;
    }

    pub const fn fullmoves(&self) -> u32 {
        self.fullmoves
    }

    /// Set the fullmove counter (clamped to `>= 1`).
    pub fn set_fullmoves(&mut self, fullmoves: u32) {
        self.fullmoves = fullmoves.max(1);
    }

    /// If the current piece placement is one of the 960 Chess960 starting layouts (mirrored
    /// back ranks, full pawn lines on ranks 2 and 7, empty middle ranks), returns its Scharnagl
    /// index `0..=959`.
    pub fn chess960_sp(&self) -> Option<u16> {
        // Middle ranks 3..6 must be empty.
        for rank in [Rank::Third, Rank::Fourth, Rank::Fifth, Rank::Sixth] {
            for file in File::ALL {
                if self
                    .board
                    .piece_at(Square::from_coords(file, rank))
                    .is_some()
                {
                    return None;
                }
            }
        }

        let mut backrank = [Role::Pawn; 8];
        for (idx, file) in File::ALL.into_iter().enumerate() {
            if self.board.piece_at(Square::from_coords(file, Rank::Second))
                != Some(Piece {
                    color: Color::White,
                    role: Role::Pawn,
                })
            {
                return None;
            }
            if self
                .board
                .piece_at(Square::from_coords(file, Rank::Seventh))
                != Some(Piece {
                    color: Color::Black,
                    role: Role::Pawn,
                })
            {
                return None;
            }
            let white_piece = self
                .board
                .piece_at(Square::from_coords(file, Rank::First))?;
            let black_piece = self
                .board
                .piece_at(Square::from_coords(file, Rank::Eighth))?;
            if white_piece.color != Color::White
                || black_piece.color != Color::Black
                || white_piece.role != black_piece.role
            {
                return None;
            }
            backrank[idx] = white_piece.role;
        }

        scharnagl_sp_from_backrank(&backrank)
    }

    /// Convert this draft into a `shakmaty::Setup` (does not require chess legality).
    pub fn to_setup(&self) -> Setup {
        Setup {
            board: self.board.clone(),
            promoted: Bitboard::EMPTY,
            pockets: None,
            turn: self.turn,
            castling_rights: self.castling_rights,
            ep_square: self.ep_square,
            remaining_checks: None,
            halfmoves: self.halfmoves,
            fullmoves: NonZeroU32::new(self.fullmoves.max(1)).unwrap_or(NonZeroU32::MIN),
        }
    }

    /// Serialize this draft to a live FEN string, even when the position is currently illegal.
    pub fn to_fen(&self) -> String {
        let fen = match Fen::try_from_setup(self.to_setup()) {
            Ok(fen) => fen,
            Err(lossy) => lossy.ignore(),
        };
        fen.to_string()
    }

    /// Validate this draft against chess rules and return a playable [`PositionState`]
    /// or specific human-readable legality errors.
    pub fn validate(&self) -> Result<PositionState, DraftValidationError> {
        let setup = self.to_setup();
        match Chess::from_setup(setup.clone(), self.castling_mode) {
            Ok(chess) => Ok(PositionState::from_chess(chess, self.castling_mode)),
            Err(err) => Err(DraftValidationError {
                issues: collect_position_issues(err.kinds(), &setup, self.castling_mode),
            }),
        }
    }

    fn prune_castling_rights(&mut self) {
        self.castling_rights =
            prune_castling_bitboard(&self.board, self.castling_rights, self.castling_mode);
    }

    fn prune_ep_square(&mut self) {
        if let Some(sq) = self.ep_square
            && !is_structurally_valid_ep(&self.board, self.turn, sq)
        {
            self.ep_square = None;
        }
    }
}

fn color_name(color: Color) -> &'static str {
    match color {
        Color::White => "White",
        Color::Black => "Black",
    }
}

const fn standard_king_square(color: Color) -> Square {
    match color {
        Color::White => Square::E1,
        Color::Black => Square::E8,
    }
}

const fn standard_rook_square(color: Color, side: CastlingSide) -> Square {
    match (color, side) {
        (Color::White, CastlingSide::KingSide) => Square::H1,
        (Color::White, CastlingSide::QueenSide) => Square::A1,
        (Color::Black, CastlingSide::KingSide) => Square::H8,
        (Color::Black, CastlingSide::QueenSide) => Square::A8,
    }
}

fn unique_king(board: &Board, color: Color) -> Option<Square> {
    let kings = board.kings() & board.by_color(color);
    if kings.count() == 1 {
        kings.first()
    } else {
        None
    }
}

fn unique_backrank_king(board: &Board, color: Color) -> Option<Square> {
    unique_king(board, color).filter(|sq| sq.rank() == color.backrank())
}

fn is_standard_castling_available(board: &Board, color: Color, side: CastlingSide) -> bool {
    let expected_king = standard_king_square(color);
    if unique_king(board, color) != Some(expected_king) {
        return false;
    }
    let rook_sq = standard_rook_square(color, side);
    board.piece_at(rook_sq)
        == Some(Piece {
            color,
            role: Role::Rook,
        })
}

fn outermost_rook(
    board: &Board,
    color: Color,
    king_sq: Square,
    side: CastlingSide,
) -> Option<Square> {
    let backrank = color.backrank();
    let files: &[File] = &File::ALL;
    let mut found = None;
    for &file in files {
        let matches_side = match side {
            CastlingSide::QueenSide => file < king_sq.file(),
            CastlingSide::KingSide => file > king_sq.file(),
        };
        if !matches_side {
            continue;
        }
        let sq = Square::from_coords(file, backrank);
        if board.piece_at(sq)
            == Some(Piece {
                color,
                role: Role::Rook,
            })
        {
            match side {
                // First match from file A upward is outermost queenside.
                CastlingSide::QueenSide => return Some(sq),
                // Keep updating to find the rightmost (closest to H) rook.
                CastlingSide::KingSide => found = Some(sq),
            }
        }
    }
    found
}

fn resolve_and_prune_castling(board: &Board, castling_str: &str, mode: CastlingMode) -> Bitboard {
    if castling_str == "-" {
        return Bitboard::EMPTY;
    }

    let mut rights = Bitboard::EMPTY;
    for ch in castling_str.chars() {
        let resolved = match ch {
            'K' => resolve_xfen_side(board, Color::White, CastlingSide::KingSide, mode),
            'Q' => resolve_xfen_side(board, Color::White, CastlingSide::QueenSide, mode),
            'k' => resolve_xfen_side(board, Color::Black, CastlingSide::KingSide, mode),
            'q' => resolve_xfen_side(board, Color::Black, CastlingSide::QueenSide, mode),
            'A'..='H' => File::from_char(ch.to_ascii_lowercase())
                .map(|file| Square::from_coords(file, Rank::First)),
            'a'..='h' => File::from_char(ch).map(|file| Square::from_coords(file, Rank::Eighth)),
            _ => None,
        };
        if let Some(sq) = resolved {
            rights.add(sq);
        }
    }

    prune_castling_bitboard(board, rights, mode)
}

fn resolve_xfen_side(
    board: &Board,
    color: Color,
    side: CastlingSide,
    mode: CastlingMode,
) -> Option<Square> {
    match mode {
        CastlingMode::Standard => Some(standard_rook_square(color, side)),
        CastlingMode::Chess960 => {
            let king_sq = unique_backrank_king(board, color)?;
            outermost_rook(board, color, king_sq, side)
        }
    }
}

fn prune_castling_bitboard(board: &Board, current: Bitboard, mode: CastlingMode) -> Bitboard {
    let mut pruned = Bitboard::EMPTY;

    match mode {
        CastlingMode::Standard => {
            for color in [Color::White, Color::Black] {
                for side in [CastlingSide::KingSide, CastlingSide::QueenSide] {
                    let sq = standard_rook_square(color, side);
                    if current.contains(sq) && is_standard_castling_available(board, color, side) {
                        pruned.add(sq);
                    }
                }
            }
        }
        CastlingMode::Chess960 => {
            for color in [Color::White, Color::Black] {
                let Some(king_sq) = unique_backrank_king(board, color) else {
                    continue;
                };
                let backrank = color.backrank();
                let mut kept_queenside: Option<Square> = None;
                let mut kept_kingside: Option<Square> = None;

                for file in File::ALL {
                    let sq = Square::from_coords(file, backrank);
                    if sq == king_sq || !current.contains(sq) {
                        continue;
                    }
                    if board.piece_at(sq)
                        != Some(Piece {
                            color,
                            role: Role::Rook,
                        })
                    {
                        continue;
                    }
                    if file < king_sq.file() {
                        // Keep the outermost (lowest file) if multiple conflict after a king move.
                        if kept_queenside.is_none() {
                            kept_queenside = Some(sq);
                        }
                    } else {
                        // Keep the outermost (highest file) if multiple conflict after a king move.
                        kept_kingside = Some(sq);
                    }
                }

                if let Some(sq) = kept_queenside {
                    pruned.add(sq);
                }
                if let Some(sq) = kept_kingside {
                    pruned.add(sq);
                }
            }
        }
    }

    pruned
}

const fn ep_target_rank(turn: Color) -> Rank {
    match turn {
        Color::White => Rank::Sixth,
        Color::Black => Rank::Third,
    }
}

const fn ep_origin_rank(turn: Color) -> Rank {
    match turn {
        Color::White => Rank::Seventh,
        Color::Black => Rank::Second,
    }
}

const fn ep_pushed_pawn_rank(turn: Color) -> Rank {
    match turn {
        Color::White => Rank::Fifth,
        Color::Black => Rank::Fourth,
    }
}

fn is_structurally_valid_ep(board: &Board, turn: Color, ep_sq: Square) -> bool {
    if ep_sq.rank() != ep_target_rank(turn) {
        return false;
    }
    let file = ep_sq.file();
    let origin_sq = Square::from_coords(file, ep_origin_rank(turn));
    let pushed_sq = Square::from_coords(file, ep_pushed_pawn_rank(turn));

    board.piece_at(ep_sq).is_none()
        && board.piece_at(origin_sq).is_none()
        && board.piece_at(pushed_sq)
            == Some(Piece {
                color: !turn,
                role: Role::Pawn,
            })
}

fn has_adjacent_capturing_pawn(board: &Board, turn: Color, ep_file: File) -> bool {
    let rank = ep_pushed_pawn_rank(turn);
    let friendly_pawn = Piece {
        color: turn,
        role: Role::Pawn,
    };
    let file_idx = ep_file as usize;
    let mut adjacent = [None; 2];
    if file_idx > 0 {
        adjacent[0] = File::ALL.get(file_idx - 1).copied();
    }
    if file_idx + 1 < File::ALL.len() {
        adjacent[1] = File::ALL.get(file_idx + 1).copied();
    }

    adjacent
        .into_iter()
        .flatten()
        .any(|adj_file| board.piece_at(Square::from_coords(adj_file, rank)) == Some(friendly_pawn))
}

fn kings_are_adjacent(board: &Board) -> bool {
    let (Some(wk), Some(bk)) = (
        unique_king(board, Color::White),
        unique_king(board, Color::Black),
    ) else {
        return false;
    };
    let df = (wk.file() as u8).abs_diff(bk.file() as u8);
    let dr = (wk.rank() as u8).abs_diff(bk.rank() as u8);
    df <= 1 && dr <= 1 && (df != 0 || dr != 0)
}

fn describe_too_much_material(board: &Board) -> String {
    for color in [Color::White, Color::Black] {
        let pawns = (board.pawns() & board.by_color(color)).count();
        if pawns > 8 {
            return format!("{} has {pawns} pawns (maximum 8)", color_name(color));
        }
    }
    for color in [Color::White, Color::Black] {
        let total = board.by_color(color).count();
        if total > 16 {
            return format!("{} has {total} pieces (maximum 16)", color_name(color));
        }
    }
    "too much material on the board to be reachable from the starting position".to_string()
}

fn collect_position_issues(
    kinds: PositionErrorKinds,
    setup: &Setup,
    castling_mode: CastlingMode,
) -> Vec<PositionIssue> {
    let mut issues = Vec::new();

    if kinds.contains(PositionErrorKinds::EMPTY_BOARD) {
        issues.push(PositionIssue::EmptyBoard);
    }

    if kinds.contains(PositionErrorKinds::MISSING_KING) {
        let white_missing = (setup.board.kings() & setup.board.white()).is_empty();
        let black_missing = (setup.board.kings() & setup.board.black()).is_empty();
        issues.push(PositionIssue::MissingKing {
            white: white_missing,
            black: black_missing,
        });
    }

    if kinds.contains(PositionErrorKinds::TOO_MANY_KINGS) {
        let white = (setup.board.kings() & setup.board.white()).count() as u32;
        let black = (setup.board.kings() & setup.board.black()).count() as u32;
        issues.push(PositionIssue::TooManyKings { white, black });
    }

    if kinds.contains(PositionErrorKinds::PAWNS_ON_BACKRANK) {
        let bad_pawns = setup.board.pawns() & Bitboard::BACKRANKS;
        let squares: Vec<Square> = bad_pawns.into_iter().collect();
        issues.push(PositionIssue::PawnsOnBackrank { squares });
    }

    if kinds.contains(PositionErrorKinds::OPPOSITE_CHECK) {
        if kings_are_adjacent(&setup.board) {
            issues.push(PositionIssue::AdjacentKings);
        } else {
            issues.push(PositionIssue::OppositeCheck {
                in_check: !setup.turn,
                turn: setup.turn,
            });
        }
    }

    if kinds.contains(PositionErrorKinds::INVALID_CASTLING_RIGHTS) {
        issues.push(PositionIssue::InvalidCastlingRights {
            mode: castling_mode,
        });
    }

    if kinds.contains(PositionErrorKinds::INVALID_EP_SQUARE) {
        if let Some(square) = setup.ep_square {
            issues.push(PositionIssue::InvalidEnPassant { square });
        } else {
            issues.push(PositionIssue::Other(
                "en passant square is invalid for this position".to_string(),
            ));
        }
    }

    if kinds.contains(PositionErrorKinds::IMPOSSIBLE_CHECK) {
        issues.push(PositionIssue::ImpossibleCheck);
    }

    if kinds.contains(PositionErrorKinds::TOO_MUCH_MATERIAL) {
        issues.push(PositionIssue::TooMuchMaterial {
            detail: describe_too_much_material(&setup.board),
        });
    }

    if kinds.contains(PositionErrorKinds::VARIANT) {
        issues.push(PositionIssue::Other(
            "position violates chess rules".to_string(),
        ));
    }

    if issues.is_empty() {
        issues.push(PositionIssue::Other("position is not legal".to_string()));
    }

    issues
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;
    use crate::tree::GameTree;

    fn piece(color: Color, role: Role) -> Piece {
        Piece { color, role }
    }

    fn backrank_string(roles: &[Role; 8]) -> String {
        roles.iter().map(|r| r.upper_char()).collect()
    }

    #[test]
    fn presets_and_position_state_round_trips() {
        let start = PositionDraft::startpos();
        assert_eq!(start, PositionDraft::default());
        assert_eq!(start.turn(), Color::White);
        assert_eq!(start.castling_mode(), CastlingMode::Standard);
        assert_eq!(start.halfmoves(), 0);
        assert_eq!(start.fullmoves(), 1);
        assert_eq!(start.ep_square(), None);
        assert_eq!(start.chess960_sp(), Some(STANDARD_CHESS960_SP));
        assert_eq!(
            start.to_fen(),
            "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1"
        );
        let validated_start = start.validate().expect("startpos is legal");
        assert_eq!(validated_start, PositionState::initial());

        let empty = PositionDraft::empty();
        assert_eq!(empty.to_fen(), "8/8/8/8/8/8/8/8 w - - 0 1");
        assert_eq!(empty.castling_rights(), Bitboard::EMPTY);
        assert_eq!(empty.chess960_sp(), None);
        let empty_err = empty.validate().expect_err("empty board is illegal");
        assert!(empty_err.issues().contains(&PositionIssue::EmptyBoard));
        assert!(empty_err.issues().contains(&PositionIssue::MissingKing {
            white: true,
            black: true,
        }));

        // Round-trip a middlegame position with legal EP, partial castling, and clocks.
        let ep_fen = "rnbqkbnr/ppp1p1pp/8/3pPp2/8/8/PPPP1PPP/RNBQKBNR w KQkq f6 0 3";
        let ep_pos = PositionState::from_fen(ep_fen, CastlingMode::Standard).expect("ep pos");
        let ep_draft = PositionDraft::from_position(&ep_pos);
        assert_eq!(ep_draft.ep_square(), Some(Square::F6));
        assert_eq!(ep_draft.to_fen(), ep_pos.to_fen());
        assert_eq!(ep_draft.validate().expect("valid ep draft"), ep_pos);

        // Round-trip a Chess960 position.
        let fen960 = "rk2r3/pppppppp/8/8/8/8/PPPPPPPP/RK2R3 w AEae - 0 1";
        let pos960 = PositionState::from_fen(fen960, CastlingMode::Chess960).expect("960 pos");
        let draft960 = PositionDraft::from_position(&pos960);
        assert_eq!(draft960.castling_mode(), CastlingMode::Chess960);
        assert_eq!(draft960.to_fen(), pos960.to_fen());
        assert_eq!(draft960.validate().expect("valid 960 draft"), pos960);

        // GameTree::from_position_state keeps root_fen None for startpos and Some otherwise.
        let start_tree = GameTree::from_position_state(validated_start);
        assert_eq!(start_tree.root_fen(), None);
        let tree960 = GameTree::from_position_state(pos960);
        assert_eq!(tree960.castling_mode(), CastlingMode::Chess960);
        assert!(tree960.root_fen().is_some());
    }

    #[test]
    fn board_mutations_and_counters() {
        let mut draft = PositionDraft::empty();
        draft.set_castling_mode(CastlingMode::Chess960);
        draft.set_turn(Color::Black);
        draft.place_piece(Square::E1, piece(Color::White, Role::King));
        draft.place_piece(Square::E8, piece(Color::Black, Role::King));
        draft.place_piece(Square::D2, piece(Color::White, Role::Queen));
        assert_eq!(
            draft.piece_at(Square::D2),
            Some(piece(Color::White, Role::Queen))
        );

        // Moving from empty square or to the same square is a no-op.
        assert!(!draft.move_piece(Square::A1, Square::A2));
        assert!(!draft.move_piece(Square::D2, Square::D2));

        // Moving onto an occupied square overwrites target and clears origin.
        draft.place_piece(Square::D7, piece(Color::Black, Role::Rook));
        assert!(draft.move_piece(Square::D2, Square::D7));
        assert_eq!(draft.piece_at(Square::D2), None);
        assert_eq!(
            draft.piece_at(Square::D7),
            Some(piece(Color::White, Role::Queen))
        );

        assert_eq!(
            draft.remove_piece(Square::D7),
            Some(piece(Color::White, Role::Queen))
        );
        assert_eq!(draft.remove_piece(Square::D7), None);

        draft.set_halfmoves(42);
        draft.set_fullmoves(0);
        assert_eq!(draft.halfmoves(), 42);
        assert_eq!(draft.fullmoves(), 1);
        draft.set_fullmoves(17);
        assert_eq!(draft.fullmoves(), 17);

        // clear_board preserves castling_mode and turn while resetting pieces and clocks.
        draft.clear_board();
        assert_eq!(draft.castling_mode(), CastlingMode::Chess960);
        assert_eq!(draft.turn(), Color::Black);
        assert_eq!(draft.piece_at(Square::E1), None);
        assert_eq!(draft.halfmoves(), 0);
        assert_eq!(draft.fullmoves(), 1);

        draft.toggle_turn();
        assert_eq!(draft.turn(), Color::White);

        draft.reset_to_startpos();
        assert_eq!(draft, PositionDraft::startpos());
    }

    #[test]
    fn standard_castling_options_and_auto_pruning() {
        let mut draft = PositionDraft::startpos();
        let opts = draft.castling_options();
        assert_eq!(opts.len(), 4);
        let chars: Vec<char> = opts
            .iter()
            .map(|o| o.fen_char(CastlingMode::Standard))
            .collect();
        assert_eq!(chars, vec!['K', 'Q', 'k', 'q']);
        assert!(opts.iter().all(|o| o.available && o.enabled));

        // Removing h1 rook prunes K only.
        draft.remove_piece(Square::H1);
        assert!(!draft.has_castling_right(Square::H1));
        assert!(draft.has_castling_right(Square::A1));
        assert!(draft.has_castling_right(Square::H8));
        assert!(draft.has_castling_right(Square::A8));
        assert!(!draft.set_standard_castling(Color::White, CastlingSide::KingSide, true));

        // Restoring h1 rook makes K available again without auto-enabling it.
        draft.place_piece(Square::H1, piece(Color::White, Role::Rook));
        let k_opt = draft.castling_options()[0];
        assert!(k_opt.available);
        assert!(!k_opt.enabled);
        assert!(draft.set_standard_castling(Color::White, CastlingSide::KingSide, true));
        assert!(draft.has_castling_right(Square::H1));

        // Moving White king off e1 prunes both K and Q.
        assert!(draft.move_piece(Square::E1, Square::E2));
        assert!(!draft.has_castling_right(Square::H1));
        assert!(!draft.has_castling_right(Square::A1));
        assert!(draft.has_castling_right(Square::H8));
        assert!(draft.has_castling_right(Square::A8));

        // Adding a second White king while one is on e1 also invalidates Standard White castling.
        assert!(draft.move_piece(Square::E2, Square::E1));
        assert!(draft.set_standard_castling(Color::White, CastlingSide::KingSide, true));
        draft.place_piece(Square::D4, piece(Color::White, Role::King));
        assert!(!draft.has_castling_right(Square::H1));
        assert!(!draft.castling_options()[0].available);
    }

    #[test]
    fn chess960_castling_options_mutual_exclusion_and_mode_switch() {
        // SP 0: BBQNNRKR -> rooks on f1/h1, king on g1.
        let sp0 = PositionDraft::chess960(0).expect("sp 0");
        let opts = sp0.castling_options();
        assert_eq!(opts.len(), 4);
        assert_eq!(opts[0].color, Color::White);
        assert_eq!(opts[0].side, CastlingSide::QueenSide);
        assert_eq!(opts[0].rook_square, Square::F1);
        assert_eq!(opts[0].fen_char(CastlingMode::Chess960), 'F');
        assert!(opts[0].available && opts[0].enabled);

        assert_eq!(opts[1].rook_square, Square::H1);
        assert_eq!(opts[1].side, CastlingSide::KingSide);
        assert_eq!(opts[1].fen_char(CastlingMode::Chess960), 'H');

        assert_eq!(opts[2].color, Color::Black);
        assert_eq!(opts[2].rook_square, Square::F8);
        assert_eq!(opts[2].fen_char(CastlingMode::Chess960), 'f');

        assert_eq!(opts[3].rook_square, Square::H8);
        assert_eq!(opts[3].fen_char(CastlingMode::Chess960), 'h');

        // Inner rook mutual exclusion: king on e1, rooks on a1, f1, h1.
        let mut inner = PositionDraft::empty();
        inner.set_castling_mode(CastlingMode::Chess960);
        inner.place_piece(Square::E1, piece(Color::White, Role::King));
        inner.place_piece(Square::A1, piece(Color::White, Role::Rook));
        inner.place_piece(Square::F1, piece(Color::White, Role::Rook));
        inner.place_piece(Square::H1, piece(Color::White, Role::Rook));
        inner.place_piece(Square::E8, piece(Color::Black, Role::King));

        assert!(inner.set_castling_right(Color::White, Square::A1, true));
        assert!(inner.set_castling_right(Color::White, Square::H1, true));
        assert!(inner.has_castling_right(Square::H1));

        // Enabling inner kingside rook f1 must automatically disable h1 while keeping a1.
        assert!(inner.set_castling_right(Color::White, Square::F1, true));
        assert!(inner.has_castling_right(Square::A1));
        assert!(inner.has_castling_right(Square::F1));
        assert!(!inner.has_castling_right(Square::H1));

        // Round-trip through FEN preserves inner rook f1 (Shredder letter 'F').
        let inner_fen = inner.to_fen();
        assert!(inner_fen.contains(" QF ") || inner_fen.contains(" FQ "));
        let reparsed = PositionDraft::from_fen(&inner_fen, CastlingMode::Chess960)
            .expect("reparse inner rook fen");
        assert!(reparsed.has_castling_right(Square::A1));
        assert!(reparsed.has_castling_right(Square::F1));
        assert!(!reparsed.has_castling_right(Square::H1));
        assert!(reparsed.validate().is_ok());

        // Switching to Standard prunes f1 (non-standard) while preserving a1 (standard).
        inner.set_castling_mode(CastlingMode::Standard);
        assert!(inner.has_castling_right(Square::A1));
        assert!(!inner.has_castling_right(Square::F1));

        // King move putting two enabled rooks on the same side auto-prunes the inner conflict.
        let mut shift = PositionDraft::empty();
        shift.set_castling_mode(CastlingMode::Chess960);
        shift.place_piece(Square::C1, piece(Color::White, Role::King));
        shift.place_piece(Square::A1, piece(Color::White, Role::Rook));
        shift.place_piece(Square::E1, piece(Color::White, Role::Rook));
        shift.place_piece(Square::H8, piece(Color::Black, Role::King));
        assert!(shift.set_castling_right(Color::White, Square::A1, true));
        assert!(shift.set_castling_right(Color::White, Square::E1, true));
        assert!(shift.move_piece(Square::C1, Square::G1));
        // Both a1 and e1 are now queenside of g1; outermost a1 is kept and e1 is pruned.
        assert!(shift.has_castling_right(Square::A1));
        assert!(!shift.has_castling_right(Square::E1));
        assert!(shift.validate().is_ok());
    }

    #[test]
    fn en_passant_candidates_and_auto_pruning() {
        let start = PositionDraft::startpos();
        assert!(start.ep_candidates().is_empty());

        // Position after 1. e4: no adjacent Black pawn, so ep_candidates is empty by default,
        // but e3 is structurally valid if set explicitly.
        let mut after_e4 = PositionDraft::startpos();
        assert!(after_e4.move_piece(Square::E2, Square::E4));
        after_e4.set_turn(Color::Black);
        assert!(after_e4.ep_candidates().is_empty());
        assert!(!after_e4.set_ep_square(Some(Square::D3)));
        assert!(after_e4.set_ep_square(Some(Square::E3)));
        assert_eq!(after_e4.ep_square(), Some(Square::E3));
        assert_eq!(after_e4.ep_candidates(), vec![Square::E3]);

        // Two plausible EP captures for White: Black pawns on c5 and f5, White pawns on d5 and e5.
        let mut draft = PositionDraft::empty();
        draft.place_piece(Square::E1, piece(Color::White, Role::King));
        draft.place_piece(Square::E8, piece(Color::Black, Role::King));
        draft.place_piece(Square::C5, piece(Color::Black, Role::Pawn));
        draft.place_piece(Square::F5, piece(Color::Black, Role::Pawn));
        draft.place_piece(Square::D5, piece(Color::White, Role::Pawn));
        draft.place_piece(Square::E5, piece(Color::White, Role::Pawn));
        assert_eq!(draft.ep_candidates(), vec![Square::C6, Square::F6]);

        assert!(draft.set_ep_square(Some(Square::C6)));
        assert!(draft.to_fen().contains(" c6 "));

        // Placing a piece on c7 (origin) prunes c6.
        draft.place_piece(Square::C7, piece(Color::Black, Role::Knight));
        assert_eq!(draft.ep_square(), None);
        assert_eq!(draft.ep_candidates(), vec![Square::F6]);

        // Re-setting f6 and then flipping turn prunes f6 (wrong rank for Black).
        assert!(draft.set_ep_square(Some(Square::F6)));
        draft.toggle_turn();
        assert_eq!(draft.ep_square(), None);

        // Removing the pushed pawn prunes EP as well.
        draft.toggle_turn();
        assert!(draft.set_ep_square(Some(Square::F6)));
        draft.remove_piece(Square::F5);
        assert_eq!(draft.ep_square(), None);
    }

    #[test]
    fn scharnagl_chess960_generator_and_reverse_lookup_cover_all_960_positions() {
        assert_eq!(
            backrank_string(&scharnagl_backrank(0).expect("sp 0")),
            "BBQNNRKR"
        );
        assert_eq!(
            backrank_string(&scharnagl_backrank(1).expect("sp 1")),
            "BQNBNRKR"
        );
        assert_eq!(
            backrank_string(&scharnagl_backrank(STANDARD_CHESS960_SP).expect("sp 518")),
            "RNBQKBNR"
        );
        assert_eq!(
            backrank_string(&scharnagl_backrank(959).expect("sp 959")),
            "RKRNNQBB"
        );

        assert_eq!(
            scharnagl_backrank(960),
            Err(DraftError::InvalidChess960Sp(960))
        );
        assert_eq!(
            PositionDraft::chess960(u16::MAX),
            Err(DraftError::InvalidChess960Sp(u16::MAX))
        );

        let mut seen = HashSet::with_capacity(usize::from(CHESS960_POSITION_COUNT));
        for sp in 0..CHESS960_POSITION_COUNT {
            let backrank = scharnagl_backrank(sp).expect("valid sp");
            assert!(seen.insert(backrank), "duplicate backrank at SP {sp}");

            // Bishops on opposite colors.
            let bishop_files: Vec<usize> = backrank
                .iter()
                .enumerate()
                .filter_map(|(i, &r)| (r == Role::Bishop).then_some(i))
                .collect();
            assert_eq!(bishop_files.len(), 2);
            assert_ne!(bishop_files[0] % 2, bishop_files[1] % 2);

            // King strictly between the two rooks.
            let king_file = backrank
                .iter()
                .position(|&r| r == Role::King)
                .expect("king");
            let rook_files: Vec<usize> = backrank
                .iter()
                .enumerate()
                .filter_map(|(i, &r)| (r == Role::Rook).then_some(i))
                .collect();
            assert_eq!(rook_files.len(), 2);
            assert!(rook_files[0] < king_file && king_file < rook_files[1]);

            assert_eq!(scharnagl_sp_from_backrank(&backrank), Some(sp));

            let draft = PositionDraft::chess960(sp).expect("draft 960");
            assert_eq!(draft.castling_mode(), CastlingMode::Chess960);
            assert_eq!(draft.chess960_sp(), Some(sp));
            assert_eq!(draft.castling_rights().count(), 4);

            let pos = draft.validate().expect("all 960 starts are legal");
            let fen = draft.to_fen();
            let reparsed = PositionDraft::from_fen(&fen, CastlingMode::Chess960)
                .expect("reparse 960 fen")
                .validate()
                .expect("validate reparsed 960");
            assert_eq!(reparsed, pos);
        }
        assert_eq!(seen.len(), usize::from(CHESS960_POSITION_COUNT));

        // Invalid backranks return None.
        assert_eq!(
            scharnagl_sp_from_backrank(&[
                Role::Bishop,
                Role::Knight,
                Role::Bishop,
                Role::Queen,
                Role::Rook,
                Role::King,
                Role::Rook,
                Role::Knight,
            ]),
            None
        );
        assert_eq!(
            scharnagl_sp_from_backrank(&[
                Role::King,
                Role::Rook,
                Role::Rook,
                Role::Bishop,
                Role::Bishop,
                Role::Queen,
                Role::Knight,
                Role::Knight,
            ]),
            None
        );

        // Moving a pawn breaks starting-position detection.
        let mut moved = PositionDraft::chess960(0).expect("sp 0");
        assert!(moved.move_piece(Square::E2, Square::E4));
        assert_eq!(moved.chess960_sp(), None);
    }

    #[test]
    fn fen_parsing_supports_illegal_drafts_short_fens_and_smart_mode_detection() {
        // Illegal position (missing Black king) still parses into PositionDraft for live editing.
        let missing_k =
            PositionDraft::from_fen("8/8/8/8/8/8/8/4K3 w - - 0 1", CastlingMode::Standard)
                .expect("syntactically valid FEN");
        assert_eq!(missing_k.to_fen(), "8/8/8/8/8/8/8/4K3 w - - 0 1");
        let err = missing_k.validate().expect_err("missing king");
        assert_eq!(
            err.issues(),
            &[PositionIssue::MissingKing {
                white: false,
                black: true
            }]
        );

        // 4-field FEN defaults halfmoves=0, fullmoves=1.
        let short =
            PositionDraft::from_fen("r3k2r/8/8/8/8/8/8/R3K2R b KQkq -", CastlingMode::Standard)
                .expect("4-field fen");
        assert_eq!(short.halfmoves(), 0);
        assert_eq!(short.fullmoves(), 1);
        assert_eq!(short.to_fen(), "r3k2r/8/8/8/8/8/8/R3K2R b KQkq - 0 1");

        // Syntax errors return specific FenError variants.
        assert_eq!(
            PositionDraft::from_fen("bad fen", CastlingMode::Standard),
            Err(FenError::WrongFieldCount { found: 2 })
        );

        // from_fen_smart detects Shredder-FEN.
        let shredder = PositionDraft::from_fen_smart(
            "rk2r3/pppppppp/8/8/8/8/PPPPPPPP/RK2R3 w AEae - 0 1",
            CastlingMode::Standard,
        )
        .expect("shredder smart");
        assert_eq!(shredder.castling_mode(), CastlingMode::Chess960);
        assert!(shredder.has_castling_right(Square::A1));
        assert!(shredder.has_castling_right(Square::E1));
        assert!(shredder.validate().is_ok());

        // from_fen_smart detects X-FEN SP 0 (`KQkq` on non-standard king/rook layout).
        let xfen_sp0 = PositionDraft::from_fen_smart(
            "bbqnnrkr/pppppppp/8/8/8/8/PPPPPPPP/BBQNNRKR w KQkq - 0 1",
            CastlingMode::Standard,
        )
        .expect("xfen sp0 smart");
        assert_eq!(xfen_sp0.castling_mode(), CastlingMode::Chess960);
        assert!(xfen_sp0.has_castling_right(Square::F1));
        assert!(xfen_sp0.has_castling_right(Square::H1));
        assert!(xfen_sp0.has_castling_right(Square::F8));
        assert!(xfen_sp0.has_castling_right(Square::H8));
        assert!(xfen_sp0.validate().is_ok());

        // Standard FEN with a missing rook stays Standard and prunes the missing rook's right.
        let missing_rook = PositionDraft::from_fen_smart(
            "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBN1 w KQkq - 0 1",
            CastlingMode::Standard,
        )
        .expect("standard missing rook");
        assert_eq!(missing_rook.castling_mode(), CastlingMode::Standard);
        assert!(!missing_rook.has_castling_right(Square::H1));
        assert!(missing_rook.has_castling_right(Square::A1));
        assert!(missing_rook.validate().is_ok());
    }

    #[test]
    fn validation_reports_specific_human_readable_errors_and_allows_terminal_positions() {
        // Checkmate, stalemate, and K vs K are all legal chess positions.
        for fen in [
            "rnb1kbnr/pppp1ppp/8/4p3/6Pq/5P2/PPPPP2P/RNBQKBNR w KQkq - 1 3", // Fool's mate
            "7k/5Q2/6K1/8/8/8/8/8 b - - 0 1",                                // Stalemate
            "4k3/8/8/8/8/8/8/4K3 w - - 0 1",                                 // K vs K
        ] {
            let draft = PositionDraft::from_fen(fen, CastlingMode::Standard).expect("parse");
            assert!(draft.validate().is_ok(), "expected legal: {fen}");
        }

        // Missing White king
        let err = PositionDraft::from_fen("4k3/8/8/8/8/8/8/8 w - - 0 1", CastlingMode::Standard)
            .expect("parse")
            .validate()
            .expect_err("missing white king");
        assert_eq!(err.primary_message(), "White is missing a king");

        // Too many kings (White: 2, Black: 2)
        let err =
            PositionDraft::from_fen("3kk3/8/8/8/8/8/8/3KK3 w - - 0 1", CastlingMode::Standard)
                .expect("parse")
                .validate()
                .expect_err("too many kings");
        assert!(
            err.to_string()
                .contains("both sides have too many kings (White: 2, Black: 2)")
        );

        // Pawns on rank 1 and rank 8
        let err =
            PositionDraft::from_fen("4k2P/8/8/8/8/8/8/p3K3 w - - 0 1", CastlingMode::Standard)
                .expect("parse")
                .validate()
                .expect_err("backrank pawns");
        assert!(err.primary_message().contains("rank 1 or rank 8"));
        assert!(err.primary_message().contains("a1"));
        assert!(err.primary_message().contains("h8"));

        // Adjacent kings
        let err = PositionDraft::from_fen("8/8/8/3kK3/8/8/8/8 w - - 0 1", CastlingMode::Standard)
            .expect("parse")
            .validate()
            .expect_err("adjacent kings");
        assert_eq!(err.issues(), &[PositionIssue::AdjacentKings]);
        assert_eq!(err.primary_message(), "kings cannot be on adjacent squares");

        // Opposite check (Black king in check on White's turn)
        let err =
            PositionDraft::from_fen("4k3/4Q3/8/8/8/8/8/4K3 w - - 0 1", CastlingMode::Standard)
                .expect("parse")
                .validate()
                .expect_err("opposite check");
        assert_eq!(
            err.issues(),
            &[PositionIssue::OppositeCheck {
                in_check: Color::Black,
                turn: Color::White,
            }]
        );
        assert_eq!(
            err.primary_message(),
            "Black king is in check, but it is White's turn to move"
        );

        // Impossible check (triple check)
        let err = PositionDraft::from_fen(
            "4k3/3P4/5N2/8/4R3/8/8/4K3 b - - 0 1",
            CastlingMode::Standard,
        )
        .expect("parse")
        .validate()
        .expect_err("triple check");
        assert!(err.issues().contains(&PositionIssue::ImpossibleCheck));
        assert!(err.to_string().contains("impossible"));

        // Too many pawns (> 8)
        let err = PositionDraft::from_fen(
            "4k3/8/8/8/8/P7/PPPPPPPP/4K3 w - - 0 1",
            CastlingMode::Standard,
        )
        .expect("parse")
        .validate()
        .expect_err("9 white pawns");
        assert!(err.to_string().contains("White has 9 pawns (maximum 8)"));

        // Too many pieces (> 16)
        let err = PositionDraft::from_fen(
            "4k3/pppppppp/nnnnnnnn/r7/8/8/8/4K3 w - - 0 1",
            CastlingMode::Standard,
        )
        .expect("parse")
        .validate()
        .expect_err("18 black pieces");
        assert!(err.to_string().contains("Black has 18 pieces (maximum 16)"));

        // Too much promoted material (10 White queens, <= 16 pieces, 0 pawns)
        let err = PositionDraft::from_fen(
            "4k3/8/8/8/QQQQQQQQ/QQ6/8/4K3 w - - 0 1",
            CastlingMode::Standard,
        )
        .expect("parse")
        .validate()
        .expect_err("too many queens");
        assert!(err.to_string().contains("too much material"));
    }

    #[test]
    fn rotate_180_maps_all_squares_preserves_colors_and_prunes_stale_state() {
        // Start from a position after 1. e4 with castling rights, EP square, and counters.
        let mut draft = PositionDraft::from_fen(
            "rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR b KQkq e3 3 7",
            CastlingMode::Standard,
        )
        .expect("parse");
        let original_board = draft.board().clone();

        draft.rotate_180();

        // White's e1 king moves to d8, Black's e8 king moves to d1; e4 pawn moves to d5; colors stay.
        assert_eq!(
            draft.piece_at(Square::D8),
            Some(piece(Color::White, Role::King))
        );
        assert_eq!(
            draft.piece_at(Square::D1),
            Some(piece(Color::Black, Role::King))
        );
        assert_eq!(
            draft.piece_at(Square::D5),
            Some(piece(Color::White, Role::Pawn))
        );
        assert_eq!(
            draft.piece_at(Square::H8),
            Some(piece(Color::White, Role::Rook))
        );
        assert_eq!(
            draft.piece_at(Square::A1),
            Some(piece(Color::Black, Role::Rook))
        );

        // Turn and clocks are preserved; invalid castling rights and EP are pruned.
        assert_eq!(draft.turn(), Color::Black);
        assert_eq!(draft.castling_mode(), CastlingMode::Standard);
        assert_eq!(draft.halfmoves(), 3);
        assert_eq!(draft.fullmoves(), 7);
        assert_eq!(draft.castling_rights(), Bitboard::EMPTY);
        assert_eq!(draft.ep_square(), None);

        // Rotating a second time is an involution on piece placement.
        draft.rotate_180();
        assert_eq!(draft.board(), &original_board);
        assert_eq!(draft.castling_rights(), Bitboard::EMPTY);
        assert!(draft.castling_options().iter().all(|opt| opt.available));
    }
}

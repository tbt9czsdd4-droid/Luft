//! Chess960-ready position state and move model backed by `shakmaty`.

use shakmaty::san::SanPlus;
use shakmaty::uci::UciMove;
use shakmaty::{
    CastlingMode, CastlingSide, Chess, Color, EnPassantMode, FromSetup, Move, Outcome, Piece,
    Position, PositionErrorKinds, Rank, Role, Square,
};
use thiserror::Error;

use crate::error::CoreError;
use crate::fen::{parse_fen, serialize_fen, serialize_fen_with_ep_mode};

/// Why a null-move (opponent-threat) position cannot be constructed from a [`PositionState`].
#[derive(Debug, Error, Clone, Copy, PartialEq, Eq)]
pub enum NullMoveError {
    #[error("cannot analyse opponent threat in a finished position")]
    GameOver,

    #[error("cannot analyse opponent threat while in check")]
    InCheck,
}

/// Canonical Chess960-ready record of a played move.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MoveRecord {
    /// Exact `shakmaty::Move` (stores king+rook squares for castling, Chess960-native).
    pub mv: Move,
    /// Pre-formatted Standard Algebraic Notation including check/mate suffixes (e.g. `Nf3+`, `O-O`).
    pub san: String,
    /// Pre-formatted UCI move string in the game's `CastlingMode` (`e1g1` or `e1h1` for 960).
    pub uci: String,
}

impl MoveRecord {
    /// Origin square for board highlights (the king's starting square for castling).
    pub fn from_square(&self) -> Square {
        match self.mv {
            Move::Normal { from, .. } | Move::EnPassant { from, .. } => from,
            Move::Castle { king, .. } => king,
            Move::Put { to, .. } => to,
        }
    }

    /// Destination square for board highlights.
    ///
    /// In `CastlingMode::Standard`, castling highlights the king's landing square (`g1`/`c1`/`g8`/`c8`);
    /// in `CastlingMode::Chess960`, it highlights the rook square (matching 960 UCI convention).
    pub fn highlight_to_square(&self, mode: CastlingMode) -> Square {
        match self.mv {
            Move::Normal { to, .. } | Move::EnPassant { to, .. } | Move::Put { to, .. } => to,
            Move::Castle { king, rook } => match mode {
                CastlingMode::Standard => standard_castle_king_dest(king, rook),
                CastlingMode::Chess960 => rook,
            },
        }
    }

    /// True if this move is a castling move.
    pub const fn is_castle(&self) -> bool {
        matches!(self.mv, Move::Castle { .. })
    }
}

/// Compute the king's landing square for a castling move (`g1`/`c1` or `g8`/`c8`).
pub fn standard_castle_king_dest(king: Square, rook: Square) -> Square {
    let rank = king.rank();
    let side = CastlingSide::from_queen_side(rook < king);
    match (side, rank) {
        (CastlingSide::KingSide, Rank::First) => Square::G1,
        (CastlingSide::QueenSide, Rank::First) => Square::C1,
        (CastlingSide::KingSide, Rank::Eighth) => Square::G8,
        (CastlingSide::QueenSide, Rank::Eighth) => Square::C8,
        // Fallback for non-standard ranks: king lands on file g or c of its own rank.
        (CastlingSide::KingSide, r) => Square::from_coords(shakmaty::File::G, r),
        (CastlingSide::QueenSide, r) => Square::from_coords(shakmaty::File::C, r),
    }
}

/// Immutable chess position paired with its `CastlingMode` (Standard or Chess960).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PositionState {
    chess: Chess,
    castling_mode: CastlingMode,
}

impl Default for PositionState {
    fn default() -> Self {
        Self::initial()
    }
}

impl PositionState {
    /// Standard starting position (`CastlingMode::Standard`).
    pub fn initial() -> Self {
        Self {
            chess: Chess::default(),
            castling_mode: CastlingMode::Standard,
        }
    }

    /// Construct a position from a FEN / X-FEN / Shredder-FEN string.
    pub fn from_fen(fen: &str, castling_mode: CastlingMode) -> Result<Self, CoreError> {
        parse_fen(fen, castling_mode).map_err(CoreError::from)
    }

    pub(crate) const fn from_chess(chess: Chess, castling_mode: CastlingMode) -> Self {
        Self {
            chess,
            castling_mode,
        }
    }

    /// Access the underlying `shakmaty::Chess` position.
    pub const fn as_chess(&self) -> &Chess {
        &self.chess
    }

    pub const fn castling_mode(&self) -> CastlingMode {
        self.castling_mode
    }

    pub fn turn(&self) -> Color {
        self.chess.turn()
    }

    pub fn fullmoves(&self) -> u32 {
        self.chess.fullmoves().get()
    }

    pub fn halfmoves(&self) -> u32 {
        self.chess.halfmoves()
    }

    pub fn piece_at(&self, square: Square) -> Option<Piece> {
        self.chess.board().piece_at(square)
    }

    pub fn is_check(&self) -> bool {
        self.chess.is_check()
    }

    /// If the side to move is in check, returns their king's square (for UI check highlight).
    pub fn checked_king_square(&self) -> Option<Square> {
        if self.chess.is_check() {
            self.chess.board().king_of(self.chess.turn())
        } else {
            None
        }
    }

    pub fn is_checkmate(&self) -> bool {
        self.chess.is_checkmate()
    }

    pub fn is_stalemate(&self) -> bool {
        self.chess.is_stalemate()
    }

    pub fn is_insufficient_material(&self) -> bool {
        self.chess.is_insufficient_material()
    }

    pub fn is_game_over(&self) -> bool {
        self.chess.is_game_over()
    }

    pub fn outcome(&self) -> Outcome {
        self.chess.outcome()
    }

    /// Serialize this position as a FEN string (using X-FEN/Shredder-FEN when in Chess960 mode).
    pub fn to_fen(&self) -> String {
        serialize_fen(self)
    }

    /// Serialize this position as a FEN string with an explicit [`EnPassantMode`].
    pub fn to_fen_with_ep_mode(&self, ep_mode: EnPassantMode) -> String {
        serialize_fen_with_ep_mode(self, ep_mode)
    }

    /// All legal moves from this position.
    pub fn legal_moves(&self) -> Vec<Move> {
        self.chess.legal_moves().into_iter().collect()
    }

    /// All legal moves from this position formatted in UCI notation for its [`CastlingMode`].
    pub fn legal_uci_moves(&self) -> Vec<String> {
        self.chess
            .legal_moves()
            .into_iter()
            .map(|mv| UciMove::from_move(mv, self.castling_mode).to_string())
            .collect()
    }

    /// Construct the null-move (opponent-threat) position obtained by passing the turn without
    /// making a move.
    ///
    /// Flips the side to move, clears any en passant square, preserves castling rights and
    /// [`CastlingMode`] (Chess960-safe), resets the halfmove clock to `0` so 50-move draw rules
    /// do not mask tactical threats, and increments the fullmove number when passing from Black
    /// to White.
    ///
    /// Rejects finished positions ([`NullMoveError::GameOver`]) and positions where the side to
    /// move is currently in check ([`NullMoveError::InCheck`]).
    pub fn null_move(&self) -> Result<Self, NullMoveError> {
        if self.is_game_over() {
            return Err(NullMoveError::GameOver);
        }
        if self.is_check() {
            return Err(NullMoveError::InCheck);
        }

        let mut setup = self.chess.to_setup(EnPassantMode::Legal);
        let prev_turn = setup.turn;
        setup.turn = !prev_turn;
        setup.ep_square = None;
        setup.halfmoves = 0;
        if prev_turn == Color::Black {
            setup.fullmoves = setup.fullmoves.checked_add(1).unwrap_or(setup.fullmoves);
        }

        let chess = Chess::from_setup(setup, self.castling_mode).map_err(|err| {
            if err.kinds().contains(PositionErrorKinds::OPPOSITE_CHECK) {
                NullMoveError::InCheck
            } else {
                NullMoveError::GameOver
            }
        })?;

        Ok(Self {
            chess,
            castling_mode: self.castling_mode,
        })
    }

    /// Legal destination squares from `from` (useful for UI legal-move indicators).
    ///
    /// In `CastlingMode::Standard`, castling adds the king's landing square (`g1`/`c1`/`g8`/`c8`);
    /// in `CastlingMode::Chess960`, it adds the rook square.
    pub fn legal_targets_from(&self, from: Square) -> Vec<Square> {
        let mut targets = Vec::new();
        for mv in self.chess.legal_moves() {
            let matches_origin = match mv {
                Move::Normal { from: f, .. } | Move::EnPassant { from: f, .. } => f == from,
                Move::Castle { king, .. } => king == from,
                Move::Put { .. } => false,
            };
            if !matches_origin {
                continue;
            }
            let target = match mv {
                Move::Normal { to, .. } | Move::EnPassant { to, .. } => to,
                Move::Castle { king, rook } => match self.castling_mode {
                    CastlingMode::Standard => standard_castle_king_dest(king, rook),
                    CastlingMode::Chess960 => rook,
                },
                Move::Put { to, .. } => to,
            };
            if !targets.contains(&target) {
                targets.push(target);
            }
        }
        targets
    }

    /// Returns true if moving from `from` to `to` is a legal pawn promotion requiring piece choice.
    pub fn needs_promotion(&self, from: Square, to: Square) -> bool {
        self.chess.legal_moves().into_iter().any(|mv| {
            matches!(
                mv,
                Move::Normal {
                    from: f,
                    to: t,
                    promotion: Some(_),
                    ..
                } if f == from && t == to
            )
        })
    }

    /// Resolve a UI click/drag `(from, to, promotion)` into a legal `Move`.
    ///
    /// Supports both king-onto-rook castling (Chess960-native, also accepted in Standard mode)
    /// and standard king-two-squares castling (`e1 -> g1`, `e1 -> c1`, etc.) in Standard mode.
    pub fn resolve_ui_move(
        &self,
        from: Square,
        to: Square,
        promotion: Option<Role>,
    ) -> Result<Move, CoreError> {
        let legal = self.chess.legal_moves();

        // 1. Direct match on normal moves, en passant, and king-onto-rook castling.
        for mv in &legal {
            match *mv {
                Move::Normal {
                    from: f,
                    to: t,
                    promotion: p,
                    ..
                } if f == from && t == to && p == promotion => return Ok(*mv),
                Move::EnPassant { from: f, to: t }
                    if f == from && t == to && promotion.is_none() =>
                {
                    return Ok(*mv);
                }
                Move::Castle { king, rook }
                    if king == from && rook == to && promotion.is_none() =>
                {
                    return Ok(*mv);
                }
                _ => {}
            }
        }

        // 2. Standard-mode king-two-squares castling target (e.g. e1 -> g1).
        if self.castling_mode == CastlingMode::Standard && promotion.is_none() {
            for mv in &legal {
                if let Move::Castle { king, rook } = *mv
                    && king == from
                    && standard_castle_king_dest(king, rook) == to
                {
                    return Ok(*mv);
                }
            }
        }

        Err(CoreError::IllegalMove {
            from,
            to,
            promotion,
        })
    }

    /// Parse a UCI move string (e.g. `e2e4`, `e7e8q`, `e1g1`, or Chess960 `e1h1`) in this position.
    pub fn parse_uci(&self, uci_str: &str) -> Result<Move, CoreError> {
        let trimmed = uci_str.trim();
        let uci = UciMove::from_ascii(trimmed.as_bytes())
            .map_err(|_| CoreError::IllegalUciMove(trimmed.to_string()))?;
        uci.to_move(&self.chess)
            .map_err(|_| CoreError::IllegalUciMove(trimmed.to_string()))
    }

    /// Parse a SAN move string (e.g. `Nf3`, `O-O`, `exd5`, `e8=Q+`) in this position.
    pub fn parse_san(&self, san_str: &str) -> Result<Move, CoreError> {
        let trimmed = san_str.trim();
        let san = SanPlus::from_ascii(trimmed.as_bytes())
            .map_err(|_| CoreError::IllegalSanMove(trimmed.to_string()))?;
        san.san
            .to_move(&self.chess)
            .map_err(|_| CoreError::IllegalSanMove(trimmed.to_string()))
    }

    /// Play a validated `Move`, returning the resulting `PositionState` and its `MoveRecord`.
    pub fn play(&self, mv: Move) -> Result<(Self, MoveRecord), CoreError> {
        if !self.chess.is_legal(mv) {
            return Err(CoreError::IllegalMove {
                from: mv.from().unwrap_or(mv.to()),
                to: mv.to(),
                promotion: mv.promotion(),
            });
        }

        Ok(self.play_legal_unchecked(mv))
    }

    /// Play a `Move` already validated as legal in `self`, avoiding redundant legality checks
    /// and double `Chess` clones.
    pub(crate) fn play_legal_unchecked(&self, mv: Move) -> (Self, MoveRecord) {
        let uci = UciMove::from_move(mv, self.castling_mode).to_string();
        let mut next = self.chess.clone();
        let san = SanPlus::from_move_and_play_unchecked(&mut next, mv).to_string();

        (
            Self {
                chess: next,
                castling_mode: self.castling_mode,
            },
            MoveRecord { mv, san, uci },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initial_position_metadata_and_legal_moves() {
        let pos = PositionState::initial();
        assert_eq!(pos.turn(), Color::White);
        assert_eq!(pos.fullmoves(), 1);
        assert_eq!(pos.halfmoves(), 0);
        assert_eq!(pos.legal_moves().len(), 20);
        assert!(!pos.is_check());
        assert_eq!(pos.checked_king_square(), None);
        assert_eq!(
            pos.to_fen(),
            "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1"
        );
        assert_eq!(
            pos.piece_at(Square::E1),
            Some(Piece {
                color: Color::White,
                role: Role::King
            })
        );

        let e2_targets = pos.legal_targets_from(Square::E2);
        assert_eq!(e2_targets.len(), 2);
        assert!(e2_targets.contains(&Square::E3));
        assert!(e2_targets.contains(&Square::E4));
    }

    #[test]
    fn handles_en_passant_promotion_check_checkmate_and_stalemate() {
        // En passant
        let ep_pos = PositionState::from_fen(
            "rnbqkbnr/ppp1p1pp/8/3pPp2/8/8/PPPP1PPP/RNBQKBNR w KQkq f6 0 3",
            CastlingMode::Standard,
        )
        .expect("valid ep fen");
        let ep_mv = ep_pos
            .resolve_ui_move(Square::E5, Square::F6, None)
            .expect("en passant legal");
        assert!(matches!(ep_mv, Move::EnPassant { .. }));
        let (after_ep, rec) = ep_pos.play(ep_mv).expect("play ep");
        assert_eq!(rec.san, "exf6");
        assert_eq!(rec.uci, "e5f6");
        assert_eq!(after_ep.piece_at(Square::F5), None);

        // Promotion
        let promo_pos =
            PositionState::from_fen("7k/P7/8/8/8/8/8/7K w - - 0 1", CastlingMode::Standard)
                .expect("valid promo fen");
        assert!(promo_pos.needs_promotion(Square::A7, Square::A8));
        assert!(matches!(
            promo_pos.resolve_ui_move(Square::A7, Square::A8, None),
            Err(CoreError::IllegalMove { .. })
        ));
        let promo_mv = promo_pos
            .resolve_ui_move(Square::A7, Square::A8, Some(Role::Queen))
            .expect("queen promotion legal");
        let (after_promo, rec) = promo_pos.play(promo_mv).expect("play promo");
        assert_eq!(rec.san, "a8=Q+");
        assert_eq!(rec.uci, "a7a8q");
        assert!(after_promo.is_check());
        assert_eq!(after_promo.checked_king_square(), Some(Square::H8));

        // Fool's mate checkmate
        let mut pos = PositionState::initial();
        for san in ["f3", "e5", "g4", "Qh4#"] {
            let mv = pos.parse_san(san).expect("valid san");
            let (next, rec) = pos.play(mv).expect("play move");
            assert_eq!(rec.san, san);
            pos = next;
        }
        assert!(pos.is_checkmate());
        assert!(pos.is_game_over());
        assert_eq!(
            pos.outcome(),
            Outcome::Known(shakmaty::KnownOutcome::Decisive {
                winner: Color::Black
            })
        );

        // Stalemate
        let stale =
            PositionState::from_fen("7k/5Q2/6K1/8/8/8/8/8 b - - 0 1", CastlingMode::Standard)
                .expect("valid stalemate fen");
        assert!(stale.is_stalemate());
        assert!(stale.is_game_over());
        assert!(!stale.is_check());
    }

    #[test]
    fn standard_castling_accepts_king_dest_and_king_onto_rook() {
        let pos = PositionState::from_fen(
            "r3k2r/8/8/8/8/8/8/R3K2R w KQkq - 0 1",
            CastlingMode::Standard,
        )
        .expect("valid castling fen");

        let targets = pos.legal_targets_from(Square::E1);
        assert!(targets.contains(&Square::G1));
        assert!(targets.contains(&Square::C1));

        let oo_by_dest = pos
            .resolve_ui_move(Square::E1, Square::G1, None)
            .expect("e1->g1 castles");
        let oo_by_rook = pos
            .resolve_ui_move(Square::E1, Square::H1, None)
            .expect("e1->h1 also castles");
        assert_eq!(oo_by_dest, oo_by_rook);

        let (after_oo, rec) = pos.play(oo_by_dest).expect("play O-O");
        assert!(rec.is_castle());
        assert_eq!(rec.san, "O-O");
        assert_eq!(rec.uci, "e1g1");
        assert_eq!(rec.from_square(), Square::E1);
        assert_eq!(rec.highlight_to_square(CastlingMode::Standard), Square::G1);
        assert_eq!(
            after_oo.piece_at(Square::G1),
            Some(Piece {
                color: Color::White,
                role: Role::King
            })
        );
        assert_eq!(
            after_oo.piece_at(Square::F1),
            Some(Piece {
                color: Color::White,
                role: Role::Rook
            })
        );
    }

    #[test]
    fn chess960_castling_disambiguates_king_step_and_rook_capture_notation() {
        // King on b1, rooks on a1 and e1. Moving b1->c1 is a normal king step (Kc1),
        // while b1->a1 is O-O-O (king to c1, rook to d1) and b1->e1 is O-O (king to g1, rook to f1).
        let pos = PositionState::from_fen(
            "rk2r3/pppppppp/8/8/8/8/PPPPPPPP/RK2R3 w AEae - 0 1",
            CastlingMode::Chess960,
        )
        .expect("valid 960 fen");

        let targets = pos.legal_targets_from(Square::B1);
        assert!(targets.contains(&Square::A1));
        assert!(targets.contains(&Square::E1));
        assert!(targets.contains(&Square::C1));

        // Normal king step b1 -> c1
        let step_mv = pos
            .resolve_ui_move(Square::B1, Square::C1, None)
            .expect("b1->c1 normal step");
        assert!(!matches!(step_mv, Move::Castle { .. }));
        let (_, step_rec) = pos.play(step_mv).expect("play Kc1");
        assert_eq!(step_rec.san, "Kc1");
        assert_eq!(step_rec.uci, "b1c1");

        // Queenside 960 castling b1 -> a1
        let ooo_mv = pos
            .resolve_ui_move(Square::B1, Square::A1, None)
            .expect("b1->a1 960 O-O-O");
        assert!(matches!(
            ooo_mv,
            Move::Castle {
                king: Square::B1,
                rook: Square::A1
            }
        ));
        let (after_ooo, ooo_rec) = pos.play(ooo_mv).expect("play 960 O-O-O");
        assert_eq!(ooo_rec.san, "O-O-O");
        assert_eq!(ooo_rec.uci, "b1a1");
        assert_eq!(
            ooo_rec.highlight_to_square(CastlingMode::Chess960),
            Square::A1
        );
        assert_eq!(
            after_ooo.piece_at(Square::C1),
            Some(Piece {
                color: Color::White,
                role: Role::King
            })
        );
        assert_eq!(
            after_ooo.piece_at(Square::D1),
            Some(Piece {
                color: Color::White,
                role: Role::Rook
            })
        );

        // Kingside 960 castling parsed from UCI `b1e1`
        let oo_mv = pos.parse_uci("b1e1").expect("parse 960 UCI O-O");
        let (after_oo, oo_rec) = pos.play(oo_mv).expect("play 960 O-O");
        assert_eq!(oo_rec.san, "O-O");
        assert_eq!(oo_rec.uci, "b1e1");
        assert_eq!(
            after_oo.piece_at(Square::G1),
            Some(Piece {
                color: Color::White,
                role: Role::King
            })
        );
        assert_eq!(
            after_oo.piece_at(Square::F1),
            Some(Piece {
                color: Color::White,
                role: Role::Rook
            })
        );
    }

    #[test]
    fn rejects_invalid_fen_and_illegal_moves() {
        assert!(matches!(
            PositionState::from_fen("not a fen", CastlingMode::Standard),
            Err(CoreError::InvalidFen(_))
        ));

        let pos = PositionState::initial();
        assert!(matches!(
            pos.resolve_ui_move(Square::E2, Square::E5, None),
            Err(CoreError::IllegalMove { .. })
        ));
        assert!(matches!(
            pos.parse_uci("e2e5"),
            Err(CoreError::IllegalUciMove(_))
        ));
        assert!(matches!(
            pos.parse_san("Ke2"),
            Err(CoreError::IllegalSanMove(_))
        ));
    }

    #[test]
    fn null_move_flips_turn_clears_ep_preserves_castling_and_clocks() {
        // White to move with legal en passant target f6 and non-zero halfmove clock.
        let ep_pos = PositionState::from_fen(
            "rnbqkbnr/ppp1p1pp/8/3pPp2/8/8/PPPP1PPP/RNBQKBNR w KQkq f6 4 3",
            CastlingMode::Standard,
        )
        .expect("valid ep fen");
        let threat = ep_pos.null_move().expect("null move succeeds");
        assert_eq!(threat.turn(), Color::Black);
        assert_eq!(threat.halfmoves(), 0);
        assert_eq!(threat.fullmoves(), 3);
        assert_eq!(
            threat.to_fen(),
            "rnbqkbnr/ppp1p1pp/8/3pPp2/8/8/PPPP1PPP/RNBQKBNR b KQkq - 0 3"
        );

        // Passing from Black to White increments fullmoves.
        let black_pos = PositionState::from_fen(
            "rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR b KQkq - 0 1",
            CastlingMode::Standard,
        )
        .expect("after e4");
        let white_threat = black_pos.null_move().expect("black null move succeeds");
        assert_eq!(white_threat.turn(), Color::White);
        assert_eq!(white_threat.fullmoves(), 2);
        assert_eq!(
            white_threat.to_fen(),
            "rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR w KQkq - 0 2"
        );
    }

    #[test]
    fn null_move_preserves_chess960_mode_and_castling_rights() {
        // Outer-rook Chess960 position.
        let outer = PositionState::from_fen(
            "rk2r3/pppppppp/8/8/8/8/PPPPPPPP/RK2R3 w AEae - 0 1",
            CastlingMode::Chess960,
        )
        .expect("valid outer 960 fen");
        let outer_null = outer.null_move().expect("outer 960 null move");
        assert_eq!(outer_null.castling_mode(), CastlingMode::Chess960);
        assert_eq!(outer_null.turn(), Color::Black);
        let reparsed = PositionState::from_fen(&outer_null.to_fen(), CastlingMode::Chess960)
            .expect("round-trip outer 960 null-move FEN");
        assert_eq!(reparsed, outer_null);
        // Black can still castle on a8/e8 in Chess960 UCI notation.
        let legal_uci = reparsed.legal_uci_moves();
        assert!(legal_uci.contains(&"b8a8".to_owned()), "{legal_uci:?}");
        assert!(legal_uci.contains(&"b8e8".to_owned()), "{legal_uci:?}");

        // Inner-rook Chess960 position: rooks on a1, c1, h1 (reachable with 7 pawns);
        // castling rights on c1 and h1 (X-FEN `CH`).
        let inner = PositionState::from_fen(
            "r1r1k2r/1ppppppp/8/8/8/8/1PPPPPPP/R1R1K2R w CHch - 0 1",
            CastlingMode::Chess960,
        )
        .expect("valid inner 960 fen");
        let inner_null = inner.null_move().expect("inner 960 null move");
        assert_eq!(inner_null.castling_mode(), CastlingMode::Chess960);
        assert_eq!(inner_null.turn(), Color::Black);
        let reparsed_inner = PositionState::from_fen(&inner_null.to_fen(), CastlingMode::Chess960)
            .expect("round-trip inner 960 null-move FEN");
        assert_eq!(reparsed_inner, inner_null);
        let inner_uci = reparsed_inner.legal_uci_moves();
        assert!(inner_uci.contains(&"e8c8".to_owned()), "{inner_uci:?}");
        assert!(inner_uci.contains(&"e8h8".to_owned()), "{inner_uci:?}");
        assert!(!inner_uci.contains(&"e8a8".to_owned()), "{inner_uci:?}");
    }

    #[test]
    fn null_move_rejects_in_check_and_game_over_positions() {
        // In check (not mate): Black king on e8 checked by Qe7, can step to d8/f8.
        let in_check =
            PositionState::from_fen("4k3/4Q3/8/8/8/8/8/4K3 b - - 0 1", CastlingMode::Standard)
                .expect("in check fen");
        assert_eq!(in_check.null_move(), Err(NullMoveError::InCheck));

        // Checkmate (also in check, reported as GameOver).
        let checkmate = PositionState::from_fen(
            "rnb1kbnr/pppp1ppp/8/4p3/6Pq/5P2/PPPPP2P/RNBQKBNR w KQkq - 1 3",
            CastlingMode::Standard,
        )
        .expect("fools mate");
        assert_eq!(checkmate.null_move(), Err(NullMoveError::GameOver));

        // Stalemate.
        let stalemate =
            PositionState::from_fen("7k/5Q2/6K1/8/8/8/8/8 b - - 0 1", CastlingMode::Standard)
                .expect("stalemate");
        assert_eq!(stalemate.null_move(), Err(NullMoveError::GameOver));

        // Insufficient material.
        let bare_kings =
            PositionState::from_fen("4k3/8/8/8/8/8/8/4K3 w - - 0 1", CastlingMode::Standard)
                .expect("bare kings");
        assert_eq!(bare_kings.null_move(), Err(NullMoveError::GameOver));

        // White to move is not game over or in check, but passing the turn stalemates Black.
        let opp_stalemated =
            PositionState::from_fen("7k/5Q2/6K1/8/8/8/8/8 w - - 0 1", CastlingMode::Standard)
                .expect("opp stalemated");
        let after_null = opp_stalemated
            .null_move()
            .expect("null move yields stalemate");
        assert!(after_null.is_stalemate());
        assert!(after_null.is_game_over());
    }
}

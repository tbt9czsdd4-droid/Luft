//! FEN parsing with specific syntax and legality diagnostics, plus FEN serialization.
//!
//! Supports standard 6-field FEN strings, 4-field FEN strings (defaulting halfmove clock
//! to `0` and fullmove number to `1`), and Chess960 X-FEN / Shredder-FEN castling rights.

use std::collections::HashSet;

use shakmaty::fen::{Fen, ParseFenError};
use shakmaty::{
    Bitboard, Board, CastlingMode, Chess, Color, EnPassantMode, PositionErrorKinds, Rank, Setup,
    Square,
};
use thiserror::Error;

use crate::chess::PositionState;

/// Specific syntax or chess-rule error returned when parsing a FEN string.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum FenError {
    #[error("FEN string is empty")]
    Empty,

    #[error("expected 6 space-separated FEN fields (or 4 without move clocks), found {found}")]
    WrongFieldCount { found: usize },

    #[error("piece placement must have 8 ranks separated by '/', found {found}")]
    WrongRankCount { found: usize },

    #[error("rank {rank} is empty (expected 8 squares)")]
    EmptyRank { rank: u8 },

    #[error(
        "invalid piece character '{ch}' on rank {rank} (expected P, N, B, R, Q, K, p, n, b, r, q, k, or 1-8)"
    )]
    InvalidPieceChar { rank: u8, ch: char },

    #[error("rank {rank} has {squares} squares (expected 8)")]
    WrongRankWidth { rank: u8, squares: usize },

    #[error("invalid side to move '{value}' (expected 'w' or 'b')")]
    InvalidTurn { value: String },

    #[error(
        "invalid castling character '{ch}' in '{value}' (expected '-', K/Q/k/q, or file letters A-H/a-h)"
    )]
    InvalidCastlingChar { value: String, ch: char },

    #[error("duplicate castling right '{ch}' in '{value}'")]
    DuplicateCastlingRight { value: String, ch: char },

    #[error("invalid en passant square '{value}' (expected '-' or a square like 'e3' or 'e6')")]
    InvalidEpSquareSyntax { value: String },

    #[error(
        "invalid en passant square '{value}': when {turn} is to move, en passant target must be on rank {expected_rank}"
    )]
    WrongEpRank {
        value: String,
        turn: &'static str,
        expected_rank: u8,
    },

    #[error("invalid halfmove clock '{value}' (expected a non-negative integer)")]
    InvalidHalfmoveClock { value: String },

    #[error("invalid fullmove number '{value}' (expected an integer >= 1)")]
    InvalidFullmoveNumber { value: String },

    #[error("illegal position: {reason}")]
    IllegalPosition { reason: String },
}

/// Syntactically validated FEN parsed into a `shakmaty::fen::Fen` along with raw field strings
/// needed for diagnostics and Chess960 castling resolution.
#[derive(Debug, Clone)]
pub(crate) struct ParsedFenSetup {
    pub(crate) fen: Fen,
    pub(crate) castling_str: String,
}

impl ParsedFenSetup {
    pub(crate) fn has_shredder_castling(&self) -> bool {
        self.castling_str
            .chars()
            .any(|ch| matches!(ch, 'A'..='H' | 'a'..='h'))
    }
}

/// Validate FEN syntax (4-field or 6-field) and parse into a `Setup` without requiring chess legality.
pub(crate) fn parse_fen_setup(fen: &str) -> Result<ParsedFenSetup, FenError> {
    let trimmed = fen.trim();
    if trimmed.is_empty() {
        return Err(FenError::Empty);
    }

    let fields: Vec<&str> = trimmed.split_ascii_whitespace().collect();
    let (placement, turn_str, castling_str, ep_str, halfmove_str, fullmove_str) =
        match fields.as_slice() {
            [placement, turn, castling, ep] => (*placement, *turn, *castling, *ep, "0", "1"),
            [placement, turn, castling, ep, halfmove, fullmove] => {
                (*placement, *turn, *castling, *ep, *halfmove, *fullmove)
            }
            _ => {
                return Err(FenError::WrongFieldCount {
                    found: fields.len(),
                });
            }
        };

    validate_placement(placement)?;
    let turn = validate_turn(turn_str)?;
    validate_castling(castling_str)?;
    validate_ep_square(ep_str, turn)?;
    validate_halfmove_clock(halfmove_str)?;
    validate_fullmove_number(fullmove_str)?;

    let normalized =
        format!("{placement} {turn_str} {castling_str} {ep_str} {halfmove_str} {fullmove_str}");
    let parsed = Fen::from_ascii(normalized.as_bytes()).map_err(|err| {
        map_parse_fen_error(err, castling_str, ep_str, halfmove_str, fullmove_str)
    })?;

    Ok(ParsedFenSetup {
        fen: parsed,
        castling_str: castling_str.to_string(),
    })
}

/// Parse a FEN / X-FEN / Shredder-FEN string into a validated [`PositionState`].
///
/// Accepts both full 6-field FENs and 4-field FENs (filling halfmove clock `0` and
/// fullmove number `1`), ignoring leading/trailing whitespace and extra internal spaces.
pub fn parse_fen(fen: &str, castling_mode: CastlingMode) -> Result<PositionState, FenError> {
    let parsed = parse_fen_setup(fen)?;
    let setup = parsed.fen.as_setup().clone();
    let chess: Chess = parsed.fen.into_position(castling_mode).map_err(|err| {
        let reason =
            describe_position_error(err.kinds(), &setup, &parsed.castling_str, castling_mode);
        FenError::IllegalPosition { reason }
    })?;

    Ok(PositionState::from_chess(chess, castling_mode))
}

/// Serialize a [`PositionState`] to its canonical FEN string (`EnPassantMode::Legal`).
pub fn serialize_fen(position: &PositionState) -> String {
    serialize_fen_with_ep_mode(position, EnPassantMode::Legal)
}

/// Serialize a [`PositionState`] to a FEN string using the specified [`EnPassantMode`].
pub fn serialize_fen_with_ep_mode(position: &PositionState, ep_mode: EnPassantMode) -> String {
    Fen::from_position(position.as_chess(), ep_mode).to_string()
}

fn validate_placement(placement: &str) -> Result<(), FenError> {
    let ranks: Vec<&str> = placement.split('/').collect();
    if ranks.len() != 8 {
        return Err(FenError::WrongRankCount { found: ranks.len() });
    }

    for (idx, rank_str) in ranks.iter().enumerate() {
        let rank_num = 8 - idx as u8;
        if rank_str.is_empty() {
            return Err(FenError::EmptyRank { rank: rank_num });
        }

        let mut squares = 0usize;
        for ch in rank_str.chars() {
            match ch {
                '1'..='8' => squares += (ch as u8 - b'0') as usize,
                'P' | 'N' | 'B' | 'R' | 'Q' | 'K' | 'p' | 'n' | 'b' | 'r' | 'q' | 'k' => {
                    squares += 1;
                }
                _ => {
                    return Err(FenError::InvalidPieceChar { rank: rank_num, ch });
                }
            }
        }

        if squares != 8 {
            return Err(FenError::WrongRankWidth {
                rank: rank_num,
                squares,
            });
        }
    }

    Ok(())
}

fn validate_turn(turn: &str) -> Result<Color, FenError> {
    match turn {
        "w" => Ok(Color::White),
        "b" => Ok(Color::Black),
        _ => Err(FenError::InvalidTurn {
            value: turn.to_string(),
        }),
    }
}

fn validate_castling(castling: &str) -> Result<(), FenError> {
    if castling == "-" {
        return Ok(());
    }

    let mut seen = HashSet::with_capacity(castling.len());
    for ch in castling.chars() {
        let valid = matches!(ch, 'K' | 'Q' | 'k' | 'q' | 'A'..='H' | 'a'..='h');
        if !valid {
            return Err(FenError::InvalidCastlingChar {
                value: castling.to_string(),
                ch,
            });
        }
        if !seen.insert(ch) {
            return Err(FenError::DuplicateCastlingRight {
                value: castling.to_string(),
                ch,
            });
        }
    }

    Ok(())
}

fn validate_ep_square(ep: &str, turn: Color) -> Result<(), FenError> {
    if ep == "-" {
        return Ok(());
    }

    let sq = Square::from_ascii(ep.as_bytes()).map_err(|_| FenError::InvalidEpSquareSyntax {
        value: ep.to_string(),
    })?;

    let (expected_rank_enum, expected_rank_num, turn_label) = match turn {
        Color::White => (Rank::Sixth, 6, "White"),
        Color::Black => (Rank::Third, 3, "Black"),
    };
    if sq.rank() != expected_rank_enum {
        return Err(FenError::WrongEpRank {
            value: ep.to_string(),
            turn: turn_label,
            expected_rank: expected_rank_num,
        });
    }

    Ok(())
}

fn validate_halfmove_clock(halfmove: &str) -> Result<(), FenError> {
    if halfmove.is_empty()
        || !halfmove.bytes().all(|b| b.is_ascii_digit())
        || halfmove.parse::<u32>().is_err()
    {
        return Err(FenError::InvalidHalfmoveClock {
            value: halfmove.to_string(),
        });
    }
    Ok(())
}

fn validate_fullmove_number(fullmove: &str) -> Result<(), FenError> {
    let valid = !fullmove.is_empty()
        && fullmove.bytes().all(|b| b.is_ascii_digit())
        && fullmove.parse::<u32>().is_ok_and(|n| n >= 1);
    if !valid {
        return Err(FenError::InvalidFullmoveNumber {
            value: fullmove.to_string(),
        });
    }
    Ok(())
}

fn map_parse_fen_error(
    err: ParseFenError,
    castling: &str,
    ep: &str,
    halfmove: &str,
    fullmove: &str,
) -> FenError {
    match err {
        ParseFenError::InvalidCastling => FenError::IllegalPosition {
            reason: format!("invalid castling field '{castling}'"),
        },
        ParseFenError::InvalidEpSquare => FenError::InvalidEpSquareSyntax {
            value: ep.to_string(),
        },
        ParseFenError::InvalidHalfmoveClock => FenError::InvalidHalfmoveClock {
            value: halfmove.to_string(),
        },
        ParseFenError::InvalidFullmoves => FenError::InvalidFullmoveNumber {
            value: fullmove.to_string(),
        },
        other => FenError::IllegalPosition {
            reason: other.to_string(),
        },
    }
}

/// Every reason why `setup` is not a legal position, for the user.
///
/// `castling` is the castling field as the user wrote it.
pub(crate) fn describe_position_error(
    kinds: PositionErrorKinds,
    setup: &Setup,
    castling: &str,
    castling_mode: CastlingMode,
) -> String {
    let board = &setup.board;
    let kings = |color| (board.kings() & board.by_color(color)).count();
    let (white_kings, black_kings) = (kings(Color::White), kings(Color::Black));
    let mut reasons: Vec<String> = Vec::new();

    if kinds.contains(PositionErrorKinds::EMPTY_BOARD) {
        reasons.push("board has no pieces".to_owned());
    }
    if kinds.contains(PositionErrorKinds::MISSING_KING) {
        reasons.push(
            match (white_kings, black_kings) {
                (0, 0) => "both White and Black are missing a king",
                (0, _) => "White is missing a king",
                (_, 0) => "Black is missing a king",
                _ => "a king is missing",
            }
            .to_owned(),
        );
    }
    if kinds.contains(PositionErrorKinds::TOO_MANY_KINGS) {
        reasons.push(match (white_kings > 1, black_kings > 1) {
            (true, true) => format!(
                "both sides have too many kings (White: {white_kings}, Black: {black_kings})"
            ),
            (true, false) => format!("White has {white_kings} kings (must have exactly 1)"),
            (false, true) => format!("Black has {black_kings} kings (must have exactly 1)"),
            (false, false) => "a player has too many kings".to_owned(),
        });
    }
    if kinds.contains(PositionErrorKinds::PAWNS_ON_BACKRANK) {
        let squares: Vec<String> = (board.pawns() & Bitboard::BACKRANKS)
            .into_iter()
            .map(|square| square.to_string())
            .collect();
        reasons.push(format!(
            "pawns cannot be placed on rank 1 or rank 8 (found on {})",
            squares.join(", ")
        ));
    }
    if kinds.contains(PositionErrorKinds::OPPOSITE_CHECK) {
        reasons.push(if kings_are_adjacent(board) {
            "kings cannot be on adjacent squares".to_owned()
        } else {
            format!(
                "{} king is in check, but it is {}'s turn to move",
                color_name(!setup.turn),
                color_name(setup.turn)
            )
        });
    }
    if kinds.contains(PositionErrorKinds::INVALID_CASTLING_RIGHTS) {
        let hint = match castling_mode {
            CastlingMode::Standard => {
                " (standard chess requires kings on e1/e8 and rooks on a1/h1/a8/h8)"
            }
            CastlingMode::Chess960 => "",
        };
        reasons.push(format!(
            "castling rights '{castling}' do not match the king and rook positions{hint}"
        ));
    }
    if kinds.contains(PositionErrorKinds::INVALID_EP_SQUARE) {
        let square = setup.ep_square.map_or("-".to_owned(), |sq| sq.to_string());
        reasons.push(format!(
            "en passant square '{square}' is invalid for this board (target and origin squares must be empty with a double-pushed pawn in front)"
        ));
    }
    if kinds.contains(PositionErrorKinds::IMPOSSIBLE_CHECK) {
        reasons.push("check configuration is impossible in a legal chess position".to_owned());
    }
    if kinds.contains(PositionErrorKinds::TOO_MUCH_MATERIAL) {
        reasons.push(describe_too_much_material(board));
    }

    if reasons.is_empty() {
        "position is not legal".to_owned()
    } else {
        reasons.join("; ")
    }
}

const fn color_name(color: Color) -> &'static str {
    match color {
        Color::White => "White",
        Color::Black => "Black",
    }
}

fn kings_are_adjacent(board: &Board) -> bool {
    match (board.king_of(Color::White), board.king_of(Color::Black)) {
        (Some(white), Some(black)) => white.distance(black) <= 1,
        _ => false,
    }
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
    "too much material on the board to be reachable from the starting position".to_owned()
}

#[cfg(test)]
mod tests {
    use shakmaty::Position as _;

    use super::*;

    #[test]
    fn parses_and_serializes_standard_midgame_short_and_chess960_fens() {
        let start = "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1";
        let pos = parse_fen(start, CastlingMode::Standard).expect("start FEN");
        assert_eq!(serialize_fen(&pos), start);

        // Leading/trailing whitespace and multiple internal spaces.
        let padded =
            "  \n rnbqkbnr/ppp1p1pp/8/3pPp2/8/8/PPPP1PPP/RNBQKBNR   w  KQkq  f6  0  3 \t\n";
        let ep_pos = parse_fen(padded, CastlingMode::Standard).expect("padded ep FEN");
        assert_eq!(
            serialize_fen(&ep_pos),
            "rnbqkbnr/ppp1p1pp/8/3pPp2/8/8/PPPP1PPP/RNBQKBNR w KQkq f6 0 3"
        );
        assert_eq!(ep_pos.fullmoves(), 3);
        assert_eq!(ep_pos.as_chess().halfmoves(), 0);

        // 4-field FEN defaults move clocks to 0 and 1.
        let short_fen = "r3k2r/pppq1ppp/2npbn2/2b1p3/2B1P3/2NP1N2/PPP2PPP/R1BQ1RK1 b kq -";
        let short_pos = parse_fen(short_fen, CastlingMode::Standard).expect("4-field FEN");
        assert_eq!(short_pos.turn(), Color::Black);
        assert_eq!(short_pos.as_chess().halfmoves(), 0);
        assert_eq!(short_pos.fullmoves(), 1);
        assert_eq!(serialize_fen(&short_pos), format!("{short_fen} 0 1"));

        // Double pawn push with no adjacent enemy pawn: parses cleanly, Legal EP normalizes to '-'.
        let after_e4_with_ep = "rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR b KQkq e3 0 1";
        let after_e4 = parse_fen(after_e4_with_ep, CastlingMode::Standard).expect("after 1. e4");
        assert_eq!(
            serialize_fen(&after_e4),
            "rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR b KQkq - 0 1"
        );
        assert_eq!(
            serialize_fen_with_ep_mode(&after_e4, EnPassantMode::Always),
            after_e4_with_ep
        );

        // Chess960 Shredder-FEN round-trips through parse and serialize.
        let fen960 = "rk2r3/pppppppp/8/8/8/8/PPPPPPPP/RK2R3 w AEae - 0 1";
        let pos960 = parse_fen(fen960, CastlingMode::Chess960).expect("960 FEN");
        let serialized960 = serialize_fen(&pos960);
        let reparsed960 = parse_fen(&serialized960, CastlingMode::Chess960).expect("reparse 960");
        assert_eq!(pos960, reparsed960);
    }

    #[test]
    fn reports_specific_syntax_errors() {
        assert_eq!(
            parse_fen("   \n\t ", CastlingMode::Standard),
            Err(FenError::Empty)
        );
        assert_eq!(FenError::Empty.to_string(), "FEN string is empty");

        let err = parse_fen("not a fen", CastlingMode::Standard).unwrap_err();
        assert_eq!(err, FenError::WrongFieldCount { found: 3 });
        assert!(
            err.to_string()
                .contains("expected 6 space-separated FEN fields")
        );
        assert!(err.to_string().contains("found 3"));

        let err = parse_fen(
            "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0",
            CastlingMode::Standard,
        )
        .unwrap_err();
        assert_eq!(err, FenError::WrongFieldCount { found: 5 });

        let err = parse_fen(
            "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP w KQkq - 0 1",
            CastlingMode::Standard,
        )
        .unwrap_err();
        assert_eq!(err, FenError::WrongRankCount { found: 7 });
        assert!(err.to_string().contains("8 ranks"));

        let err = parse_fen(
            "rnbqkbnr//8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1",
            CastlingMode::Standard,
        )
        .unwrap_err();
        assert_eq!(err, FenError::EmptyRank { rank: 7 });
        assert!(err.to_string().contains("rank 7 is empty"));

        let err = parse_fen(
            "rnbqkbnr/pppppppp/8/4X3/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1",
            CastlingMode::Standard,
        )
        .unwrap_err();
        assert_eq!(err, FenError::InvalidPieceChar { rank: 5, ch: 'X' });
        assert!(err.to_string().contains("'X'"));
        assert!(err.to_string().contains("rank 5"));

        let err = parse_fen(
            "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPP/RNBQKBNR w KQkq - 0 1",
            CastlingMode::Standard,
        )
        .unwrap_err();
        assert_eq!(
            err,
            FenError::WrongRankWidth {
                rank: 2,
                squares: 7
            }
        );
        assert!(err.to_string().contains("rank 2 has 7 squares"));

        let err = parse_fen(
            "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR W KQkq - 0 1",
            CastlingMode::Standard,
        )
        .unwrap_err();
        assert_eq!(
            err,
            FenError::InvalidTurn {
                value: "W".to_string()
            }
        );
        assert!(err.to_string().contains("expected 'w' or 'b'"));

        let err = parse_fen(
            "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQ- - 0 1",
            CastlingMode::Standard,
        )
        .unwrap_err();
        assert_eq!(
            err,
            FenError::InvalidCastlingChar {
                value: "KQ-".to_string(),
                ch: '-'
            }
        );

        let err = parse_fen(
            "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkK - 0 1",
            CastlingMode::Standard,
        )
        .unwrap_err();
        assert_eq!(
            err,
            FenError::DuplicateCastlingRight {
                value: "KQkK".to_string(),
                ch: 'K'
            }
        );

        let err = parse_fen(
            "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq e9 0 1",
            CastlingMode::Standard,
        )
        .unwrap_err();
        assert_eq!(
            err,
            FenError::InvalidEpSquareSyntax {
                value: "e9".to_string()
            }
        );

        let err = parse_fen(
            "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq e3 0 1",
            CastlingMode::Standard,
        )
        .unwrap_err();
        assert_eq!(
            err,
            FenError::WrongEpRank {
                value: "e3".to_string(),
                turn: "White",
                expected_rank: 6
            }
        );
        assert!(err.to_string().contains("rank 6"));

        let err = parse_fen(
            "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR b KQkq e6 0 1",
            CastlingMode::Standard,
        )
        .unwrap_err();
        assert_eq!(
            err,
            FenError::WrongEpRank {
                value: "e6".to_string(),
                turn: "Black",
                expected_rank: 3
            }
        );
        assert!(err.to_string().contains("rank 3"));

        let err = parse_fen(
            "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - -1 1",
            CastlingMode::Standard,
        )
        .unwrap_err();
        assert_eq!(
            err,
            FenError::InvalidHalfmoveClock {
                value: "-1".to_string()
            }
        );

        let err = parse_fen(
            "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - +0 1",
            CastlingMode::Standard,
        )
        .unwrap_err();
        assert_eq!(
            err,
            FenError::InvalidHalfmoveClock {
                value: "+0".to_string()
            }
        );

        let err = parse_fen(
            "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 0",
            CastlingMode::Standard,
        )
        .unwrap_err();
        assert_eq!(
            err,
            FenError::InvalidFullmoveNumber {
                value: "0".to_string()
            }
        );
    }

    #[test]
    fn reports_specific_illegal_position_errors() {
        // Empty board
        let err = parse_fen("8/8/8/8/8/8/8/8 w - - 0 1", CastlingMode::Standard).unwrap_err();
        assert!(err.to_string().contains("board has no pieces"));
        assert!(
            err.to_string()
                .contains("both White and Black are missing a king")
        );

        // Missing Black king
        let err = parse_fen("8/8/8/8/8/8/8/4K3 w - - 0 1", CastlingMode::Standard).unwrap_err();
        assert!(err.to_string().contains("Black is missing a king"));

        // Two White kings
        let err = parse_fen("4k3/8/8/8/8/8/4K3/4K3 w - - 0 1", CastlingMode::Standard).unwrap_err();
        assert!(err.to_string().contains("White has 2 kings"));

        // Pawn on back rank
        let err = parse_fen("4k2P/8/8/8/8/8/8/4K3 w - - 0 1", CastlingMode::Standard).unwrap_err();
        assert!(err.to_string().contains("rank 1 or rank 8"));
        assert!(err.to_string().contains("h8"));

        // Side not to move is in check (Black king in check on White's turn)
        let err = parse_fen("4k3/4Q3/8/8/8/8/8/4K3 w - - 0 1", CastlingMode::Standard).unwrap_err();
        assert!(
            err.to_string()
                .contains("Black king is in check, but it is White's turn to move")
        );

        // Invalid castling rights (no rook on h1)
        let err = parse_fen(
            "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBN1 w KQkq - 0 1",
            CastlingMode::Standard,
        )
        .unwrap_err();
        assert!(err.to_string().contains("castling rights 'KQkq'"));
        assert!(err.to_string().contains("standard chess requires"));

        // Invalid en passant square (no black pawn pushed to e5)
        let err = parse_fen(
            "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq e6 0 1",
            CastlingMode::Standard,
        )
        .unwrap_err();
        assert!(err.to_string().contains("en passant square 'e6'"));

        // Too much material (10 white queens)
        let err = parse_fen(
            "4k3/8/8/8/QQQQQQQQ/QQ6/8/4K3 w - - 0 1",
            CastlingMode::Standard,
        )
        .unwrap_err();
        assert!(err.to_string().contains("too much material"));

        // Impossible check (triple check by pawn on d7, knight on f6, and rook on e4)
        let err = parse_fen(
            "4k3/3P4/5N2/8/4R3/8/8/4K3 b - - 0 1",
            CastlingMode::Standard,
        )
        .unwrap_err();
        assert!(err.to_string().contains("impossible"));
    }
}

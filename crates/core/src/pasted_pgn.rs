//! Reads the games of a pasted text, whose moves may be written in other ways than a PGN file
//! allows: with figurines or the piece letters of another language, as `e2e4`, `Ng1-f3`, or `0-0`.
//! A line with a move that cannot be played is kept up to this move.

use std::fmt;
use std::slice;

use shakmaty::{CastlingSide, Color, File, Move, Position, Rank, Role, Square};

use crate::chess::{PositionState, standard_castle_king_dest};
use crate::find::{plain_text, read_square};
use crate::pgn::{PgnError, ReadGame, SkippedGames, keep_readable, read_games, read_written_game};
use crate::tree::GameTree;

/// The games of a pasted text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PastedGames {
    /// Readable games in the order of the text; never empty.
    pub games: Vec<PastedGame>,
    /// What had to be left out, or `None` when every game was readable.
    pub skipped: Option<SkippedGames>,
}

impl PastedGames {
    /// True if no game and no part of one had to be left out.
    #[must_use]
    pub fn is_complete(&self) -> bool {
        self.skipped.is_none() && self.games.iter().all(|game| game.stops.is_empty())
    }
}

/// A game of a pasted text, up to the first move of each line that cannot be played.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PastedGame {
    pub tree: GameTree,
    /// The lines that end early, in the order of the text.
    pub stops: Vec<StoppedLine>,
}

/// The place where a line ends early. Prints as the move with its number (`4. Qh8`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoppedLine {
    pub ply: u32,
    pub move_number: u32,
    pub turn: Color,
    /// The move, as it is written in the text.
    pub text: String,
    pub reason: StopReason,
    pub in_variation: bool,
}

/// Why a move cannot be played.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopReason {
    Illegal,
    /// Several legal moves fit, for example `Nd2` with two knights, or `e8` without a new piece.
    Ambiguous,
}

impl fmt::Display for StoppedLine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let dots = self.turn.fold_wb(".", "...");
        write!(f, "{}{dots} {}", self.move_number, self.text)
    }
}

/// Read the games of a pasted text.
///
/// Other notations are only tried for games that [`crate::parse_pgn_bytes`] cannot read
/// completely, so a normal PGN gives the same games in both ways.
pub fn parse_pasted_pgn(text: &str) -> Result<PastedGames, PgnError> {
    let games = read_games(text.as_bytes())?;
    let games = games.into_iter().enumerate().map(|(index, (range, game))| {
        let text = text.get(range).unwrap_or_default();
        read_again(text, index + 1, &game).unwrap_or(game)
    });
    let (games, skipped) = keep_readable(games)?;
    let games = games.into_iter().map(|game| PastedGame {
        tree: game.tree,
        stops: game.stops,
    });
    Ok(PastedGames {
        games: games.collect(),
        skipped,
    })
}

/// True for a single move in any notation that [`parse_pasted_pgn`] reads, legal or not.
#[must_use]
pub fn is_written_move(token: &str) -> bool {
    WrittenMove::parse(&plain_text(token)).is_some()
}

/// Read a game with its moves as they are written, or return `None` if `strict` is as good.
fn read_again(
    text: &str,
    game_index: usize,
    strict: &Result<ReadGame, PgnError>,
) -> Option<Result<ReadGame, PgnError>> {
    let written = WrittenGame::scan(text);
    let strict_moves = strict.as_ref().map_or(0, |game| game.moves);
    let all_read = strict.is_ok() && strict_moves == written.moves.len();
    if all_read || written.moves.is_empty() {
        return None;
    }

    let mut best: Option<ReadGame> = None;
    for letters in PIECE_LETTERS {
        let moves = WrittenMoves {
            moves: written.moves.iter(),
            letters,
        };
        let Ok(game) = read_written_game(&written.text, moves, game_index) else {
            continue;
        };
        let is_complete = game.stops.is_empty();
        if best.as_ref().is_none_or(|best| game.moves > best.moves) {
            best = Some(game);
        }
        if is_complete {
            break;
        }
    }

    let mut best = best?;
    // The strict reader leaves out words it does not know. If it gets further that way, they were
    // probably no moves.
    if best.moves < strict_moves {
        return None;
    }
    // Moves from the middle of a game can only fit the start position by chance.
    let has_position = best.tree.root_fen().is_some();
    let is_unreadable = !has_position && (best.moves == 0 || written.starts_late);
    if is_unreadable && !best.stops.is_empty() {
        let stop = best.stops.swap_remove(0);
        return Some(Err(PgnError::IllegalMove {
            game: game_index,
            ply: stop.ply,
            san: stop.text,
        }));
    }
    Some(Ok(best))
}

// --- Moves ---

const ROLES: [Role; 6] = [
    Role::King,
    Role::Queen,
    Role::Rook,
    Role::Bishop,
    Role::Knight,
    Role::Pawn,
];

/// The letters for [`ROLES`] by language, in the order in which they are tried. They overlap (`R`
/// is a rook in English and a king in French), so a game is read in one language only.
const PIECE_LETTERS: [&str; 6] = [
    "KQRBNP", // English
    "KDTLS",  // German, Danish, Norwegian, Swedish
    "RDTFC",  // French
    "RDTAC",  // Spanish, Italian
    "KDTLP",  // Dutch
    "RDTBC",  // Portuguese
];

/// A move as it is written, not yet compared with a position.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WrittenMove {
    text: String,
    kind: MoveKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum MoveKind {
    Normal {
        piece: Option<PieceMark>,
        file: Option<File>,
        rank: Option<Rank>,
        is_capture: bool,
        to: Square,
        promotion: Option<PieceMark>,
    },
    Castle(CastlingSide),
    /// `--`, which passes the turn. Luft has no such moves.
    Null,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PieceMark {
    Role(Role),
    /// Its meaning depends on the language.
    Letter(char),
}

impl PieceMark {
    fn from_char(ch: char) -> Option<Self> {
        if ('♔'..='♟').contains(&ch) {
            return read_square(ch)?.map(|piece| Self::Role(piece.role));
        }
        PIECE_LETTERS
            .iter()
            .any(|letters| letters.contains(ch))
            .then_some(Self::Letter(ch))
    }

    fn role(self, letters: &str) -> Option<Role> {
        match self {
            Self::Role(role) => Some(role),
            Self::Letter(letter) => letters.find(letter).map(|index| ROLES[index]),
        }
    }
}

impl WrittenMove {
    /// Read a word that has gone through [`plain_text`] and has no check sign.
    fn parse(word: &str) -> Option<Self> {
        // `1.-e5` or `1-e4`
        let word = word
            .strip_prefix('-')
            .filter(|rest| *rest != "-")
            .unwrap_or(word);
        let kind = match word {
            "O-O" | "0-0" | "o-o" => MoveKind::Castle(CastlingSide::KingSide),
            "O-O-O" | "0-0-0" | "o-o-o" => MoveKind::Castle(CastlingSide::QueenSide),
            "--" | "Z0" => MoveKind::Null,
            _ => parse_normal(word)?,
        };
        Some(Self {
            text: word.to_owned(),
            kind,
        })
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// The legal move that is meant, with the piece letters of one language.
    pub fn play(&self, position: &PositionState, letters: &str) -> Result<Move, StopReason> {
        let role = |mark: PieceMark| mark.role(letters).ok_or(StopReason::Illegal);
        let (piece, file, rank, is_capture, to, promotion) = match self.kind {
            MoveKind::Null => return Err(StopReason::Illegal),
            MoveKind::Castle(side) => {
                let castling = position.as_chess().castling_moves(side);
                return castling.first().copied().ok_or(StopReason::Illegal);
            }
            MoveKind::Normal {
                piece,
                file,
                rank,
                is_capture,
                to,
                promotion,
            } => (piece, file, rank, is_capture, to, promotion),
        };
        let from = file.zip(rank);
        let piece = match piece {
            Some(mark) => Some(role(mark)?),
            // `g1f3` does not name the piece.
            None if from.is_some() => None,
            None => Some(Role::Pawn),
        };
        let promotion = promotion.map(role).transpose()?;

        let mut moves = position.legal_moves();
        moves.retain(|mv| match *mv {
            // `e1g1`, or `e1h1` as in Chess960.
            Move::Castle { king, rook } => {
                from == Some((king.file(), king.rank()))
                    && piece.is_none_or(|piece| piece == Role::King)
                    && (to == rook || to == standard_castle_king_dest(king, rook))
            }
            _ => {
                mv.to() == to
                    && piece.is_none_or(|piece| piece == mv.role())
                    && file.is_none_or(|file| mv.from().is_some_and(|from| from.file() == file))
                    && rank.is_none_or(|rank| mv.from().is_some_and(|from| from.rank() == rank))
                    && (promotion.is_none() || promotion == mv.promotion())
            }
        });
        if moves.len() > 1 {
            // Many people leave out the capture sign, so it only counts if it helps.
            let mut fitting = moves.iter().filter(|mv| mv.is_capture() == is_capture);
            if let (Some(&only), None) = (fitting.next(), fitting.next()) {
                return Ok(only);
            }
        }
        match moves.as_slice() {
            [only] => Ok(*only),
            [] => Err(StopReason::Illegal),
            _ => Err(StopReason::Ambiguous),
        }
    }
}

/// Read `Nf3`, `exd5`, `Ng1-f3`, `g1f3`, `S:f3`, `e8D`, and the like, from the end to the start.
fn parse_normal(word: &str) -> Option<MoveKind> {
    // `exd6ep`, or what is left of `exd6e.p.`; and `Qe7=` for an equal position.
    let rest = word.strip_suffix("ep").or_else(|| word.strip_suffix('e'));
    let rest = rest.unwrap_or(word);
    let rest = rest.strip_suffix('=').unwrap_or(rest);
    let (rest, captures_behind) = match rest.strip_suffix(':') {
        Some(rest) => (rest, true),
        None => (rest, false),
    };

    let first = rest.chars().next()?;
    let piece = PieceMark::from_char(first);
    let rest = if piece.is_some() {
        &rest[first.len_utf8()..]
    } else {
        rest
    };

    let last = rest.chars().next_back()?;
    let (rest, promotion) = if last.is_ascii_digit() {
        (rest, None)
    } else {
        let mark = match last {
            'q' | 'r' | 'b' | 'n' => PieceMark::Role(Role::from_char(last)?),
            _ => PieceMark::from_char(last)?,
        };
        let rest = &rest[..rest.len() - last.len_utf8()];
        (rest.strip_suffix(['=', '/']).unwrap_or(rest), Some(mark))
    };

    let split = rest.len().checked_sub(2)?;
    let to = Square::from_ascii(rest.get(split..)?.as_bytes()).ok()?;
    let from = &rest[..split];
    let (from, captures_between) = match from.strip_suffix(['x', 'X', ':', '×']) {
        Some(from) => (from, true),
        None => (from.strip_suffix('-').unwrap_or(from), false),
    };
    let (file, rank) = match *from.as_bytes() {
        [] => (None, None),
        [file @ b'a'..=b'h'] => (File::from_char(file.into()), None),
        // `1e4` is a move behind its number.
        [rank @ b'1'..=b'8'] if piece.is_some() => (None, Rank::from_char(rank.into())),
        [file @ b'a'..=b'h', rank @ b'1'..=b'8'] => {
            (File::from_char(file.into()), Rank::from_char(rank.into()))
        }
        _ => return None,
    };
    if promotion.is_some() && !matches!(to.rank(), Rank::First | Rank::Eighth) {
        return None;
    }
    Some(MoveKind::Normal {
        piece,
        file,
        rank,
        is_capture: captures_behind || captures_between,
        to,
        promotion,
    })
}

/// The moves of a [`WrittenGame`] in one language, one for each placeholder in its text.
#[derive(Debug, Clone)]
pub(crate) struct WrittenMoves<'a> {
    moves: slice::Iter<'a, WrittenMove>,
    letters: &'static str,
}

impl<'a> WrittenMoves<'a> {
    pub fn next_with_letters(&mut self) -> Option<(&'a WrittenMove, &'static str)> {
        self.moves.next().map(|mv| (mv, self.letters))
    }
}

// --- Text ---

/// Stands for a move in the text of a [`WrittenGame`].
const PLACEHOLDER: &str = " -- ";

/// One game, with its moves apart from the rest of the text.
struct WrittenGame {
    /// Headers and comments as they are, and between them numbers, marks, results, brackets, and
    /// a [`PLACEHOLDER`] for each move.
    text: String,
    moves: Vec<WrittenMove>,
    /// The first move has a higher number than 1.
    starts_late: bool,
}

impl WrittenGame {
    fn scan(text: &str) -> Self {
        let mut rest = text.trim_start();
        while rest.starts_with('[') {
            let line_end = rest.find('\n').unwrap_or(rest.len());
            // The moves can follow on the same line.
            let end = rest[..line_end].find("\"]").map_or(line_end, |at| at + 2);
            rest = rest[end..].trim_start();
        }

        let mut game = Self {
            text: text[..text.len() - rest.len()].to_owned(),
            moves: Vec::new(),
            starts_late: false,
        };
        while !rest.is_empty() {
            let (moves, comment) = rest.split_at(rest.find(['{', ';']).unwrap_or(rest.len()));
            game.add_moves(&plain_text(moves));
            let end = if comment.starts_with('{') {
                let end = comment.find('}').map_or(comment.len(), |at| at + 1);
                game.text.push_str(&comment[..end]);
                end
            } else {
                comment.find('\n').unwrap_or(comment.len())
            };
            rest = &comment[end..];
        }
        game
    }

    fn add_moves(&mut self, text: &str) {
        let is_word =
            |ch: char| ch.is_alphanumeric() || "-=:/@×".contains(ch) || ('♔'..='♟').contains(&ch);
        let mut number = None;
        let mut rest = text;
        while let Some(first) = rest.chars().next() {
            let end = rest.find(|ch| !is_word(ch)).unwrap_or(rest.len());
            if end == 0 {
                let is_mark = matches!(first, '.' | '(' | ')' | '!' | '?' | '$' | '*');
                self.text.push(if is_mark { first } else { ' ' });
                rest = &rest[first.len_utf8()..];
            } else {
                self.add_word(&rest[..end], &mut number);
                rest = &rest[end..];
            }
        }
    }

    /// Add a move, number, or result; other words are left out. `number` is the last word if it
    /// was a number.
    fn add_word(&mut self, word: &str, number: &mut Option<u32>) {
        let without_number = word.trim_start_matches(|ch: char| ch.is_ascii_digit());
        let digits = &word[..word.len() - without_number.len()];
        let mv = WrittenMove::parse(word).or_else(|| {
            // `1e4` or `1-e4`
            let mv = WrittenMove::parse(without_number)?;
            self.text.push_str(digits);
            *number = digits.parse().ok();
            Some(mv)
        });
        if let Some(mv) = mv {
            if self.moves.is_empty() {
                self.starts_late = number.is_some_and(|number| number > 1);
            }
            self.moves.push(mv);
            self.text.push_str(PLACEHOLDER);
        } else if without_number.is_empty() || matches!(word, "1-0" | "0-1" | "1/2-1/2" | "½-½") {
            self.text.push_str(word);
            *number = word.parse().ok();
            return;
        } else {
            self.text.push(' ');
        }
        *number = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pgn::{parse_pgn, parse_pgn_bytes};

    const RUY_LOPEZ: &str = "1. e4 e5 2. Nf3 Nc6 3. Bb5 a6 4. Ba4 Nf6 5. O-O b5 6. Bb3 Bb7 \
        7. d3 Be7 8. Re1 O-O 9. Qe2 Re8 10. Kf1 Rb8 *";

    fn only_game(text: &str) -> PastedGame {
        let mut pasted = parse_pasted_pgn(text).unwrap_or_else(|error| panic!("{text}: {error}"));
        assert_eq!((pasted.games.len(), &pasted.skipped), (1, &None), "{text}");
        pasted.games.remove(0)
    }

    fn assert_reads(text: &str, expected: &str) {
        let game = only_game(text);
        assert_eq!(game.stops, [], "{text}");
        let expected = parse_pgn(expected).expect("expected game");
        assert_eq!(game.tree.to_pgn(), expected.to_pgn(), "{text}");
    }

    /// The moves of the game, and each place where a line stops.
    fn stopped(text: &str) -> (String, Vec<(String, StopReason, bool)>) {
        let game = only_game(text);
        let stops = game.stops.iter();
        let stops = stops.map(|stop| (stop.to_string(), stop.reason, stop.in_variation));
        let mut tree = game.tree;
        tree.set_result(None);
        (tree.to_pgn(), stops.collect())
    }

    /// Write the English piece letters in another way; the letters `KQRBN` are replaced in order.
    fn translate(pgn: &str, pieces: &str) -> String {
        pgn.chars()
            .map(|ch| match "KQRBN".find(ch) {
                Some(index) => pieces.chars().nth(index).expect("piece"),
                _ => ch,
            })
            .collect()
    }

    #[test]
    fn reads_figurines_and_the_letters_of_other_languages() {
        for pieces in [
            "KQRBN",
            "♔♕♖♗♘",
            "♚♛♜♝♞",
            "KDTLS",
            "RDTFC",
            "RDTAC",
            "KDTLP",
            "RDTBC",
        ] {
            assert_reads(&translate(RUY_LOPEZ, pieces), RUY_LOPEZ);
        }
        // As browsers copy figurines: with a sign that asks for text instead of an emoji.
        assert_reads("1. e4 e5 2. ♘\u{fe0e}f3 ♞\u{fe0e}c6", "1. e4 e5 2. Nf3 Nc6");
        // Figurines for one side, letters for the other.
        assert_reads("1. ♘f3 Sf6 2. ♙c4 Sc6", "1. Nf3 Nf6 2. c4 Nc6");

        // The strict reader leaves out unknown words, and this is legal without them.
        assert_reads("1. Sf3 Sf6 2. c4 g6 *", "1. Nf3 Nf6 2. c4 g6 *");
        // `R` is a king here, although some of these moves also fit a rook.
        assert_reads(
            "[FEN \"4k3/8/8/8/8/8/3R4/5K2 w - - 0 1\"]\n\n1. Rf2 Rf7 2. Td7+ Re8",
            "[FEN \"4k3/8/8/8/8/8/3R4/5K2 w - - 0 1\"]\n\n1. Kf2 Kf7 2. Rd7+ Ke8",
        );
    }

    #[test]
    fn reads_other_ways_to_write_a_move() {
        let short = "1. e4 e5 2. Nf3 Nc6 3. Bc4 Nf6 4. O-O Nxe4 5. d3 Nd6 6. Nxe5 Nxe5 7. Re1";
        for text in [
            "e2e4 e7e5 g1f3 b8c6 f1c4 g8f6 e1g1 f6e4 d2d3 e4d6 f3e5 c6e5 f1e1",
            "e2e4 e7e5 g1f3 b8c6 f1c4 g8f6 e1h1 f6e4 d2d3 e4d6 f3e5 c6e5 f1e1",
            "1. e2-e4 e7-e5 2. Ng1-f3 Nb8-c6 3. Bf1-c4 Ng8-f6 4. 0-0 Nf6xe4 5. d2-d3 Ne4-d6 \
             6. Nf3xe5 Nc6xe5 7. Rf1-e1",
            // Printed text has long dashes, and special spaces behind the numbers.
            "1.\u{a0}e2–e4 e7–e5 2.\u{a0}Sg1–f3 Sb8–c6 3.\u{a0}Lf1–c4 Sg8–f6 4.\u{a0}0–0 S×e4 \
             5.\u{a0}d3 Sd6 6.\u{a0}S:e5 Se5: 7.\u{a0}Te1",
            // Without the capture signs, and with numbers as in Spanish books.
            "1-e4 e5 2-Cf3 Cc6 3-Ac4 Cf6 4-0-0 Ce4 5-d3 Cd6 6-Ce5 Ce5 7-Te1",
            "1.e4 1.-e5 2.Nf3 2.-Nc6 3.Bc4 Nf6 4.o-o Nxe4 5.d3 Nd6 6.Nxe5= Nxe5 7.Re1",
        ] {
            assert_reads(text, short);
        }

        let fen = |fen: &str, moves: &str| format!("[FEN \"{fen}\"]\n\n{moves}");
        let promotion = "1r2k3/P7/8/8/8/8/8/4K3 w - - 0 1";
        for (text, san) in [
            ("a7xb8D+", "axb8=Q+"),
            ("axb8=D", "axb8=Q+"),
            ("a7b8n", "axb8=N"),
            ("ab8S", "axb8=N"),
            ("a8/T", "a8=R"),
            ("a8♕", "a8=Q"),
        ] {
            assert_reads(&fen(promotion, text), &fen(promotion, san));
        }
        let en_passant = "4k3/8/8/3pP3/8/8/8/4K3 w - d6 0 1";
        for text in ["exd6 e.p.", "exd6e.p.", "ed6ep", "e5d6", "e5:d6"] {
            assert_reads(&fen(en_passant, text), &fen(en_passant, "exd6"));
        }
    }

    #[test]
    fn stops_at_a_move_that_cannot_be_played() {
        use StopReason::{Ambiguous, Illegal};
        let line = |moves: &str, stops: &[(&str, StopReason, bool)]| {
            let stops = stops.iter();
            let stops = stops.map(|&(at, reason, inner)| (at.to_owned(), reason, inner));
            (moves.to_owned(), stops.collect::<Vec<_>>())
        };
        for (text, expected) in [
            (
                "1. e4 e5 2. Nf3 Nc6 3. Bb5 a6 4. Qh8 {no} (4. Ba4 Nf6) Nf6 5. O-O) Be7",
                line(
                    "1. e4 e5 2. Nf3 Nc6 3. Bb5 a6",
                    &[("4. Qh8", Illegal, false)],
                ),
            ),
            // It is named as it is written.
            (
                "1. e4 e5 2. Sf3 Dh8+ 3. d4",
                line("1. e4 e5 2. Nf3", &[("2... Dh8", Illegal, false)]),
            ),
            (
                "1. d4 d5 2. Nf3 Nf6 3. Nd2 e6",
                line("1. d4 d5 2. Nf3 Nf6", &[("3. Nd2", Ambiguous, false)]),
            ),
            (
                "1. d4 -- 2. e4",
                line("1. d4", &[("1... --", Illegal, false)]),
            ),
            // Only the rest of a variation is missing, not the game behind it.
            (
                "1. e4 e5 (1... c5 2. Nf3 d6 3. Ke3 {bad} $1 (3. d4 cxd4) cxd4 {worse}) \
                 (1... Ke6 2. d4) {main} 2. Nf3",
                line(
                    "1. e4 e5 (1... c5 2. Nf3 d6) {main} 2. Nf3",
                    &[("3. Ke3", Illegal, true), ("1... Ke6", Illegal, true)],
                ),
            ),
        ] {
            let (moves, stops) = stopped(text);
            assert_eq!(stops, expected.1, "{text}");
            let expected = parse_pgn(&expected.0).expect("expected game").to_pgn();
            assert_eq!(moves, expected, "{text}");
        }

        // The language that fits longest is used, English if none is better.
        let (_, stops) = stopped("1. e4 e5 2. Cf3 Cc6 3. Fb5 Sf6 4. O-O");
        assert_eq!(stops[0].0, "3... Sf6");
        let (_, stops) = stopped("1. e4 e5 2. Sh8");
        assert_eq!(stops[0].0, "2. Sh8");
    }

    #[test]
    fn a_game_without_a_playable_start_is_unreadable() {
        for (text, ply, san) in [
            ("1. Ke3 *", 1, "Ke3"),
            ("[White \"A\"]\n\n1. Dh8 *", 1, "Dh8"),
            // From the middle of a game: the pawn move is legal at the start only by chance.
            ("14. Bd3 Qe7 15. O-O Rd8", 1, "Bd3"),
            ("14. a3 De7 15. 0-0 Td8", 2, "De7"),
        ] {
            let error = parse_pasted_pgn(text).expect_err(text);
            let san = san.to_owned();
            assert_eq!(error, PgnError::IllegalMove { game: 1, ply, san });
        }
        // But a position is worth opening, and its moves can have any number.
        let position = "[FEN \"4k3/8/8/8/8/8/3R4/5K2 w - - 0 14\"]\n\n";
        assert_eq!(
            stopped(&format!("{position}14. Sh8")).1[0].0,
            "14. Sh8".to_owned()
        );
        assert_eq!(stopped(&format!("{position}14. Td7 Sh8")).1.len(), 1);
    }

    #[test]
    fn everything_but_the_moves_stays_as_it_is() {
        let text = "[White \"Dame, Sf3\"]\n[Annotator \"♘f3 – e2e4\"]\n[Result \"1-0\"]\n\n\
            {Nach Sf3 – 0-0 ♘} 1. e4! e5 $14 2. Sf3 {\nSf3, e2e4: [%cal Gg1f3]\n} \
            (2. f4?! exf4 {Lc4}) Sc6 1-0";
        let expected = "[White \"Dame, Sf3\"]\n[Annotator \"♘f3 – e2e4\"]\n[Result \"1-0\"]\n\n\
            {Nach Sf3 – 0-0 ♘} 1. e4! e5 $14 2. Nf3 {\nSf3, e2e4: [%cal Gg1f3]\n} \
            (2. f4?! exf4 {Lc4}) Nc6 1-0";
        assert_reads(text, expected);
        assert_reads(&text.replace('\n', "\r\n"), &expected.replace('\n', "\r\n"));
        // Also if everything has moved to one line.
        assert_reads(&text.replace("]\n", "] ").replace('\n', " "), &{
            expected.replace("]\n", "]\n\n").replace("{\n", "{")
        });
        // Words of a sentence are no moves.
        assert_reads(
            "Ich spielte 1. e4 e5 2. Sf3 Sc6 3. Lb5 und mein Freund gab in Raum C4 auf (1:30 Uhr)",
            "1. e4 e5 2. Nf3 Nc6 3. Bb5",
        );
    }

    #[test]
    fn every_game_of_a_text_has_its_own_language() {
        let text = "[White \"A\"]\n\n1. e4 e5 2. Sf3 *\n\n[White \"B\"]\n\n1. e4 e5 2. Ke3 *\n\n\
            [White \"C\"]\n[Variant \"Horde\"]\n\n1. e4 *\n\n[White \"D\"]\n\n1. Cf3 Cf6 *\n\n\
            [White \"E\"]\n\n1. e4 {never closed *\n\n[White \"F\"]\n\n1. Nf3 *\n";
        let pasted = parse_pasted_pgn(text).expect("games");
        assert!(!pasted.is_complete());
        let games = pasted.games.iter().map(|game| {
            let name = game.tree.header("White").expect("name").to_owned();
            (name, game.tree.main_line_len() - 1, game.stops.len())
        });
        let expected = [("A", 3, 0), ("B", 2, 1), ("D", 2, 0), ("F", 1, 0)];
        let expected = expected.map(|(name, plies, stops)| (name.to_owned(), plies, stops));
        assert_eq!(games.collect::<Vec<_>>(), expected);
        let skipped = pasted.skipped.expect("two unreadable games");
        assert_eq!(skipped.count, 2);
        assert!(skipped.first_error.to_string().contains("Horde"));

        // Files and links skip all games that are not completely correct.
        let strict = parse_pgn_bytes(text.as_bytes()).expect("games");
        assert_eq!(strict.skipped.map(|skipped| skipped.count), Some(3));
    }

    #[test]
    fn a_normal_pgn_is_read_as_from_a_file() {
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures");
        for name in ["lichess_game.pgn", "lichess_study.pgn", "chesscom_game.pgn"] {
            let text = std::fs::read_to_string(folder.join(name)).expect(name);
            let strict = parse_pgn_bytes(text.as_bytes()).expect(name);
            let pasted = parse_pasted_pgn(&text).expect(name);
            assert!(pasted.is_complete());
            let pasted: Vec<_> = pasted.games.into_iter().map(|game| game.tree).collect();
            assert_eq!(pasted, strict.games, "{name}");
        }
    }

    #[test]
    fn a_thousand_games_do_not_take_long() {
        let time = |text: &str, read: &dyn Fn(&str) -> usize| {
            let start = std::time::Instant::now();
            assert_eq!(read(text), 1000);
            start.elapsed()
        };
        let strict = |text: &str| parse_pgn_bytes(text.as_bytes()).expect("games").games.len();
        let pasted = |text: &str| {
            let pasted = parse_pasted_pgn(text).expect("games");
            assert!(pasted.skipped.is_none());
            let plies = |game: &PastedGame| game.tree.main_line_len() - 1;
            assert!(pasted.games.iter().all(|game| plies(game) == 20));
            pasted.games.len()
        };
        let moves = RUY_LOPEZ.replace('*', "{ a comment } (10... a5) *");
        let games = |moves: &str| format!("[Event \"Club\"]\n\n{moves}\n\n").repeat(1000);
        let normal = time(&games(&moves), &strict);
        println!("strict: {normal:?}");
        // The last one is tried in every language, and all of them fail at the same move.
        for (name, moves) in [
            ("english", moves.clone()),
            ("figurines", translate(&moves, "♔♕♖♗♘")),
            ("portuguese", translate(&moves, "RDTBC")),
            ("wrong move", moves.replace(" (10.", " a1a8 (10.")),
        ] {
            let duration = time(&games(&moves), &pasted);
            println!("{name}: {duration:?}");
            // Generous, because other tests run at the same time.
            let limit = normal * 20 + std::time::Duration::from_secs(2);
            assert!(duration < limit, "{name}: {duration:?}, strict: {normal:?}");
        }
    }

    #[test]
    fn tells_moves_from_words() {
        for token in [
            "e4", "Nf3", "exd5", "O-O", "e8=Q", "R1a3", "♘f3", "Sf3", "e2e4", "Ng1–f3", "0-0-0",
        ] {
            assert!(is_written_move(token), "{token}");
        }
        for token in [
            "",
            "-",
            "4",
            "Be",
            "Bob",
            "C4",
            "1-0",
            "½-½",
            "a4b",
            "Zf3",
            "1/2",
            "♘",
            "e9",
            "ép",
            "r1bqkbnr/pppp1ppp",
            "e4e5e6",
            "me@e4",
            "10:30",
        ] {
            assert!(!is_written_move(token), "{token}");
        }
    }
}

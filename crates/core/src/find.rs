//! Finds positions in any text: FENs, UCI `position` commands, and boards that are drawn with
//! characters or listed piece by piece.

use std::collections::HashSet;
use std::ops::Range;

use shakmaty::{CastlingMode, Color, File, Piece, Rank, Role, Square};

use crate::chess::PositionState;
use crate::draft::PositionDraft;
use crate::fen::{FenError, parse_fen};
use crate::tree::GameTree;

/// A position found by [`find_positions`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundPosition {
    /// The position, with the moves of a `position` command.
    pub tree: GameTree,
    /// Where it starts in the searched text, in bytes.
    pub offset: usize,
    /// The text does not say who is to move and both sides are possible, so White was chosen.
    pub turn_assumed: bool,
    /// The move of a `position` command that is not legal; it and the moves after it are missing.
    pub illegal_move: Option<String>,
    /// The side at the bottom of the board. Only some links tell it, never the text itself.
    pub bottom: Option<Color>,
}

/// Result of [`find_positions`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FoundPositions {
    /// Every different position, in the order of the text.
    pub positions: Vec<FoundPosition>,
    /// Why the first thing that looks like a position is none.
    pub first_error: Option<FenError>,
}

/// Replace typographic characters that only look like the ones of a FEN: dashes, special spaces,
/// invisible characters, and `\/` from JSON.
#[must_use]
pub fn plain_text(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\u{ad}'
            | '\u{200b}'..='\u{200f}'
            | '\u{2060}'
            | '\u{feff}'
            | '\u{fe00}'..='\u{fe0f}' => {}
            '\u{2010}'..='\u{2015}' | '\u{2212}' | '\u{fe58}' | '\u{fe63}' | '\u{ff0d}' => {
                plain.push('-');
            }
            '\r' if chars.peek() == Some(&'\n') => {}
            '\r' | '\u{2028}' | '\u{2029}' => plain.push('\n'),
            '\\' if chars.peek() == Some(&'/') => {}
            '\n' | '\t' => plain.push(ch),
            _ if ch.is_whitespace() => plain.push(' '),
            _ => plain.push(ch),
        }
    }
    plain
}

/// Find every position in `text`, which should have gone through [`plain_text`].
///
/// A FEN may stand anywhere, be broken over two lines, and lack its last fields. Boards are read
/// from eight lines of characters (`r n b q . b n r`, `| r | n |`, `♜♞♝♛`) or from a list
/// (`White: Kg1, pawns f2 g2. Black: Kg8`). A drawn board is left out if the text also has its FEN.
#[must_use]
pub fn find_positions(text: &str) -> FoundPositions {
    let mut result = FoundPositions::default();
    let mut candidates = Vec::new();
    find_fens(text, &mut candidates, &mut result.first_error);
    let with_fen: HashSet<String> = candidates.iter().filter_map(Candidate::placement).collect();
    find_drawn_boards(text, &mut candidates);
    find_piece_lists(text, &mut candidates);
    candidates.retain(|candidate| {
        !candidate.drawn || candidate.placement().is_none_or(|p| !with_fen.contains(&p))
    });
    candidates.sort_by_key(|candidate| candidate.start);

    // A caption such as "Black to move" stands above every board of a text or below every one.
    let caption_above = candidates
        .first()
        .is_some_and(|first| !turns_in(&text[..first.start]).is_empty());
    let mut seen = HashSet::new();
    for (index, candidate) in candidates.iter().enumerate() {
        let caption = if caption_above {
            let from = index.checked_sub(1).map_or(0, |i| candidates[i].end);
            turns_in(text.get(from..candidate.start).unwrap_or_default()).pop()
        } else {
            let to = candidates.get(index + 1).map_or(text.len(), |c| c.start);
            let below = turns_in(text.get(candidate.end..to).unwrap_or_default());
            below.first().copied()
        };
        match candidate.resolve(caption) {
            Ok(found) => {
                let tree = &found.tree;
                let last = tree.end_of_line(tree.root()).unwrap_or(tree.root());
                if seen.insert(tree.uci_position_command(last).ok()) {
                    result.positions.push(found);
                }
            }
            Err(error) => {
                result.first_error.get_or_insert(error);
            }
        }
    }
    result
}

/// Something that looks like a position, with what the text says about it.
struct Candidate<'a> {
    start: usize,
    end: usize,
    position: Result<Stated, FenError>,
    /// Shown by its pieces only, not as a FEN.
    drawn: bool,
    /// Moves of a `position` command.
    moves: Vec<&'a str>,
}

enum Stated {
    Complete(PositionState),
    /// Castling rights, and the side to move if it is `None`, have to be guessed.
    Pieces(PositionDraft, Option<Color>),
}

impl Candidate<'_> {
    /// First field of the FEN.
    fn placement(&self) -> Option<String> {
        let fen = match self.position.as_ref().ok()? {
            Stated::Complete(position) => position.to_fen(),
            Stated::Pieces(draft, _) => draft.to_fen(),
        };
        fen.split(' ').next().map(str::to_owned)
    }

    fn resolve(&self, caption: Option<Color>) -> Result<FoundPosition, FenError> {
        let (position, turn_assumed) = match self.position.as_ref().map_err(Clone::clone)? {
            Stated::Complete(position) => (position.clone(), false),
            Stated::Pieces(draft, turn) => guess_missing(draft, turn.or(caption))?,
        };
        let mut tree = GameTree::from_position_state(position);
        let mut current = tree.root();
        let mut illegal_move = None;
        for uci in &self.moves {
            match tree.add_uci_move(current, uci) {
                Ok(next) => current = next,
                Err(_) => {
                    illegal_move = Some((*uci).to_owned());
                    break;
                }
            }
        }
        Ok(FoundPosition {
            tree,
            offset: self.start,
            turn_assumed,
            illegal_move,
            bottom: None,
        })
    }
}

/// Fill in what a board alone does not tell, by the same rules as for a board in a picture.
///
/// Also returns whether the side to move is only assumed.
fn guess_missing(
    draft: &PositionDraft,
    turn: Option<Color>,
) -> Result<(PositionState, bool), FenError> {
    let position = |turn| {
        let mut draft = draft.clone();
        draft.set_turn(turn);
        draft.enable_available_castling();
        draft.validate()
    };
    match (position(Color::White), position(Color::Black)) {
        (Ok(white), Ok(black)) => Ok(match turn {
            Some(Color::Black) => (black, false),
            Some(Color::White) => (white, false),
            None => (white, true),
        }),
        (Ok(only), Err(_)) | (Err(_), Ok(only)) => Ok((only, false)),
        (Err(error), Err(_)) => Err(FenError::IllegalPosition {
            reason: error.to_string(),
        }),
    }
}

/// Every "White to move", "Black to play and win", and the like.
fn turns_in(text: &str) -> Vec<Color> {
    let text = text.to_ascii_lowercase();
    text.match_indices(" to ")
        .filter_map(|(at, to)| {
            let action = &text[at + to.len()..];
            if !["move", "play", "win", "draw", "mate"]
                .iter()
                .any(|word| action.starts_with(word))
            {
                return None;
            }
            let side = text[..at].rsplit(|ch: char| !ch.is_alphanumeric()).next();
            side_name(side?)
        })
        .collect()
}

fn side_name(word: &str) -> Option<Color> {
    if word.eq_ignore_ascii_case("white") {
        Some(Color::White)
    } else if word.eq_ignore_ascii_case("black") {
        Some(Color::Black)
    } else {
        None
    }
}

// --- FENs and `position` commands ---

fn find_fens<'a>(
    text: &'a str,
    candidates: &mut Vec<Candidate<'a>>,
    first_error: &mut Option<FenError>,
) {
    let mut previous = ' ';
    let mut resume = 0;
    for (at, ch) in text.char_indices() {
        let is_start = !previous.is_alphanumeric() && previous != '/';
        previous = ch;
        if at < resume || !is_start || !ch.is_ascii_alphanumeric() {
            continue;
        }
        let (position, mut end) = if let Some((placement, end)) = read_placement(text, at) {
            read_fields(text, &placement, end)
        } else if let Some(("startpos", end)) = word_at(text, at)
            && !is_in_a_name(text, at..end)
        {
            (Ok(Stated::Complete(PositionState::initial())), end)
        } else {
            if first_error.is_none() {
                *first_error = damaged_placement(&text[at..]);
            }
            continue;
        };
        let mut moves = Vec::new();
        if let Some(("moves", after)) = next_field(text, end) {
            end = after;
            while let Some((uci, after)) = next_field(text, end).filter(|(field, _)| is_uci(field))
            {
                moves.push(uci);
                end = after;
            }
        }
        resume = end;
        candidates.push(Candidate {
            start: at,
            end,
            position,
            drawn: false,
            moves,
        });
    }
}

/// True if the word is only a part of something longer, such as `board_startpos.png`.
fn is_in_a_name(text: &str, word: Range<usize>) -> bool {
    let joins = |ch: char| matches!(ch, '_' | '-' | '.');
    let after = text[word.end..].trim_start_matches(joins);
    text[..word.start].ends_with(joins)
        || after.len() < text.len() - word.end && after.starts_with(char::is_alphanumeric)
}

/// The word that starts at `at`, and its end.
fn word_at(text: &str, at: usize) -> Option<(&str, usize)> {
    let word = text[at..]
        .split(|ch: char| !ch.is_alphanumeric())
        .next()
        .filter(|word| !word.is_empty())?;
    Some((word, at + word.len()))
}

const fn is_placement_char(byte: u8) -> bool {
    matches!(
        byte.to_ascii_lowercase(),
        b'1'..=b'8' | b'p' | b'n' | b'b' | b'r' | b'q' | b'k'
    )
}

/// Read eight complete ranks and return them without spaces, with the place where they end.
///
/// The line may be broken anywhere; a space is only accepted next to a slash.
fn read_placement(text: &str, start: usize) -> Option<(String, usize)> {
    let bytes = text.as_bytes();
    let mut placement = String::new();
    let (mut rank, mut squares) = (1, 0);
    let mut at = start;
    while rank < 8 || squares < 8 {
        let byte = *bytes.get(at)?;
        if byte.is_ascii_whitespace() {
            let gap = bytes[at..]
                .iter()
                .take_while(|byte| byte.is_ascii_whitespace())
                .count();
            let line_breaks = text[at..at + gap].matches('\n').count();
            at += gap;
            if line_breaks > 1
                || line_breaks == 0 && !placement.ends_with('/') && bytes.get(at) != Some(&b'/')
            {
                return None;
            }
            continue;
        }
        if byte == b'/' && squares == 8 {
            (rank, squares) = (rank + 1, 0);
        } else if byte.is_ascii_digit() && is_placement_char(byte) {
            squares += byte - b'0';
        } else if is_placement_char(byte) {
            squares += 1;
        } else {
            return None;
        }
        if squares > 8 {
            return None;
        }
        placement.push(char::from(byte));
        at += 1;
    }
    let goes_on = text[at..].starts_with(|ch: char| ch.is_alphanumeric() || ch == '/');
    (!goes_on).then_some((placement, at))
}

/// Explain what is wrong with something that can only be meant as the board of a FEN.
fn damaged_placement(text: &str) -> Option<FenError> {
    let len = text
        .bytes()
        .take_while(|&byte| byte == b'/' || byte.is_ascii_digit() || is_placement_char(byte))
        .count();
    let placement = &text[..len];
    if placement.matches('/').count() < 5 || !placement.contains(['k', 'K']) {
        return None;
    }
    parse_fen(&format!("{placement} w - - 0 1"), CastlingMode::Standard).err()
}

/// The next field of a FEN without punctuation behind it, at most one line further, and its end.
///
/// The fields are separated by spaces, or by underscores as in Lichess links.
fn next_field(text: &str, at: usize) -> Option<(&str, usize)> {
    let is_gap = |ch: char| ch.is_whitespace() || ch == '_';
    let rest = &text[at..];
    let start = rest.find(|ch| !is_gap(ch))?;
    if start == 0 || rest[..start].matches('\n').count() > 1 {
        return None;
    }
    let rest = &rest[start..];
    let field = rest[..rest.find(is_gap).unwrap_or(rest.len())]
        .trim_end_matches(|ch: char| !ch.is_alphanumeric() && ch != '-');
    Some((field, at + start + field.len()))
}

/// Read as many of the fields behind the board as there are.
fn read_fields(text: &str, placement: &str, after: usize) -> (Result<Stated, FenError>, usize) {
    let mut end = after;
    let mut take = |accept: fn(&str) -> bool| {
        let (field, after) = next_field(text, end).filter(|(field, _)| accept(field))?;
        end = after;
        Some(field)
    };
    let turn = take(|field| matches!(field, "w" | "b" | "W" | "B"));
    let castling = turn.and_then(|_| take(is_castling_field));
    let Some((turn, castling)) = turn.zip(castling) else {
        let draft = PositionDraft::from_fen_smart(
            &format!("{placement} w - - 0 1"),
            CastlingMode::Standard,
        );
        let turn = turn.map(|turn| Color::from_white(turn.eq_ignore_ascii_case("w")));
        return (draft.map(|draft| Stated::Pieces(draft, turn)), end);
    };
    let en_passant = take(is_en_passant_field).unwrap_or("-");
    let is_number = |field: &str| field.len() < 5 && field.bytes().all(|b| b.is_ascii_digit());
    let mut halfmoves = "0";
    let mut fullmoves = "1";
    // `- 3. Bb5` is the number of a move and not a counter.
    if let Some((field, after)) = next_field(text, end)
        && is_number(field)
        && !text[after..].starts_with('.')
    {
        (halfmoves, end) = (field, after);
        if let Some((field, after)) = next_field(text, end)
            && is_number(field)
        {
            // Some programs start to count at zero.
            fullmoves = if field == "0" { "1" } else { field };
            end = after;
        }
    }
    let turn = turn.to_ascii_lowercase();
    let fen = format!("{placement} {turn} {castling} {en_passant} {halfmoves} {fullmoves}");
    let position = parse_fen(&fen, CastlingMode::Standard)
        .or_else(|error| parse_fen(&fen, CastlingMode::Chess960).map_err(|_| error));
    (position.map(Stated::Complete), end)
}

fn is_castling_field(field: &str) -> bool {
    field == "-"
        || (1..=4).contains(&field.len())
            && field
                .bytes()
                .all(|byte| matches!(byte.to_ascii_lowercase(), b'k' | b'q' | b'a'..=b'h'))
}

fn is_en_passant_field(field: &str) -> bool {
    field == "-" || matches!(field.as_bytes(), [b'a'..=b'h', b'3' | b'6'])
}

fn is_uci(field: &str) -> bool {
    let is_square = |square: &[u8]| matches!(square, [b'a'..=b'h', b'1'..=b'8']);
    match field.as_bytes() {
        [from @ .., b'n' | b'b' | b'r' | b'q'] if from.len() == 4 => is_uci(&field[..4]),
        squares => squares.len() == 4 && squares.chunks(2).all(is_square),
    }
}

// --- Drawn boards ---

type Cells = [Option<Piece>; 8];

struct Row {
    start: usize,
    /// Number of the rank next to the row.
    label: Option<char>,
    cells: Cells,
}

fn find_drawn_boards<'a>(text: &'a str, candidates: &mut Vec<Candidate<'a>>) {
    let mut rows: Vec<Row> = Vec::new();
    let mut end = 0;
    for line in text.split_inclusive('\n') {
        let start = end;
        end += line.len();
        let line = line.trim();
        // A line of dashes can be an empty rank or the frame; above the board it is the frame.
        let is_top_frame = rows.is_empty() && line.chars().all(|ch| matches!(ch, '-' | '+'));
        if let Some((label, cells)) = read_row(line).filter(|_| !is_top_frame) {
            rows.push(Row {
                start,
                label,
                cells,
            });
        } else if !line.chars().all(is_frame) {
            rows.clear();
        }
        if rows.len() < 8 {
            continue;
        }
        if let Some(draft) = board_from_rows(&rows) {
            candidates.push(Candidate::drawn(rows[0].start, end, draft));
            rows.clear();
        } else {
            rows.remove(0);
        }
    }
}

impl Candidate<'_> {
    const fn drawn(start: usize, end: usize, draft: PositionDraft) -> Self {
        Self {
            start,
            end,
            position: Ok(Stated::Pieces(draft, None)),
            drawn: true,
            moves: Vec::new(),
        }
    }
}

/// Lines between and around the rows.
fn is_frame(ch: char) -> bool {
    matches!(ch, '+' | '-' | '=' | '_' | '|' | '\u{2500}'..='\u{257f}') || ch.is_whitespace()
}

const fn is_bar(ch: char) -> bool {
    matches!(ch, '|' | '│' | '┃' | '║')
}

/// Read one rank, with or without lines between the squares, and the number next to it.
fn read_row(line: &str) -> Option<(Option<char>, Cells)> {
    let mut parts: Vec<&str> = line.split(is_bar).map(str::trim).collect();
    let mut label = None;
    if parts.len() < 8 {
        // At most the frame has lines: `8 | r n b q k b n r |`.
        let row = parts.iter().max_by_key(|part| part.len())?;
        let mut squares: Vec<char> = row.chars().filter(|ch| !ch.is_whitespace()).collect();
        label = parts.iter().find_map(|part| rank_label(part));
        if squares.len() > 8 && squares.first().is_some_and(|&ch| is_rank(ch)) {
            label = Some(squares.remove(0));
        }
        if squares.len() > 8 && squares.last().is_some_and(|&ch| is_rank(ch)) {
            label = squares.pop();
        }
        let cells: Option<Vec<_>> = squares.into_iter().map(read_square).collect();
        return Some((label, cells?.try_into().ok()?));
    }

    // Every square has its own cell. What is outside the board is a number or empty.
    let (mut open_left, mut open_right) = (true, true);
    while parts.len() > 8 {
        let (first, last) = (*parts.first()?, *parts.last()?);
        if let Some(rank) = rank_label(first) {
            label = Some(rank);
            parts.remove(0);
        } else if let Some(rank) = rank_label(last) {
            label = Some(rank);
            parts.pop();
        } else if open_left && first.is_empty() {
            open_left = false;
            parts.remove(0);
        } else if open_right && last.is_empty() {
            open_right = false;
            parts.pop();
        } else {
            return None;
        }
    }
    let cells: Option<Vec<_>> = parts
        .into_iter()
        .map(|cell| {
            let mut chars = cell.chars();
            match (chars.next(), chars.next()) {
                (None, _) => Some(None),
                (Some(square), None) => read_square(square),
                _ => None,
            }
        })
        .collect();
    Some((label, cells?.try_into().ok()?))
}

const fn is_rank(ch: char) -> bool {
    matches!(ch, '1'..='8')
}

fn rank_label(part: &str) -> Option<char> {
    let mut chars = part.chars();
    chars
        .next()
        .filter(|&ch| is_rank(ch) && chars.next().is_none())
}

/// The piece on a square, `Some(None)` for an empty one, or `None` if this is no square.
pub(crate) fn read_square(ch: char) -> Option<Option<Piece>> {
    const ROLES: [Role; 6] = [
        Role::King,
        Role::Queen,
        Role::Rook,
        Role::Bishop,
        Role::Knight,
        Role::Pawn,
    ];
    let figurine = |first: char, color| {
        let role = ROLES[ch as usize - first as usize];
        Some(Some(Piece { color, role }))
    };
    match ch {
        '♔'..='♙' => figurine('♔', Color::White),
        '♚'..='♟' => figurine('♚', Color::Black),
        '.' | '-' | '_' | '*' | '+' | ':' | '·' | '•' | '∙' | '⋅' | '░' | '▒' | '▓' | '█' | '■'
        | '□' | '▢' | '▣' | '▪' | '▫' | '◻' | '◼' | '◽' | '◾' | '⬛' | '⬜' => {
            Some(None)
        }
        _ => Piece::from_char(ch).map(Some),
    }
}

fn board_from_rows(rows: &[Row]) -> Option<PositionDraft> {
    let label = |row: Option<&Row>| row.and_then(|row| row.label);
    let from_black = label(rows.first()) == Some('1') && label(rows.last()) == Some('8');
    let mut draft = PositionDraft::empty();
    for (row, rank) in rows.iter().zip(Rank::ALL.into_iter().rev()) {
        for (cell, file) in row.cells.iter().zip(File::ALL) {
            if let Some(piece) = *cell {
                draft.place_piece(Square::from_coords(file, rank), piece);
            }
        }
    }
    if from_black {
        draft.rotate_180();
    }
    has_both_kings(&draft).then_some(draft)
}

fn has_both_kings(draft: &PositionDraft) -> bool {
    let board = draft.board();
    [Color::White, Color::Black]
        .into_iter()
        .all(|color| (board.kings() & board.by_color(color)).count() == 1)
}

// --- Piece lists ---

fn find_piece_lists<'a>(text: &'a str, candidates: &mut Vec<Candidate<'a>>) {
    let mut at = 0;
    while let Some((start, word)) = next_word(text, at) {
        at = start + word.len();
        if let Some(side) = listed_side(text, at, word)
            && let Some((draft, end)) = read_piece_list(text, at, side)
        {
            candidates.push(Candidate::drawn(start, end, draft));
            at = end;
        }
    }
}

fn next_word(text: &str, at: usize) -> Option<(usize, &str)> {
    let start = at + text[at..].find(char::is_alphanumeric)?;
    word_at(text, start).map(|(word, _)| (start, word))
}

/// The side whose pieces follow `word`, which ends at `end`: `White`, or `W:`.
fn listed_side(text: &str, end: usize, word: &str) -> Option<Color> {
    let has_colon = text[end..].trim_start().starts_with(':');
    match word {
        "W" | "w" if has_colon => Some(Color::White),
        "B" | "b" if has_colon => Some(Color::Black),
        _ => side_name(word),
    }
}

/// Read the pieces of `side` from `at` on, and then those of the other side.
fn read_piece_list(text: &str, at: usize, side: Color) -> Option<(PositionDraft, usize)> {
    let mut draft = PositionDraft::empty();
    let mut color = side;
    // Squares without a letter are those of pawns, or of the piece named before them.
    let mut role = Role::Pawn;
    let mut end = at;
    let mut at = at;
    while let Some((start, word)) = next_word(text, at) {
        at = start + word.len();
        let square_of = |square: &str| Square::from_ascii(square.as_bytes()).ok();
        let piece = match word.as_bytes() {
            [letter @ (b'K' | b'Q' | b'R' | b'B' | b'N' | b'P'), _, _] => {
                role = Role::Pawn;
                Role::from_char(char::from(*letter)).zip(square_of(&word[1..]))
            }
            _ => square_of(word).map(|square| (role, square)),
        };
        if let Some((role, square)) = piece {
            if draft.piece_at(square).is_some() {
                return None;
            }
            draft.place_piece(square, Piece { color, role });
            end = at;
        } else if let Some(named) = role_name(word) {
            role = named;
        } else if color == side && listed_side(text, at, word) == Some(!side) {
            color = !side;
            role = Role::Pawn;
        } else if !matches!(word, "and" | "on" | "at") {
            break;
        }
    }
    has_both_kings(&draft).then_some((draft, end))
}

fn role_name(word: &str) -> Option<Role> {
    match word.to_ascii_lowercase().trim_end_matches('s') {
        "king" => Some(Role::King),
        "queen" => Some(Role::Queen),
        "rook" => Some(Role::Rook),
        "bishop" => Some(Role::Bishop),
        "knight" => Some(Role::Knight),
        "pawn" => Some(Role::Pawn),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FEN: &str = "r1bqkbnr/pppp1ppp/2n5/4p3/4P3/5N2/PPPP1PPP/RNBQKB1R w KQkq - 2 3";
    const PLACEMENT: &str = "r1bqkbnr/pppp1ppp/2n5/4p3/4P3/5N2/PPPP1PPP/RNBQKB1R";
    const ENDGAME: &str = "8/8/8/4k3/8/8/4P3/4K3 w - - 0 1";

    fn find(text: &str) -> Vec<FoundPosition> {
        find_positions(&plain_text(text)).positions
    }

    /// FEN of every position found, before the moves of a `position` command.
    fn fens(text: &str) -> Vec<String> {
        find(text)
            .iter()
            .map(|found| {
                let root = found.tree.node(found.tree.root()).expect("root");
                root.position().to_fen()
            })
            .collect()
    }

    #[test]
    fn finds_a_fen_wherever_it_stands() {
        for text in [
            FEN.to_owned(),
            format!("FEN: {FEN}"),
            format!("FEN:{FEN}"),
            format!("fen={FEN}."),
            format!("What now? {FEN} I like Bb5"),
            format!("(`{FEN}`)"),
            format!("**{FEN}**"),
            format!("\u{201c}{FEN}\u{201d}, White is better"),
            format!("[FEN \"{FEN}\"]"),
            format!("{{\"fen\":\"{}\"}}", FEN.replace('/', "\\/")),
            FEN.replace(" - ", " \u{2013} "),
            FEN.replace(' ', "\u{a0}"),
            FEN.replace(' ', "_"),
            FEN.replace(' ', "  "),
            FEN.replace("5N2/", "5N2/\r\n"),
            FEN.replace("/5N2", "\n/5N2"),
            FEN.replace("2/PPPP1", "2/ PPPP\n1"),
            FEN.replace(" w ", "\nw "),
            FEN.replace(" - 2", " -\n2"),
            format!("position fen {FEN}"),
        ] {
            assert_eq!(fens(&text), [FEN], "{text}");
        }
    }

    #[test]
    fn missing_fields_are_filled_in() {
        let turn_assumed = |text: &str| find(text)[0].turn_assumed;
        let start = |fields: &str| format!("{PLACEMENT} {fields}");
        for (text, fields, assumed) in [
            (PLACEMENT.to_owned(), "w KQkq - 0 1", true),
            (format!("{PLACEMENT}."), "w KQkq - 0 1", true),
            (start("w"), "w KQkq - 0 1", false),
            (start("b"), "b KQkq - 0 1", false),
            (start("B kq"), "b kq - 0 1", false),
            (start("w KQkq -"), "w KQkq - 0 1", false),
            (start("w KQkq - 2"), "w KQkq - 2 1", false),
            (start("w KQkq - 0 0"), "w KQkq - 0 1", false),
            // EPD, and moves that follow without counters.
            (start("w KQkq - bm Bb5; id \"x\";"), "w KQkq - 0 1", false),
            (start("w KQkq - 3. Bb5 a6"), "w KQkq - 0 1", false),
            (start("and Black to move"), "b KQkq - 0 1", false),
            (
                format!("White to play and win: {PLACEMENT}"),
                "w KQkq - 0 1",
                false,
            ),
        ] {
            assert_eq!(fens(&text), [start(fields)], "{text}");
            assert_eq!(turn_assumed(&text), assumed, "{text}");
        }

        // A king in check tells who is to move, whatever the caption says.
        for text in [
            "4k3/8/8/8/8/8/4R3/4K3",
            "4k3/8/8/8/8/8/4R3/4K3 White to move",
        ] {
            assert_eq!(fens(text), ["4k3/8/8/8/8/8/4R3/4K3 b - - 0 1"]);
            assert!(!turn_assumed(text));
        }
        // Rights that the text denies stay denied, and Chess960 is recognised.
        assert_eq!(fens(&start("w - - 0 5")), [start("w - - 0 5")]);
        let found = find("Game 5: rk2r3/pppppppp/8/8/8/8/PPPPPPPP/RK2R3 w AEae - 0 1");
        assert_eq!(found[0].tree.castling_mode(), CastlingMode::Chess960);
    }

    #[test]
    fn several_positions_keep_their_order_and_their_captions() {
        let other = "8/5pk1/6p1/3P3p/2Q4P/6P1/5PK1/4q3 b - - 0 1";
        let list = format!("1. {FEN}\n2. {ENDGAME}\n3. {other}\n{ENDGAME}");
        assert_eq!(fens(&list), [FEN, ENDGAME, other]);
        let found = find(&list);
        assert_eq!(found[0].offset, 3);
        assert!(found.is_sorted_by_key(|found| found.offset));

        let boards = ["8/8/8/4k3/8/8/4P3/4K3", "8/8/8/4k3/8/8/3P4/4K3"];
        let expected = [
            format!("{} b - - 0 1", boards[0]),
            format!("{} w - - 0 1", boards[1]),
        ];
        let [first, second] = boards;
        for text in [
            format!("Black to move\n{first}\nWhite to move\n{second}"),
            format!("{first}\nBlack to move\n{second}\nWhite to move"),
        ] {
            assert_eq!(fens(&text), expected, "{text}");
        }
    }

    #[test]
    fn position_commands_bring_their_moves() {
        let line = |text: &str| {
            let found = find(text).remove(0);
            let end = found.tree.end_of_line(found.tree.root()).expect("end");
            let moves = found.tree.uci_moves_to_node(end).expect("moves");
            (moves.join(" "), found.illegal_move)
        };
        for (text, moves, illegal) in [
            (
                format!("position fen {FEN} moves f1b5 a7a6"),
                "f1b5 a7a6",
                None,
            ),
            (
                "> position startpos moves e2e4 e7e5\n> go infinite".to_owned(),
                "e2e4 e7e5",
                None,
            ),
            ("position startpos".to_owned(), "", None),
            (
                "startpos moves e2e4 e2e4 e7e5".to_owned(),
                "e2e4",
                Some("e2e4"),
            ),
        ] {
            assert_eq!(
                line(&text),
                (moves.to_owned(), illegal.map(str::to_owned)),
                "{text}"
            );
        }
        // Also a promotion.
        let (moves, _) = line("fen 8/P3k3/8/8/8/8/8/4K3 w - - 0 1 moves a7a8q");
        assert_eq!(moves, "a7a8q");
    }

    #[test]
    fn reads_drawn_boards() {
        let expected = "r3kb1r/ppp5/8/8/4P3/8/5PPP/R3K2R w KQkq - 0 1";
        let plain = "\
r . . . k b . r
p p p . . . . .
. . . . . . . .
. . . . . . . .
. . . . P . . .
. . . . . . . .
. . . . . P P P
R . . . K . . R";
        let ranks: Vec<&str> = plain.lines().collect();
        let join = |line: &dyn Fn(usize, &str) -> String| {
            let lines: Vec<_> = (0..8).map(|row| line(row, ranks[row])).collect();
            lines.join("\n")
        };
        let blank_cells = |rank: &str| rank.replace(' ', " | ").replace('.', " ");
        let figurines = |rank: &str| -> String {
            let letters = "KQRBNPkqrbnp";
            rank.chars()
                .filter(|ch| *ch != ' ')
                .map(|ch| match letters.find(ch) {
                    Some(at) => "♔♕♖♗♘♙♚♛♜♝♞♟".chars().nth(at).expect("figurine"),
                    None => '□',
                })
                .collect()
        };
        for text in [
            plain.to_owned(),
            plain.replace(' ', ""),
            plain.replace('.', "-"),
            plain.replace('\n', "\r\n\r\n"),
            format!("Look:\n--------\n{}\n--------\n", plain.replace(' ', "")),
            join(&|_, rank| figurines(rank)),
            join(&|_, rank| figurines(rank).replace('♟', "♟\u{fe0e}")),
            format!(
                "  a b c d e f g h\n{}\n  a b c d e f g h",
                join(&|row, rank| format!("{} {rank} {}", 8 - row, 8 - row))
            ),
            join(&|row, rank| format!("{}| {rank} |", 8 - row)),
            join(&|row, rank| format!(" {} | {rank}", 8 - row)),
            // Stockfish, and a table in Markdown with the ranks in the first column.
            join(&|row, rank| {
                let line = "+---+---+---+---+---+---+---+---+";
                format!(" {line}\n | {} | {}", blank_cells(rank), 8 - row)
            }),
            join(&|row, rank| format!("| {} | {} |", 8 - row, blank_cells(rank))),
            join(&|_, rank| format!("║ {} ║", blank_cells(rank).replace('|', "│"))),
        ] {
            assert_eq!(fens(&text), [expected], "{text}");
        }

        // Seen from Black's side, as the numbers of the ranks tell.
        let turned: Vec<String> = (0..8)
            .map(|row| {
                let rank: String = ranks[7 - row].chars().rev().collect();
                format!("{} {rank}", row + 1)
            })
            .collect();
        assert_eq!(fens(&turned.join("\n")), [expected]);

        // Captions count, and a FEN of the same board says more than the board.
        let caption = format!("{plain}\nBlack to move");
        assert_eq!(fens(&caption), [expected.replace(" w ", " b ")]);
        let with_fen = format!("{plain}\nFen: {}", expected.replace("0 1", "3 9"));
        assert_eq!(fens(&with_fen), [expected.replace("0 1", "3 9")]);
        assert_eq!(
            fens(&format!("{plain}\n\n{}", plain.replace('P', "."))).len(),
            2
        );
        // Seven ranks are no board.
        assert_eq!(fens(&ranks[..7].join("\n")), [""; 0]);
    }

    #[test]
    fn reads_piece_lists() {
        let expected = "3q2k1/5ppp/8/8/8/8/5PPP/3Q1RK1";
        for text in [
            "White: Kg1, Qd1, Rf1, pawns f2 g2 h2. Black: Kg8, Qd8, pawns f7 g7 h7",
            "White: Kg1 Qd1 Rf1 f2 g2 h2\nBlack: Kg8 Qd8 f7 g7 h7\nCan White win?",
            "W: Kg1, Qd1, Rf1, Pf2, Pg2, Ph2; B: Kg8, Qd8, Pf7, Pg7, Ph7.",
            "Black: Kg8, Qd8, f7, g7, h7 - White: Kg1, Qd1, Rf1, f2, g2, h2",
            "White king g1, queen d1, rook on f1, pawns f2, g2 and h2; \
             black king g8, queen d8, pawns f7, g7 and h7",
        ] {
            assert_eq!(fens(text), [format!("{expected} w - - 0 1")], "{text}");
            assert!(find(text)[0].turn_assumed);
            let caption = format!("Black to move. {text}");
            assert_eq!(fens(&caption), [format!("{expected} b - - 0 1")], "{text}");
        }
        for text in [
            "White: Carlsen, Black: Nakamura",
            "White: e4, Black: e5",
            "White: Kg1 Black: Kg1",
            "White: Kg1, Qd1",
        ] {
            assert_eq!(find_positions(text), FoundPositions::default(), "{text}");
        }
    }

    #[test]
    fn names_what_is_wrong_and_finds_nothing_in_other_text() {
        let error = |text: &str| {
            let found = find_positions(&plain_text(text));
            assert_eq!(found.positions, [], "{text}");
            found.first_error.map(|error| error.to_string())
        };
        for (text, part) in [
            (
                "FEN: rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP w KQkq - 0 1",
                "8 ranks",
            ),
            ("See 8/8/8/9/8/8/4P3/4K3", "rank 5"),
            (
                "See 8/8/8/8/8/8/4P3/4K3 w - - 0 1",
                "Black is missing a king",
            ),
            ("See 4k3/8/8/8/8/8/8/R3K3 w KQ - 0 1", "castling"),
            ("8/8/8/8/8/8/4k3/4K3", "adjacent"),
        ] {
            let error = error(text).expect("error");
            assert!(error.contains(part), "{text}: {error}");
        }
        for text in [
            "",
            "Nothing to see here",
            "On 1/2/3 we played 8/8 rounds",
            "/usr/lib/a/b/c/d/e/f/g/h",
            "1. e4 e5 2. Nf3 Nc6 3. Bb5 a6",
            "The knight is on f3 and the pawn on e4. White to move!",
            // The name of a file is no start position.
            "vision/cropped_brown_startpos.png",
            "Open startpos.pgn please",
            "8\n8\n8\n8\n8\n8\n8\n8",
        ] {
            assert_eq!(error(text), None, "{text}");
        }
    }
}

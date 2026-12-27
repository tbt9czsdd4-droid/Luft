//! Finds chess in pasted text that is not exactly one FEN or link.

use std::borrow::Cow;
use std::collections::HashSet;
use std::ops::Range;

use base64::Engine as _;
use base64::alphabet;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use luft_core::{
    FoundPosition, GameTree, NodeAnnotations, PastedGames, PgnError, find_positions,
    is_written_move, parse_pasted_pgn, plain_text,
};

use crate::link_import::{ChessLink, LinkParseError, ParsedLink, PictureLink, parse_link};
use crate::paste::{ParsedPaste, PasteError, is_supported_chess_host, percent_decode_utf8};

/// More links than this are not fetched from one text, out of respect for the servers.
pub const MAX_PASTED_LINKS: usize = 20;

/// Where a picture begins that is written into a text, for example in a web page.
pub(crate) const EMBEDDED_PICTURE_START: &str = "data:image/";

/// One find in a pasted text that holds several.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PastedItem {
    Position(FoundPosition),
    Link(ChessLink),
}

/// Everything found in a pasted text, in the order of the text; at least two items.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PastedList {
    pub items: Vec<PastedItem>,
    /// Number of links beyond [`MAX_PASTED_LINKS`], which `items` does not have.
    pub links_left_out: usize,
}

/// Find games, positions, and links in `text`.
///
/// A PGN is read as one: a FEN or a link in its headers and comments belongs to the game. In other
/// text, positions and links go before moves, which may only be mentioned there.
pub(crate) fn search_text(text: &str) -> Result<ParsedPaste, PasteError> {
    let whole = match read_pgn(text) {
        Ok(pgn) if pgn.is_complete() && (has_headers(&pgn) || starts_a_game(text)) => {
            return Ok(ParsedPaste::Pgn(pgn));
        }
        whole => whole,
    };
    // The code of a picture must not be searched.
    let picture = embedded_picture(text);
    let without_picture = match &picture {
        Some(range) => Cow::Owned(format!("{} {}", &text[..range.start], &text[range.end..])),
        None => Cow::Borrowed(text),
    };
    // What could not be read may only be the text around the games.
    let unquoted = remove_quoting(&without_picture);
    let games = match read_pgn(&remove_prose(&unquoted)) {
        Ok(pgn) if has_headers(&pgn) => return Ok(ParsedPaste::Pgn(pgn)),
        games => games,
    };

    let links = take_links(&blank_game_notes(&plain_text(&unquoted)));
    let found = find_positions(&links.rest);
    let mut finds: Vec<(usize, PastedItem)> = found
        .positions
        .into_iter()
        .map(|position| (position.offset, PastedItem::Position(position)))
        .chain(links.finds)
        .collect();
    finds.sort_by_key(|(offset, _)| *offset);
    // The same position often stands in a link and beside it.
    let mut seen = HashSet::new();
    finds.retain(|(_, item)| match item {
        PastedItem::Position(position) => seen.insert(position.tree.to_pgn()),
        PastedItem::Link(_) => true,
    });
    let mut items: Vec<PastedItem> = finds.into_iter().map(|(_, item)| item).collect();
    if items.len() > 1 {
        let links_left_out = limit_links(&mut items);
        return Ok(ParsedPaste::List(PastedList {
            items,
            links_left_out,
        }));
    }
    match items.pop() {
        Some(PastedItem::Position(position)) => return Ok(ParsedPaste::Position(position)),
        Some(PastedItem::Link(link)) => return Ok(ParsedPaste::Link(link)),
        None => {}
    }
    if !has_numbered_move(&unquoted) {
        if let Some(range) = picture {
            return decode_picture(&text[range])
                .map(|bytes| ParsedPaste::EmbeddedPicture(bytes.into()))
                .ok_or(PasteError::UnreadablePicture);
        }
        if let Some(picture) = links.picture {
            return Ok(ParsedPaste::PictureLink(picture));
        }
    }

    if let Some(error) = found.first_error {
        return Err(PasteError::InvalidFen(error.to_string()));
    }
    let has_moves = |pgn: &PastedGames| pgn.games.iter().any(|game| game.tree.len() > 1);
    let error = match (games, whole) {
        (Ok(pgn), _) | (_, Ok(pgn)) if has_moves(&pgn) => return Ok(ParsedPaste::Pgn(pgn)),
        (games, _) => games.err(),
    };
    Err(match (links.first_error, error) {
        (Some(error), _) => PasteError::InvalidLink(error),
        (None, Some(error))
            if matches!(error, PgnError::IllegalMove { .. }) || has_games(&unquoted) =>
        {
            PasteError::Unrecognized(error.to_string())
        }
        _ => PasteError::NoChess,
    })
}

/// Drop all but the first [`MAX_PASTED_LINKS`] links and return how many that were.
fn limit_links(items: &mut Vec<PastedItem>) -> usize {
    let mut links = 0;
    items.retain(|item| {
        let is_link = matches!(item, PastedItem::Link(_));
        links += usize::from(is_link);
        !is_link || links <= MAX_PASTED_LINKS
    });
    links.saturating_sub(MAX_PASTED_LINKS)
}

// --- Embedded pictures ---

/// Find the first picture that is written into the text as a `data:` address.
fn embedded_picture(text: &str) -> Option<Range<usize>> {
    let start = text.find(EMBEDDED_PICTURE_START)?;
    let address = &text[start..];
    let is_end = |ch: char| {
        ch.is_whitespace() || matches!(ch, '"' | '\'' | '`' | '<' | '>' | '(' | ')' | '[' | ']')
    };
    let len = address.find(is_end).unwrap_or(address.len());
    Some(start..start + len)
}

/// The bytes of a `data:` address, if they are complete and written in Base64.
fn decode_picture(address: &str) -> Option<Vec<u8>> {
    const BASE64: GeneralPurpose = GeneralPurpose::new(
        &alphabet::STANDARD,
        GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
    );
    let (kind, code) = address.split_once(',')?;
    if !kind.ends_with(";base64") {
        return None;
    }
    let is_code = |ch: char| ch.is_ascii_alphanumeric() || matches!(ch, '+' | '/' | '=');
    let code = code.trim_end_matches(|ch| !is_code(ch));
    BASE64.decode(percent_decode_utf8(code)?).ok()
}

// --- Games ---

/// Read the games of a text, without the empty ones that a stray `*` or `?` leaves.
fn read_pgn(text: &str) -> Result<PastedGames, PgnError> {
    let mut pgn = parse_pasted_pgn(text)?;
    // Luft itself writes a new game as `*`.
    if text != "*" {
        pgn.games.retain(|game| !is_empty_game(&game.tree));
    }
    if pgn.games.is_empty() {
        return Err(pgn
            .skipped
            .map_or(PgnError::EmptyInput, |skipped| skipped.first_error));
    }
    Ok(pgn)
}

fn is_empty_game(game: &GameTree) -> bool {
    let has_notes = |notes: &NodeAnnotations| {
        let without_nags = NodeAnnotations {
            nags: Vec::new(),
            ..notes.clone()
        };
        !without_nags.is_empty()
    };
    game.headers().is_empty()
        && game.len() == 1
        && !game.annotations(game.root()).is_ok_and(has_notes)
}

fn has_headers(pgn: &PastedGames) -> bool {
    let mut games = pgn.games.iter();
    games.any(|game| !game.tree.headers().is_empty())
}

/// True if the text starts with a move, or is one of Luft's own games without any.
fn starts_a_game(text: &str) -> bool {
    let mut text = text.trim_start();
    let mut has_comment = false;
    while let Some((_, rest)) = text.strip_prefix('{').and_then(|rest| rest.split_once('}')) {
        text = rest.trim_start();
        has_comment = true;
    }
    let first = text
        .split_whitespace()
        .map(without_move_number)
        .find(|token| !token.is_empty());
    first.is_some_and(is_move) || text == "*" || has_comment && first == Some("*")
}

fn is_move(token: &str) -> bool {
    is_written_move(token.trim_end_matches(['!', '?', '+', '#', ',', ')']))
}

fn without_move_number(token: &str) -> &str {
    token
        .trim_start_matches(|ch: char| ch.is_ascii_digit())
        .trim_start_matches('.')
}

/// True if a move with its number, such as `1. e4`, stands anywhere in the text.
fn has_numbered_move(text: &str) -> bool {
    let mut after_number = false;
    text.split_whitespace().any(|token| {
        let rest = without_move_number(token);
        let number = &token[..token.len() - rest.len()];
        let is_numbered =
            after_number || number.starts_with(|ch: char| ch != '.') && number.ends_with('.');
        after_number = is_numbered && rest.is_empty();
        is_numbered && is_move(rest)
    })
}

fn is_header_line(line: &str) -> bool {
    let line = line.trim();
    line.strip_prefix('[')
        .is_some_and(|tag| tag.starts_with(|ch: char| ch.is_ascii_alphabetic()))
        && line.contains('"')
        && line.ends_with(']')
}

fn has_games(text: &str) -> bool {
    text.lines().any(is_header_line) || has_numbered_move(text)
}

/// Remove the `>` in front of quoted lines, and the lines around a code block.
fn remove_quoting(text: &str) -> String {
    let mut unquoted = String::with_capacity(text.len());
    for line in text.lines() {
        let mut line = line;
        while let Some(quoted) = line.trim_start().strip_prefix('>') {
            line = quoted.strip_prefix(' ').unwrap_or(quoted);
        }
        let is_fence = line
            .trim()
            .strip_prefix("```")
            .is_some_and(|language| language.chars().all(char::is_alphanumeric));
        if !is_fence {
            unquoted.push_str(line);
        }
        unquoted.push('\n');
    }
    unquoted
}

/// Keep only the paragraphs that can belong to a game.
fn remove_prose(text: &str) -> String {
    let mut kept: Vec<&str> = Vec::new();
    let mut in_comment = false;
    for paragraph in text.split("\n\n") {
        // A greeting may stand directly above the headers.
        let headers_at = paragraph
            .split_inclusive('\n')
            .scan(0, |end, line| {
                let start = *end;
                *end += line.len();
                Some((start, line))
            })
            .find(|(_, line)| is_header_line(line))
            .map(|(start, _)| start);
        let is_prose = |text: &str| {
            !in_comment && !text.contains('{') && !starts_a_game(text) && !has_numbered_move(text)
        };
        match headers_at {
            Some(start) if is_prose(&paragraph[..start]) => kept.push(&paragraph[start..]),
            None if is_prose(paragraph) => {}
            _ => kept.push(paragraph),
        }
        if let Some(brace) = paragraph.rfind(['{', '}']) {
            in_comment = paragraph[brace..].starts_with('{');
        }
    }
    kept.join("\n\n")
}

/// Blank out the headers and, if there are games, their comments, so that every find keeps its
/// place in the text.
fn blank_game_notes(text: &str) -> String {
    let mut has_headers = false;
    let mut without_headers = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        if is_header_line(line) {
            has_headers = true;
            push_blank(&mut without_headers, line);
        } else {
            without_headers.push_str(line);
        }
    }

    let mut without_comments = String::with_capacity(text.len());
    let mut comment_end = None;
    for ch in without_headers.chars() {
        comment_end = comment_end.or(match ch {
            '{' => Some('}'),
            ';' => Some('\n'),
            _ => None,
        });
        if comment_end.is_some() {
            push_blank(&mut without_comments, ch.encode_utf8(&mut [0; 4]));
        } else {
            without_comments.push(ch);
        }
        comment_end = comment_end.filter(|end| *end != ch);
    }
    // In JSON, everything is between braces.
    if has_headers || has_numbered_move(&without_comments) {
        without_comments
    } else {
        without_headers
    }
}

/// Add as many spaces as `text` has bytes, but keep its line breaks.
fn push_blank(target: &mut String, text: &str) {
    target.extend(
        text.bytes()
            .map(|byte| if byte == b'\n' { '\n' } else { ' ' }),
    );
}

// --- Links ---

struct FoundLinks {
    /// The different links to games, and the positions that are written in links.
    finds: Vec<(usize, PastedItem)>,
    /// The first link to a picture.
    picture: Option<PictureLink>,
    /// Why the first other link to Lichess or Chess.com cannot be opened.
    first_error: Option<LinkParseError>,
    /// The text with all web addresses blanked out.
    rest: String,
}

fn take_links(text: &str) -> FoundLinks {
    let is_delimiter = |ch: char| {
        ch.is_whitespace()
            || matches!(
                ch,
                '(' | ')' | '[' | ']' | '{' | '}' | '<' | '>' | '|' | ','
            )
            || matches!(
                ch,
                '"' | '\'' | '`' | '\u{ab}' | '\u{bb}' | '\u{2018}'..='\u{201f}'
            )
    };
    let mut finds = Vec::new();
    let mut seen = HashSet::new();
    let mut picture = None;
    let mut first_error = None;
    let mut rest = String::with_capacity(text.len());
    for word in text.split_inclusive(is_delimiter) {
        let Some(start) = address_start(word) else {
            rest.push_str(word);
            continue;
        };
        let address = word[start..].trim_end_matches(|ch: char| {
            is_delimiter(ch) || matches!(ch, '.' | ';' | ':' | '!' | '?' | '*' | '_' | '~')
        });
        let offset = rest.len() + start;
        match parse_link(address) {
            Ok(ParsedLink::Fetch(link)) => {
                if seen.insert(link.clone()) {
                    finds.push((offset, PastedItem::Link(link)));
                }
            }
            Ok(ParsedLink::Position(position)) => {
                let position = FoundPosition {
                    offset,
                    ..*position
                };
                finds.push((offset, PastedItem::Position(position)));
            }
            Ok(ParsedLink::Picture(link)) => {
                picture.get_or_insert(link);
            }
            Err(LinkParseError::UnsupportedHost { .. }) => {}
            Err(error) => {
                first_error.get_or_insert(error);
            }
        }
        rest.push_str(&word[..start]);
        push_blank(&mut rest, address);
        rest.push_str(&word[start + address.len()..]);
    }
    FoundLinks {
        finds,
        picture,
        first_error,
        rest,
    }
}

/// Where a web address starts in a word: at `https://`, or at a chess site without it.
fn address_start(word: &str) -> Option<usize> {
    if word.contains("://") {
        let word = word.to_ascii_lowercase();
        return word.find("https://").or_else(|| word.find("http://"));
    }
    let (host, _) = word.split_once('/')?;
    is_supported_chess_host(&host.to_ascii_lowercase()).then_some(0)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::paste::{is_pgn_file, parse_smart_paste};

    const FEN: &str = "r1bqkbnr/pppp1ppp/2n5/4p3/4P3/5N2/PPPP1PPP/RNBQKB1R w KQkq - 2 3";
    const ENDGAME: &str = "8/8/8/4k3/8/8/4P3/4K3 w - - 0 1";
    const GAME: &str = "[White \"A\"]\n[Black \"B\"]\n\n1. e4 e5 2. Nf3 Nc6 *";
    const LINK: &str = "https://lichess.org/AbCdEfGh";

    fn root_fen(game: &GameTree) -> String {
        let root = game.node(game.root()).expect("root");
        root.position().to_fen()
    }

    fn plies(game: &GameTree) -> usize {
        game.main_line_len() - 1
    }

    /// What a text opens, in the words of `cases.txt`, and the first position of it.
    fn outcome(text: &str) -> (String, String) {
        let one_game = |game: &GameTree| {
            let result = match (game.root_fen().is_some(), plies(game)) {
                (true, 0) => "position".to_owned(),
                (true, 1) => "position, 1 ply".to_owned(),
                (_, 1) => "1 ply".to_owned(),
                (_, plies) => format!("{plies} plies"),
            };
            (result, root_fen(game))
        };
        match parse_smart_paste(text) {
            Ok(ParsedPaste::Fen(game)) => one_game(&game),
            Ok(ParsedPaste::Position(position)) => one_game(&position.tree),
            Ok(ParsedPaste::Pgn(pgn)) => {
                assert_eq!(pgn.skipped, None, "{text}");
                let stops = pgn.games.iter().flat_map(|game| &game.stops);
                let stops: Vec<_> = stops.map(ToString::to_string).collect();
                let (result, first) = match pgn.games.as_slice() {
                    [game] => one_game(&game.tree),
                    games => (format!("{} games", games.len()), root_fen(&games[0].tree)),
                };
                if stops.is_empty() {
                    (result, first)
                } else {
                    (format!("{result} and a message"), stops.join(", "))
                }
            }
            Ok(ParsedPaste::Link(link)) => ("link".to_owned(), link.to_string()),
            Ok(ParsedPaste::PictureLink(link)) => ("image link".to_owned(), link.url),
            Ok(ParsedPaste::EmbeddedPicture(_)) => ("image".to_owned(), String::new()),
            Ok(ParsedPaste::Files(files)) => {
                let kind = if is_pgn_file(&files[0]) {
                    "pgn"
                } else {
                    "image"
                };
                (format!("{kind} file"), files[0].display().to_string())
            }
            Ok(ParsedPaste::List(list)) => {
                let describe = |item: &PastedItem| match item {
                    PastedItem::Position(position) => ("positions", one_game(&position.tree).1),
                    PastedItem::Link(link) => ("links", link.to_string()),
                };
                let (kind, first) = describe(&list.items[0]);
                let is_mixed = list.items.iter().any(|item| describe(item).0 != kind);
                let kind = if is_mixed { "finds" } else { kind };
                (format!("{} {kind}", list.items.len()), first)
            }
            Err(error) => ("message".to_owned(), error.to_string()),
        }
    }

    #[test]
    fn opens_the_texts_that_people_copy() {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/paste/cases.txt");
        let cases = std::fs::read_to_string(path).expect("cases");
        let cases = cases.replace("\r\n", "\n");
        let mut names = HashSet::new();
        for case in cases.split("\n=====\n") {
            let (head, text) = case.split_once('\n').expect("text");
            let (name, expected) = head.split_once(" -> ").expect("expected result");
            assert!(names.insert(name.to_owned()), "{name} is there twice");
            let (result, first) = outcome(text);
            assert_eq!(result, expected, "{name}: {first}");
            let placement = match name {
                _ if !expected.contains("position") => continue,
                "ascii board stockfish style" | "unicode board" => {
                    "rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR w KQkq"
                }
                "piece list" => "3q2k1/5ppp/8/8/8/8/5PPP/3Q1RK1 w -",
                _ => "r1bqkbnr/pppp1ppp/2n5/4p3/4P3/5N2/PPPP1PPP/RNBQKB1R w KQkq",
            };
            assert!(first.starts_with(placement), "{name}: {first}");
        }
        assert_eq!(names.len(), 42);
    }

    /// A small board as it stands in a web page.
    fn embedded_board() -> (String, Vec<u8>) {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/vision/small_board_corner.png");
        let bytes = std::fs::read(path).expect("fixture");
        let code = base64::engine::general_purpose::STANDARD.encode(&bytes);
        (format!("data:image/png;base64,{code}"), bytes)
    }

    #[test]
    fn a_picture_inside_a_text_is_decoded_unless_there_is_chess_beside_it() {
        let (address, bytes) = embedded_board();
        let picture = Ok(ParsedPaste::EmbeddedPicture(bytes.into()));
        let encoded = address.replace('+', "%2B").replace('=', "%3D");
        for text in [
            address.clone(),
            format!("\"{address}\""),
            format!("{address}."),
            encoded,
            format!("<p>Look:</p>\n<img alt=\"board\" src=\"{address}\" width=\"200\">"),
            format!("![my board]({address}) after e4 it was crazy"),
            address.trim_end_matches('=').to_owned(),
        ] {
            assert!(parse_smart_paste(&text) == picture, "{:.80}", text);
        }

        let image = format!("<img src=\"{address}\">");
        for (text, expected) in [
            (format!("{image}\n{FEN}"), "position"),
            (format!("{image} {LINK}"), "link"),
            (format!("{image}\n{GAME}"), "4 plies"),
            (format!("{image}\n1. e4 e5 2. Nf3 Nc6"), "4 plies"),
        ] {
            assert_eq!(outcome(&text).0, expected);
        }

        // In the comment of a game, the picture belongs to the game.
        let commented = GAME.replace("2. Nf3", &format!("{{ {address} }} 2. Nf3"));
        let Ok(ParsedPaste::Pgn(pgn)) = parse_smart_paste(&commented) else {
            panic!("a game");
        };
        assert!(pgn.games[0].tree.to_pgn().contains(&address));
    }

    #[test]
    fn an_embedded_picture_that_cannot_be_read_gets_its_own_message() {
        let (address, _) = embedded_board();
        let cut_off = (1..4)
            .map(|missing| address[..2001 - missing].to_owned())
            .find(|text| (text.len() - "data:image/png;base64,".len()) % 4 == 1)
            .expect("length that no Base64 has");
        for text in [
            cut_off.as_str(),
            "data:image/svg+xml,%3Csvg%20xmlns='http://www.w3.org/2000/svg'/%3E",
            "data:image/png",
        ] {
            assert_eq!(
                parse_smart_paste(text),
                Err(PasteError::UnreadablePicture),
                "{text:.60}"
            );
        }
    }

    #[test]
    fn games_go_before_what_they_mention_and_positions_before_mentioned_moves() {
        let commented = format!("1. e4 {{ see {LINK} or {FEN} }} e5 2. Nf3 Nc6");
        let with_site = GAME.replace("[White", &format!("[Site \"{LINK}\"]\n[White"));
        let damaged = with_site.replace("Nc6", "Qh4 3. Qh8");
        for (text, expected, first) in [
            (commented.clone(), "4 plies", None),
            (format!("{commented} ({LINK})"), "4 plies", None),
            (with_site.clone(), "4 plies", None),
            // A game with a wrong move does not make its notes a find.
            (damaged, "4 plies and a message", Some("3. Qh8")),
            (
                format!("1. e4 {{ {LINK} }} Qh8 ; {FEN}"),
                "1 ply and a message",
                Some("1... Qh8"),
            ),
            (
                format!("1. Qh8 {{ {LINK} }} e5 ; {FEN}"),
                "message",
                Some("Qh8"),
            ),
            // Other notations are found in the same texts.
            (
                format!(
                    "> Schau mal, Anna:\n>\n> {}",
                    GAME.replace("2. N", "2. S").replace("Nc6", "Sc6")
                ),
                "4 plies",
                None,
            ),
            (
                "Wir spielten 1. Sf3 Sf6 2. ♙c4 und 2... g6, dann Remis".to_owned(),
                "4 plies",
                None,
            ),
            (
                format!("Nach Sf3 {LINK} war es verrückt"),
                "link",
                Some("AbCdEfGh"),
            ),
            // The text around a game, also when it is copied from a mail or a chat.
            (
                format!("Here is my game, Bob:\n\n{GAME}\n\nWhat do you think?"),
                "4 plies",
                None,
            ),
            (format!("Hi!\n{GAME}\n\nThanks, Bob"), "4 plies", None),
            (
                format!("> Look\n>\n> {}\n\nNice!", GAME.replace('\n', "\n> ")),
                "4 plies",
                None,
            ),
            (
                format!("```pgn\n{GAME}\n```\nand\n```\n{GAME}\n```"),
                "2 games",
                None,
            ),
            (format!("My game was {LINK}\n\n{GAME}"), "4 plies", None),
            // Moves that are only mentioned.
            (
                format!("See {LINK} after e4 it was crazy"),
                "link",
                Some("AbCdEfGh"),
            ),
            (
                format!("What about {FEN} and then a3?"),
                "position",
                Some(FEN),
            ),
            (format!("{ENDGAME}\n\n1. e4"), "position", Some(ENDGAME)),
            (
                "we played e4 e5 Nf3 and he resigned".to_owned(),
                "3 plies",
                None,
            ),
            // JSON is no comment.
            (
                format!("{{\"id\": 5, \"fen\": \"{FEN}\"}}"),
                "position",
                Some(FEN),
            ),
        ] {
            let (result, found) = outcome(&text);
            assert_eq!(result, expected, "{text}: {found}");
            if let Some(first) = first {
                assert!(found.contains(first), "{text}: {found}");
            }
        }
    }

    #[test]
    fn finds_links_in_other_text() {
        for text in [
            format!("[my game]({LINK})"),
            format!("**{LINK}**, wow"),
            format!("<{LINK}>."),
            format!("Look:{LINK}!"),
            format!("{LINK}/black#12 and again {LINK}"),
            format!("{{\"url\":\"{}\"}}", LINK.replace('/', "\\/")),
            "on lichess.org/AbCdEfGh.".to_owned(),
            format!("https://example.org/{FEN} and {LINK}"),
        ] {
            let expected = ("link".to_owned(), "Lichess game AbCdEfGh".to_owned());
            assert_eq!(outcome(&text), expected, "{text}");
        }
        assert_eq!(outcome(&format!("{LINK}\n{FEN}\n{ENDGAME}")).0, "3 finds");
        assert_eq!(
            outcome(&format!("{FEN} {LINK}")),
            ("2 finds".to_owned(), FEN.to_owned())
        );

        // A position in a link is found like one in the text, but only once.
        let analysis = format!("https://lichess.org/analysis/{}", FEN.replace(' ', "_"));
        for text in [
            format!("[the position]({analysis}?color=black)!"),
            format!("{analysis}?color=black shows {FEN}"),
        ] {
            let Ok(ParsedPaste::Position(position)) = parse_smart_paste(&text) else {
                panic!("a position: {text}");
            };
            assert_eq!(root_fen(&position.tree), FEN);
            assert_eq!(position.bottom, Some(luft_core::Color::Black), "{text}");
        }
        assert_eq!(
            outcome(&format!("{analysis} {ENDGAME} {LINK}")).0,
            "3 finds"
        );

        // A picture is only worth a download if there is nothing else.
        const PICTURE: &str = "https://i.imgur.com/abcdefg.png";
        for (text, expected) in [
            (format!("![board]({PICTURE}) what about Nf3?"), "image link"),
            (format!("{PICTURE} {FEN}"), "position"),
            (format!("{PICTURE} {LINK}"), "link"),
            (
                format!("We played 1. e4 e5 2. Nf3, see {PICTURE}"),
                "3 plies",
            ),
        ] {
            assert_eq!(outcome(&text).0, expected, "{text}");
        }

        // Another page of a known site is worth a specific message, other sites are not.
        let (result, message) = outcome("Look at https://lichess.org/training please");
        assert_eq!(result, "message");
        assert!(message.contains("training"), "{message}");
        let other = parse_smart_paste("Look at https://example.org/training please");
        assert_eq!(other, Err(PasteError::NoChess));
    }

    #[test]
    fn long_lists_of_links_are_cut() {
        let links: String = (0..MAX_PASTED_LINKS + 5)
            .map(|n| format!("https://lichess.org/AbCdEf{n:02}\n"))
            .collect();
        let Ok(ParsedPaste::List(list)) = parse_smart_paste(&format!("{links}{FEN}")) else {
            panic!("a list");
        };
        assert_eq!(list.items.len(), MAX_PASTED_LINKS + 1);
        assert!(matches!(list.items.last(), Some(PastedItem::Position(_))));
        assert_eq!(list.links_left_out, 5);
    }

    #[test]
    fn text_without_chess_fails_with_one_message() {
        for text in [
            "What do you think?",
            "* milk\n* eggs",
            "Meeting at 10:30, room 5/6. Agenda:\n1. Budget\n2. Plan",
            "{\"name\": \"value\", \"list\": [1, 2, 3]}",
            "fn main() { println!(\"hi\"); }",
            "https://example.org and more",
            "a | b | c\n--|---|--\n1 | 2 | 3",
        ] {
            assert_eq!(parse_smart_paste(text), Err(PasteError::NoChess), "{text}");
        }
        // But a new game, as Luft copies it, can be pasted.
        for text in ["*", "{ Only a comment } *"] {
            assert!(
                matches!(parse_smart_paste(text), Ok(ParsedPaste::Pgn(_))),
                "{text}"
            );
        }
        // A damaged FEN and an illegal move are named.
        for (text, part) in [
            (
                "My FEN is rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP w KQkq - 0 1",
                "8 ranks",
            ),
            ("8/8/8/8/8/8/4P3/4K3 w - - 0 1", "Black is missing a king"),
            ("Qh8 e5", "Qh8"),
        ] {
            let message = parse_smart_paste(text).expect_err(text).to_string();
            assert!(message.contains(part), "{text}: {message}");
        }
    }
}

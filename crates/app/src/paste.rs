//! Smart Paste auto-detection and parsing for clipboard text (`Ctrl+V`).
//!
//! Classifies clipboard text into a validated Lichess/Chess.com link ([`ChessLink`]),
//! a link to a picture on any website ([`PictureLink`]), a Standard or Chess960 FEN position, a single-/multi-game PGN, or a local image
//! file path / `file://` URI (PNG/JPEG/WebP), returning specific diagnostics (and
//! suggesting PGN paste for unsupported URLs) when input cannot be imported.
//! Anything else is searched for chess in `text_search.rs`.

use std::fmt;
use std::path::{Path, PathBuf};

use luft_core::{CastlingMode, FoundPosition, GameTree, PastedGames};

use crate::link_import::{
    ChessLink, LinkParseError, ParsedLink, PictureLink, parse_link, parse_picture_link,
};
use crate::text_search::{PastedList, search_text};

/// Supported raster image extensions for local file / `file://` Smart Paste and image import.
pub const SUPPORTED_IMAGE_EXTENSIONS: [&str; 4] = ["png", "jpg", "jpeg", "webp"];

/// Successful classification and parse result for clipboard text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParsedPaste {
    /// A single position parsed from a 4- or 6-field Standard/Chess960 FEN.
    Fen(GameTree),
    /// The readable games of a single- or multi-game PGN, or of moves in another notation.
    Pgn(PastedGames),
    /// A validated Lichess or Chess.com link ready for background HTTP import.
    Link(ChessLink),
    /// A link to a picture on any website, which has to be downloaded for offline board vision.
    PictureLink(PictureLink),
    /// A local PNG/JPEG/WebP image file path (or decoded `file://` URI) for offline board vision.
    ImageFile(PathBuf),
    /// The only position in a longer text or in a link, or one that is no complete FEN.
    Position(FoundPosition),
    /// Several positions and links in one text.
    List(PastedList),
}

/// User-facing error when clipboard text cannot be imported by Smart Paste.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PasteError {
    Empty,
    InvalidFen(String),
    InvalidLink(LinkParseError),
    /// There is a game, but it cannot be read.
    Unrecognized(String),
    NoChess,
}

impl fmt::Display for PasteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("Clipboard is empty"),
            Self::InvalidFen(msg) => f.write_str(msg),
            Self::InvalidLink(err) => {
                let message = err.to_string();
                if message.contains("PGN") || matches!(err, LinkParseError::Explained(_)) {
                    f.write_str(&message)
                } else {
                    write!(f, "{message} — paste the PGN instead")
                }
            }
            Self::Unrecognized(detail) => {
                write!(
                    f,
                    "Clipboard does not contain a valid FEN, PGN, game URL, or image ({detail})"
                )
            }
            Self::NoChess => {
                f.write_str("Clipboard does not contain a FEN, PGN, game URL, or image")
            }
        }
    }
}

impl std::error::Error for PasteError {}

/// Auto-detect and parse clipboard `input` as a game URL, FEN, single-/multi-game PGN,
/// or local image file path / `file://` URI.
///
/// Priority order:
/// 1. URL (`http://`, `https://`, or Lichess/Chess.com links) of games, a position, or a picture
/// 2. Local image file path or `file://` URI (checked before FEN so deep `/a/b/c/d/e/f.png` paths
///    with 5+ slashes are never misclassified as malformed FENs)
/// 3. Standard or Chess960 FEN
/// 4. Single- or multi-game PGN
/// 5. Positions, links, and moves anywhere in the text
pub fn parse_smart_paste(input: &str) -> Result<ParsedPaste, PasteError> {
    let trimmed = input.trim().trim_start_matches('\u{feff}').trim();
    if trimmed.is_empty() {
        return Err(PasteError::Empty);
    }

    if looks_like_url(trimmed) {
        return match parse_link(trimmed) {
            Ok(ParsedLink::Fetch(link)) => Ok(ParsedPaste::Link(link)),
            Ok(ParsedLink::Position(position)) => Ok(ParsedPaste::Position(*position)),
            Err(error) => parse_picture_link(trimmed)
                .map(ParsedPaste::PictureLink)
                .ok_or(PasteError::InvalidLink(error)),
        };
    }

    if let Some(image_path) = parse_image_file_paste(trimmed) {
        return Ok(ParsedPaste::ImageFile(image_path));
    }

    let mut fen_error = None;
    if looks_like_fen(trimmed) {
        match GameTree::from_fen(trimmed, CastlingMode::Standard) {
            Ok(tree) => return Ok(ParsedPaste::Fen(tree)),
            Err(error) => fen_error = Some(PasteError::InvalidFen(error.to_string())),
        }
        if let Ok(tree) = GameTree::from_fen(trimmed, CastlingMode::Chess960) {
            return Ok(ParsedPaste::Fen(tree));
        }
    }

    search_text(trimmed).map_err(|error| fen_error.unwrap_or(error))
}

/// True if `path` ends with one of [`SUPPORTED_IMAGE_EXTENSIONS`] (case-insensitive).
#[must_use]
pub fn has_supported_image_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            SUPPORTED_IMAGE_EXTENSIONS
                .iter()
                .any(|supported| ext.eq_ignore_ascii_case(supported))
        })
}

/// Parse a local image file path or `file://` URI (including single-entry `text/uri-list`
/// payloads from desktop file managers) into a [`PathBuf`].
#[must_use]
pub fn parse_image_file_paste(input: &str) -> Option<PathBuf> {
    let trimmed = input.trim().trim_start_matches('\u{feff}').trim();
    if trimmed.is_empty() {
        return None;
    }

    // Desktop file managers often place `text/uri-list` on the clipboard (optional `#` comment
    // lines plus CRLF/LF line endings). Accept a single non-comment line.
    let mut lines = trimmed
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'));
    let line = lines.next()?;
    if lines.next().is_some() {
        return None;
    }

    let unwrapped = unwrap_enclosing(line);
    if unwrapped.is_empty() {
        return None;
    }

    if let Some(rest) = strip_ascii_prefix_ignore_case(unwrapped, "file://") {
        return parse_file_uri_image_path(rest);
    }

    // Never treat non-file URL schemes (e.g. `https://...`, `data:...`) as local paths.
    if unwrapped.contains("://") {
        return None;
    }

    let path = expand_home_prefix(unwrapped);
    if !has_supported_image_extension(&path) {
        return None;
    }

    if has_explicit_path_prefix(unwrapped)
        || ((unwrapped.contains('/') || unwrapped.contains('\\'))
            && !unwrapped.chars().any(char::is_whitespace))
        || path.is_file()
    {
        Some(path)
    } else {
        None
    }
}

fn unwrap_enclosing(s: &str) -> &str {
    let s = s.trim();
    for (open, close) in [('"', '"'), ('\'', '\''), ('<', '>')] {
        if let Some(inner) = s
            .strip_prefix(open)
            .and_then(|rest| rest.strip_suffix(close))
        {
            return inner.trim();
        }
    }
    s
}

fn strip_ascii_prefix_ignore_case<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    let head = s.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix)
        .then(|| &s[prefix.len()..])
}

fn parse_file_uri_image_path(after_scheme: &str) -> Option<PathBuf> {
    // Strip optional RFC 8089 query/fragment delimiters.
    let without_frag = after_scheme
        .split(['?', '#'])
        .next()
        .unwrap_or(after_scheme);

    // Accept `file:///path` (empty authority) or `file://localhost/path`.
    let raw_path = if without_frag.starts_with('/') {
        without_frag
    } else {
        let rest = strip_ascii_prefix_ignore_case(without_frag, "localhost/")?;
        // Keep the leading `/` before the path.
        without_frag["localhost".len()..]
            .get(..1 + rest.len())
            .unwrap_or("")
    };

    let decoded = percent_decode_utf8(raw_path)?;
    // Normalize Windows drive URI form `/C:/Users/...` -> `C:/Users/...`.
    let normalized = strip_windows_uri_leading_slash(&decoded);
    let path = PathBuf::from(normalized);
    has_supported_image_extension(&path).then_some(path)
}

fn strip_windows_uri_leading_slash(path: &str) -> &str {
    let bytes = path.as_bytes();
    if bytes.len() >= 3 && bytes[0] == b'/' && bytes[1].is_ascii_alphabetic() && bytes[2] == b':' {
        &path[1..]
    } else {
        path
    }
}

pub(crate) fn percent_decode_utf8(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut idx = 0;
    while idx < bytes.len() {
        if bytes[idx] == b'%' {
            let hi = hex_nibble(*bytes.get(idx + 1)?)?;
            let lo = hex_nibble(*bytes.get(idx + 2)?)?;
            out.push((hi << 4) | lo);
            idx += 3;
        } else {
            out.push(bytes[idx]);
            idx += 1;
        }
    }
    String::from_utf8(out).ok()
}

const fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn expand_home_prefix(raw: &str) -> PathBuf {
    if let Some(rest) = raw.strip_prefix("~/").or_else(|| raw.strip_prefix("~\\"))
        && let Some(base_dirs) = directories::BaseDirs::new()
    {
        return base_dirs.home_dir().join(rest);
    }
    PathBuf::from(raw)
}

fn has_explicit_path_prefix(raw: &str) -> bool {
    if raw.starts_with('/')
        || raw.starts_with("~/")
        || raw.starts_with("~\\")
        || raw.starts_with("./")
        || raw.starts_with("../")
        || raw.starts_with(".\\")
        || raw.starts_with("..\\")
        || raw.starts_with("\\\\")
    {
        return true;
    }

    let bytes = raw.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/')
}

fn looks_like_url(trimmed: &str) -> bool {
    // URLs must be a single token without embedded whitespace or newlines.
    if trimmed.chars().any(char::is_whitespace) {
        return false;
    }

    // Strip optional angle-bracket wrapper `<https://...>` used by some chat/email clients.
    let candidate = trimmed
        .strip_prefix('<')
        .and_then(|s| s.strip_suffix('>'))
        .unwrap_or(trimmed);

    let lower = candidate.to_ascii_lowercase();
    if let Some(after_scheme) = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))
    {
        let host = extract_host(after_scheme);
        return !host.is_empty() && host.contains('.');
    }

    // Also recognize scheme-less Lichess / Chess.com links like `lichess.org/AbCdEfGh`,
    // `www.chess.com/game/live/123456789`, or bare `lichess.org`.
    let host = extract_host(&lower);
    is_supported_chess_host(host)
}

fn extract_host(after_scheme: &str) -> &str {
    let authority = after_scheme
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default();
    let without_userinfo = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    without_userinfo
        .split(':')
        .next()
        .unwrap_or_default()
        .trim_end_matches('.')
}

pub(crate) fn is_supported_chess_host(host: &str) -> bool {
    host == "lichess.org"
        || host.ends_with(".lichess.org")
        || host == "chess.com"
        || host.ends_with(".chess.com")
}

fn looks_like_fen(trimmed: &str) -> bool {
    if trimmed.contains('\n')
        || trimmed.contains('\r')
        || trimmed.contains('[')
        || trimmed.contains('{')
    {
        return false;
    }

    let fields: Vec<&str> = trimmed.split_whitespace().collect();
    if fields.is_empty() || fields.len() > 6 {
        return false;
    }

    let slash_count = fields[0].chars().filter(|&ch| ch == '/').count();
    if slash_count >= 5 {
        return true;
    }

    slash_count >= 2
        && (4..=6).contains(&fields.len())
        && matches!(fields[1], "w" | "b" | "W" | "B")
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    use crate::link_import::ChessComGameKind;

    #[test]
    fn parses_supported_lichess_and_chesscom_urls_including_schemeless_links() {
        let cases = [
            (
                "https://lichess.org/AbCdEfGh1234",
                ChessLink::LichessGame {
                    id: "AbCdEfGh".to_string(),
                },
            ),
            (
                "  https://lichess.org/study/XyZ98765/ChApTeR1  \n",
                ChessLink::LichessStudy {
                    study_id: "XyZ98765".to_string(),
                    chapter_id: Some("ChApTeR1".to_string()),
                },
            ),
            (
                "lichess.org/AbCdEfGh",
                ChessLink::LichessGame {
                    id: "AbCdEfGh".to_string(),
                },
            ),
            (
                "https://www.chess.com/game/live/123456789012",
                ChessLink::ChessComGame {
                    kind: ChessComGameKind::Live,
                    id: "123456789012".to_string(),
                },
            ),
            (
                "www.chess.com/analysis/game/daily/998877",
                ChessLink::ChessComGame {
                    kind: ChessComGameKind::Daily,
                    id: "998877".to_string(),
                },
            ),
        ];

        for (raw, expected) in cases {
            let parsed = parse_smart_paste(raw).expect("URL must parse as ChessLink");
            assert_eq!(parsed, ParsedPaste::Link(expected));
        }

        // Unsupported hosts and non-game Lichess/Chess.com URLs return specific errors suggesting PGN paste.
        for unsupported in [
            "<https://example.org/chess/game/42>",
            "https://lichess.org/training",
            "https://www.chess.com/game/computer/12345",
            "lichess.org",
        ] {
            let err = parse_smart_paste(unsupported).expect_err("unsupported URL must error");
            assert!(
                matches!(err, PasteError::InvalidLink(_)),
                "expected InvalidLink for {unsupported:?}, got {err:?}"
            );
            assert!(
                err.to_string().contains("PGN"),
                "error for {unsupported:?} must suggest PGN paste: {err}"
            );
        }
    }

    #[test]
    fn parses_standard_short_and_chess960_fens_and_reports_specific_fen_errors() {
        // Standard 6-field FEN.
        let standard = "rnbqkbnr/pppp1ppp/8/4p3/4P3/5N2/PPPP1PPP/RNBQKB1R b KQkq - 1 2";
        match parse_smart_paste(standard).expect("standard FEN must parse") {
            ParsedPaste::Fen(tree) => {
                assert_eq!(tree.castling_mode(), CastlingMode::Standard);
                assert_eq!(tree.root_fen(), Some(standard));
            }
            other => panic!("expected Fen, got {other:?}"),
        }

        // 4-field FEN (no halfmove/fullmove clocks).
        let short_fen = "8/8/4k3/8/4P3/4K3/8/8 b - -";
        assert!(matches!(
            parse_smart_paste(short_fen),
            Ok(ParsedPaste::Fen(_))
        ));

        // Chess960 Shredder-FEN falls back automatically to CastlingMode::Chess960.
        let fen_960 = "rk2r3/pppppppp/8/8/8/8/PPPPPPPP/RK2R3 w AEae - 0 1";
        match parse_smart_paste(fen_960).expect("Chess960 FEN must parse") {
            ParsedPaste::Fen(tree) => {
                assert_eq!(tree.castling_mode(), CastlingMode::Chess960);
            }
            other => panic!("expected Chess960 Fen, got {other:?}"),
        }

        // Malformed FEN (only 7 ranks) produces a specific FenError, not a PGN syntax error.
        let bad_fen = "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP w KQkq - 0 1";
        let err = parse_smart_paste(bad_fen).expect_err("7-rank FEN must fail");
        assert!(
            matches!(&err, PasteError::InvalidFen(msg) if msg.contains("8 ranks")),
            "unexpected error: {err:?}"
        );
    }

    #[test]
    fn parses_single_and_multi_game_pgns_even_when_headers_contain_urls() {
        let headerless = "1. e4 e5 2. Nf3 Nc6 3. Bb5 a6 *";
        match parse_smart_paste(headerless).expect("headerless PGN must parse") {
            ParsedPaste::Pgn(PastedGames { games, .. }) => {
                assert_eq!(games.len(), 1);
                assert_eq!(games[0].tree.main_line().len(), 7);
            }
            other => panic!("expected Pgn, got {other:?}"),
        }

        // Real Lichess multi-chapter study containing `[Site "https://lichess.org/study/..."]`.
        let study_path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/lichess_study.pgn");
        let study_text = std::fs::read_to_string(&study_path).expect("fixture must read");
        match parse_smart_paste(&study_text).expect("study PGN must parse") {
            ParsedPaste::Pgn(parsed) => assert_eq!(parsed.games.len(), 2),
            other => panic!("expected multi-game Pgn, got {other:?}"),
        }

        // Real Chess.com multi-game export containing `[Link "https://www.chess.com/..."]`.
        let chesscom_path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/chesscom_game.pgn");
        let chesscom_text = std::fs::read_to_string(&chesscom_path).expect("fixture must read");
        match parse_smart_paste(&chesscom_text).expect("chess.com PGN must parse") {
            ParsedPaste::Pgn(parsed) => assert_eq!(parsed.games.len(), 2),
            other => panic!("expected multi-game Pgn, got {other:?}"),
        }
    }

    #[test]
    fn parses_local_image_paths_and_file_uris_without_confusing_with_fen_or_http_urls() {
        // Deep Unix path with >= 5 slashes must be classified as ImageFile, never malformed FEN.
        let deep_unix = "/home/patrick/Pictures/Screenshots/2026/chess/diagram.png";
        assert_eq!(
            parse_smart_paste(deep_unix),
            Ok(ParsedPaste::ImageFile(PathBuf::from(deep_unix)))
        );

        // Quoted path with spaces and uppercase JPEG extension.
        assert_eq!(
            parse_smart_paste("  \"/Users/alice/Desktop/Screen Shot 1.JPEG\" \n"),
            Ok(ParsedPaste::ImageFile(PathBuf::from(
                "/Users/alice/Desktop/Screen Shot 1.JPEG"
            )))
        );

        // Windows drive path (WebP).
        assert_eq!(
            parse_smart_paste(r"C:\Users\alice\Pictures\board 2.webp"),
            Ok(ParsedPaste::ImageFile(PathBuf::from(
                r"C:\Users\alice\Pictures\board 2.webp"
            )))
        );

        // `file://` URI with percent-encoded spaces and desktop `text/uri-list` comment.
        let uri_list =
            "# copied by file manager\r\nfile:///home/user/My%20Boards/endgame%231.png\r\n";
        assert_eq!(
            parse_smart_paste(uri_list),
            Ok(ParsedPaste::ImageFile(PathBuf::from(
                "/home/user/My Boards/endgame#1.png"
            )))
        );

        // `file://localhost/...` and Windows `file:///C:/...` forms.
        assert_eq!(
            parse_smart_paste("file://localhost/tmp/puzzle.jpg"),
            Ok(ParsedPaste::ImageFile(PathBuf::from("/tmp/puzzle.jpg")))
        );
        assert_eq!(
            parse_smart_paste("file:///C:/Temp/My%20Board.PNG"),
            Ok(ParsedPaste::ImageFile(PathBuf::from(
                "C:/Temp/My Board.PNG"
            )))
        );

        // A picture on a website is no local file, also with the end of a sentence behind it.
        for link in ["", ":", "`:", ".", ")"].map(|end| format!("https://example.org/a.png{end}")) {
            let Ok(ParsedPaste::PictureLink(picture)) = parse_smart_paste(&link) else {
                panic!("a picture: {link}");
            };
            assert_eq!(picture.url, "https://example.org/a.png");
        }

        // Non-image file URI or prose mentioning a `.png` file must not match ImageFile.
        assert!(parse_image_file_paste("file:///home/user/game.pgn").is_none());
        assert!(parse_image_file_paste("check out diagrams/board.png please").is_none());
    }

    #[test]
    fn rejects_empty_and_unrecognized_clipboard_text_clearly() {
        assert_eq!(parse_smart_paste("   \n\t "), Err(PasteError::Empty));
        assert_eq!(parse_smart_paste("\u{feff}  "), Err(PasteError::Empty));

        let err = parse_smart_paste("just some random notes").expect_err("garbage must fail");
        assert_eq!(err, PasteError::NoChess);
        assert!(err.to_string().contains("FEN, PGN, game URL, or image"));
    }
}

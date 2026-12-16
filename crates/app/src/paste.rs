//! Smart Paste auto-detection and parsing for clipboard text (`Ctrl+V`).
//!
//! Classifies clipboard text into a chess game URL (deferring live network import to M8),
//! a Standard or Chess960 FEN position, or a single-/multi-game PGN, returning specific
//! diagnostics when input looks like a malformed FEN or invalid PGN.

use std::fmt;

use luft_core::{CastlingMode, GameTree, parse_pgn_games};

/// Recognized chess link host category for pasted URLs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasteUrlKind {
    Lichess,
    ChessCom,
    Other,
}

impl PasteUrlKind {
    /// Helpful M2.5 status note pointing users to M8 link import.
    pub const fn deferred_note(self) -> &'static str {
        match self {
            Self::Lichess => {
                "Lichess URL import arrives in M8 — paste the PGN or FEN instead for now."
            }
            Self::ChessCom => {
                "Chess.com URL import arrives in M8 — paste the PGN or FEN instead for now."
            }
            Self::Other => {
                "URL import arrives in M8 (Lichess and Chess.com links) — paste a PGN or FEN instead for now."
            }
        }
    }
}

/// Successful classification and parse result for clipboard text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParsedPaste {
    /// A single position parsed from a 4- or 6-field Standard/Chess960 FEN.
    Fen(GameTree),
    /// One or more games parsed from a single- or multi-game PGN.
    Pgn(Vec<GameTree>),
    /// A detected web URL (including bare `lichess.org/...` and `chess.com/...` links).
    Url { kind: PasteUrlKind, url: String },
}

/// User-facing error when clipboard text cannot be imported by Smart Paste.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PasteError {
    Empty,
    InvalidFen(String),
    Unrecognized(String),
}

impl fmt::Display for PasteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("Clipboard is empty"),
            Self::InvalidFen(msg) => f.write_str(msg),
            Self::Unrecognized(detail) => {
                write!(
                    f,
                    "Clipboard does not contain a valid FEN, PGN, or game URL ({detail})"
                )
            }
        }
    }
}

impl std::error::Error for PasteError {}

/// Auto-detect and parse clipboard `input` as a game URL, FEN, or single-/multi-game PGN.
pub fn parse_smart_paste(input: &str) -> Result<ParsedPaste, PasteError> {
    let trimmed = input.trim().trim_start_matches('\u{feff}').trim();
    if trimmed.is_empty() {
        return Err(PasteError::Empty);
    }

    if let Some((kind, url)) = detect_url(trimmed) {
        return Ok(ParsedPaste::Url { kind, url });
    }

    if looks_like_fen(trimmed) {
        return match GameTree::from_fen(trimmed, CastlingMode::Standard) {
            Ok(tree) => Ok(ParsedPaste::Fen(tree)),
            Err(std_err) => match GameTree::from_fen(trimmed, CastlingMode::Chess960) {
                Ok(tree) => Ok(ParsedPaste::Fen(tree)),
                Err(_) => Err(PasteError::InvalidFen(std_err.to_string())),
            },
        };
    }

    match parse_pgn_games(trimmed) {
        Ok(games) => Ok(ParsedPaste::Pgn(games)),
        Err(err) => Err(PasteError::Unrecognized(err.to_string())),
    }
}

fn detect_url(trimmed: &str) -> Option<(PasteUrlKind, String)> {
    // URLs must be a single token without embedded whitespace or newlines.
    if trimmed.chars().any(char::is_whitespace) {
        return None;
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
        if host.is_empty() || !host.contains('.') {
            return None;
        }
        let kind = classify_host(host);
        return Some((kind, candidate.to_string()));
    }

    // Also recognize scheme-less Lichess / Chess.com links like `lichess.org/AbCdEfGh`
    // or `www.chess.com/game/live/123456789`.
    if let Some((host, rest)) = lower.split_once('/')
        && !rest.is_empty()
    {
        let kind = classify_host(host);
        if kind != PasteUrlKind::Other {
            return Some((kind, format!("https://{candidate}")));
        }
    }

    None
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

fn classify_host(host: &str) -> PasteUrlKind {
    if host == "lichess.org" || host.ends_with(".lichess.org") {
        PasteUrlKind::Lichess
    } else if host == "chess.com" || host.ends_with(".chess.com") {
        PasteUrlKind::ChessCom
    } else {
        PasteUrlKind::Other
    }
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

    #[test]
    fn detects_lichess_chesscom_and_generic_urls_including_schemeless_links() {
        let cases = [
            (
                "https://lichess.org/AbCdEfGh1234",
                PasteUrlKind::Lichess,
                "https://lichess.org/AbCdEfGh1234",
            ),
            (
                "  https://lichess.org/study/XyZ98765/ChApTeR1  \n",
                PasteUrlKind::Lichess,
                "https://lichess.org/study/XyZ98765/ChApTeR1",
            ),
            (
                "lichess.org/AbCdEfGh",
                PasteUrlKind::Lichess,
                "https://lichess.org/AbCdEfGh",
            ),
            (
                "https://www.chess.com/game/live/123456789012",
                PasteUrlKind::ChessCom,
                "https://www.chess.com/game/live/123456789012",
            ),
            (
                "www.chess.com/analysis/game/daily/998877",
                PasteUrlKind::ChessCom,
                "https://www.chess.com/analysis/game/daily/998877",
            ),
            (
                "<https://example.org/chess/game/42>",
                PasteUrlKind::Other,
                "https://example.org/chess/game/42",
            ),
        ];

        for (raw, expected_kind, expected_url) in cases {
            let parsed = parse_smart_paste(raw).expect("URL must be detected");
            assert_eq!(
                parsed,
                ParsedPaste::Url {
                    kind: expected_kind,
                    url: expected_url.to_string(),
                }
            );
            assert!(
                expected_kind
                    .deferred_note()
                    .contains("URL import arrives in M8"),
                "URL note must mention M8"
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
            ParsedPaste::Pgn(games) => {
                assert_eq!(games.len(), 1);
                assert_eq!(games[0].main_line().len(), 7);
            }
            other => panic!("expected Pgn, got {other:?}"),
        }

        // Real Lichess multi-chapter study containing `[Site "https://lichess.org/study/..."]`.
        let study_path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/lichess_study.pgn");
        let study_text = std::fs::read_to_string(&study_path).expect("fixture must read");
        match parse_smart_paste(&study_text).expect("study PGN must parse") {
            ParsedPaste::Pgn(games) => assert_eq!(games.len(), 2),
            other => panic!("expected multi-game Pgn, got {other:?}"),
        }

        // Real Chess.com multi-game export containing `[Link "https://www.chess.com/..."]`.
        let chesscom_path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/chesscom_game.pgn");
        let chesscom_text = std::fs::read_to_string(&chesscom_path).expect("fixture must read");
        match parse_smart_paste(&chesscom_text).expect("chess.com PGN must parse") {
            ParsedPaste::Pgn(games) => assert_eq!(games.len(), 2),
            other => panic!("expected multi-game Pgn, got {other:?}"),
        }
    }

    #[test]
    fn rejects_empty_and_unrecognized_clipboard_text_clearly() {
        assert_eq!(parse_smart_paste("   \n\t "), Err(PasteError::Empty));
        assert_eq!(parse_smart_paste("\u{feff}  "), Err(PasteError::Empty));

        let err = parse_smart_paste("just some random notes").expect_err("garbage must fail");
        assert!(matches!(err, PasteError::Unrecognized(_)));
        assert!(err.to_string().contains("FEN, PGN, or game URL"));
    }
}

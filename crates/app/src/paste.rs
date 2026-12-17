//! Smart Paste auto-detection and parsing for clipboard text (`Ctrl+V`).
//!
//! Classifies clipboard text into a validated Lichess/Chess.com link ([`ChessLink`]),
//! a Standard or Chess960 FEN position, or a single-/multi-game PGN, returning specific
//! diagnostics (and suggesting PGN paste for unsupported URLs) when input cannot be imported.

use std::fmt;

use luft_core::{CastlingMode, GameTree, parse_pgn_games};

use crate::link_import::{ChessLink, LinkParseError, parse_chess_url};

/// Successful classification and parse result for clipboard text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParsedPaste {
    /// A single position parsed from a 4- or 6-field Standard/Chess960 FEN.
    Fen(GameTree),
    /// One or more games parsed from a single- or multi-game PGN.
    Pgn(Vec<GameTree>),
    /// A validated Lichess or Chess.com link ready for background HTTP import.
    Link(ChessLink),
}

/// User-facing error when clipboard text cannot be imported by Smart Paste.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PasteError {
    Empty,
    InvalidFen(String),
    InvalidLink(LinkParseError),
    Unrecognized(String),
}

impl fmt::Display for PasteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("Clipboard is empty"),
            Self::InvalidFen(msg) => f.write_str(msg),
            Self::InvalidLink(err) => {
                let message = err.to_string();
                if message.contains("PGN") {
                    f.write_str(&message)
                } else {
                    write!(f, "{message} — paste the PGN instead")
                }
            }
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

    if looks_like_url(trimmed) {
        return parse_chess_url(trimmed)
            .map(ParsedPaste::Link)
            .map_err(PasteError::InvalidLink);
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

fn is_supported_chess_host(host: &str) -> bool {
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

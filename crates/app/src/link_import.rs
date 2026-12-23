//! URL parser and classifier for Lichess and Chess.com link import.
//!
//! Pure offline parsing (no network I/O): normalizes pasted or typed chess links
//! into typed targets ([`ChessLink`]) and returns specific diagnostics
//! ([`LinkParseError`]) for malformed or unsupported URLs.

use std::fmt;

/// Kind of Chess.com game referenced by an importable URL.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ChessComGameKind {
    Live,
    Daily,
}

impl ChessComGameKind {
    /// Lowercase route segment (`"live"` or `"daily"`).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Live => "live",
            Self::Daily => "daily",
        }
    }
}

impl fmt::Display for ChessComGameKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A classified chess URL ready for network import.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ChessLink {
    /// A single Lichess game, normalized to its canonical 8-character base62 ID.
    ///
    /// 12-character player-specific URLs (e.g. `https://lichess.org/AbCdEfGh1234`)
    /// are trimmed to their leading 8-character game ID (`AbCdEfGh`).
    LichessGame { id: String },

    /// A Lichess study, optionally referencing a specific 8-character chapter.
    LichessStudy {
        study_id: String,
        chapter_id: Option<String>,
    },

    /// A Chess.com live or daily game (including `/analysis/game/{live|daily}/{id}` URLs).
    ChessComGame { kind: ChessComGameKind, id: String },
}

impl ChessLink {
    /// Canonical HTTPS web URL for this link.
    pub fn canonical_url(&self) -> String {
        match self {
            Self::LichessGame { id } => format!("https://lichess.org/{id}"),
            Self::LichessStudy {
                study_id,
                chapter_id: Some(chapter_id),
            } => format!("https://lichess.org/study/{study_id}/{chapter_id}"),
            Self::LichessStudy {
                study_id,
                chapter_id: None,
            } => format!("https://lichess.org/study/{study_id}"),
            Self::ChessComGame { kind, id } => {
                format!("https://www.chess.com/game/{}/{id}", kind.as_str())
            }
        }
    }

    /// Human-readable site name (`"Lichess"` or `"Chess.com"`).
    pub const fn site_name(&self) -> &'static str {
        match self {
            Self::LichessGame { .. } | Self::LichessStudy { .. } => "Lichess",
            Self::ChessComGame { .. } => "Chess.com",
        }
    }
}

impl fmt::Display for ChessLink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::LichessGame { id } => write!(f, "Lichess game {id}"),
            Self::LichessStudy {
                study_id,
                chapter_id: Some(chapter_id),
            } => write!(f, "Lichess study {study_id} (chapter {chapter_id})"),
            Self::LichessStudy {
                study_id,
                chapter_id: None,
            } => write!(f, "Lichess study {study_id}"),
            Self::ChessComGame { kind, id } => write!(f, "Chess.com {kind} game {id}"),
        }
    }
}

/// Specific error explaining why a string could not be parsed as an importable chess link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkParseError {
    /// Input was empty or whitespace-only.
    Empty,
    /// Input is not a syntactically valid HTTP(S) URL.
    InvalidUrl(String),
    /// Host is neither Lichess nor Chess.com.
    UnsupportedHost { host: String },
    /// Lichess URL does not point to an importable game or study.
    UnsupportedLichessUrl { reason: String },
    /// Chess.com URL does not point to an importable live or daily game.
    UnsupportedChessComUrl { reason: String },
}

impl fmt::Display for LinkParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("Link is empty"),
            Self::InvalidUrl(reason) => f.write_str(reason),
            Self::UnsupportedHost { host } => write!(
                f,
                "Unsupported site \"{host}\" — only Lichess and Chess.com links can be imported (paste the PGN instead)"
            ),
            Self::UnsupportedLichessUrl { reason } => {
                write!(
                    f,
                    "Unsupported Lichess link: {reason} (paste the PGN instead)"
                )
            }
            Self::UnsupportedChessComUrl { reason } => {
                write!(
                    f,
                    "Unsupported Chess.com link: {reason} (paste the PGN instead)"
                )
            }
        }
    }
}

impl std::error::Error for LinkParseError {}

/// Parse and classify a Lichess or Chess.com URL.
///
/// Accepts `https://`, `http://`, and scheme-less links (such as `lichess.org/AbCdEfGh`
/// or `www.chess.com/game/live/123456789`), optional angle-bracket wrappers (`<...>`),
/// and preserves case in Lichess IDs.
pub fn parse_chess_url(input: &str) -> Result<ChessLink, LinkParseError> {
    let trimmed = input.trim().trim_start_matches('\u{feff}').trim();
    if trimmed.is_empty() {
        return Err(LinkParseError::Empty);
    }

    if trimmed.chars().any(char::is_whitespace) {
        return Err(LinkParseError::InvalidUrl(
            "URL must not contain whitespace".to_string(),
        ));
    }

    let candidate = trimmed
        .strip_prefix('<')
        .and_then(|s| s.strip_suffix('>'))
        .unwrap_or(trimmed);

    if candidate.is_empty() {
        return Err(LinkParseError::Empty);
    }

    let parts = split_http_url(candidate)?;

    if is_lichess_host(&parts.host) {
        parse_lichess_url(&parts)
    } else if is_chesscom_host(&parts.host) {
        parse_chesscom_url(&parts)
    } else {
        Err(LinkParseError::UnsupportedHost { host: parts.host })
    }
}

struct UrlParts<'a> {
    host: String,
    segments: Vec<&'a str>,
    query: Option<&'a str>,
    fragment: Option<&'a str>,
}

fn split_http_url(candidate: &str) -> Result<UrlParts<'_>, LinkParseError> {
    let first_delim = candidate.find(['/', '?', '#']).unwrap_or(candidate.len());

    let after_scheme = if let Some(scheme_end) = candidate.find("://")
        && scheme_end < first_delim
    {
        let scheme = &candidate[..scheme_end];
        if !scheme.eq_ignore_ascii_case("https") && !scheme.eq_ignore_ascii_case("http") {
            return Err(LinkParseError::InvalidUrl(format!(
                "Unsupported URL scheme \"{scheme}\" — expected http:// or https://"
            )));
        }
        &candidate[scheme_end + 3..]
    } else {
        // Reject non-HTTP opaque schemes such as `mailto:a@b.com` or `javascript:...`.
        let before_delim = &candidate[..first_delim];
        if let Some((prefix, suffix)) = before_delim.split_once(':')
            && (!prefix.contains('.') || suffix.parse::<u16>().is_err())
        {
            return Err(LinkParseError::InvalidUrl(format!(
                "Unsupported URL scheme \"{prefix}\" — expected http:// or https://"
            )));
        }
        candidate
    };

    let authority_end = after_scheme
        .find(['/', '?', '#'])
        .unwrap_or(after_scheme.len());
    let authority = &after_scheme[..authority_end];
    let rest = &after_scheme[authority_end..];

    let host = parse_host(authority)?;

    let (before_fragment, fragment) = match rest.split_once('#') {
        Some((before, frag)) => (before, Some(frag)),
        None => (rest, None),
    };
    let (path, query) = match before_fragment.split_once('?') {
        Some((p, q)) => (p, Some(q)),
        None => (before_fragment, None),
    };

    let segments = path.split('/').filter(|seg| !seg.is_empty()).collect();

    Ok(UrlParts {
        host,
        segments,
        query,
        fragment,
    })
}

fn parse_host(authority: &str) -> Result<String, LinkParseError> {
    if authority.is_empty() {
        return Err(LinkParseError::InvalidUrl(
            "URL is missing a hostname".to_string(),
        ));
    }

    let host_port = authority.rsplit_once('@').map_or(authority, |(_, hp)| hp);

    let raw_host = match host_port.split_once(':') {
        Some((host, port)) => {
            if port.is_empty() || port.parse::<u16>().is_err() {
                return Err(LinkParseError::InvalidUrl(format!(
                    "Invalid port \"{port}\" in URL"
                )));
            }
            host
        }
        None => host_port,
    };

    let normalized = raw_host
        .strip_suffix('.')
        .unwrap_or(raw_host)
        .to_ascii_lowercase();

    if !is_valid_hostname(&normalized) {
        return Err(LinkParseError::InvalidUrl(format!(
            "Invalid hostname \"{raw_host}\""
        )));
    }

    Ok(normalized)
}

fn is_valid_hostname(host: &str) -> bool {
    if host.is_empty() || !host.contains('.') {
        return false;
    }

    host.split('.').all(|label| {
        !label.is_empty()
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    })
}

fn is_lichess_host(host: &str) -> bool {
    host == "lichess.org" || host.ends_with(".lichess.org")
}

fn is_chesscom_host(host: &str) -> bool {
    host == "chess.com" || host.ends_with(".chess.com")
}

fn parse_lichess_url(parts: &UrlParts<'_>) -> Result<ChessLink, LinkParseError> {
    let segs = &parts.segments;
    if segs.is_empty() {
        return Err(LinkParseError::UnsupportedLichessUrl {
            reason: "URL points to the Lichess homepage, not a game or study".to_string(),
        });
    }

    // Study routes:
    // - /study/{studyId}
    // - /study/{studyId}.pgn
    // - /study/{studyId}/{chapterId}[.pgn]
    // - /study/embed/{studyId}[/{chapterId}]
    if segs[0].eq_ignore_ascii_case("study") {
        return parse_lichess_study_segments(&segs[1..], false);
    }

    // API study routes:
    // - /api/study/{studyId}[.pgn]
    // - /api/study/{studyId}/{chapterId}[.pgn]
    if segs.len() >= 2
        && segs[0].eq_ignore_ascii_case("api")
        && segs[1].eq_ignore_ascii_case("study")
    {
        return parse_lichess_study_segments(&segs[2..], true);
    }

    // Game routes:
    // - /game/export/{id}[.pgn]
    // - /game/{id}[/white|/black]
    if segs[0].eq_ignore_ascii_case("game") {
        if segs
            .get(1)
            .is_some_and(|s| s.eq_ignore_ascii_case("export"))
        {
            if segs.len() != 3 {
                return Err(LinkParseError::UnsupportedLichessUrl {
                    reason: "expected /game/export/<id>".to_string(),
                });
            }
            let raw = strip_pgn_suffix(segs[2]);
            let id = normalize_lichess_game_id(raw).ok_or_else(|| {
                LinkParseError::UnsupportedLichessUrl {
                    reason: format!(
                        "expected an 8- or 12-character Lichess game ID, got \"{raw}\""
                    ),
                }
            })?;
            return Ok(ChessLink::LichessGame { id });
        }
        return parse_lichess_game_segments(&segs[1..], false);
    }

    // Embed game routes:
    // - /embed/game/{id}[/white|/black]
    // - /embed/{id}[/white|/black]
    if segs[0].eq_ignore_ascii_case("embed") {
        let rest = if segs.get(1).is_some_and(|s| s.eq_ignore_ascii_case("game")) {
            &segs[2..]
        } else {
            &segs[1..]
        };
        return parse_lichess_game_segments(rest, false);
    }

    // Standard game route:
    // - /{id}
    // - /{id}/white
    // - /{id}/black
    parse_lichess_game_segments(segs, true)
}

fn parse_lichess_study_segments(
    segs: &[&str],
    is_api_route: bool,
) -> Result<ChessLink, LinkParseError> {
    let segs = if !is_api_route
        && segs
            .first()
            .is_some_and(|s| s.eq_ignore_ascii_case("embed"))
    {
        &segs[1..]
    } else {
        segs
    };

    match segs {
        [] => Err(LinkParseError::UnsupportedLichessUrl {
            reason: "study URL is missing its 8-character study ID".to_string(),
        }),
        [raw_study] => {
            let study_id = strip_pgn_suffix(raw_study);
            if !is_lichess_short_id(study_id) {
                return Err(LinkParseError::UnsupportedLichessUrl {
                    reason: format!("expected an 8-character Lichess study ID, got \"{study_id}\""),
                });
            }
            Ok(ChessLink::LichessStudy {
                study_id: study_id.to_string(),
                chapter_id: None,
            })
        }
        [raw_study, raw_chapter] => {
            if !is_lichess_short_id(raw_study) {
                return Err(LinkParseError::UnsupportedLichessUrl {
                    reason: format!(
                        "expected an 8-character Lichess study ID, got \"{raw_study}\""
                    ),
                });
            }
            let chapter_id = strip_pgn_suffix(raw_chapter);
            if !is_lichess_short_id(chapter_id) {
                return Err(LinkParseError::UnsupportedLichessUrl {
                    reason: format!(
                        "expected an 8-character Lichess chapter ID, got \"{chapter_id}\""
                    ),
                });
            }
            Ok(ChessLink::LichessStudy {
                study_id: (*raw_study).to_string(),
                chapter_id: Some(chapter_id.to_string()),
            })
        }
        _ => Err(LinkParseError::UnsupportedLichessUrl {
            reason: "study URL has unexpected extra path segments".to_string(),
        }),
    }
}

fn parse_lichess_game_segments(
    segs: &[&str],
    reject_reserved_routes: bool,
) -> Result<ChessLink, LinkParseError> {
    let (raw_id, trailing) = match segs {
        [id] => (*id, None),
        [id, side] => (*id, Some(*side)),
        [] => {
            return Err(LinkParseError::UnsupportedLichessUrl {
                reason: "URL is missing a Lichess game ID".to_string(),
            });
        }
        _ => {
            return Err(LinkParseError::UnsupportedLichessUrl {
                reason: format!("\"/{}\" is not a Lichess game or study URL", segs.join("/")),
            });
        }
    };

    if let Some(side) = trailing
        && !side.eq_ignore_ascii_case("white")
        && !side.eq_ignore_ascii_case("black")
    {
        return Err(LinkParseError::UnsupportedLichessUrl {
            reason: format!("\"/{raw_id}/{side}\" is not a Lichess game or study URL"),
        });
    }

    if reject_reserved_routes && is_reserved_lichess_route(raw_id) {
        return Err(LinkParseError::UnsupportedLichessUrl {
            reason: format!("\"/{raw_id}\" is a Lichess page, not a game"),
        });
    }

    let id =
        normalize_lichess_game_id(raw_id).ok_or_else(|| LinkParseError::UnsupportedLichessUrl {
            reason: format!("expected an 8- or 12-character Lichess game ID, got \"{raw_id}\""),
        })?;

    Ok(ChessLink::LichessGame { id })
}

fn strip_pgn_suffix(segment: &str) -> &str {
    let stem_len = segment.len().saturating_sub(4);
    match segment.get(stem_len..) {
        Some(suffix) if stem_len > 0 && suffix.eq_ignore_ascii_case(".pgn") => &segment[..stem_len],
        _ => segment,
    }
}

fn is_lichess_short_id(s: &str) -> bool {
    s.len() == 8 && s.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn normalize_lichess_game_id(s: &str) -> Option<String> {
    if (s.len() == 8 || s.len() == 12) && s.bytes().all(|b| b.is_ascii_alphanumeric()) {
        Some(s[..8].to_string())
    } else {
        None
    }
}

/// Well-known 8- or 12-character Lichess top-level pages that should not be mistaken for game IDs.
fn is_reserved_lichess_route(segment: &str) -> bool {
    const RESERVED: &[&str] = &[
        "analysis",
        "calendar",
        "endgames",
        "features",
        "insights",
        "openings",
        "patterns",
        "practice",
        "rankings",
        "settings",
        "sponsors",
        "streamer",
        "timeline",
        "training",
        "broadcasting",
    ];
    RESERVED
        .iter()
        .any(|word| segment.eq_ignore_ascii_case(word))
}

fn parse_chesscom_url(parts: &UrlParts<'_>) -> Result<ChessLink, LinkParseError> {
    let segs = strip_chesscom_locale(&parts.segments);
    if segs.is_empty() {
        return Err(LinkParseError::UnsupportedChessComUrl {
            reason: "URL points to the Chess.com homepage, not a game".to_string(),
        });
    }

    // Modern game URLs:
    // - /game/live/{id}[/review|/analysis]
    // - /game/daily/{id}[/review|/analysis]
    if segs[0].eq_ignore_ascii_case("game") {
        return parse_chesscom_kind_and_id(&segs[1..]);
    }

    // Analysis URLs:
    // - /analysis/game/live/{id}[/review|/analysis]
    // - /analysis/game/daily/{id}[/review|/analysis]
    if segs[0].eq_ignore_ascii_case("analysis") {
        if segs.len() >= 2 && segs[1].eq_ignore_ascii_case("game") {
            return parse_chesscom_kind_and_id(&segs[2..]);
        }
        return Err(LinkParseError::UnsupportedChessComUrl {
            reason: "analysis URL does not reference a live or daily game".to_string(),
        });
    }

    // Callback URLs:
    // - /callback/live/game/{id}
    // - /callback/daily/game/{id}
    if segs[0].eq_ignore_ascii_case("callback") {
        return match segs {
            [_, kind_str, game, raw_id] if game.eq_ignore_ascii_case("game") => {
                let kind = parse_chesscom_kind(kind_str)?;
                parse_chesscom_numeric_id(kind, raw_id)
            }
            _ => Err(LinkParseError::UnsupportedChessComUrl {
                reason: "expected /callback/live/game/<id> or /callback/daily/game/<id>"
                    .to_string(),
            }),
        };
    }

    // Legacy / alternate live routes:
    // - /live/game/{id}[/review|/analysis]
    // - /live#g={id} or /live#a={id}
    if segs[0].eq_ignore_ascii_case("live") {
        if segs.len() >= 2 && segs[1].eq_ignore_ascii_case("game") {
            return parse_chesscom_id_tail(ChessComGameKind::Live, &segs[2..]);
        }
        if segs.len() == 1
            && let Some(fragment) = parts.fragment
            && let Some(raw_id) = extract_live_fragment_game_id(fragment)
        {
            return parse_chesscom_numeric_id(ChessComGameKind::Live, raw_id);
        }
        return Err(LinkParseError::UnsupportedChessComUrl {
            reason: "live URL does not contain a numeric game ID".to_string(),
        });
    }

    // Legacy / alternate daily route:
    // - /daily/game/{id}[/review|/analysis]
    if segs[0].eq_ignore_ascii_case("daily") {
        if segs.len() >= 2 && segs[1].eq_ignore_ascii_case("game") {
            return parse_chesscom_id_tail(ChessComGameKind::Daily, &segs[2..]);
        }
        return Err(LinkParseError::UnsupportedChessComUrl {
            reason: "daily URL does not contain a numeric game ID".to_string(),
        });
    }

    // Historical query-based routes:
    // - /echess/game?id={id} (daily)
    // - /livechess/game?id={id} (live)
    if segs.len() == 2 && segs[1].eq_ignore_ascii_case("game") {
        let kind = if segs[0].eq_ignore_ascii_case("echess") {
            Some(ChessComGameKind::Daily)
        } else if segs[0].eq_ignore_ascii_case("livechess") {
            Some(ChessComGameKind::Live)
        } else {
            None
        };
        if let Some(kind) = kind {
            let raw_id = parts
                .query
                .and_then(|q| find_query_param(q, "id"))
                .ok_or_else(|| LinkParseError::UnsupportedChessComUrl {
                    reason: "URL is missing an \"id\" query parameter".to_string(),
                })?;
            return parse_chesscom_numeric_id(kind, raw_id);
        }
    }

    Err(LinkParseError::UnsupportedChessComUrl {
        reason: format!(
            "\"/{}\" is not a Chess.com live, daily, or analysis game URL",
            segs.join("/")
        ),
    })
}

fn strip_chesscom_locale<'a>(segs: &'a [&'a str]) -> &'a [&'a str] {
    if segs.len() >= 2 && is_locale_segment(segs[0]) && is_chesscom_route_root(segs[1]) {
        &segs[1..]
    } else {
        segs
    }
}

fn is_locale_segment(seg: &str) -> bool {
    let bytes = seg.as_bytes();
    match bytes.len() {
        2 => bytes.iter().all(u8::is_ascii_alphabetic),
        5 => {
            bytes[2] == b'-'
                && bytes[0].is_ascii_alphabetic()
                && bytes[1].is_ascii_alphabetic()
                && bytes[3].is_ascii_alphabetic()
                && bytes[4].is_ascii_alphabetic()
        }
        _ => false,
    }
}

fn is_chesscom_route_root(seg: &str) -> bool {
    const ROOTS: &[&str] = &[
        "game",
        "analysis",
        "live",
        "daily",
        "callback",
        "echess",
        "livechess",
    ];
    ROOTS.iter().any(|root| seg.eq_ignore_ascii_case(root))
}

fn parse_chesscom_kind_and_id(segs: &[&str]) -> Result<ChessLink, LinkParseError> {
    let Some((kind_str, rest)) = segs.split_first() else {
        return Err(LinkParseError::UnsupportedChessComUrl {
            reason: "game URL is missing /live/<id> or /daily/<id>".to_string(),
        });
    };

    if kind_str.eq_ignore_ascii_case("computer") || kind_str.eq_ignore_ascii_case("bot") {
        return Err(LinkParseError::UnsupportedChessComUrl {
            reason: "computer/bot games are not available via Chess.com link import".to_string(),
        });
    }

    if kind_str.eq_ignore_ascii_case("pgn") {
        return Err(LinkParseError::UnsupportedChessComUrl {
            reason: "custom PGN analysis links are not available via Chess.com link import"
                .to_string(),
        });
    }

    let kind = parse_chesscom_kind(kind_str)?;
    parse_chesscom_id_tail(kind, rest)
}

fn parse_chesscom_kind(seg: &str) -> Result<ChessComGameKind, LinkParseError> {
    if seg.eq_ignore_ascii_case("live") {
        Ok(ChessComGameKind::Live)
    } else if seg.eq_ignore_ascii_case("daily") {
        Ok(ChessComGameKind::Daily)
    } else {
        Err(LinkParseError::UnsupportedChessComUrl {
            reason: format!("expected \"live\" or \"daily\" game type, got \"{seg}\""),
        })
    }
}

fn parse_chesscom_id_tail(
    kind: ChessComGameKind,
    segs: &[&str],
) -> Result<ChessLink, LinkParseError> {
    match segs {
        [raw_id] => parse_chesscom_numeric_id(kind, raw_id),
        [raw_id, tail]
            if tail.eq_ignore_ascii_case("review") || tail.eq_ignore_ascii_case("analysis") =>
        {
            parse_chesscom_numeric_id(kind, raw_id)
        }
        [] => Err(LinkParseError::UnsupportedChessComUrl {
            reason: format!("{kind} game URL is missing its numeric game ID"),
        }),
        _ => Err(LinkParseError::UnsupportedChessComUrl {
            reason: "game URL has unexpected extra path segments".to_string(),
        }),
    }
}

fn parse_chesscom_numeric_id(
    kind: ChessComGameKind,
    raw_id: &str,
) -> Result<ChessLink, LinkParseError> {
    if !is_chesscom_game_id(raw_id) {
        return Err(LinkParseError::UnsupportedChessComUrl {
            reason: format!("expected a numeric Chess.com game ID, got \"{raw_id}\""),
        });
    }

    Ok(ChessLink::ChessComGame {
        kind,
        id: raw_id.to_string(),
    })
}

fn is_chesscom_game_id(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) && s.bytes().any(|b| b != b'0')
}

fn find_query_param<'a>(query: &'a str, key: &str) -> Option<&'a str> {
    query.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=')?;
        k.eq_ignore_ascii_case(key).then_some(v)
    })
}

fn extract_live_fragment_game_id(fragment: &str) -> Option<&str> {
    fragment.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=')?;
        (k.eq_ignore_ascii_case("g") || k.eq_ignore_ascii_case("a")).then_some(v)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_lichess_game_urls_and_trims_12_char_player_ids() {
        let cases = [
            ("https://lichess.org/AbCdEfGh", "AbCdEfGh"),
            ("http://lichess.org/AbCdEfGh/", "AbCdEfGh"),
            ("https://lichess.org/AbCdEfGh/black", "AbCdEfGh"),
            ("https://lichess.org/AbCdEfGh/white#42", "AbCdEfGh"),
            ("https://lichess.org/AbCdEfGh1234", "AbCdEfGh"),
            ("https://lichess.org/AbCdEfGh1234/black#17", "AbCdEfGh"),
            (
                "  <https://fr.lichess.org/q7ZvsdUF9999?theme=brown> \n",
                "q7ZvsdUF",
            ),
            ("lichess.org/q7ZvsdUF1234", "q7ZvsdUF"),
            ("HTTPS://WWW.LICHESS.ORG/q7ZvsdUF", "q7ZvsdUF"),
            (
                "https://lichess.org/game/export/AbCdEfGh?clocks=true&evals=true",
                "AbCdEfGh",
            ),
            (
                "https://lichess.org/game/export/AbCdEfGh1234.pgn",
                "AbCdEfGh",
            ),
            ("https://lichess.org/game/dOUjSbfg", "dOUjSbfg"),
            ("https://lichess.org/game/dOUjSbfg/black", "dOUjSbfg"),
            ("https://lichess.org/game/dOUjSbfg/white#24", "dOUjSbfg"),
            ("https://lichess.org/game/dOUjSbfg1234/black", "dOUjSbfg"),
            ("lichess.org/game/dOUjSbfg/black", "dOUjSbfg"),
            ("https://lichess.org/embed/game/AbCdEfGh/black", "AbCdEfGh"),
            (
                "https://lichess.org/embed/AbCdEfGh1234?theme=auto",
                "AbCdEfGh",
            ),
        ];

        for (raw, expected_id) in cases {
            let parsed = parse_chess_url(raw).unwrap_or_else(|err| {
                panic!("expected Lichess game for {raw:?}, got error: {err}")
            });
            assert_eq!(
                parsed,
                ChessLink::LichessGame {
                    id: expected_id.to_string(),
                },
                "mismatch for {raw:?}"
            );
            assert_eq!(parsed.site_name(), "Lichess");
            assert_eq!(
                parsed.canonical_url(),
                format!("https://lichess.org/{expected_id}")
            );
        }
    }

    #[test]
    fn parses_lichess_study_urls_with_and_without_chapters() {
        let cases = [
            ("https://lichess.org/study/XyZ98765", "XyZ98765", None),
            ("https://lichess.org/study/XyZ98765/", "XyZ98765", None),
            ("https://lichess.org/study/XyZ98765.pgn", "XyZ98765", None),
            (
                "https://lichess.org/api/study/XyZ98765.pgn",
                "XyZ98765",
                None,
            ),
            (
                "https://lichess.org/study/XyZ98765/ChApTeR1",
                "XyZ98765",
                Some("ChApTeR1"),
            ),
            (
                "lichess.org/study/XyZ98765/ChApTeR1#24",
                "XyZ98765",
                Some("ChApTeR1"),
            ),
            (
                "https://lichess.org/study/XyZ98765/ChApTeR1.pgn",
                "XyZ98765",
                Some("ChApTeR1"),
            ),
            (
                "https://lichess.org/api/study/XyZ98765/ChApTeR1.pgn?clocks=true",
                "XyZ98765",
                Some("ChApTeR1"),
            ),
            (
                "https://lichess.org/study/embed/XyZ98765/ChApTeR1",
                "XyZ98765",
                Some("ChApTeR1"),
            ),
            ("https://lichess.org/study/embed/XyZ98765", "XyZ98765", None),
        ];

        for (raw, expected_study, expected_chapter) in cases {
            let parsed = parse_chess_url(raw).unwrap_or_else(|err| {
                panic!("expected Lichess study for {raw:?}, got error: {err}")
            });
            assert_eq!(
                parsed,
                ChessLink::LichessStudy {
                    study_id: expected_study.to_string(),
                    chapter_id: expected_chapter.map(str::to_string),
                },
                "mismatch for {raw:?}"
            );
            assert_eq!(parsed.site_name(), "Lichess");
        }

        assert_eq!(
            ChessLink::LichessStudy {
                study_id: "XyZ98765".to_string(),
                chapter_id: None,
            }
            .canonical_url(),
            "https://lichess.org/study/XyZ98765"
        );
        assert_eq!(
            ChessLink::LichessStudy {
                study_id: "XyZ98765".to_string(),
                chapter_id: Some("ChApTeR1".to_string()),
            }
            .canonical_url(),
            "https://lichess.org/study/XyZ98765/ChApTeR1"
        );
    }

    #[test]
    fn parses_chesscom_live_daily_and_analysis_urls() {
        let cases = [
            (
                "https://www.chess.com/game/live/123456789012",
                ChessComGameKind::Live,
                "123456789012",
            ),
            (
                "https://www.chess.com/game/live/123456789012?username=hikaru",
                ChessComGameKind::Live,
                "123456789012",
            ),
            (
                "https://chess.com/game/live/123456789012/review",
                ChessComGameKind::Live,
                "123456789012",
            ),
            (
                "https://m.chess.com/game/daily/987654321/",
                ChessComGameKind::Daily,
                "987654321",
            ),
            (
                "https://www.chess.com/es/game/live/555666777",
                ChessComGameKind::Live,
                "555666777",
            ),
            (
                "https://www.chess.com/pt-BR/game/daily/444555666",
                ChessComGameKind::Daily,
                "444555666",
            ),
            (
                "https://www.chess.com/analysis/game/live/123456789012?tab=review",
                ChessComGameKind::Live,
                "123456789012",
            ),
            (
                "www.chess.com/analysis/game/daily/998877/analysis",
                ChessComGameKind::Daily,
                "998877",
            ),
            (
                "https://www.chess.com/de/analysis/game/live/321321321/review?move=14",
                ChessComGameKind::Live,
                "321321321",
            ),
            (
                "https://www.chess.com/live/game/1122334455",
                ChessComGameKind::Live,
                "1122334455",
            ),
            (
                "https://www.chess.com/daily/game/99887766",
                ChessComGameKind::Daily,
                "99887766",
            ),
            (
                "https://www.chess.com/live#g=77889900",
                ChessComGameKind::Live,
                "77889900",
            ),
            (
                "https://www.chess.com/live#a=66778899",
                ChessComGameKind::Live,
                "66778899",
            ),
            (
                "https://www.chess.com/callback/live/game/123456789",
                ChessComGameKind::Live,
                "123456789",
            ),
            (
                "https://www.chess.com/callback/daily/game/246810",
                ChessComGameKind::Daily,
                "246810",
            ),
            (
                "https://www.chess.com/echess/game?id=31415926",
                ChessComGameKind::Daily,
                "31415926",
            ),
            (
                "https://www.chess.com/livechess/game?foo=1&id=27182818",
                ChessComGameKind::Live,
                "27182818",
            ),
        ];

        for (raw, expected_kind, expected_id) in cases {
            let parsed = parse_chess_url(raw).unwrap_or_else(|err| {
                panic!("expected Chess.com game for {raw:?}, got error: {err}")
            });
            assert_eq!(
                parsed,
                ChessLink::ChessComGame {
                    kind: expected_kind,
                    id: expected_id.to_string(),
                },
                "mismatch for {raw:?}"
            );
            assert_eq!(parsed.site_name(), "Chess.com");
            assert_eq!(
                parsed.canonical_url(),
                format!(
                    "https://www.chess.com/game/{}/{expected_id}",
                    expected_kind.as_str()
                )
            );
        }
    }

    #[test]
    fn rejects_invalid_and_unsupported_urls_with_clear_errors() {
        assert_eq!(parse_chess_url("   \t\n "), Err(LinkParseError::Empty));
        assert_eq!(parse_chess_url("\u{feff}<>"), Err(LinkParseError::Empty));

        // Invalid syntax / non-HTTP schemes / whitespace.
        for bad in [
            "ftp://lichess.org/AbCdEfGh",
            "javascript:alert(1)",
            "mailto:user@lichess.org",
            "https://lichess.org/AbCdEfGh extra",
            "not-a-url",
            "/local/path/game.pgn",
            "https://lichess.org:badport/AbCdEfGh",
        ] {
            let err = parse_chess_url(bad).expect_err("must fail");
            assert!(
                matches!(err, LinkParseError::InvalidUrl(_)),
                "expected InvalidUrl for {bad:?}, got {err:?}"
            );
        }

        // Unsupported hosts (including lookalike suffix domains).
        for other in [
            "https://example.org/game/123",
            "https://evil-lichess.org/AbCdEfGh",
            "https://notchess.com/game/live/123456",
            "https://lichess.org.evil.example/AbCdEfGh",
        ] {
            let err = parse_chess_url(other).expect_err("must fail");
            assert!(
                matches!(err, LinkParseError::UnsupportedHost { .. }),
                "expected UnsupportedHost for {other:?}, got {err:?}"
            );
            assert!(err.to_string().contains("paste the PGN instead"));
        }

        // Unsupported Lichess pages, reserved 8-char routes, and malformed IDs.
        for bad_lichess in [
            "https://lichess.org/",
            "https://lichess.org/training",
            "https://lichess.org/analysis",
            "https://lichess.org/practice",
            "https://lichess.org/training/61053",
            "https://lichess.org/@/DrNykterstein",
            "https://lichess.org/AbCdEfG",        // 7 chars
            "https://lichess.org/AbCdEfGh123",    // 11 chars
            "https://lichess.org/AbCdEfGh12345",  // 13 chars
            "https://lichess.org/AbCdEfGh/extra", // not white/black
            "https://lichess.org/game/",
            "https://lichess.org/game/export",
            "https://lichess.org/game/import",
            "https://lichess.org/game/dOUjSbfg/extra",
            "https://lichess.org/game/dOUjSbfg/black/extra",
            "https://lichess.org/study",
            "https://lichess.org/study/all/hot",
            "https://lichess.org/study/XyZ98765/short",
            "https://lichess.org/broadcast/world-cup/round-1/AbCdEfGh",
            // The fourth byte from the end lies inside a character.
            "https://lichess.org/study/éabc",
            "https://lichess.org/study/XyZ98765/éabc",
            "https://lichess.org/game/export/éabc",
        ] {
            let err = parse_chess_url(bad_lichess).expect_err("must fail");
            assert!(
                matches!(err, LinkParseError::UnsupportedLichessUrl { .. }),
                "expected UnsupportedLichessUrl for {bad_lichess:?}, got {err:?}"
            );
            assert!(err.to_string().contains("paste the PGN instead"));
        }

        // Unsupported Chess.com URLs (bot games, uploaded PGNs, missing IDs, non-numeric IDs).
        for bad_chesscom in [
            "https://www.chess.com/",
            "https://www.chess.com/member/hikaru",
            "https://www.chess.com/puzzles/rated",
            "https://www.chess.com/analysis?tab=analysis",
            "https://www.chess.com/game/computer/12345678",
            "https://www.chess.com/analysis/game/pgn/12345678",
            "https://www.chess.com/game/12345678",
            "https://www.chess.com/game/live/notanumber",
            "https://www.chess.com/game/live/0",
            "https://www.chess.com/game/live/",
            "https://www.chess.com/game/live/123456/unexpected",
            "https://www.chess.com/live",
            "https://www.chess.com/echess/game",
        ] {
            let err = parse_chess_url(bad_chesscom).expect_err("must fail");
            assert!(
                matches!(err, LinkParseError::UnsupportedChessComUrl { .. }),
                "expected UnsupportedChessComUrl for {bad_chesscom:?}, got {err:?}"
            );
            assert!(err.to_string().contains("paste the PGN instead"));
        }
    }

    #[test]
    fn display_formats_clean_human_labels() {
        assert_eq!(
            ChessLink::LichessGame {
                id: "AbCdEfGh".to_string()
            }
            .to_string(),
            "Lichess game AbCdEfGh"
        );
        assert_eq!(
            ChessLink::LichessStudy {
                study_id: "XyZ98765".to_string(),
                chapter_id: None
            }
            .to_string(),
            "Lichess study XyZ98765"
        );
        assert_eq!(
            ChessLink::LichessStudy {
                study_id: "XyZ98765".to_string(),
                chapter_id: Some("ChApTeR1".to_string())
            }
            .to_string(),
            "Lichess study XyZ98765 (chapter ChApTeR1)"
        );
        assert_eq!(
            ChessLink::ChessComGame {
                kind: ChessComGameKind::Live,
                id: "123456".to_string()
            }
            .to_string(),
            "Chess.com live game 123456"
        );
        assert_eq!(
            ChessLink::ChessComGame {
                kind: ChessComGameKind::Daily,
                id: "654321".to_string()
            }
            .to_string(),
            "Chess.com daily game 654321"
        );
    }
}

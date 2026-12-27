//! URL parser and classifier for Lichess and Chess.com link import.
//!
//! Pure offline parsing (no network I/O): normalizes pasted or typed chess links
//! into typed targets ([`ChessLink`]), reads positions that are written in the link
//! itself, and returns specific diagnostics ([`LinkParseError`]) for malformed or
//! unsupported URLs.

use std::fmt;
use std::path::Path;

use luft_core::{CastlingMode, Color, FoundPosition, GameTree, find_positions, plain_text};

use crate::paste::{has_supported_image_extension, percent_decode_utf8};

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

    /// A Lichess puzzle, by its 5-character ID.
    LichessPuzzle { id: String },

    /// A round of a Lichess broadcast, or a single game of it.
    LichessBroadcast {
        round_id: String,
        game_id: Option<String>,
    },

    /// A Chess.com live or daily game (including `/analysis/game/{live|daily}/{id}` URLs).
    ChessComGame { kind: ChessComGameKind, id: String },
}

impl ChessLink {
    /// Human-readable site name (`"Lichess"` or `"Chess.com"`).
    pub const fn site_name(&self) -> &'static str {
        match self {
            Self::LichessGame { .. }
            | Self::LichessStudy { .. }
            | Self::LichessPuzzle { .. }
            | Self::LichessBroadcast { .. } => "Lichess",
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
            Self::LichessPuzzle { id } => write!(f, "Lichess puzzle {id}"),
            Self::LichessBroadcast {
                game_id: Some(game_id),
                ..
            } => write!(f, "Lichess broadcast game {game_id}"),
            Self::LichessBroadcast {
                round_id,
                game_id: None,
            } => write!(f, "Lichess broadcast round {round_id}"),
            Self::ChessComGame { kind, id } => write!(f, "Chess.com {kind} game {id}"),
        }
    }
}

/// What a link stands for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParsedLink {
    /// Games that have to be fetched.
    Fetch(ChessLink),
    /// A position whose FEN is part of the link, so nothing has to be fetched.
    Position(Box<FoundPosition>),
    /// A picture that has to be downloaded, so that its board can be recognized.
    Picture(PictureLink),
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
    /// A known page that cannot be opened. The message is complete and says what to do instead.
    Explained(String),
}

impl fmt::Display for LinkParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("Link is empty"),
            Self::InvalidUrl(reason) => f.write_str(reason),
            Self::UnsupportedHost { host } => write!(
                f,
                "Unsupported site \"{host}\" — only links to Lichess, Chess.com, or a picture can be imported (paste the PGN instead)"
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
            Self::Explained(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for LinkParseError {}

/// Find out what a link stands for: games to fetch, a position that is written in it, or a picture.
///
/// Every website may have pictures, and a FEN as `fen=...` in its links; other than that, only
/// Lichess and Chess.com are known. The accepted forms are those of [`parse_chess_url`].
pub fn parse_link(input: &str) -> Result<ParsedLink, LinkParseError> {
    let parts = split_link(input)?;
    let error = match classify(&parts) {
        Ok(link) => return Ok(ParsedLink::Fetch(link)),
        Err(error) => error,
    };
    match position_in_link(&parts)? {
        Some(position) => Ok(ParsedLink::Position(Box::new(position))),
        None => parse_picture_link(input)
            .map(ParsedLink::Picture)
            .ok_or(error),
    }
}

/// Parse and classify a Lichess or Chess.com URL whose games have to be fetched.
///
/// Accepts `https://`, `http://`, and scheme-less links (such as `lichess.org/AbCdEfGh`
/// or `www.chess.com/game/live/123456789`), optional angle-bracket wrappers (`<...>`),
/// and preserves case in Lichess IDs.
pub fn parse_chess_url(input: &str) -> Result<ChessLink, LinkParseError> {
    classify(&split_link(input)?)
}

fn classify(parts: &UrlParts<'_>) -> Result<ChessLink, LinkParseError> {
    if is_lichess_host(&parts.host) {
        parse_lichess_url(parts)
    } else if is_chesscom_host(&parts.host) {
        parse_chesscom_url(parts)
    } else {
        let host = parts.host.clone();
        Err(LinkParseError::UnsupportedHost { host })
    }
}

fn split_link(input: &str) -> Result<UrlParts<'_>, LinkParseError> {
    let link = bare_link(input);
    if link.is_empty() {
        return Err(LinkParseError::Empty);
    }

    if link.chars().any(char::is_whitespace) {
        return Err(LinkParseError::InvalidUrl(
            "URL must not contain whitespace".to_string(),
        ));
    }

    split_http_url(link)
}

/// The link without what is easily copied along with it: spaces, quotes, brackets, and the
/// punctuation of the sentence behind it.
fn bare_link(input: &str) -> &str {
    let is_around = |ch: char| ch.is_whitespace() || "\u{feff}<>()[]\"'`".contains(ch);
    input
        .trim_start_matches(is_around)
        .trim_end_matches(|ch| is_around(ch) || ".,;:!?*_~".contains(ch))
}

/// A link to a PNG, JPEG, or WebP picture on any website.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PictureLink {
    pub url: String,
    pub host: String,
}

/// Recognize a link to a picture by the end of its path (`.png`), or by `format=png`.
fn parse_picture_link(input: &str) -> Option<PictureLink> {
    let url = bare_link(input);
    let parts = split_link(url).ok().filter(|_| url.contains("://"))?;
    let format = parts.query.and_then(|q| find_query_param(q, "format"));
    let is_picture = |name: &str| has_supported_image_extension(Path::new(name));
    let by_name = parts.segments.last().is_some_and(|name| is_picture(name));
    let by_format = format.is_some_and(|format| is_picture(&format!("picture.{format}")));
    (by_name || by_format).then(|| PictureLink {
        url: url.to_string(),
        host: parts.host,
    })
}

// --- Positions ---

/// Variants of Lichess whose rules Luft does not have.
const UNKNOWN_VARIANTS: [&str; 7] = [
    "antichess",
    "atomic",
    "crazyhouse",
    "horde",
    "kingOfTheHill",
    "racingKings",
    "threeCheck",
];

/// Read the FEN of an analysis or editor page of Lichess, or the value of `fen=`.
fn position_in_link(parts: &UrlParts<'_>) -> Result<Option<FoundPosition>, LinkParseError> {
    let value = |key| parts.query.and_then(|query| find_query_param(query, key));
    let is_chess960;
    let fen = if let Some(fen) = value("fen") {
        is_chess960 = false;
        fen.replace('+', " ")
    } else if is_lichess_host(&parts.host)
        && let [page, rest @ ..] = parts.segments.as_slice()
        && (page.eq_ignore_ascii_case("analysis") || page.eq_ignore_ascii_case("editor"))
    {
        let variant = rest.first().copied().unwrap_or_default();
        if UNKNOWN_VARIANTS.contains(&variant) {
            return Err(LinkParseError::Explained(format!(
                "This link is about the variant \"{variant}\", which Luft does not support"
            )));
        }
        is_chess960 = variant == "chess960";
        let has_variant = is_chess960 || matches!(variant, "standard" | "fromPosition");
        rest[usize::from(has_variant)..].join("/")
    } else {
        return Ok(None);
    };
    let text = plain_text(&percent_decode_utf8(&fen).unwrap_or(fen));

    let mut position = if is_chess960
        && let Ok(tree) = GameTree::from_fen(&text.replace('_', " "), CastlingMode::Chess960)
    {
        FoundPosition {
            tree,
            offset: 0,
            turn_assumed: false,
            illegal_move: None,
            bottom: None,
        }
    } else {
        let found = find_positions(&text);
        match (found.positions.into_iter().next(), found.first_error) {
            (Some(position), _) => position,
            (None, Some(error))
                if is_lichess_host(&parts.host) || is_chesscom_host(&parts.host) =>
            {
                return Err(LinkParseError::Explained(format!(
                    "The FEN in this link cannot be read: {error}"
                )));
            }
            (None, _) => return Ok(None),
        }
    };
    // Lichess writes `color=black`, Chess.com `flip=true`.
    position.bottom = match (value("color"), value("flip")) {
        (Some("black"), _) | (_, Some("true" | "1")) => Some(Color::Black),
        (Some("white"), _) | (_, Some("false" | "0")) => Some(Color::White),
        _ => None,
    };
    Ok(Some(position))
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

    // Puzzle routes:
    // - /training/{id}
    // - /training/{theme or opening}/{id}
    if segs[0].eq_ignore_ascii_case("training") && segs.len() > 1 {
        return parse_lichess_puzzle_segments(&segs[1..]);
    }

    // Broadcast routes:
    // - /broadcast/{event}/{round}/{roundId}[/{gameId}]
    // - /api/broadcast/round/{roundId}.pgn
    if segs[0].eq_ignore_ascii_case("broadcast") {
        return parse_lichess_broadcast_segments(segs);
    }
    if let [api, broadcast, _, raw_round] = segs.as_slice()
        && api.eq_ignore_ascii_case("api")
        && broadcast.eq_ignore_ascii_case("broadcast")
    {
        let round = strip_pgn_suffix(raw_round);
        return parse_lichess_broadcast_segments(&["broadcast", "-", "-", round]);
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

fn parse_lichess_puzzle_segments(segs: &[&str]) -> Result<ChessLink, LinkParseError> {
    match segs {
        // `short` is a theme.
        [id] | [_, id]
            if id.len() == 5 && id.bytes().all(|b| b.is_ascii_alphanumeric()) && *id != "short" =>
        {
            Ok(ChessLink::LichessPuzzle {
                id: (*id).to_string(),
            })
        }
        // Newer IDs can be five digits as well, so only Lichess knows about those.
        [id] if id.bytes().all(|b| b.is_ascii_digit()) => Err(LinkParseError::Explained(format!(
            "Lichess puzzle {id}: {OLD_PUZZLE_NOTE}"
        ))),
        _ => Err(LinkParseError::Explained(
            "This link leads to a kind of puzzles, not to a single one — open a puzzle and copy \
             its link"
                .to_string(),
        )),
    }
}

/// `segs` is the whole path, starting with `broadcast`.
fn parse_lichess_broadcast_segments(segs: &[&str]) -> Result<ChessLink, LinkParseError> {
    let (round_id, game_id) = match segs {
        [_, _, _, round] => (*round, None),
        [_, _, _, round, game] => (*round, Some(*game)),
        _ => ("", None),
    };
    if !is_lichess_short_id(round_id) || !game_id.is_none_or(is_lichess_short_id) {
        return Err(LinkParseError::Explained(
            "This link does not lead to a round of a Lichess broadcast — open a round or one of \
             its games and copy that link"
                .to_string(),
        ));
    }
    Ok(ChessLink::LichessBroadcast {
        round_id: round_id.to_string(),
        game_id: game_id.map(str::to_string),
    })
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

/// What to say about the puzzles that Lichess had before its present collection.
pub(crate) const OLD_PUZZLE_NOTE: &str =
    "Lichess no longer has its old puzzles with a number — paste a screenshot of the board instead";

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

    // Pages without a public way to their games:
    // - /puzzles/..., /daily-chess-puzzle, /daily/{date}
    // - /events/{event}/{round}/{players}
    let page = segs[0].to_ascii_lowercase();
    let is_daily_puzzle = page == "daily" && segs.get(1).is_some_and(|date| date.contains('-'));
    if is_daily_puzzle || matches!(page.as_str(), "puzzles" | "daily-chess-puzzle") {
        return Err(LinkParseError::Explained(
            "Chess.com does not give out its puzzles — paste a screenshot of the board instead"
                .to_string(),
        ));
    }
    if page == "events" {
        return Err(LinkParseError::Explained(
            "Chess.com does not give out the games of its events — paste the PGN of the game or \
             a screenshot of the board instead"
                .to_string(),
        ));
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
        "puzzles",
        "daily-chess-puzzle",
        "events",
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
            "https://lichess.org/analysis/standard",
            "https://lichess.org/analysis/pgn/e4_e5",
            "https://lichess.org/editor",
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
    fn parses_lichess_puzzles_and_broadcasts() {
        for (link, expected) in [
            ("https://lichess.org/training/SzQDy", "SzQDy"),
            ("https://lichess.org/training/mateIn2/00008?x=1#5", "00008"),
            ("lichess.org/training/Sicilian_Defense/61053", "61053"),
            ("https://lichess.org/training/SzQDy:", "SzQDy"),
            ("https://lichess.org/training/daily", "daily"),
        ] {
            let id = expected.to_string();
            assert_eq!(parse_chess_url(link), Ok(ChessLink::LichessPuzzle { id }));
        }
        for (link, game_id) in [
            (
                "https://lichess.org/broadcast/an-event/round-6/G1U6CbQm",
                None,
            ),
            ("https://lichess.org/broadcast/-/-/G1U6CbQm#boards", None),
            ("https://lichess.org/api/broadcast/round/G1U6CbQm.pgn", None),
            (
                "https://lichess.org/broadcast/an-event/round-6/G1U6CbQm/G3ZdKfHI",
                Some("G3ZdKfHI"),
            ),
        ] {
            let expected = ChessLink::LichessBroadcast {
                round_id: "G1U6CbQm".to_string(),
                game_id: game_id.map(str::to_string),
            };
            assert_eq!(parse_chess_url(link), Ok(expected), "{link}");
        }
    }

    #[test]
    fn known_pages_that_cannot_be_opened_say_what_to_do_instead() {
        for (link, advice) in [
            ("https://lichess.org/training/125", "screenshot"),
            ("https://lichess.org/training/mateIn2", "open a puzzle"),
            ("https://lichess.org/training/short", "open a puzzle"),
            ("https://lichess.org/broadcast", "open a round"),
            (
                "https://lichess.org/broadcast/an-event/wUgQa6Qd",
                "open a round",
            ),
            (
                "https://lichess.org/analysis/atomic/8/8/8/4k3/8/8/4P3/4K3_w_-_-_0_1",
                "variant \"atomic\"",
            ),
            (
                "https://lichess.org/editor/8/8/8/8/8/8/4P3/4K3_w_-_-_0_1",
                "missing a king",
            ),
            (
                "https://www.chess.com/analysis?fen=8/8/8/4k3/8/4P3/4K3+w+-+-+0+1",
                "8 ranks",
            ),
            (
                "https://www.chess.com/puzzles/problem/1234567",
                "screenshot",
            ),
            ("https://www.chess.com/de/puzzles/rated", "screenshot"),
            ("https://www.chess.com/daily/2026-12-26", "screenshot"),
            (
                "https://www.chess.com/events/2026-an-event/01/A-B",
                "PGN of the game or a screenshot",
            ),
        ] {
            let error = parse_link(link).expect_err(link);
            assert!(matches!(error, LinkParseError::Explained(_)), "{error:?}");
            assert!(error.to_string().contains(advice), "{link}: {error}");
        }
    }

    #[test]
    fn reads_the_position_that_is_written_in_a_link() {
        let position = |link: &str| match parse_link(link) {
            Ok(ParsedLink::Position(position)) => *position,
            other => panic!("{link}: {other:?}"),
        };
        const FEN: &str = "8/8/8/4k3/8/8/4P3/4K3 b - - 2 3";
        for (link, bottom) in [
            (
                "https://lichess.org/analysis/8/8/8/4k3/8/8/4P3/4K3_b_-_-_2_3",
                None,
            ),
            (
                "https://lichess.org/analysis/standard/8/8/8/4k3/8/8/4P3/4K3_b_-_-_2_3?color=black#4",
                Some(Color::Black),
            ),
            (
                "lichess.org/analysis/fromPosition/8/8/8/4k3/8/8/4P3/4K3%20b%20-%20-%202%203",
                None,
            ),
            (
                "https://lichess.org/editor/8/8/8/4k3/8/8/4P3/4K3_b_-_-_2_3?color=white",
                Some(Color::White),
            ),
            (
                "https://lichess.org/?fen=8/8/8/4k3/8/8/4P3/4K3_b_-_-_2_3#friend",
                None,
            ),
            (
                "https://www.chess.com/analysis?tab=analysis&flip=true&fen=8%2F8%2F8%2F4k3%2F8%2F8%2F4P3%2F4K3+b+-+-+2+3",
                Some(Color::Black),
            ),
            (
                "https://example.org/board.gif?fen=8/8/8/4k3/8/8/4P3/4K3%20b%20-%20-%202%203",
                None,
            ),
        ] {
            let position = position(link);
            assert_eq!(position.tree.root_fen(), Some(FEN), "{link}");
            assert_eq!(position.bottom, bottom, "{link}");
            assert!(!position.turn_assumed);
        }

        // Only the board is given.
        let board = position("https://lichess.org/analysis/8/8/8/4k3/8/8/4P3/4K3");
        assert!(board.turn_assumed);

        // Chess960 is kept, also where the pieces stand as in normal chess.
        for (link, mode) in [
            (
                "https://lichess.org/analysis/chess960/bbqnnrkr/pppppppp/8/8/8/8/PPPPPPPP/BBQNNRKR_w_KQkq_-_0_1",
                CastlingMode::Chess960,
            ),
            (
                "https://lichess.org/analysis/chess960/rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR_w_KQkq_-_0_1",
                CastlingMode::Chess960,
            ),
            (
                "https://lichess.org/editor/bbqnnrkr/pppppppp/8/8/8/8/PPPPPPPP/BBQNNRKR_w_KQkq_-_0_1",
                CastlingMode::Chess960,
            ),
            (
                "https://lichess.org/analysis/rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR_w_KQkq_-_0_1",
                CastlingMode::Standard,
            ),
        ] {
            assert_eq!(position(link).tree.castling_mode(), mode, "{link}");
        }

        // A game stays a game, and a broken FEN on another website is not worth a message.
        assert!(matches!(
            parse_link("https://www.chess.com/game/live/123?fen=8/8/8/4k3/8/8/4P3/4K3"),
            Ok(ParsedLink::Fetch(_))
        ));
        assert!(matches!(
            parse_link("https://example.org/?fen=8/8/8/4k3/8/4P3/4K3"),
            Err(LinkParseError::UnsupportedHost { .. })
        ));
    }

    #[test]
    fn recognizes_links_to_pictures_on_any_website() {
        for (link, host) in [
            ("https://i.imgur.com/abcdefg.png", "i.imgur.com"),
            (
                "<HTTP://Example.org:8080/a/b.JPEG?width=640>",
                "example.org",
            ),
            ("https://example.org/b.webp#top", "example.org"),
            (
                "https://pbs.twimg.com/media/AbC?format=jpg&name=large",
                "pbs.twimg.com",
            ),
        ] {
            let picture = parse_picture_link(link).expect(link);
            assert_eq!(picture.host, host);
            assert_eq!(picture.url, link.trim_matches(['<', '>']));
            // The end of a sentence is easily copied as well.
            for text in [
                format!("{link}:"),
                format!("`{link}`."),
                format!("({link}),"),
            ] {
                assert_eq!(parse_picture_link(&text), Some(picture.clone()), "{text}");
            }
        }
        for link in [
            "https://example.org/b.gif",
            "https://example.org/b.png/page",
            "https://example.org/?name=b.png",
            "example.org/b.png",
            "file:///home/user/b.png",
            "data:image/png;base64,iVBORw0KGgo=",
        ] {
            assert_eq!(parse_picture_link(link), None, "{link}");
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

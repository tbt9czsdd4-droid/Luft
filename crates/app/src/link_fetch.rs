//! Non-blocking HTTP link fetcher and worker thread for Lichess and Chess.com imports.
//!
//! Uses blocking `ureq` (+ `rustls`) on a dedicated background thread communicating
//! over `std::sync::mpsc` channels so the UI thread never blocks on network I/O.
//!
//! Supported endpoints:
//! - Lichess games: `GET https://lichess.org/game/export/{id}?clocks=true&evals=true`
//! - Lichess studies: `GET https://lichess.org/api/study/{studyId}.pgn` (loads all
//!   chapters and records `initial_game_index` when a specific chapter was linked)
//! - Chess.com games: `GET https://www.chess.com/callback/{live|daily}/game/{id}`
//!   to resolve players and archive month(s), followed by serial lookups against
//!   `GET https://api.chess.com/pub/player/{user}/games/{YYYY}/{MM}` matching the
//!   numeric game ID against both the archive entry `url` and the PGN `[Link]` tag.

use std::collections::VecDeque;
use std::fmt;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::thread;
use std::time::Duration;

use luft_core::{GameTree, ParsedGames, SkippedGames, parse_pgn_bytes};
use serde::Deserialize;
use ureq::Agent;
use ureq::tls::TlsConfig;

use crate::link_import::{ChessComGameKind, ChessLink, parse_chess_url};

/// `User-Agent` sent on every link-import HTTP request (required by Chess.com PubAPI).
pub const LINK_IMPORT_USER_AGENT: &str = concat!(
    "Luft/",
    env!("CARGO_PKG_VERSION"),
    " (+",
    env!("CARGO_PKG_REPOSITORY"),
    ")"
);

/// TCP + TLS connection timeout per HTTP request.
pub const HTTP_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// Total end-to-end timeout per HTTP request (connect, redirects, and body download).
pub const HTTP_REQUEST_TIMEOUT: Duration = Duration::from_secs(20);

/// Maximum response body size read into memory (32 MiB accommodates busy monthly archives).
pub const MAX_RESPONSE_BYTES: u64 = 32 * 1024 * 1024;

const ACCEPT_PGN: &str = "application/x-chess-pgn, text/plain;q=0.9, */*;q=0.1";
const ACCEPT_JSON: &str = "application/json";

/// Build the Lichess single-game PGN export URL (with clocks and evals).
pub fn lichess_game_export_url(id: &str) -> String {
    format!("https://lichess.org/game/export/{id}?clocks=true&evals=true")
}

/// Build the Lichess full-study PGN export URL.
pub fn lichess_study_export_url(study_id: &str) -> String {
    format!("https://lichess.org/api/study/{study_id}.pgn")
}

/// Build the Chess.com metadata callback URL for a live or daily game.
pub fn chesscom_callback_url(kind: ChessComGameKind, id: &str) -> String {
    format!("https://www.chess.com/callback/{}/game/{id}", kind.as_str())
}

/// Build the Chess.com PubAPI monthly archive URL for a player.
pub fn chesscom_archive_url(username: &str, year: u16, month: u8) -> String {
    format!(
        "https://api.chess.com/pub/player/{}/games/{year:04}/{month:02}",
        username.to_ascii_lowercase()
    )
}

/// Successfully fetched and parsed chess link payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchedLink {
    pub link: ChessLink,
    pub games: Vec<GameTree>,
    /// Games in the response that could not be read, if any.
    pub skipped: Option<SkippedGames>,
    /// Index in `games` to select initially (e.g. matching chapter of a Lichess study).
    pub initial_game_index: usize,
}

/// User-facing error when fetching or parsing a chess link over HTTP.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkFetchError {
    Timeout { site: &'static str },
    Network { site: &'static str, detail: String },
    NotFound { message: String },
    AccessDenied { message: String },
    RateLimited { site: &'static str },
    HttpStatus { site: &'static str, status: u16 },
    InvalidResponse { site: &'static str, detail: String },
    GameNotInArchive { id: String, in_progress: bool },
    PgnParse { site: &'static str, detail: String },
}

impl fmt::Display for LinkFetchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Timeout { site } => write!(
                f,
                "Request to {site} timed out — try again or paste the PGN instead"
            ),
            Self::Network { site, detail } => write!(
                f,
                "Could not reach {site} ({detail}) — check your connection or paste the PGN instead"
            ),
            Self::NotFound { message } => {
                write!(f, "{message} — paste the PGN instead")
            }
            Self::AccessDenied { message } => {
                write!(f, "{message} — paste the PGN instead")
            }
            Self::RateLimited { site } => write!(
                f,
                "{site} rate-limited the request — wait a moment or paste the PGN instead"
            ),
            Self::HttpStatus { site, status } if (500..=599).contains(status) => write!(
                f,
                "{site} is temporarily unavailable (HTTP {status}) — try again later or paste the PGN instead"
            ),
            Self::HttpStatus { site, status } => write!(
                f,
                "{site} returned HTTP {status} — try again later or paste the PGN instead"
            ),
            Self::InvalidResponse { site, detail } => write!(
                f,
                "Unexpected response from {site} ({detail}) — paste the PGN instead"
            ),
            Self::GameNotInArchive {
                id,
                in_progress: true,
            } => write!(
                f,
                "Chess.com game {id} appears to still be in progress and is not in the public archive yet — paste the PGN instead"
            ),
            Self::GameNotInArchive {
                id,
                in_progress: false,
            } => write!(
                f,
                "Chess.com game {id} could not be found in the players' public monthly archives — paste the PGN instead"
            ),
            Self::PgnParse { site, detail } => write!(
                f,
                "Failed to parse PGN returned by {site} ({detail}) — paste the PGN instead"
            ),
        }
    }
}

impl std::error::Error for LinkFetchError {}

/// Metadata extracted from Chess.com's `/callback/{live|daily}/game/{id}` JSON payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChessComCallbackInfo {
    /// Deduplicated, lowercased player usernames in lookup priority order.
    pub players: Vec<String>,
    /// Deduplicated `(year, month)` archive candidates, ordered with end-date first.
    pub archive_months: Vec<(u16, u8)>,
    /// True when the callback explicitly indicates the game is not finished yet.
    pub in_progress: bool,
}

#[derive(Debug, Deserialize)]
struct CallbackPayload {
    #[serde(default)]
    game: Option<CallbackGame>,
    #[serde(default)]
    players: Option<CallbackPlayers>,
}

#[derive(Debug, Deserialize)]
struct CallbackGame {
    #[serde(default, rename = "pgnHeaders", alias = "pgnheader")]
    pgn_headers: Option<CallbackPgnHeaders>,
    #[serde(default, rename = "endTime")]
    end_time: Option<serde_json::Value>,
    #[serde(default, rename = "isFinished")]
    is_finished: Option<bool>,
    #[serde(default)]
    players: Option<CallbackPlayers>,
}

#[derive(Debug, Deserialize)]
struct CallbackPgnHeaders {
    #[serde(default, rename = "White")]
    white: Option<String>,
    #[serde(default, rename = "Black")]
    black: Option<String>,
    #[serde(default, rename = "EndDate")]
    end_date: Option<String>,
    #[serde(default, rename = "UTCDate")]
    utc_date: Option<String>,
    #[serde(default, rename = "Date")]
    date: Option<String>,
    #[serde(default, rename = "Result")]
    result: Option<String>,
}

#[derive(Debug, Deserialize)]
struct CallbackPlayers {
    #[serde(default)]
    white: Option<CallbackPlayer>,
    #[serde(default)]
    black: Option<CallbackPlayer>,
    #[serde(default)]
    top: Option<CallbackPlayer>,
    #[serde(default)]
    bottom: Option<CallbackPlayer>,
}

#[derive(Debug, Deserialize)]
struct CallbackPlayer {
    #[serde(default)]
    username: Option<String>,
}

/// Parse Chess.com `/callback/{live|daily}/game/{id}` JSON to extract candidate player
/// usernames and `(year, month)` archive buckets.
pub fn parse_chesscom_callback_json(json: &str) -> Result<ChessComCallbackInfo, LinkFetchError> {
    let payload: CallbackPayload =
        serde_json::from_str(json).map_err(|err| LinkFetchError::InvalidResponse {
            site: "Chess.com",
            detail: format!("invalid callback JSON: {err}"),
        })?;

    let mut players = Vec::new();
    let mut archive_months = Vec::new();
    let mut in_progress = false;

    if let Some(game) = &payload.game {
        if game.is_finished == Some(false) {
            in_progress = true;
        }

        if let Some(headers) = &game.pgn_headers {
            push_player(&mut players, headers.white.as_deref());
            push_player(&mut players, headers.black.as_deref());

            if let Some(ym) = headers.end_date.as_deref().and_then(parse_pgn_date_month) {
                push_unique_month(&mut archive_months, ym);
            }
            if let Some(ym) = game
                .end_time
                .as_ref()
                .and_then(parse_unix_timestamp)
                .and_then(unix_seconds_to_year_month)
            {
                push_unique_month(&mut archive_months, ym);
            }
            if let Some(ym) = headers.utc_date.as_deref().and_then(parse_pgn_date_month) {
                push_unique_month(&mut archive_months, ym);
            }
            if let Some(ym) = headers.date.as_deref().and_then(parse_pgn_date_month) {
                push_unique_month(&mut archive_months, ym);
            }

            if headers.result.as_deref() == Some("*")
                && headers.end_date.is_none()
                && game.end_time.is_none()
            {
                in_progress = true;
            }
        } else if let Some(ym) = game
            .end_time
            .as_ref()
            .and_then(parse_unix_timestamp)
            .and_then(unix_seconds_to_year_month)
        {
            push_unique_month(&mut archive_months, ym);
        }

        if let Some(game_players) = &game.players {
            collect_callback_players(&mut players, game_players);
        }
    }

    if let Some(top_players) = &payload.players {
        collect_callback_players(&mut players, top_players);
    }

    if players.is_empty() {
        return Err(LinkFetchError::InvalidResponse {
            site: "Chess.com",
            detail: "callback metadata did not include player usernames".to_string(),
        });
    }

    if archive_months.is_empty() {
        return Err(LinkFetchError::InvalidResponse {
            site: "Chess.com",
            detail: "callback metadata did not include a game date".to_string(),
        });
    }

    Ok(ChessComCallbackInfo {
        players,
        archive_months,
        in_progress,
    })
}

fn collect_callback_players(out: &mut Vec<String>, players: &CallbackPlayers) {
    for candidate in [
        players.white.as_ref(),
        players.black.as_ref(),
        players.bottom.as_ref(),
        players.top.as_ref(),
    ] {
        push_player(out, candidate.and_then(|p| p.username.as_deref()));
    }
}

fn push_player(out: &mut Vec<String>, raw: Option<&str>) {
    let Some(name) = raw.map(str::trim) else {
        return;
    };
    if name.is_empty() || name == "?" || !is_safe_chesscom_username(name) {
        return;
    }
    let lower = name.to_ascii_lowercase();
    if !out.contains(&lower) {
        out.push(lower);
    }
}

fn is_safe_chesscom_username(name: &str) -> bool {
    name.bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn push_unique_month(out: &mut Vec<(u16, u8)>, ym: (u16, u8)) {
    if !out.contains(&ym) {
        out.push(ym);
    }
}

fn parse_pgn_date_month(date: &str) -> Option<(u16, u8)> {
    let mut parts = date.trim().split(['.', '-']);
    let year: u16 = parts.next()?.parse().ok()?;
    let month: u8 = parts.next()?.parse().ok()?;
    if (1970..=2200).contains(&year) && (1..=12).contains(&month) {
        Some((year, month))
    } else {
        None
    }
}

fn parse_unix_timestamp(value: &serde_json::Value) -> Option<i64> {
    match value {
        serde_json::Value::Number(n) => n.as_i64(),
        serde_json::Value::String(s) => s.trim().parse::<i64>().ok(),
        _ => None,
    }
    .filter(|&ts| ts > 0)
}

/// Convert positive UTC Unix seconds into `(year, month)` via Howard Hinnant's civil-from-days algorithm.
fn unix_seconds_to_year_month(timestamp: i64) -> Option<(u16, u8)> {
    if timestamp < 0 {
        return None;
    }
    let z = timestamp.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(month <= 2);
    let year_u16 = u16::try_from(year).ok()?;
    let month_u8 = u8::try_from(month).ok()?;
    Some((year_u16, month_u8))
}

#[derive(Debug, Deserialize)]
struct MonthlyArchivePayload {
    #[serde(default)]
    games: Vec<ArchiveGameEntry>,
}

#[derive(Debug, Deserialize)]
struct ArchiveGameEntry {
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    pgn: Option<String>,
}

/// Search a Chess.com PubAPI monthly archive JSON payload for the game matching `kind` and
/// numeric `id` against both each entry's `url` field and its PGN `[Link "..."]` tag.
pub fn find_chesscom_game_pgn_in_archive(
    json: &str,
    kind: ChessComGameKind,
    id: &str,
) -> Result<Option<String>, LinkFetchError> {
    let archive: MonthlyArchivePayload =
        serde_json::from_str(json).map_err(|err| LinkFetchError::InvalidResponse {
            site: "Chess.com",
            detail: format!("invalid archive JSON: {err}"),
        })?;

    for entry in archive.games {
        let url_matched = entry
            .url
            .as_deref()
            .is_some_and(|url| url_matches_chesscom_game(url, kind, id));
        let pgn_link_matched = entry
            .pgn
            .as_deref()
            .and_then(extract_pgn_link_tag)
            .is_some_and(|link| url_matches_chesscom_game(&link, kind, id));

        if url_matched || pgn_link_matched {
            let pgn = entry
                .pgn
                .filter(|text| !text.trim().is_empty())
                .ok_or_else(|| LinkFetchError::InvalidResponse {
                    site: "Chess.com",
                    detail: format!("matched game {id} has no PGN in the archive"),
                })?;
            return Ok(Some(pgn));
        }
    }

    Ok(None)
}

fn url_matches_chesscom_game(raw_url: &str, kind: ChessComGameKind, target_id: &str) -> bool {
    matches!(
        parse_chess_url(raw_url),
        Ok(ChessLink::ChessComGame {
            kind: found_kind,
            id: found_id,
        }) if found_kind == kind && found_id == target_id
    )
}

/// Extract the value of a PGN `[Link "..."]` header tag from raw PGN text.
fn extract_pgn_link_tag(pgn: &str) -> Option<String> {
    let mut saw_header = false;
    for raw_line in pgn.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            if saw_header {
                break;
            }
            continue;
        }
        let Some(inner) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) else {
            break;
        };
        saw_header = true;

        let inner = inner.trim();
        let Some(first_quote) = inner.find('"') else {
            continue;
        };
        let tag_name = inner[..first_quote].trim();
        if !tag_name.eq_ignore_ascii_case("Link") {
            continue;
        }
        return parse_pgn_quoted_value(&inner[first_quote + 1..]);
    }
    None
}

fn parse_pgn_quoted_value(after_open_quote: &str) -> Option<String> {
    let mut out = String::new();
    let mut escaped = false;
    for ch in after_open_quote.chars() {
        if escaped {
            out.push(ch);
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == '"' {
            return Some(out);
        } else {
            out.push(ch);
        }
    }
    None
}

#[derive(Clone)]
struct HttpResponse {
    status: u16,
    body: String,
}

trait HttpTransport {
    fn get(
        &self,
        url: &str,
        accept: &str,
        site: &'static str,
    ) -> Result<HttpResponse, LinkFetchError>;
}

struct UreqTransport {
    agent: Agent,
}

impl UreqTransport {
    fn new() -> Self {
        let config = Agent::config_builder()
            .https_only(true)
            .http_status_as_error(false)
            .user_agent(LINK_IMPORT_USER_AGENT)
            .timeout_connect(Some(HTTP_CONNECT_TIMEOUT))
            .timeout_global(Some(HTTP_REQUEST_TIMEOUT))
            .tls_config(tls_config())
            .build();
        Self {
            agent: Agent::new_with_config(config),
        }
    }
}

/// HTTPS settings with `ring` for the cryptography. `ureq` is built without a provider
/// of its own, so a request without this one would panic.
#[expect(
    deprecated,
    reason = "`ring` has no post-quantum key exchange, which public games do not need; \
              the alternative `aws-lc-rs` adds 2 MB"
)]
fn tls_config() -> TlsConfig {
    TlsConfig::builder()
        .unversioned_rustls_crypto_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .build()
}

impl HttpTransport for UreqTransport {
    fn get(
        &self,
        url: &str,
        accept: &str,
        site: &'static str,
    ) -> Result<HttpResponse, LinkFetchError> {
        let response = self
            .agent
            .get(url)
            .header("Accept", accept)
            .call()
            .map_err(|err| map_ureq_error(err, site))?;

        let status = response.status().as_u16();
        let body = response
            .into_body()
            .with_config()
            .limit(MAX_RESPONSE_BYTES)
            .read_to_string()
            .map_err(|err| map_ureq_error(err, site))?;

        Ok(HttpResponse { status, body })
    }
}

fn map_ureq_error(err: ureq::Error, site: &'static str) -> LinkFetchError {
    match err {
        ureq::Error::Timeout(_) => LinkFetchError::Timeout { site },
        ureq::Error::HostNotFound => LinkFetchError::Network {
            site,
            detail: "could not resolve hostname".to_string(),
        },
        ureq::Error::ConnectionFailed => LinkFetchError::Network {
            site,
            detail: "connection failed".to_string(),
        },
        ureq::Error::Tls(_) => LinkFetchError::Network {
            site,
            detail: "TLS/HTTPS handshake failed".to_string(),
        },
        ureq::Error::TooManyRedirects => LinkFetchError::InvalidResponse {
            site,
            detail: "too many redirects".to_string(),
        },
        ureq::Error::BodyExceedsLimit(_) => LinkFetchError::InvalidResponse {
            site,
            detail: "response exceeded maximum size limit".to_string(),
        },
        ureq::Error::Io(io_err) => match io_err.kind() {
            std::io::ErrorKind::TimedOut => LinkFetchError::Timeout { site },
            std::io::ErrorKind::ConnectionRefused => LinkFetchError::Network {
                site,
                detail: "connection refused".to_string(),
            },
            std::io::ErrorKind::ConnectionReset
            | std::io::ErrorKind::ConnectionAborted
            | std::io::ErrorKind::UnexpectedEof => LinkFetchError::Network {
                site,
                detail: "connection closed unexpectedly".to_string(),
            },
            _ => LinkFetchError::Network {
                site,
                detail: io_err.to_string(),
            },
        },
        other => LinkFetchError::Network {
            site,
            detail: other.to_string(),
        },
    }
}

fn fetch_chess_link_with<T, F>(
    transport: &T,
    link: &ChessLink,
    mut on_progress: F,
) -> Result<FetchedLink, LinkFetchError>
where
    T: HttpTransport,
    F: FnMut(String),
{
    match link {
        ChessLink::LichessGame { id } => {
            on_progress(format!("Fetching Lichess game {id}..."));
            let url = lichess_game_export_url(id);
            let resp = transport.get(&url, ACCEPT_PGN, "Lichess")?;
            check_lichess_status(
                resp.status,
                || format!("Lichess game {id} was not found (it may be private or deleted)"),
                || format!("Lichess refused access to game {id}"),
            )?;

            let ParsedGames { games, skipped } = parse_fetched_pgn("Lichess", &resp.body)?;
            Ok(FetchedLink {
                link: link.clone(),
                games,
                skipped,
                initial_game_index: 0,
            })
        }
        ChessLink::LichessStudy {
            study_id,
            chapter_id,
        } => {
            on_progress(format!("Fetching Lichess study {study_id}..."));
            let url = lichess_study_export_url(study_id);
            let resp = transport.get(&url, ACCEPT_PGN, "Lichess")?;
            check_lichess_status(
                resp.status,
                || format!("Lichess study {study_id} was not found or is private"),
                || format!("Lichess study {study_id} is private or requires login"),
            )?;

            let ParsedGames { games, skipped } = parse_fetched_pgn("Lichess", &resp.body)?;
            let initial_game_index = chapter_id
                .as_deref()
                .and_then(|target| find_study_chapter_index(&games, target))
                .unwrap_or(0);

            Ok(FetchedLink {
                link: link.clone(),
                games,
                skipped,
                initial_game_index,
            })
        }
        ChessLink::ChessComGame { kind, id } => {
            on_progress(format!("Looking up Chess.com {kind} game {id}..."));
            let callback_url = chesscom_callback_url(*kind, id);
            let callback_resp = transport.get(&callback_url, ACCEPT_JSON, "Chess.com")?;
            match callback_resp.status {
                200..=299 => {}
                404 => {
                    return Err(LinkFetchError::NotFound {
                        message: format!("Chess.com {kind} game {id} was not found"),
                    });
                }
                401 | 403 => {
                    return Err(LinkFetchError::AccessDenied {
                        message: "Chess.com blocked the game metadata request (HTTP 403)"
                            .to_string(),
                    });
                }
                429 => return Err(LinkFetchError::RateLimited { site: "Chess.com" }),
                status => {
                    return Err(LinkFetchError::HttpStatus {
                        site: "Chess.com",
                        status,
                    });
                }
            }

            let info = parse_chesscom_callback_json(&callback_resp.body)?;
            let mut last_error: Option<LinkFetchError> = None;

            for player in &info.players {
                for &(year, month) in &info.archive_months {
                    on_progress(format!(
                        "Fetching Chess.com archive for {player} ({year:04}-{month:02})..."
                    ));
                    let archive_url = chesscom_archive_url(player, year, month);
                    let archive_resp = match transport.get(&archive_url, ACCEPT_JSON, "Chess.com") {
                        Ok(resp) => resp,
                        Err(err) => {
                            last_error = Some(err);
                            continue;
                        }
                    };

                    match archive_resp.status {
                        200..=299 => {
                            if let Some(pgn) =
                                find_chesscom_game_pgn_in_archive(&archive_resp.body, *kind, id)?
                            {
                                let ParsedGames { games, skipped } =
                                    parse_fetched_pgn("Chess.com", &pgn)?;
                                return Ok(FetchedLink {
                                    link: link.clone(),
                                    games,
                                    skipped,
                                    initial_game_index: 0,
                                });
                            }
                        }
                        404 => {
                            // Player has no archive for this month; try next candidate.
                        }
                        401 | 403 => {
                            return Err(LinkFetchError::AccessDenied {
                                message: "Chess.com PubAPI returned HTTP 403 Forbidden".to_string(),
                            });
                        }
                        429 => return Err(LinkFetchError::RateLimited { site: "Chess.com" }),
                        status => {
                            last_error = Some(LinkFetchError::HttpStatus {
                                site: "Chess.com",
                                status,
                            });
                        }
                    }
                }
            }

            if let Some(err) = last_error {
                return Err(err);
            }

            Err(LinkFetchError::GameNotInArchive {
                id: id.clone(),
                in_progress: info.in_progress,
            })
        }
    }
}

fn check_lichess_status(
    status: u16,
    not_found: impl FnOnce() -> String,
    access_denied: impl FnOnce() -> String,
) -> Result<(), LinkFetchError> {
    match status {
        200..=299 => Ok(()),
        404 => Err(LinkFetchError::NotFound {
            message: not_found(),
        }),
        401 | 403 => Err(LinkFetchError::AccessDenied {
            message: access_denied(),
        }),
        429 => Err(LinkFetchError::RateLimited { site: "Lichess" }),
        status => Err(LinkFetchError::HttpStatus {
            site: "Lichess",
            status,
        }),
    }
}

fn parse_fetched_pgn(site: &'static str, body: &str) -> Result<ParsedGames, LinkFetchError> {
    if body.trim().is_empty() {
        return Err(LinkFetchError::InvalidResponse {
            site,
            detail: "server returned an empty PGN".to_string(),
        });
    }

    parse_pgn_bytes(body.as_bytes()).map_err(|err| LinkFetchError::PgnParse {
        site,
        detail: err.to_string(),
    })
}

fn find_study_chapter_index(games: &[GameTree], target_chapter_id: &str) -> Option<usize> {
    games.iter().position(|game| {
        game.header("Site")
            .and_then(|site| parse_chess_url(site).ok())
            .is_some_and(|parsed| {
                matches!(
                    parsed,
                    ChessLink::LichessStudy {
                        chapter_id: Some(found),
                        ..
                    } if found == target_chapter_id
                )
            })
    })
}

/// Event emitted from [`LinkImportWorker`] back to the UI thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkImportEvent {
    /// Intermediate status message while a fetch is in progress.
    Progress { request_id: u64, message: String },
    /// Link was fetched and parsed into one or more games.
    Loaded {
        request_id: u64,
        result: FetchedLink,
    },
    /// Link import failed with a user-facing diagnostic message.
    Failed {
        request_id: u64,
        link: ChessLink,
        error: String,
        /// The site did not answer or refuses more requests, so other links would fail as well.
        site_unavailable: bool,
    },
}

struct WorkerRequest {
    request_id: u64,
    link: ChessLink,
}

type FetchFn = Box<
    dyn FnMut(&ChessLink, &mut dyn FnMut(String)) -> Result<FetchedLink, LinkFetchError>
        + Send
        + 'static,
>;

/// Lazily spawned background worker thread for blocking HTTP link imports.
pub struct LinkImportWorker {
    tx: Option<Sender<WorkerRequest>>,
    rx: Option<Receiver<LinkImportEvent>>,
    pending_events: VecDeque<LinkImportEvent>,
    next_request_id: u64,
    active_request_id: Option<u64>,
    custom_fetcher: Option<FetchFn>,
}

impl Default for LinkImportWorker {
    fn default() -> Self {
        Self::new()
    }
}

impl LinkImportWorker {
    /// Create a new worker handle without spawning a thread until the first import request.
    pub fn new() -> Self {
        Self {
            tx: None,
            rx: None,
            pending_events: VecDeque::new(),
            next_request_id: 1,
            active_request_id: None,
            custom_fetcher: None,
        }
    }

    #[cfg(test)]
    fn with_fetcher(fetcher: FetchFn) -> Self {
        Self {
            custom_fetcher: Some(fetcher),
            ..Self::new()
        }
    }

    /// Queue a non-blocking link import on the background thread and return its `request_id`.
    pub fn submit(&mut self, link: ChessLink) -> u64 {
        let request_id = self.next_request_id;
        self.next_request_id = self.next_request_id.wrapping_add(1).max(1);

        if self.tx.is_none()
            && let Err(err) = self.spawn_worker()
        {
            self.pending_events.push_back(LinkImportEvent::Failed {
                request_id,
                link,
                error: format!(
                    "Failed to start link import worker ({err}) — paste the PGN instead"
                ),
                site_unavailable: true,
            });
            return request_id;
        }

        if let Some(tx) = &self.tx {
            self.active_request_id = Some(request_id);
            if tx
                .send(WorkerRequest {
                    request_id,
                    link: link.clone(),
                })
                .is_err()
            {
                self.active_request_id = None;
                self.tx = None;
                self.rx = None;
                self.pending_events.push_back(LinkImportEvent::Failed {
                    request_id,
                    link,
                    error: "Link import worker thread stopped unexpectedly — paste the PGN instead"
                        .to_string(),
                    site_unavailable: true,
                });
            }
        }

        request_id
    }

    /// Drain all queued [`LinkImportEvent`]s without blocking the UI thread.
    pub fn drain_events(&mut self) -> Vec<LinkImportEvent> {
        let mut events: Vec<LinkImportEvent> = self.pending_events.drain(..).collect();

        let mut disconnected = false;
        if let Some(rx) = &self.rx {
            loop {
                match rx.try_recv() {
                    Ok(event) => {
                        match &event {
                            LinkImportEvent::Loaded { request_id, .. }
                            | LinkImportEvent::Failed { request_id, .. }
                                if self.active_request_id == Some(*request_id) =>
                            {
                                self.active_request_id = None;
                            }
                            _ => {}
                        }
                        events.push(event);
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
        }

        if disconnected {
            self.active_request_id = None;
            self.tx = None;
            self.rx = None;
        }

        events
    }

    fn spawn_worker(&mut self) -> std::io::Result<()> {
        let (req_tx, req_rx) = mpsc::channel::<WorkerRequest>();
        let (ev_tx, ev_rx) = mpsc::channel::<LinkImportEvent>();

        let mut fetcher: FetchFn = self.custom_fetcher.take().unwrap_or_else(|| {
            let transport = UreqTransport::new();
            Box::new(move |link, on_progress| fetch_chess_link_with(&transport, link, on_progress))
        });

        thread::Builder::new()
            .name("luft-link-import".to_string())
            .spawn(move || {
                while let Ok(request) = req_rx.recv() {
                    let request_id = request.request_id;
                    let mut emit_progress = |message: String| {
                        let _ = ev_tx.send(LinkImportEvent::Progress {
                            request_id,
                            message,
                        });
                    };

                    let outcome = fetcher(&request.link, &mut emit_progress);
                    let final_event = match outcome {
                        Ok(result) => LinkImportEvent::Loaded { request_id, result },
                        Err(err) => {
                            LinkFetchError::into_failed_event(err, request_id, request.link)
                        }
                    };

                    if ev_tx.send(final_event).is_err() {
                        break;
                    }
                }
            })?;

        self.tx = Some(req_tx);
        self.rx = Some(ev_rx);
        Ok(())
    }
}

impl LinkFetchError {
    fn into_failed_event(self, request_id: u64, link: ChessLink) -> LinkImportEvent {
        LinkImportEvent::Failed {
            request_id,
            link,
            error: self.to_string(),
            site_unavailable: match self {
                Self::Timeout { .. } | Self::Network { .. } | Self::RateLimited { .. } => true,
                Self::HttpStatus { status, .. } => status >= 500,
                _ => false,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::path::Path;
    use std::time::Instant;

    use super::*;

    fn read_fixture(name: &str) -> String {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures")
            .join(name);
        std::fs::read_to_string(&path)
            .unwrap_or_else(|err| panic!("failed to read fixture `{name}`: {err}"))
    }

    struct MockTransport {
        responses: HashMap<String, Result<HttpResponse, LinkFetchError>>,
        recorded: RefCell<Vec<(String, String)>>,
    }

    impl MockTransport {
        fn new() -> Self {
            Self {
                responses: HashMap::new(),
                recorded: RefCell::new(Vec::new()),
            }
        }

        fn insert_ok(&mut self, url: impl Into<String>, status: u16, body: impl Into<String>) {
            self.responses.insert(
                url.into(),
                Ok(HttpResponse {
                    status,
                    body: body.into(),
                }),
            );
        }

        fn insert_err(&mut self, url: impl Into<String>, err: LinkFetchError) {
            self.responses.insert(url.into(), Err(err));
        }

        fn recorded_requests(&self) -> Vec<(String, String)> {
            self.recorded.borrow().clone()
        }
    }

    impl HttpTransport for MockTransport {
        fn get(
            &self,
            url: &str,
            accept: &str,
            site: &'static str,
        ) -> Result<HttpResponse, LinkFetchError> {
            self.recorded
                .borrow_mut()
                .push((url.to_string(), accept.to_string()));
            self.responses.get(url).cloned().unwrap_or_else(|| {
                Err(LinkFetchError::Network {
                    site,
                    detail: format!("unexpected mock request to {url}"),
                })
            })
        }
    }

    #[test]
    fn user_agent_includes_app_version_and_repository_contact() {
        assert!(LINK_IMPORT_USER_AGENT.starts_with("Luft/"));
        assert!(LINK_IMPORT_USER_AGENT.contains("github.com/"));
    }

    #[test]
    fn unix_timestamp_to_year_month_handles_epoch_leap_days_and_year_boundaries() {
        assert_eq!(unix_seconds_to_year_month(0), Some((1970, 1)));
        assert_eq!(unix_seconds_to_year_month(1_675_239_776), Some((2023, 2)));
        assert_eq!(unix_seconds_to_year_month(1_704_067_199), Some((2023, 12)));
        assert_eq!(unix_seconds_to_year_month(1_704_067_200), Some((2024, 1)));
        assert_eq!(unix_seconds_to_year_month(1_709_251_199), Some((2024, 2)));
        assert_eq!(unix_seconds_to_year_month(1_709_251_200), Some((2024, 3)));
        assert_eq!(unix_seconds_to_year_month(1_797_365_384), Some((2026, 12)));
        assert_eq!(unix_seconds_to_year_month(-1), None);
    }

    #[test]
    fn parses_chesscom_live_and_daily_callback_json_fixtures() {
        let live_json = read_fixture("chesscom_callback_live.json");
        let live_info = parse_chesscom_callback_json(&live_json).expect("live callback parses");
        assert_eq!(
            live_info.players,
            vec!["rapid_player1".to_string(), "elephant_trapper".to_string()]
        );
        assert_eq!(live_info.archive_months, vec![(2026, 12)]);
        assert!(!live_info.in_progress);

        let daily_json = read_fixture("chesscom_callback_daily.json");
        let daily_info = parse_chesscom_callback_json(&daily_json).expect("daily callback parses");
        assert_eq!(
            daily_info.players,
            vec!["daily_white".to_string(), "daily_black".to_string()]
        );
        // EndDate (Dec 2026) is prioritized ahead of start Date (Nov 2026).
        assert_eq!(daily_info.archive_months, vec![(2026, 12), (2026, 11)]);
        assert!(!daily_info.in_progress);
    }

    #[test]
    fn matches_chesscom_archive_fixture_by_url_and_pgn_link_tag_without_prefix_collisions() {
        let archive_json = read_fixture("chesscom_archive_month.json");

        // Exact live match (must NOT match the earlier 1234567890129 prefix-collision entry).
        let live_pgn = find_chesscom_game_pgn_in_archive(
            &archive_json,
            ChessComGameKind::Live,
            "123456789012",
        )
        .expect("archive JSON parses")
        .expect("live game must be found");
        assert!(live_pgn.contains("elephant_trapper"));
        assert!(!live_pgn.contains("prefix_collision"));

        // Daily match where archive `url` has a different ID (555000111) but PGN `[Link]` tag
        // carries the requested ID (987654321).
        let daily_pgn =
            find_chesscom_game_pgn_in_archive(&archive_json, ChessComGameKind::Daily, "987654321")
                .expect("archive JSON parses")
                .expect("daily game must be found via PGN Link tag");
        assert!(daily_pgn.contains("daily_white"));

        // Wrong kind (daily vs live) with the same ID must not match.
        let wrong_kind = find_chesscom_game_pgn_in_archive(
            &archive_json,
            ChessComGameKind::Daily,
            "123456789012",
        )
        .expect("archive JSON parses");
        assert!(wrong_kind.is_none());

        // Missing ID returns Ok(None).
        let missing =
            find_chesscom_game_pgn_in_archive(&archive_json, ChessComGameKind::Live, "999999999")
                .expect("archive JSON parses");
        assert!(missing.is_none());
    }

    #[test]
    fn fetches_lichess_game_and_full_study_with_chapter_selection_offline() {
        let game_pgn = read_fixture("lichess_game.pgn");
        let study_pgn = read_fixture("lichess_study.pgn");

        let mut transport = MockTransport::new();
        transport.insert_ok(
            "https://lichess.org/game/export/AbCdEfGh?clocks=true&evals=true",
            200,
            game_pgn,
        );
        transport.insert_ok("https://lichess.org/api/study/XyZ98765.pgn", 200, study_pgn);

        let game_link = parse_chess_url("https://lichess.org/AbCdEfGh1234").expect("valid link");
        let mut progress = Vec::new();
        let fetched_game = fetch_chess_link_with(&transport, &game_link, |msg| progress.push(msg))
            .expect("lichess game fetch succeeds");
        assert_eq!(fetched_game.games.len(), 1);
        assert_eq!(fetched_game.initial_game_index, 0);
        assert!(!fetched_game.games[0].main_line().is_empty());
        assert_eq!(progress, vec!["Fetching Lichess game AbCdEfGh..."]);

        // Study link with chapter 2 still fetches the whole study PGN and selects index 1.
        let study_link =
            parse_chess_url("https://lichess.org/study/XyZ98765/ChApTeR2").expect("valid study");
        let fetched_study = fetch_chess_link_with(&transport, &study_link, |_| {})
            .expect("lichess study fetch succeeds");
        assert_eq!(fetched_study.games.len(), 2);
        assert_eq!(fetched_study.initial_game_index, 1);

        // An unreadable chapter is skipped, and the linked one behind it is still found.
        let variant_study = "[Variant \"Horde\"]\n\n1. e4 *\n\n\
            [Site \"https://lichess.org/study/Mixed123/ChApTeR2\"]\n\n1. d4 *\n\n\
            [Site \"https://lichess.org/study/Mixed123/ChApTeR3\"]\n\n1. c4 *\n";
        let mut variant_transport = MockTransport::new();
        variant_transport.insert_ok(
            "https://lichess.org/api/study/Mixed123.pgn",
            200,
            variant_study.to_owned(),
        );
        let variant_link =
            parse_chess_url("https://lichess.org/study/Mixed123/ChApTeR3").expect("valid study");
        let fetched = fetch_chess_link_with(&variant_transport, &variant_link, |_| {})
            .expect("readable chapters are imported");
        assert_eq!((fetched.games.len(), fetched.initial_game_index), (2, 1));
        assert_eq!(fetched.skipped.map(|skipped| skipped.count), Some(1));

        let requests = transport.recorded_requests();
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[0].1, ACCEPT_PGN);
        assert_eq!(requests[1].0, "https://lichess.org/api/study/XyZ98765.pgn");
    }

    #[test]
    fn fetches_chesscom_live_and_daily_games_via_callback_and_archive_fallback() {
        let live_callback = read_fixture("chesscom_callback_live.json");
        let daily_callback = read_fixture("chesscom_callback_daily.json");
        let archive_json = read_fixture("chesscom_archive_month.json");

        let mut transport = MockTransport::new();
        transport.insert_ok(
            "https://www.chess.com/callback/live/game/123456789012",
            200,
            live_callback,
        );
        transport.insert_ok(
            "https://api.chess.com/pub/player/rapid_player1/games/2026/12",
            200,
            archive_json.clone(),
        );

        // Daily game: first player's Dec archive 404s and Nov archive is empty; second player's
        // Dec archive has the match via PGN `[Link]` tag.
        transport.insert_ok(
            "https://www.chess.com/callback/daily/game/987654321",
            200,
            daily_callback,
        );
        transport.insert_ok(
            "https://api.chess.com/pub/player/daily_white/games/2026/12",
            404,
            "{}",
        );
        transport.insert_ok(
            "https://api.chess.com/pub/player/daily_white/games/2026/11",
            200,
            r#"{"games":[]}"#,
        );
        transport.insert_ok(
            "https://api.chess.com/pub/player/daily_black/games/2026/12",
            200,
            archive_json,
        );

        let live_link =
            parse_chess_url("https://www.chess.com/analysis/game/live/123456789012?tab=review")
                .expect("valid live analysis link");
        let mut live_progress = Vec::new();
        let fetched_live =
            fetch_chess_link_with(&transport, &live_link, |msg| live_progress.push(msg))
                .expect("chess.com live fetch succeeds");
        assert_eq!(fetched_live.games.len(), 1);
        assert_eq!(
            fetched_live.games[0].header("Black"),
            Some("elephant_trapper")
        );
        assert_eq!(live_progress.len(), 2);

        let daily_link =
            parse_chess_url("https://www.chess.com/game/daily/987654321").expect("valid daily");
        let fetched_daily = fetch_chess_link_with(&transport, &daily_link, |_| {})
            .expect("chess.com daily fetch succeeds via opponent archive + Link tag");
        assert_eq!(fetched_daily.games.len(), 1);
        assert_eq!(fetched_daily.games[0].header("White"), Some("daily_white"));
    }

    #[test]
    fn maps_http_statuses_timeouts_and_unfinished_games_to_helpful_errors() {
        let mut transport = MockTransport::new();
        transport.insert_ok(
            "https://lichess.org/game/export/Missing1?clocks=true&evals=true",
            404,
            "Not found",
        );
        transport.insert_ok("https://lichess.org/api/study/Private1.pgn", 403, "");
        transport.insert_ok(
            "https://lichess.org/game/export/RateLim1?clocks=true&evals=true",
            429,
            "",
        );
        transport.insert_err(
            "https://lichess.org/game/export/TimeOut1?clocks=true&evals=true",
            LinkFetchError::Timeout { site: "Lichess" },
        );
        transport.insert_ok(
            "https://www.chess.com/callback/live/game/777777",
            200,
            r#"{"game":{"isFinished":false,"pgnHeaders":{"White":"alice","Black":"bob","Date":"2026.12.15","Result":"*"}}}"#,
        );
        transport.insert_ok(
            "https://api.chess.com/pub/player/alice/games/2026/12",
            200,
            r#"{"games":[]}"#,
        );
        transport.insert_ok(
            "https://api.chess.com/pub/player/bob/games/2026/12",
            200,
            r#"{"games":[]}"#,
        );

        let err_404 = fetch_chess_link_with(
            &transport,
            &ChessLink::LichessGame {
                id: "Missing1".to_string(),
            },
            |_| {},
        )
        .expect_err("404 must fail");
        assert!(matches!(err_404, LinkFetchError::NotFound { .. }));
        assert!(err_404.to_string().contains("paste the PGN instead"));

        let err_403 = fetch_chess_link_with(
            &transport,
            &ChessLink::LichessStudy {
                study_id: "Private1".to_string(),
                chapter_id: None,
            },
            |_| {},
        )
        .expect_err("403 must fail");
        assert!(matches!(err_403, LinkFetchError::AccessDenied { .. }));

        let err_429 = fetch_chess_link_with(
            &transport,
            &ChessLink::LichessGame {
                id: "RateLim1".to_string(),
            },
            |_| {},
        )
        .expect_err("429 must fail");
        assert_eq!(err_429, LinkFetchError::RateLimited { site: "Lichess" });

        let err_timeout = fetch_chess_link_with(
            &transport,
            &ChessLink::LichessGame {
                id: "TimeOut1".to_string(),
            },
            |_| {},
        )
        .expect_err("timeout must fail");
        assert_eq!(err_timeout, LinkFetchError::Timeout { site: "Lichess" });

        let err_unfinished = fetch_chess_link_with(
            &transport,
            &ChessLink::ChessComGame {
                kind: ChessComGameKind::Live,
                id: "777777".to_string(),
            },
            |_| {},
        )
        .expect_err("unfinished game must fail");
        assert_eq!(
            err_unfinished,
            LinkFetchError::GameNotInArchive {
                id: "777777".to_string(),
                in_progress: true,
            }
        );
        assert!(err_unfinished.to_string().contains("in progress"));
    }

    #[test]
    fn worker_runs_imports_off_ui_thread_and_streams_progress_and_results() {
        let game_pgn = read_fixture("lichess_game.pgn");
        let mut worker = LinkImportWorker::with_fetcher(Box::new(move |link, on_progress| {
            on_progress(format!("Fetching {link}..."));
            match link {
                ChessLink::LichessGame { id } if id == "AbCdEfGh" => Ok(FetchedLink {
                    link: link.clone(),
                    games: luft_core::parse_pgn_games(&game_pgn).expect("fixture parses"),
                    skipped: None,
                    initial_game_index: 0,
                }),
                _ => Err(LinkFetchError::NotFound {
                    message: "mock not found".to_string(),
                }),
            }
        }));

        assert!(worker.active_request_id.is_none());
        let req1 = worker.submit(ChessLink::LichessGame {
            id: "AbCdEfGh".to_string(),
        });
        assert!(worker.active_request_id.is_some());
        assert_eq!(worker.active_request_id, Some(req1));

        let deadline = Instant::now() + Duration::from_secs(3);
        let mut events = Vec::new();
        while Instant::now() < deadline && worker.active_request_id.is_some() {
            events.extend(worker.drain_events());
            if worker.active_request_id.is_some() {
                thread::sleep(Duration::from_millis(10));
            }
        }
        events.extend(worker.drain_events());

        assert!(worker.active_request_id.is_none());
        assert_eq!(events.len(), 2);
        assert_eq!(
            events[0],
            LinkImportEvent::Progress {
                request_id: req1,
                message: "Fetching Lichess game AbCdEfGh...".to_string(),
            }
        );
        assert!(matches!(
            &events[1],
            LinkImportEvent::Loaded { request_id, result }
                if *request_id == req1 && result.games.len() == 1
        ));

        // Second request exercises the error path on the same worker thread.
        let req2 = worker.submit(ChessLink::LichessGame {
            id: "Nope1234".to_string(),
        });
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut err_events = Vec::new();
        while Instant::now() < deadline && worker.active_request_id.is_some() {
            err_events.extend(worker.drain_events());
            if worker.active_request_id.is_some() {
                thread::sleep(Duration::from_millis(10));
            }
        }
        err_events.extend(worker.drain_events());
        assert!(matches!(
            err_events.last(),
            Some(LinkImportEvent::Failed { request_id, error, .. })
                if *request_id == req2 && error.contains("paste the PGN instead")
        ));
    }

    #[test]
    fn a_failure_tells_whether_other_links_are_worth_a_try() {
        let site = "Lichess";
        let message = String::new;
        for (error, unavailable) in [
            (LinkFetchError::Timeout { site }, true),
            (LinkFetchError::RateLimited { site }, true),
            (LinkFetchError::HttpStatus { site, status: 503 }, true),
            (LinkFetchError::HttpStatus { site, status: 418 }, false),
            (LinkFetchError::NotFound { message: message() }, false),
        ] {
            let id = "AbCdEfGh".to_string();
            let event = error.into_failed_event(1, ChessLink::LichessGame { id });
            assert!(matches!(
                event,
                LinkImportEvent::Failed { site_unavailable, .. } if site_unavailable == unavailable
            ));
        }
    }

    #[test]
    fn formats_server_unavailable_and_transport_errors_clearly() {
        let msg_503 = LinkFetchError::HttpStatus {
            site: "Lichess",
            status: 503,
        }
        .to_string();
        assert!(
            msg_503.contains("temporarily unavailable (HTTP 503)"),
            "{msg_503}"
        );
        assert!(msg_503.contains("paste the PGN instead"), "{msg_503}");

        let conn_err = map_ureq_error(ureq::Error::ConnectionFailed, "Chess.com");
        assert!(
            conn_err.to_string().contains("connection failed"),
            "{conn_err}"
        );

        let timeout_io = map_ureq_error(
            ureq::Error::Io(std::io::Error::from(std::io::ErrorKind::TimedOut)),
            "Lichess",
        );
        assert_eq!(timeout_io, LinkFetchError::Timeout { site: "Lichess" });
    }

    #[test]
    fn https_requests_start_a_tls_handshake() {
        use std::io::Read;

        // Without a crypto provider, `ureq` panics here instead of saying hello.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind local port");
        let url = format!("https://{}/", listener.local_addr().expect("local address"));
        let (sender, first_byte) = mpsc::channel();
        thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept connection");
            let mut byte = [0_u8; 1];
            stream.read_exact(&mut byte).expect("read client hello");
            sender.send(byte[0]).expect("report first byte");
        });

        let result = UreqTransport::new().get(&url, ACCEPT_JSON, "Lichess");

        const TLS_HANDSHAKE_RECORD: u8 = 0x16;
        assert_eq!(
            first_byte.recv_timeout(HTTP_CONNECT_TIMEOUT),
            Ok(TLS_HANDSHAKE_RECORD)
        );
        assert!(matches!(result, Err(LinkFetchError::Network { .. })));
    }

    #[test]
    #[ignore = "requires live network access to lichess.org"]
    fn live_smoke_fetches_public_lichess_game() {
        let link = parse_chess_url("https://lichess.org/q7ZvsdUF").expect("valid lichess link");
        let fetched = fetch_chess_link_with(&UreqTransport::new(), &link, |_| {})
            .expect("live Lichess game fetch must succeed");
        assert_eq!(fetched.games.len(), 1);
        assert!(!fetched.games[0].main_line().is_empty());
    }

    #[test]
    #[ignore = "requires live network access to chess.com"]
    fn live_smoke_fetches_public_chesscom_game() {
        let link = parse_chess_url("https://www.chess.com/game/live/68978881803")
            .expect("valid chess.com link");
        let fetched = fetch_chess_link_with(&UreqTransport::new(), &link, |_| {})
            .expect("live Chess.com game fetch must succeed");
        assert_eq!(fetched.games.len(), 1);
        assert!(!fetched.games[0].main_line().is_empty());
    }
}

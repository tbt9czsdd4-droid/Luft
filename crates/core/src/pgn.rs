//! PGN parsing and serialization for [`GameTree`], preserving headers, nested
//! variations, comments, NAGs, and `[%...]` comment commands (`[%clk]`,
//! `[%eval]`, `[%cal]`, `[%csl]`, plus unknown commands).

use std::io::{Cursor, Seek, SeekFrom};
use std::ops::{ControlFlow, Range};

use pgn_reader::{RawComment, RawTag, Reader, SanPlus, Skip, Visitor};
use shakmaty::{CastlingMode, Color, KnownOutcome, Outcome, Square};
use thiserror::Error;

use crate::annotations::{BoardDrawing, DrawingColor, Nag, NodeAnnotations};
use crate::error::CoreError;
use crate::fen::FenError;
use crate::pasted_pgn::{StoppedLine, WrittenMoves};
use crate::tree::{GameNode, GameTree, NodeId};

const SUPPORTED_TAG_LINE_BYTES: usize = 4096;
const SUPPORTED_COMMENT_BYTES: usize = 4096;
const PGN_LINE_WRAP_COLUMNS: usize = 80;
const STANDARD_START_FEN: &str = "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1";

/// Typed errors returned when parsing PGN input into [`GameTree`]s.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum PgnError {
    #[error("PGN input contains no games")]
    EmptyInput,

    #[error("game {game}: malformed PGN syntax: {message}")]
    Syntax { game: usize, message: String },

    #[error("game {game}: unsupported chess variant `{variant}`")]
    UnsupportedVariant { game: usize, variant: String },

    #[error("game {game}: invalid FEN header: {source}")]
    InvalidFenHeader {
        game: usize,
        #[source]
        source: FenError,
    },

    #[error("game {game}, ply {ply}: illegal move `{san}`")]
    IllegalMove { game: usize, ply: u32, san: String },

    #[error("game {game}: unmatched closing parenthesis `)` in variations")]
    UnmatchedVariationClose { game: usize },

    #[error("game {game}: unclosed variation `(` at end of game")]
    UnclosedVariation { game: usize },

    #[error("game {game}: variation cannot appear before any move")]
    VariationWithoutMove { game: usize },
}

/// The readable games of a PGN input that may also contain unreadable ones.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedGames {
    /// Readable games in input order; never empty.
    pub games: Vec<GameTree>,
    /// What had to be left out, or `None` when every game was readable.
    pub skipped: Option<SkippedGames>,
}

/// Games left out of [`ParsedGames`] because they could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedGames {
    /// Number of skipped games; at least 1.
    pub count: usize,
    /// Reason for the first skipped game, naming its 1-based position in the input.
    pub first_error: PgnError,
}

/// Parse the first game from a PGN string into a [`GameTree`].
///
/// For tests, like [`parse_pgn_games`]: the app reads files with [`parse_pgn_bytes`].
pub fn parse_pgn(input: &str) -> Result<GameTree, PgnError> {
    parse_pgn_games(input).map(|mut games| games.swap_remove(0))
}

/// Parse all games from a single- or multi-game PGN string, failing if any of them is unreadable.
///
/// Use [`parse_pgn_bytes`] to keep the readable games of a damaged PGN.
pub fn parse_pgn_games(input: &str) -> Result<Vec<GameTree>, PgnError> {
    let parsed = parse_pgn_bytes(input.as_bytes())?;
    match parsed.skipped {
        Some(skipped) => Err(skipped.first_error),
        None => Ok(parsed.games),
    }
}

/// Parse the readable games from raw PGN bytes (supporting UTF-8 and ISO-8859-1 fallback).
///
/// Unreadable games are skipped and reported in [`ParsedGames::skipped`]. If no game is readable,
/// the error of the first one is returned.
pub fn parse_pgn_bytes(input: &[u8]) -> Result<ParsedGames, PgnError> {
    let games = read_games(input)?.into_iter().map(|(_, game)| game);
    let (games, skipped) = keep_readable(games)?;
    Ok(ParsedGames {
        games: games.into_iter().map(|game| game.tree).collect(),
        skipped,
    })
}

/// A game as the reader left it.
#[derive(Debug)]
pub(crate) struct ReadGame {
    pub tree: GameTree,
    /// Number of moves read. Two variations with the same move count it twice.
    pub moves: usize,
    /// Lines that end early; only for moves read as they are written ([`WrittenMoves`]).
    pub stops: Vec<StoppedLine>,
}

/// A game, or why it cannot be read, with its place in the input.
type PlacedGame = (Range<usize>, Result<ReadGame, PgnError>);

/// Read every game of an input, the unreadable ones as errors.
pub(crate) fn read_games(input: &[u8]) -> Result<Vec<PlacedGame>, PgnError> {
    let mut reader = make_reader(input);
    let mut games = Vec::new();

    for game_index in 1usize.. {
        let to_error = |err: std::io::Error| reader_error(game_index, &err);
        if !reader.has_more().map_err(to_error)? {
            break;
        }
        let game_start = reader.stream_position().map_err(to_error)?;

        let (game, reader_gave_up) = match reader.read_game(&mut GameTreeVisitor::new(game_index)) {
            Ok(Some(game)) => (game, false),
            Ok(None) => break,
            Err(io_err) => (Err(to_error(io_err)), true),
        };
        if game.is_err() {
            // The reader normally continues after the skipped game. But an unclosed comment runs
            // on into the games behind it, up to their next `}` or the end of the input, and an
            // overlong header leaves the reader inside the game.
            let next_headers = next_game_headers(input, game_start);
            reader.has_more().map_err(to_error)?;
            if reader_gave_up || reader.stream_position().map_err(to_error)? > next_headers {
                reader
                    .seek(SeekFrom::Start(next_headers))
                    .map_err(to_error)?;
            }
        }
        let game_end = reader.stream_position().map_err(to_error)?;
        let offset = |at: u64| usize::try_from(at).map_or(input.len(), |at| at.min(input.len()));
        games.push((offset(game_start)..offset(game_end), game));
    }
    Ok(games)
}

/// Read the one game in `input`, with its moves as they are written.
pub(crate) fn read_written_game(
    input: &str,
    moves: WrittenMoves<'_>,
    game_index: usize,
) -> Result<ReadGame, PgnError> {
    let mut visitor = GameTreeVisitor {
        game_index,
        written: Some(moves),
    };
    match make_reader(input.as_bytes()).read_game(&mut visitor) {
        Ok(Some(game)) => game,
        Ok(None) => Err(PgnError::EmptyInput),
        Err(err) => Err(reader_error(game_index, &err)),
    }
}

/// Separate the readable games from the others; it is an error if there are none.
pub(crate) fn keep_readable(
    results: impl Iterator<Item = Result<ReadGame, PgnError>>,
) -> Result<(Vec<ReadGame>, Option<SkippedGames>), PgnError> {
    let mut games = Vec::new();
    let mut skipped: Option<SkippedGames> = None;
    for result in results {
        match (result, &mut skipped) {
            (Ok(game), _) => games.push(game),
            (Err(_), Some(skipped)) => skipped.count += 1,
            (Err(first_error), None) => {
                skipped = Some(SkippedGames {
                    count: 1,
                    first_error,
                });
            }
        }
    }

    if skipped.is_some() {
        // Without headers and moves this is the tail of a skipped game or plain text with a
        // stray `?`, not a game worth opening.
        games.retain(|game| !game.tree.headers().is_empty() || game.tree.main_line_len() > 1);
    }
    if games.is_empty() {
        return Err(skipped.map_or(PgnError::EmptyInput, |skipped| skipped.first_error));
    }
    Ok((games, skipped))
}

fn reader_error(game: usize, err: &std::io::Error) -> PgnError {
    PgnError::Syntax {
        game,
        message: err.to_string(),
    }
}

/// Offset of the first header line after the moves of the game that starts at `game_start`, or
/// the end of `input`.
fn next_game_headers(input: &[u8], game_start: u64) -> u64 {
    let mut offset =
        usize::try_from(game_start).map_or(input.len(), |start| start.min(input.len()));
    let mut in_moves = false;
    for line in input[offset..].split_inclusive(|&byte| byte == b'\n') {
        // Unlike `[Event "..."]`, a `[%clk ...]` at the start of a line belongs to a comment.
        let is_header = line.first() == Some(&b'[')
            && line.get(1).is_some_and(u8::is_ascii_alphabetic)
            && line.contains(&b'"');
        if is_header && in_moves {
            break;
        }
        in_moves |= !is_header && !line.trim_ascii().is_empty();
        offset += line.len();
    }
    offset as u64
}

fn make_reader(input: &[u8]) -> Reader<Cursor<&[u8]>> {
    Reader::build(Cursor::new(input))
        .set_supported_tag_line_length(SUPPORTED_TAG_LINE_BYTES)
        .set_supported_comment_length(SUPPORTED_COMMENT_BYTES)
        .finish()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VariantKind {
    Unspecified,
    Standard,
    Chess960,
}

#[derive(Debug, Clone, Copy)]
struct VariationFrame {
    /// Node to restore when `)` closes this variation.
    return_node: NodeId,
    /// True until the first move inside this variation is played.
    at_variation_start: bool,
}

struct MovetextState {
    tree: GameTree,
    current: NodeId,
    variation_stack: Vec<VariationFrame>,
    pending_pre_comments: Vec<String>,
    just_closed_variation: bool,
    partial_comment: Vec<u8>,
    saw_any_content: bool,
    moves: usize,
    stops: Vec<StoppedLine>,
    /// Number of open variations where a line stopped: everything up to its end is left out, and
    /// with 0 the rest of the game.
    stopped_in: Option<usize>,
}

impl MovetextState {
    fn flush_pending_pre_comments_to_current(&mut self) {
        if self.pending_pre_comments.is_empty() {
            return;
        }
        let pending = std::mem::take(&mut self.pending_pre_comments);
        if let Ok(ann) = self.tree.annotations_mut(self.current) {
            for raw in pending {
                apply_comment_to_annotations(ann, &raw);
            }
        }
    }

    fn is_expecting_pre_comment(&self) -> bool {
        self.just_closed_variation
            || self
                .variation_stack
                .last()
                .is_some_and(|frame| frame.at_variation_start)
    }
}

struct GameTreeVisitor<'a> {
    game_index: usize,
    /// If set, the reader only gives the places of the moves, and these are the moves.
    written: Option<WrittenMoves<'a>>,
}

impl GameTreeVisitor<'_> {
    const fn new(game_index: usize) -> Self {
        Self {
            game_index,
            written: None,
        }
    }
}

impl Visitor for GameTreeVisitor<'_> {
    type Tags = Vec<(String, String)>;
    type Movetext = MovetextState;
    type Output = Result<ReadGame, PgnError>;

    fn begin_tags(&mut self) -> ControlFlow<Self::Output, Self::Tags> {
        ControlFlow::Continue(Vec::new())
    }

    fn tag(
        &mut self,
        tags: &mut Self::Tags,
        name: &[u8],
        value: RawTag<'_>,
    ) -> ControlFlow<Self::Output> {
        let key = decode_pgn_text(name);
        let decoded_value = decode_pgn_text(value.decode().as_ref());
        tags.push((key, decoded_value));
        ControlFlow::Continue(())
    }

    fn begin_movetext(&mut self, tags: Self::Tags) -> ControlFlow<Self::Output, Self::Movetext> {
        let saw_any_content = !tags.is_empty();
        let mut tree = match build_initial_tree(&tags, self.game_index) {
            Ok(tree) => tree,
            Err(err) => return ControlFlow::Break(Err(err)),
        };

        for (key, value) in tags {
            tree.set_header(key, value);
        }

        let root = tree.root();
        ControlFlow::Continue(MovetextState {
            tree,
            current: root,
            variation_stack: Vec::new(),
            pending_pre_comments: Vec::new(),
            just_closed_variation: false,
            partial_comment: Vec::new(),
            saw_any_content,
            moves: 0,
            stops: Vec::new(),
            stopped_in: None,
        })
    }

    fn san(
        &mut self,
        movetext: &mut Self::Movetext,
        san_plus: SanPlus,
    ) -> ControlFlow<Self::Output> {
        movetext.saw_any_content = true;
        let written = self
            .written
            .as_mut()
            .and_then(WrittenMoves::next_with_letters);
        if movetext.stopped_in.is_some() {
            return ControlFlow::Continue(());
        }

        let Some(curr_node) = movetext.tree.node(movetext.current) else {
            return ControlFlow::Break(Err(PgnError::Syntax {
                game: self.game_index,
                message: "internal parser error: current node missing".to_string(),
            }));
        };
        let next_ply = curr_node.ply() + 1;
        let mv = match written {
            None => san_plus.san.to_move(curr_node.position().as_chess()).ok(),
            Some((written, letters)) => match written.play(curr_node.position(), letters) {
                Ok(mv) => Some(mv),
                Err(reason) => {
                    let open_variations = movetext.variation_stack.len();
                    movetext.stops.push(StoppedLine {
                        ply: next_ply,
                        move_number: curr_node.position().fullmoves(),
                        turn: curr_node.position().turn(),
                        text: written.text().to_owned(),
                        reason,
                        in_variation: open_variations > 0,
                    });
                    movetext.stopped_in = Some(open_variations);
                    return ControlFlow::Continue(());
                }
            },
        };
        let mv = match mv {
            Some(mv) => mv,
            None => {
                return ControlFlow::Break(Err(PgnError::IllegalMove {
                    game: self.game_index,
                    ply: next_ply,
                    san: san_plus.to_string(),
                }));
            }
        };

        let next_id = match movetext.tree.add_legal_move(movetext.current, mv) {
            Ok(id) => id,
            Err(_) => {
                return ControlFlow::Break(Err(PgnError::IllegalMove {
                    game: self.game_index,
                    ply: next_ply,
                    san: san_plus.to_string(),
                }));
            }
        };

        movetext.moves += 1;
        movetext.current = next_id;
        movetext.just_closed_variation = false;
        if let Some(frame) = movetext.variation_stack.last_mut() {
            frame.at_variation_start = false;
        }

        if !movetext.pending_pre_comments.is_empty() {
            let pre_chunks = std::mem::take(&mut movetext.pending_pre_comments);
            if let Ok(ann) = movetext.tree.annotations_mut(next_id) {
                for raw in pre_chunks {
                    let trimmed = raw.trim();
                    if !trimmed.is_empty() {
                        append_prose(&mut ann.pre_comment, trimmed);
                    }
                }
            }
        }

        ControlFlow::Continue(())
    }

    fn nag(
        &mut self,
        movetext: &mut Self::Movetext,
        nag: pgn_reader::Nag,
    ) -> ControlFlow<Self::Output> {
        movetext.saw_any_content = true;
        if movetext.stopped_in.is_none()
            && let Ok(ann) = movetext.tree.annotations_mut(movetext.current)
        {
            ann.add_nag(Nag(nag.0));
        }
        ControlFlow::Continue(())
    }

    fn partial_comment(
        &mut self,
        movetext: &mut Self::Movetext,
        comment: RawComment<'_>,
    ) -> ControlFlow<Self::Output> {
        movetext
            .partial_comment
            .extend_from_slice(comment.as_bytes());
        ControlFlow::Continue(())
    }

    fn comment(
        &mut self,
        movetext: &mut Self::Movetext,
        comment: RawComment<'_>,
    ) -> ControlFlow<Self::Output> {
        movetext.saw_any_content = true;

        let raw_text = if movetext.partial_comment.is_empty() {
            decode_pgn_text(comment.as_bytes())
        } else {
            let mut full = std::mem::take(&mut movetext.partial_comment);
            full.extend_from_slice(comment.as_bytes());
            decode_pgn_text(&full)
        };
        if movetext.stopped_in.is_some() {
            return ControlFlow::Continue(());
        }
        let normalized = normalize_line_endings(&raw_text);

        if movetext.is_expecting_pre_comment() {
            movetext.pending_pre_comments.push(normalized);
        } else if let Ok(ann) = movetext.tree.annotations_mut(movetext.current) {
            apply_comment_to_annotations(ann, &normalized);
        }

        ControlFlow::Continue(())
    }

    fn begin_variation(
        &mut self,
        movetext: &mut Self::Movetext,
    ) -> ControlFlow<Self::Output, Skip> {
        movetext.saw_any_content = true;
        if movetext.stopped_in.is_some() {
            movetext.variation_stack.push(VariationFrame {
                return_node: movetext.current,
                at_variation_start: false,
            });
            return ControlFlow::Continue(Skip(false));
        }

        // If a comment appeared between `)` and a following sibling `(`, keep it on the
        // node we returned to rather than attaching it to the sibling variation's first move.
        if movetext.just_closed_variation {
            movetext.flush_pending_pre_comments_to_current();
        }

        let Some(parent_id) = movetext
            .tree
            .node(movetext.current)
            .and_then(GameNode::parent)
        else {
            return ControlFlow::Break(Err(PgnError::VariationWithoutMove {
                game: self.game_index,
            }));
        };

        movetext.variation_stack.push(VariationFrame {
            return_node: movetext.current,
            at_variation_start: true,
        });
        movetext.current = parent_id;
        movetext.just_closed_variation = false;

        ControlFlow::Continue(Skip(false))
    }

    fn end_variation(&mut self, movetext: &mut Self::Movetext) -> ControlFlow<Self::Output> {
        movetext.saw_any_content = true;

        let closed = movetext.variation_stack.pop();
        if let Some(open_variations) = movetext.stopped_in {
            if movetext.variation_stack.len() >= open_variations {
                return ControlFlow::Continue(());
            }
            movetext.stopped_in = None;
        }
        let Some(frame) = closed else {
            return ControlFlow::Break(Err(PgnError::UnmatchedVariationClose {
                game: self.game_index,
            }));
        };

        // Preserve any trailing comment after a nested variation or inside an empty variation.
        movetext.flush_pending_pre_comments_to_current();

        movetext.current = frame.return_node;
        movetext.just_closed_variation = true;
        ControlFlow::Continue(())
    }

    fn outcome(
        &mut self,
        movetext: &mut Self::Movetext,
        outcome: Outcome,
    ) -> ControlFlow<Self::Output> {
        movetext.saw_any_content = true;
        movetext.tree.set_result(Some(outcome));
        ControlFlow::Continue(())
    }

    fn end_game(&mut self, mut movetext: Self::Movetext) -> Self::Output {
        if !movetext.variation_stack.is_empty() && movetext.stopped_in != Some(0) {
            return Err(PgnError::UnclosedVariation {
                game: self.game_index,
            });
        }

        movetext.flush_pending_pre_comments_to_current();

        if !movetext.saw_any_content {
            return Err(PgnError::Syntax {
                game: self.game_index,
                message: "no valid PGN headers, moves, or result found".to_string(),
            });
        }

        if movetext.tree.result().is_none()
            && let Some(header_result) = movetext.tree.header("Result").and_then(parse_outcome_str)
        {
            movetext.tree.set_result(Some(header_result));
        }

        Ok(ReadGame {
            tree: movetext.tree,
            moves: movetext.moves,
            stops: movetext.stops,
        })
    }
}

fn build_initial_tree(tags: &[(String, String)], game_index: usize) -> Result<GameTree, PgnError> {
    let variant = classify_variant(tags, game_index)?;
    let fen_header = tags
        .iter()
        .rev()
        .find(|(k, _)| k == "FEN")
        .map(|(_, v)| v.as_str());

    match (variant, fen_header) {
        (VariantKind::Standard, None) | (VariantKind::Unspecified, None) => Ok(GameTree::new()),
        (VariantKind::Chess960, None) => GameTree::from_fen(
            "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1",
            CastlingMode::Chess960,
        )
        .map_err(|err| map_fen_core_error(err, game_index)),
        (VariantKind::Standard, Some(fen)) => GameTree::from_fen(fen, CastlingMode::Standard)
            .map_err(|err| map_fen_core_error(err, game_index)),
        (VariantKind::Chess960, Some(fen)) => GameTree::from_fen(fen, CastlingMode::Chess960)
            .map_err(|err| map_fen_core_error(err, game_index)),
        (VariantKind::Unspecified, Some(fen)) => {
            match GameTree::from_fen(fen, CastlingMode::Standard) {
                Ok(tree) => Ok(tree),
                Err(standard_err) => {
                    // Chess960 PGNs without an explicit `[Variant "Chess960"]` header
                    // may use Shredder-FEN / X-FEN castling letters.
                    if let Ok(tree960) = GameTree::from_fen(fen, CastlingMode::Chess960) {
                        Ok(tree960)
                    } else {
                        Err(map_fen_core_error(standard_err, game_index))
                    }
                }
            }
        }
    }
}

fn classify_variant(tags: &[(String, String)], game_index: usize) -> Result<VariantKind, PgnError> {
    let Some((_, raw_variant)) = tags.iter().rev().find(|(k, _)| k == "Variant") else {
        return Ok(VariantKind::Unspecified);
    };

    let normalized = raw_variant.trim().to_ascii_lowercase();
    match normalized.as_str() {
        "" | "?" | "standard" | "from position" => Ok(VariantKind::Standard),
        "chess960" | "fischerandom" | "fischer random" | "960" | "frc" => Ok(VariantKind::Chess960),
        _ => Err(PgnError::UnsupportedVariant {
            game: game_index,
            variant: raw_variant.clone(),
        }),
    }
}

fn map_fen_core_error(err: CoreError, game_index: usize) -> PgnError {
    match err {
        CoreError::InvalidFen(source) => PgnError::InvalidFenHeader {
            game: game_index,
            source,
        },
        other => PgnError::Syntax {
            game: game_index,
            message: other.to_string(),
        },
    }
}

fn parse_outcome_str(value: &str) -> Option<Outcome> {
    match value.trim() {
        "1-0" => Some(Outcome::Known(KnownOutcome::Decisive {
            winner: Color::White,
        })),
        "0-1" => Some(Outcome::Known(KnownOutcome::Decisive {
            winner: Color::Black,
        })),
        "1/2-1/2" | "½-½" => Some(Outcome::Known(KnownOutcome::Draw)),
        "*" => Some(Outcome::Unknown),
        _ => None,
    }
}

/// Decode PGN bytes as UTF-8, falling back to ISO-8859-1 (Latin-1) per the PGN spec.
fn decode_pgn_text(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_owned(),
        Err(_) => bytes.iter().map(|&b| char::from(b)).collect(),
    }
}

fn normalize_line_endings(text: &str) -> String {
    if !text.contains('\r') {
        return text.to_owned();
    }
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// Parse `[%...]` commands out of a comment string and merge both structured tags
/// and remaining prose into `annotations`.
pub fn apply_comment_to_annotations(annotations: &mut NodeAnnotations, raw_comment: &str) {
    let mut prose = String::new();
    let mut cursor = 0usize;

    while let Some(rel_start) = raw_comment[cursor..].find("[%") {
        let cmd_start = cursor + rel_start;
        let after_marker = cmd_start + 2;

        let Some(rel_end) = raw_comment[after_marker..].find(']') else {
            break;
        };
        let cmd_end = after_marker + rel_end;
        let inner = &raw_comment[after_marker..cmd_end];

        if let Some((name, value)) = split_command(inner) {
            push_prose_chunk(&mut prose, &raw_comment[cursor..cmd_start]);
            apply_command(annotations, name, value);
            cursor = cmd_end + 1;
        } else {
            // Not a valid `[%name ...]` command; keep `[%` as plain prose and continue.
            push_prose_chunk(&mut prose, &raw_comment[cursor..after_marker]);
            cursor = after_marker;
        }
    }

    push_prose_chunk(&mut prose, &raw_comment[cursor..]);
    let trimmed = prose.trim();
    if !trimmed.is_empty() {
        append_prose(&mut annotations.comment, trimmed);
    }
}

fn split_command(inner: &str) -> Option<(&str, &str)> {
    let name_len = inner
        .bytes()
        .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_' || *b == b'-')
        .count();
    if name_len == 0 {
        return None;
    }

    let name = &inner[..name_len];
    let rest = &inner[name_len..];
    if rest.is_empty() {
        return Some((name, ""));
    }

    let first_rest = rest.as_bytes()[0];
    if !first_rest.is_ascii_whitespace() {
        return None;
    }

    Some((name, rest.trim()))
}

fn apply_command(annotations: &mut NodeAnnotations, name: &str, value: &str) {
    match name {
        "clk" if !value.is_empty() => {
            annotations.clock = Some(value.to_owned());
        }
        "eval" if !value.is_empty() => {
            annotations.eval = Some(value.to_owned());
        }
        "cal" => {
            let mut unparsed = Vec::new();
            for item in value.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                if let Some(drawing) = parse_cal_item(item) {
                    upsert_drawing(annotations, drawing);
                } else {
                    unparsed.push(item);
                }
            }
            if !unparsed.is_empty() {
                annotations.push_extra_command(name, unparsed.join(","));
            }
        }
        "csl" => {
            let mut unparsed = Vec::new();
            for item in value.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                if let Some(drawing) = parse_csl_item(item) {
                    upsert_drawing(annotations, drawing);
                } else {
                    unparsed.push(item);
                }
            }
            if !unparsed.is_empty() {
                annotations.push_extra_command(name, unparsed.join(","));
            }
        }
        _ => {
            annotations.push_extra_command(name, value);
        }
    }
}

fn parse_square_ascii(bytes: &[u8]) -> Option<Square> {
    if bytes.len() != 2 {
        return None;
    }
    let normalized = [bytes[0].to_ascii_lowercase(), bytes[1]];
    Square::from_ascii(&normalized).ok()
}

fn parse_cal_item(item: &str) -> Option<BoardDrawing> {
    let bytes = item.as_bytes();
    if bytes.len() != 5 {
        return None;
    }
    let color = DrawingColor::from_pgn_code(char::from(bytes[0]))?;
    let from = parse_square_ascii(&bytes[1..3])?;
    let to = parse_square_ascii(&bytes[3..5])?;
    Some(BoardDrawing::from_squares(color, from, to))
}

fn parse_csl_item(item: &str) -> Option<BoardDrawing> {
    let bytes = item.as_bytes();
    if bytes.len() != 3 {
        return None;
    }
    let color = DrawingColor::from_pgn_code(char::from(bytes[0]))?;
    let square = parse_square_ascii(&bytes[1..3])?;
    Some(BoardDrawing::Circle { color, square })
}

/// Insert `drawing`, replacing any existing drawing with the same geometry (last wins)
/// so each node keeps at most one drawing per square/arrow geometry.
fn upsert_drawing(annotations: &mut NodeAnnotations, drawing: BoardDrawing) {
    if let Some(existing) = annotations
        .drawings
        .iter_mut()
        .find(|existing| existing.same_geometry(drawing))
    {
        *existing = drawing;
    } else {
        annotations.drawings.push(drawing);
    }
}

fn push_prose_chunk(prose: &mut String, chunk: &str) {
    if chunk.is_empty() {
        return;
    }
    let to_push = if prose.ends_with('\n') {
        chunk
            .strip_prefix('\n')
            .unwrap_or(chunk)
            .trim_start_matches([' ', '\t'])
    } else if prose.chars().last().is_some_and(char::is_whitespace) {
        chunk.trim_start_matches([' ', '\t'])
    } else {
        chunk
    };
    prose.push_str(to_push);
}

fn append_prose(target: &mut String, addition: &str) {
    if target.is_empty() {
        target.push_str(addition);
    } else {
        target.push(' ');
        target.push_str(addition);
    }
}

/// Serialize a single [`GameTree`] to a standard PGN string.
///
/// Preserves headers, nested variations, pre- and post-move comments, NAGs,
/// `[%eval]`, `[%clk]`, `[%csl]`, `[%cal]`, and any extra `[%...]` commands.
pub fn serialize_pgn(tree: &GameTree) -> String {
    let mut out = String::with_capacity(estimate_pgn_capacity(tree));
    serialize_pgn_into(tree, &mut out);
    out
}

/// Serialize a sequence of [`GameTree`]s into a multi-game PGN separated by blank lines.
pub fn serialize_pgn_games(games: &[GameTree]) -> String {
    let estimated: usize = games.iter().map(estimate_pgn_capacity).sum();
    let mut out = String::with_capacity(estimated + games.len().saturating_mul(2));
    for (idx, game) in games.iter().enumerate() {
        if idx > 0 {
            out.push_str("\n\n");
        }
        serialize_pgn_into(game, &mut out);
    }
    out
}

fn estimate_pgn_capacity(tree: &GameTree) -> usize {
    tree.headers().len() * 32 + tree.len() * 12 + 32
}

fn serialize_pgn_into(tree: &GameTree, out: &mut String) {
    let mut header_count = 0usize;

    for (key, value) in tree.headers() {
        if header_count > 0 {
            out.push('\n');
        }
        out.push('[');
        out.push_str(key);
        out.push_str(" \"");
        push_escaped_header_value(out, value);
        out.push_str("\"]");
        header_count += 1;
    }

    // Ensure programmatically constructed custom-FEN / Chess960 games always round-trip.
    if tree.castling_mode() == CastlingMode::Chess960 && tree.header("Variant").is_none() {
        if header_count > 0 {
            out.push('\n');
        }
        out.push_str("[Variant \"Chess960\"]");
        header_count += 1;
    }
    if let Some(root_fen) = tree.root_fen()
        && root_fen != STANDARD_START_FEN
        && tree.header("FEN").is_none()
    {
        if tree.header("SetUp").is_none() {
            if header_count > 0 {
                out.push('\n');
            }
            out.push_str("[SetUp \"1\"]");
            header_count += 1;
        }
        if header_count > 0 {
            out.push('\n');
        }
        out.push_str("[FEN \"");
        push_escaped_header_value(out, root_fen);
        out.push_str("\"]");
        header_count += 1;
    }

    if header_count > 0 {
        out.push_str("\n\n");
    }

    let mut writer = PgnMovetextWriter::new(out);
    let root_id = tree.root();
    if let Some(root_node) = tree.node(root_id) {
        if let Some(root_comment) = format_node_comment(root_node.annotations()) {
            writer.push_token(&root_comment);
        }

        if let Some((&first_child, root_variations)) = root_node.children().split_first() {
            serialize_line(tree, first_child, root_variations, true, &mut writer);
        }
    }

    let result_str = tree
        .result()
        .map(format_outcome)
        .or_else(|| {
            tree.header("Result")
                .and_then(parse_outcome_str)
                .map(format_outcome)
        })
        .unwrap_or("*");
    writer.push_token(result_str);
}

fn serialize_line(
    tree: &GameTree,
    first_node: NodeId,
    first_siblings: &[NodeId],
    mut force_black_move_number: bool,
    writer: &mut PgnMovetextWriter<'_>,
) {
    use std::fmt::Write as _;

    let mut curr_id = first_node;
    let mut sibling_variations = first_siblings;
    let mut token_scratch = String::with_capacity(16);

    while let Some(node) = tree.node(curr_id) {
        let Some(parent_id) = node.parent() else {
            break;
        };
        let Some(parent_node) = tree.node(parent_id) else {
            break;
        };
        let Some(incoming) = node.incoming() else {
            break;
        };

        let ann = node.annotations();
        let pre_comment = ann.pre_comment.trim();
        if !pre_comment.is_empty() {
            writer.push_token(&format!("{{ {} }}", sanitize_comment_text(pre_comment)));
            force_black_move_number = true;
        }

        let parent_pos = parent_node.position();
        let move_num = parent_pos.fullmoves();
        match parent_pos.turn() {
            Color::White => {
                token_scratch.clear();
                let _ = write!(token_scratch, "{move_num}.");
                writer.push_token(&token_scratch);
            }
            Color::Black if force_black_move_number => {
                token_scratch.clear();
                let _ = write!(token_scratch, "{move_num}...");
                writer.push_token(&token_scratch);
            }
            Color::Black => {}
        }

        writer.push_token(&incoming.san);

        for nag in &ann.nags {
            token_scratch.clear();
            let _ = write!(token_scratch, "${}", nag.0);
            writer.push_token(&token_scratch);
        }

        let had_post_comment = if let Some(comment) = format_node_comment(ann) {
            writer.push_token(&comment);
            true
        } else {
            false
        };

        let had_variations = !sibling_variations.is_empty();
        for &var_root in sibling_variations {
            writer.open_paren();
            serialize_line(tree, var_root, &[], true, writer);
            writer.close_paren();
        }

        force_black_move_number = had_post_comment || had_variations;

        let Some((&next_main, next_siblings)) = node.children().split_first() else {
            break;
        };
        curr_id = next_main;
        sibling_variations = next_siblings;
    }
}

fn begin_comment_part(out: &mut String) {
    if out.is_empty() {
        out.push_str("{ ");
    } else {
        out.push(' ');
    }
}

fn format_node_comment(ann: &NodeAnnotations) -> Option<String> {
    if ann.is_empty() {
        return None;
    }

    let mut out = String::new();

    if let Some(eval) = &ann.eval {
        let trimmed = eval.trim();
        if !trimmed.is_empty() {
            begin_comment_part(&mut out);
            out.push_str("[%eval ");
            push_sanitized_comment_text(&mut out, trimmed);
            out.push(']');
        }
    }

    if let Some(clk) = &ann.clock {
        let trimmed = clk.trim();
        if !trimmed.is_empty() {
            begin_comment_part(&mut out);
            out.push_str("[%clk ");
            push_sanitized_comment_text(&mut out, trimmed);
            out.push(']');
        }
    }

    if !ann.drawings.is_empty() {
        let mut parts = Vec::with_capacity(2);
        format_drawing_commands(&ann.drawings, &mut parts);
        for part in parts {
            begin_comment_part(&mut out);
            out.push_str(&part);
        }
    }

    for cmd in &ann.extra_commands {
        let name = cmd.name.trim();
        if name.is_empty() {
            continue;
        }
        begin_comment_part(&mut out);
        out.push_str("[%");
        push_sanitized_comment_text(&mut out, name);
        let val = cmd.value.trim();
        if !val.is_empty() {
            out.push(' ');
            push_sanitized_comment_text(&mut out, val);
        }
        out.push(']');
    }

    let prose = ann.comment.trim();
    if !prose.is_empty() {
        begin_comment_part(&mut out);
        push_sanitized_comment_text(&mut out, prose);
    }

    if out.is_empty() {
        None
    } else {
        out.push_str(" }");
        Some(out)
    }
}

/// Emit at most one `[%csl ...]` (all circles) and one `[%cal ...]` (all arrows) in order,
/// placing whichever drawing kind appears first ahead of the other so both Lichess (`csl` then
/// `cal`) and Chess.com (`cal` then `csl`) ordering round-trip cleanly without duplicate tags.
fn format_drawing_commands(drawings: &[BoardDrawing], out: &mut Vec<String>) {
    let mut circles = Vec::new();
    let mut arrows = Vec::new();
    let mut first_is_arrow = None;

    for &drawing in drawings {
        match drawing {
            BoardDrawing::Circle { color, square } => {
                first_is_arrow.get_or_insert(false);
                circles.push(format!("{}{}", color.pgn_code(), square));
            }
            BoardDrawing::Arrow { color, from, to } if from == to => {
                first_is_arrow.get_or_insert(false);
                circles.push(format!("{}{}", color.pgn_code(), from));
            }
            BoardDrawing::Arrow { color, from, to } => {
                first_is_arrow.get_or_insert(true);
                arrows.push(format!("{}{}{}", color.pgn_code(), from, to));
            }
        }
    }

    let emit_csl = |out: &mut Vec<String>| {
        if !circles.is_empty() {
            out.push(format!("[%csl {}]", circles.join(",")));
        }
    };
    let emit_cal = |out: &mut Vec<String>| {
        if !arrows.is_empty() {
            out.push(format!("[%cal {}]", arrows.join(",")));
        }
    };

    if first_is_arrow == Some(true) {
        emit_cal(out);
        emit_csl(out);
    } else {
        emit_csl(out);
        emit_cal(out);
    }
}

fn format_outcome(outcome: Outcome) -> &'static str {
    match outcome {
        Outcome::Known(KnownOutcome::Decisive {
            winner: Color::White,
        }) => "1-0",
        Outcome::Known(KnownOutcome::Decisive {
            winner: Color::Black,
        }) => "0-1",
        Outcome::Known(KnownOutcome::Draw) => "1/2-1/2",
        Outcome::Unknown => "*",
    }
}

fn push_escaped_header_value(out: &mut String, value: &str) {
    if !value
        .bytes()
        .any(|b| matches!(b, b'\\' | b'"' | b'\r' | b'\n'))
    {
        out.push_str(value);
        return;
    }
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\r' | '\n' => out.push(' '),
            other => out.push(other),
        }
    }
}

fn push_sanitized_comment_text(out: &mut String, text: &str) {
    if !text.contains('}') {
        out.push_str(text);
        return;
    }
    for ch in text.chars() {
        if ch == '}' {
            out.push(')');
        } else {
            out.push(ch);
        }
    }
}

fn sanitize_comment_text(text: &str) -> String {
    if !text.contains('}') {
        return text.to_owned();
    }
    text.replace('}', ")")
}

struct PgnMovetextWriter<'a> {
    buf: &'a mut String,
    col: usize,
    need_space: bool,
}

impl<'a> PgnMovetextWriter<'a> {
    const fn new(buf: &'a mut String) -> Self {
        Self {
            buf,
            col: 0,
            need_space: false,
        }
    }

    fn push_token(&mut self, token: &str) {
        if token.is_empty() {
            return;
        }
        let first_line_len = token.find('\n').unwrap_or(token.len());
        if self.need_space {
            if self.col > 0 && self.col + 1 + first_line_len > PGN_LINE_WRAP_COLUMNS {
                self.buf.push('\n');
                self.col = 0;
            } else {
                self.buf.push(' ');
                self.col += 1;
            }
        }
        self.buf.push_str(token);
        if let Some(last_nl) = token.rfind('\n') {
            self.col = token.len() - last_nl - 1;
        } else {
            self.col += token.len();
        }
        self.need_space = true;
    }

    fn open_paren(&mut self) {
        if self.need_space {
            if self.col > 0 && self.col + 2 > PGN_LINE_WRAP_COLUMNS {
                self.buf.push('\n');
                self.col = 0;
            } else {
                self.buf.push(' ');
                self.col += 1;
            }
        }
        self.buf.push('(');
        self.col += 1;
        self.need_space = false;
    }

    fn close_paren(&mut self) {
        self.buf.push(')');
        self.col += 1;
        self.need_space = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::annotations::CommentCommand;

    #[test]
    fn parses_headers_nested_variations_pre_and_post_comments_nags_and_tags() {
        let pgn = r#"[Event "Annotated Study"]
[Site "https://lichess.org/study/abcd1234"]
[Date "2026.12.16"]
[Round "?"]
[White "Player \"One\""]
[Black "Player \\Two"]
[Result "1-0"]

{ [%csl Ge4,Yd4] Opening overview }
1. e4! { [%eval 0.18] [%clk 0:10:00] [%cal Ge2e4] Controls the center. }
(1. d4 { Queen's pawn } 1... d5)
1... e5 { [%eval 0.22] [%clk 0:09:58] }
({ Sicilian is sharper } 1... c5 $5 { [%cal Rc7c5,Bc5d4] } 2. Nf3 (2. Nc3 Nc6 { Closed Sicilian }) 2... d6)
(1... e6 $14 { French Defense })
{ Back to the open game. }
2. Nf3 Nc6 3. Bb5 a6 1-0
"#;

        let tree = parse_pgn(pgn).expect("valid annotated PGN");
        assert_eq!(tree.header("Event"), Some("Annotated Study"));
        assert_eq!(tree.header("White"), Some("Player \"One\""));
        assert_eq!(tree.header("Black"), Some("Player \\Two"));
        assert_eq!(tree.header("Result"), Some("1-0"));
        assert_eq!(
            tree.result(),
            Some(Outcome::Known(KnownOutcome::Decisive {
                winner: Color::White
            }))
        );

        let root = tree.root();
        let root_ann = tree.annotations(root).expect("root annotations");
        assert_eq!(root_ann.comment, "Opening overview");
        assert_eq!(
            root_ann.drawings,
            vec![
                BoardDrawing::Circle {
                    color: DrawingColor::Green,
                    square: Square::E4
                },
                BoardDrawing::Circle {
                    color: DrawingColor::Yellow,
                    square: Square::D4
                },
            ]
        );

        // Root children: [1. e4, 1. d4]
        let root_children = tree.node(root).expect("root").children();
        assert_eq!(root_children.len(), 2);
        let e4 = root_children[0];
        let d4 = root_children[1];
        assert_eq!(
            tree.node(e4).expect("e4").incoming().expect("rec").san,
            "e4"
        );
        assert_eq!(
            tree.node(d4).expect("d4").incoming().expect("rec").san,
            "d4"
        );

        let e4_ann = tree.annotations(e4).expect("e4 ann");
        assert_eq!(e4_ann.nags, vec![Nag::GOOD]);
        assert_eq!(e4_ann.eval.as_deref(), Some("0.18"));
        assert_eq!(e4_ann.clock.as_deref(), Some("0:10:00"));
        assert_eq!(e4_ann.comment, "Controls the center.");
        assert_eq!(
            e4_ann.drawings,
            vec![BoardDrawing::Arrow {
                color: DrawingColor::Green,
                from: Square::E2,
                to: Square::E4,
            }]
        );

        // Children of 1. e4: [1... e5, 1... c5, 1... e6]
        let e4_children = tree.node(e4).expect("e4").children();
        assert_eq!(e4_children.len(), 3);
        let e5 = e4_children[0];
        let c5 = e4_children[1];
        let e6 = e4_children[2];

        let c5_ann = tree.annotations(c5).expect("c5 ann");
        assert_eq!(c5_ann.pre_comment, "Sicilian is sharper");
        assert_eq!(c5_ann.nags, vec![Nag::INTERESTING]);
        assert_eq!(
            c5_ann.drawings,
            vec![
                BoardDrawing::Arrow {
                    color: DrawingColor::Red,
                    from: Square::C7,
                    to: Square::C5,
                },
                BoardDrawing::Arrow {
                    color: DrawingColor::Blue,
                    from: Square::C5,
                    to: Square::D4,
                },
            ]
        );

        // Nested subvariation inside Sicilian: 1... c5 -> [2. Nf3, 2. Nc3]
        let c5_children = tree.node(c5).expect("c5").children();
        assert_eq!(c5_children.len(), 2);
        let sic_nf3 = c5_children[0];
        let sic_nc3 = c5_children[1];
        let sic_d6 = tree.main_child(sic_nf3).expect("d6").expect("exists");
        assert_eq!(
            tree.node(sic_d6).expect("d6").incoming().expect("rec").san,
            "d6"
        );
        let sic_nc6 = tree.main_child(sic_nc3).expect("nc6").expect("exists");
        assert_eq!(
            tree.annotations(sic_nc6).expect("nc6 ann").comment,
            "Closed Sicilian"
        );

        // Sibling variation 1... e6
        let e6_ann = tree.annotations(e6).expect("e6 ann");
        assert_eq!(e6_ann.nags, vec![Nag(14)]);
        assert_eq!(e6_ann.comment, "French Defense");

        // Pre-comment after variations attaches to 2. Nf3 on the main line
        let nf3 = tree.main_child(e5).expect("nf3").expect("exists");
        assert_eq!(
            tree.annotations(nf3).expect("nf3 ann").pre_comment,
            "Back to the open game."
        );
        let main_sans: Vec<&str> = tree
            .main_line()
            .into_iter()
            .skip(1)
            .map(|id| {
                tree.node(id)
                    .expect("node")
                    .incoming()
                    .expect("rec")
                    .san
                    .as_str()
            })
            .collect();
        assert_eq!(main_sans, vec!["e4", "e5", "Nf3", "Nc6", "Bb5", "a6"]);
    }

    #[test]
    fn preserves_unknown_commands_bracketed_prose_and_long_comments() {
        let long_prefix = "Long analysis ".repeat(400);
        let pgn = format!(
            "1. e4 {{ {long_prefix} [Carlsen-Caruana] [%emt 0:00:04] [%wdl 450,400,150] [%cal Ge2e4,Oe7e5] [%clk 0:05:00] End note. }} *"
        );

        let tree = parse_pgn(&pgn).expect("long comment pgn");
        let e4 = tree.main_child(tree.root()).expect("e4").expect("exists");
        let ann = tree.annotations(e4).expect("ann");

        assert_eq!(ann.clock.as_deref(), Some("0:05:00"));
        assert_eq!(
            ann.drawings,
            vec![BoardDrawing::Arrow {
                color: DrawingColor::Green,
                from: Square::E2,
                to: Square::E4,
            }]
        );
        assert_eq!(
            ann.extra_commands,
            vec![
                CommentCommand::new("emt", "0:00:04"),
                CommentCommand::new("wdl", "450,400,150"),
                CommentCommand::new("cal", "Oe7e5"),
            ]
        );
        assert!(ann.comment.contains("[Carlsen-Caruana]"));
        assert!(ann.comment.ends_with("End note."));
        assert!(ann.comment.len() > 5000);
    }

    #[test]
    fn parses_custom_fen_chess960_and_latin1_bytes() {
        let pgn_960 = r#"[Event "Chess960 Game"]
[Variant "Chess960"]
[SetUp "1"]
[FEN "rk2r3/pppppppp/8/8/8/8/PPPPPPPP/RK2R3 w AEae - 0 1"]
[Result "*"]

1. O-O-O O-O *
"#;
        let tree = parse_pgn(pgn_960).expect("960 pgn");
        assert_eq!(tree.castling_mode(), CastlingMode::Chess960);
        assert!(tree.root_fen().is_some());
        let ooo = tree.main_child(tree.root()).expect("ooo").expect("exists");
        let oo = tree.main_child(ooo).expect("oo").expect("exists");
        assert_eq!(
            tree.node(ooo).expect("n").incoming().expect("r").uci,
            "b1a1"
        );
        assert_eq!(tree.node(oo).expect("n").incoming().expect("r").uci, "b8e8");

        // Shredder-FEN without explicit Variant header still auto-detects Chess960.
        let implicit_960 = r#"[SetUp "1"]
[FEN "rk2r3/pppppppp/8/8/8/8/PPPPPPPP/RK2R3 w AEae - 0 1"]

1. O-O *
"#;
        let tree2 = parse_pgn(implicit_960).expect("implicit 960");
        assert_eq!(tree2.castling_mode(), CastlingMode::Chess960);

        // ISO-8859-1 encoded player name (Müller) and comment (café)
        let latin1: &[u8] = b"[White \"M\xfcller\"]\n\n1. e4 { caf\xe9 } *\n";
        let games = parse_pgn_bytes(latin1).expect("latin1 pgn").games;
        assert_eq!(games.len(), 1);
        assert_eq!(games[0].header("White"), Some("Müller"));
        let e4 = games[0]
            .main_child(games[0].root())
            .expect("e4")
            .expect("exists");
        assert_eq!(games[0].annotations(e4).expect("ann").comment, "café");
    }

    #[test]
    fn parses_headerless_movetext_zero_castling_unicode_draw_and_trailing_variation_comment() {
        let pgn =
            "1. e4 e5 2. Nf3 Nc6 3. Bc4 Bc5 4. 0-0 Nf6 (4... d6) { [%eval 0.05] Drawn line } ½-½";
        let tree = parse_pgn(pgn).expect("headerless pgn");
        assert!(tree.headers().is_empty());
        assert_eq!(tree.result(), Some(Outcome::Known(KnownOutcome::Draw)));

        let main = tree.main_line();
        // 4. O-O is ply 7, 4... Nf6 is ply 8
        assert_eq!(
            tree.node(main[7])
                .expect("O-O")
                .incoming()
                .expect("rec")
                .san,
            "O-O"
        );
        let nf6_ann = tree.annotations(main[8]).expect("Nf6 ann");
        assert_eq!(nf6_ann.eval.as_deref(), Some("0.05"));
        assert_eq!(nf6_ann.comment, "Drawn line");
    }

    #[test]
    fn reports_clear_errors_for_invalid_pgns() {
        assert_eq!(parse_pgn("   \n\t  "), Err(PgnError::EmptyInput));
        assert!(matches!(
            parse_pgn("this is not a pgn at all"),
            Err(PgnError::Syntax { game: 1, .. })
        ));
        assert!(matches!(
            parse_pgn("1. e4 e5 2. Ke3 *"),
            Err(PgnError::IllegalMove {
                game: 1,
                ply: 3,
                ..
            })
        ));
        assert!(matches!(
            parse_pgn("[Variant \"Crazyhouse\"]\n\n1. e4 e5 *"),
            Err(PgnError::UnsupportedVariant { game: 1, .. })
        ));
        assert!(matches!(
            parse_pgn("[SetUp \"1\"]\n[FEN \"8/8/8/8/8/8/8/8 w - - 0 1\"]\n\n*"),
            Err(PgnError::InvalidFenHeader { game: 1, .. })
        ));
        assert_eq!(
            parse_pgn("1. e4 (1. d4 *"),
            Err(PgnError::UnclosedVariation { game: 1 })
        );
        assert_eq!(
            parse_pgn("1. e4 ) *"),
            Err(PgnError::UnmatchedVariationClose { game: 1 })
        );
        assert_eq!(
            parse_pgn("(1. d4) 1. e4 *"),
            Err(PgnError::VariationWithoutMove { game: 1 })
        );
        assert!(matches!(
            parse_pgn("1. e4 { unterminated comment"),
            Err(PgnError::Syntax { game: 1, .. })
        ));
    }

    /// Names of the readable White players, then the number of skipped games and the first reason.
    fn readable(pgn: &str) -> (Vec<String>, usize, String) {
        let parsed = parse_pgn_bytes(pgn.as_bytes()).expect("some games are readable");
        let names = parsed
            .games
            .iter()
            .map(|game| game.header("White").unwrap_or("-").to_owned())
            .collect();
        let skipped = parsed.skipped.expect("some games are skipped");
        (names, skipped.count, skipped.first_error.to_string())
    }

    #[test]
    fn unreadable_games_are_skipped_and_reported_with_their_number() {
        let pgn = "\
[White \"A\"]

1. e4 e5 *

[White \"B\"]

1. e4 e5 2. Ke3 { [%clk 0:01:00] } (2. Nf3 { still
[%clk 0:02:00] skipped }) Nc6 *

[White \"C\"]
[Variant \"Crazyhouse\"]

1. e4 e5 *

[White \"D\"]

1. d4 d5 *
";
        let expected = (
            vec!["A".to_owned(), "D".to_owned()],
            2,
            "game 2, ply 3: illegal move `Ke3`".to_owned(),
        );
        assert_eq!(readable(pgn), expected);
        assert_eq!(readable(&pgn.replace('\n', "\r\n")), expected);
        assert_eq!(
            parse_pgn_games(pgn),
            Err(PgnError::IllegalMove {
                game: 2,
                ply: 3,
                san: "Ke3".to_owned()
            })
        );

        // The reader stops inside these games, or reads on into the ones behind them.
        let overlong = format!(
            "[Event \"{}\"]\n[White \"B\"]\n\n1. c4 *",
            "x".repeat(20_000)
        );
        for (bad, reason) in [
            (
                "[White \"B\"]\n\n1. e4 { never closed *",
                "game 2: malformed PGN syntax: unterminated comment",
            ),
            (&overlong, "game 2: malformed PGN syntax: unterminated tag"),
        ] {
            let pgn = format!(
                "[White \"A\"]\n\n1. e4 *\n\n{bad}\n\n[White \"C\"]\n\n1. d4 *\n\n[White \"D\"]\n\n1. c4 *\n"
            );
            assert_eq!(
                readable(&pgn),
                (
                    vec!["A".to_owned(), "C".to_owned(), "D".to_owned()],
                    1,
                    reason.to_owned()
                )
            );
        }
        let closed_by_next_game = "[White \"A\"]\n\n1. e4 { never closed *\n\n\
            [White \"B\"]\n\n1. d4 { a comment } d5 2. Qd3 *\n\n[White \"C\"]\n\n1. c4 *\n";
        assert_eq!(
            readable(closed_by_next_game),
            (
                vec!["B".to_owned(), "C".to_owned()],
                1,
                "game 1, ply 3: illegal move `Qd3`".to_owned()
            )
        );
    }

    #[test]
    fn leftovers_and_plain_text_are_no_games() {
        // The blank line cuts off the result of the unreadable game.
        let pgn = "[White \"A\"]\n\n1. e4 Ke3\n\n1-0\n\n[White \"B\"]\n\n1. d4 *\n";
        let (names, count, _) = readable(pgn);
        assert_eq!((names, count), (vec!["B".to_owned()], 1));

        // A `?` alone reads as a move mark.
        assert!(matches!(
            parse_pgn_bytes(b"Hello,\n\nhow are you?\n\nBye"),
            Err(PgnError::Syntax { game: 1, .. })
        ));

        // With nothing readable, the first error counts.
        assert_eq!(
            parse_pgn_bytes(b"1. Ke3 *\n\n1. e4 ) *\n"),
            Err(PgnError::IllegalMove {
                game: 1,
                ply: 1,
                san: "Ke3".to_owned()
            })
        );
        assert_eq!(parse_pgn_bytes(b" \n"), Err(PgnError::EmptyInput));
    }

    #[test]
    fn serializes_and_round_trips_programmatic_trees_custom_fen_chess960_and_escaping() {
        // Empty default game
        let empty = GameTree::new();
        assert_eq!(empty.to_pgn(), "*");
        let empty_reparsed = parse_pgn(&empty.to_pgn()).expect("reparse empty");
        assert_eq!(empty_reparsed.len(), 1);
        assert_eq!(empty_reparsed.result(), Some(Outcome::Unknown));
        assert_eq!(serialize_pgn_games(&[]), "");

        // Rich programmatic game with escaped headers, variations, NAGs, tags, and brace in prose
        let mut tree = GameTree::new();
        tree.set_header("Event", "Test \"Match\" \\ 2026");
        tree.set_header("White", "Alice");
        tree.set_header("Black", "Bob");
        tree.set_header("Result", "1-0");
        tree.set_result(Some(Outcome::Known(KnownOutcome::Decisive {
            winner: Color::White,
        })));

        let root = tree.root();
        let e4 = tree.add_san_move(root, "e4").expect("e4");
        let d4 = tree.add_san_move(root, "d4").expect("d4");
        let _d5 = tree.add_san_move(d4, "d5").expect("d5");
        let e5 = tree.add_san_move(e4, "e5").expect("e5");
        let c5 = tree.add_san_move(e4, "c5").expect("c5");
        let nf3 = tree.add_san_move(e5, "Nf3").expect("Nf3");

        {
            let e4_ann = tree.annotations_mut(e4).expect("e4 ann");
            e4_ann.add_nag(Nag::GOOD);
            e4_ann.set_eval(Some("0.20".to_string()));
            e4_ann.clock = Some("0:10:00".to_string());
            e4_ann.toggle_drawing(BoardDrawing::Arrow {
                color: DrawingColor::Green,
                from: Square::E2,
                to: Square::E4,
            });
            e4_ann.push_extra_command("emt", "0:00:02");
            e4_ann.set_comment("Best by test } safe");
        }
        tree.annotations_mut(c5).expect("c5 ann").pre_comment = "Sharp counter".to_owned();
        tree.annotations_mut(nf3).expect("nf3 ann").add_nag(Nag(14));

        let pgn = tree.to_pgn();
        assert!(pgn.contains("[Event \"Test \\\"Match\\\" \\\\ 2026\"]"));
        assert!(pgn.contains("1. e4 $1"));
        assert!(pgn.contains("(1. d4 d5) 1... e5"));
        assert!(pgn.contains("({ Sharp counter } 1... c5)"));
        assert!(pgn.contains("2. Nf3 $14"));

        let reparsed = parse_pgn(&pgn).expect("reparse programmatic game");
        assert_eq!(reparsed.header("Event"), Some("Test \"Match\" \\ 2026"));
        let rep_e4 = reparsed.main_line()[1];
        let rep_e4_ann = reparsed.annotations(rep_e4).expect("rep e4 ann");
        assert_eq!(rep_e4_ann.comment, "Best by test ) safe");
        assert_eq!(rep_e4_ann.eval.as_deref(), Some("0.20"));
        assert_eq!(rep_e4_ann.clock.as_deref(), Some("0:10:00"));
        assert_eq!(rep_e4_ann.nags, vec![Nag::GOOD]);
        assert_eq!(
            rep_e4_ann.extra_commands,
            vec![CommentCommand::new("emt", "0:00:02")]
        );
        assert_eq!(rep_e4_ann.drawings.len(), 1);

        // Programmatic Chess960 game without manually set headers auto-emits Variant/SetUp/FEN.
        let mut tree960 = GameTree::from_fen(
            "rk2r3/pppppppp/8/8/8/8/PPPPPPPP/RK2R3 w AEae - 0 1",
            CastlingMode::Chess960,
        )
        .expect("960 tree");
        let ooo = tree960
            .add_san_move(tree960.root(), "O-O-O")
            .expect("O-O-O");
        let _oo = tree960.add_san_move(ooo, "O-O").expect("O-O");

        let pgn960 = tree960.to_pgn();
        assert!(pgn960.contains("[Variant \"Chess960\"]"));
        assert!(pgn960.contains("[SetUp \"1\"]"));
        let expected_fen960 = tree960.root_fen().expect("960 root fen");
        assert!(pgn960.contains(&format!("[FEN \"{expected_fen960}\"]")));

        let reparsed960 = parse_pgn(&pgn960).expect("reparse 960");
        assert_eq!(reparsed960.castling_mode(), CastlingMode::Chess960);
        assert_eq!(reparsed960.root_fen(), tree960.root_fen());
        let rep_main = reparsed960.main_line();
        assert_eq!(
            reparsed960
                .uci_position_command(*rep_main.last().expect("last"))
                .expect("uci"),
            tree960
                .uci_position_command(*tree960.main_line().last().expect("last"))
                .expect("uci")
        );
    }

    #[test]
    fn drawings_consolidate_interleaved_shapes_and_round_trip_all_colours() {
        let mut tree = GameTree::new();
        let root = tree.root();
        let e4 = tree.add_san_move(root, "e4").expect("1. e4");
        let e5 = tree.add_san_move(e4, "e5").expect("1... e5");
        let c5 = tree.add_san_move(e4, "c5").expect("1... c5");

        // Root node: interleaved circles and arrows across all 4 colours, starting with a circle.
        {
            let root_ann = tree.annotations_mut(root).expect("root ann");
            root_ann.toggle_drawing(BoardDrawing::Circle {
                color: DrawingColor::Green,
                square: Square::E4,
            });
            root_ann.toggle_drawing(BoardDrawing::Arrow {
                color: DrawingColor::Red,
                from: Square::E2,
                to: Square::E4,
            });
            root_ann.toggle_drawing(BoardDrawing::Circle {
                color: DrawingColor::Yellow,
                square: Square::D5,
            });
            root_ann.toggle_drawing(BoardDrawing::Arrow {
                color: DrawingColor::Blue,
                from: Square::G1,
                to: Square::F3,
            });
            root_ann.toggle_drawing(BoardDrawing::Circle {
                color: DrawingColor::Red,
                square: Square::C5,
            });
            root_ann.toggle_drawing(BoardDrawing::Arrow {
                color: DrawingColor::Yellow,
                from: Square::F1,
                to: Square::C4,
            });
            root_ann.toggle_drawing(BoardDrawing::Circle {
                color: DrawingColor::Blue,
                square: Square::F7,
            });
            root_ann.toggle_drawing(BoardDrawing::Arrow {
                color: DrawingColor::Green,
                from: Square::D2,
                to: Square::D4,
            });
            root_ann.set_comment("Opening board overview.");
        }

        // Main-line move: interleaved starting with an arrow, plus eval/clock/extra tags and prose.
        {
            let e4_ann = tree.annotations_mut(e4).expect("e4 ann");
            e4_ann.set_eval(Some("0.22".to_string()));
            e4_ann.clock = Some("0:09:58".to_string());
            e4_ann.push_extra_command("emt", "0:00:02");
            e4_ann.push_extra_command("wdl", "320,560,120");
            e4_ann.toggle_drawing(BoardDrawing::Arrow {
                color: DrawingColor::Green,
                from: Square::E4,
                to: Square::D5,
            });
            e4_ann.toggle_drawing(BoardDrawing::Circle {
                color: DrawingColor::Red,
                square: Square::F7,
            });
            e4_ann.toggle_drawing(BoardDrawing::Arrow {
                color: DrawingColor::Blue,
                from: Square::F1,
                to: Square::B5,
            });
            e4_ann.toggle_drawing(BoardDrawing::Circle {
                color: DrawingColor::Yellow,
                square: Square::E4,
            });
            e4_ann.set_comment("Controls d5 and opens the diagonal.");
        }

        // Variation move: degenerate Arrow with `from == to` normalizes to `[%csl ...]`.
        {
            let c5_ann = tree.annotations_mut(c5).expect("c5 ann");
            c5_ann.drawings.push(BoardDrawing::Arrow {
                color: DrawingColor::Blue,
                from: Square::D4,
                to: Square::D4,
            });
            c5_ann.pre_comment = "Sicilian alternative".to_owned();
            c5_ann.set_comment("Fights for d4.");
        }

        // 1... e5 has prose only (no drawings); verify no empty `[%csl]`/`[%cal]` is emitted.
        tree.annotations_mut(e5)
            .expect("e5 ann")
            .set_comment("Classical reply.");

        let pgn = tree.to_pgn();
        // Root emits exactly one [%csl] then one [%cal] (circle-first).
        assert!(pgn.contains(
            "{ [%csl Ge4,Yd5,Rc5,Bf7] [%cal Re2e4,Bg1f3,Yf1c4,Gd2d4] Opening board overview. }"
        ));
        // 1. e4 emits exactly one [%cal] then one [%csl] (arrow-first), preserving all other tags.
        assert!(pgn.contains(
            "{ [%eval 0.22] [%clk 0:09:58] [%cal Ge4d5,Bf1b5] [%csl Rf7,Ye4] [%emt 0:00:02] [%wdl 320,560,120] Controls d5 and opens the diagonal. }"
        ));
        // Variation normalizes degenerate arrow to [%csl Bd4].
        assert!(pgn.contains("{ [%csl Bd4] Fights for d4. }"));
        assert!(pgn.contains("1... e5 { Classical reply. }"));

        // Re-parse and verify idempotent serialization.
        let reparsed = parse_pgn(&pgn).expect("reparse drawings PGN");
        assert_eq!(reparsed.to_pgn(), pgn);

        let rep_root = reparsed.annotations(reparsed.root()).expect("root ann");
        assert_eq!(rep_root.comment, "Opening board overview.");
        assert_eq!(rep_root.drawings.len(), 8);

        let rep_e4 = reparsed.main_line()[1];
        let rep_e4_ann = reparsed.annotations(rep_e4).expect("e4 ann");
        assert_eq!(rep_e4_ann.eval.as_deref(), Some("0.22"));
        assert_eq!(rep_e4_ann.clock.as_deref(), Some("0:09:58"));
        assert_eq!(
            rep_e4_ann.extra_commands,
            vec![
                CommentCommand::new("emt", "0:00:02"),
                CommentCommand::new("wdl", "320,560,120"),
            ]
        );
        assert_eq!(rep_e4_ann.comment, "Controls d5 and opens the diagonal.");
        assert_eq!(
            rep_e4_ann.drawings,
            vec![
                BoardDrawing::Arrow {
                    color: DrawingColor::Green,
                    from: Square::E4,
                    to: Square::D5,
                },
                BoardDrawing::Arrow {
                    color: DrawingColor::Blue,
                    from: Square::F1,
                    to: Square::B5,
                },
                BoardDrawing::Circle {
                    color: DrawingColor::Red,
                    square: Square::F7,
                },
                BoardDrawing::Circle {
                    color: DrawingColor::Yellow,
                    square: Square::E4,
                },
            ]
        );

        let rep_c5 = reparsed.node(rep_e4).expect("e4").children()[1];
        let rep_c5_ann = reparsed.annotations(rep_c5).expect("c5 ann");
        assert_eq!(rep_c5_ann.pre_comment, "Sicilian alternative");
        assert_eq!(rep_c5_ann.comment, "Fights for d4.");
        assert_eq!(
            rep_c5_ann.drawings,
            vec![BoardDrawing::Circle {
                color: DrawingColor::Blue,
                square: Square::D4,
            }]
        );
    }

    #[test]
    fn drawings_deduplicate_override_colour_and_handle_casing_wrapping_and_malformed_items() {
        // Covers:
        // - Multiple consecutive comments on one move (`{ ... } { ... }`)
        // - Lowercase colours & uppercase square files (`ge2e4`, `RE2E4`, `bD5`)
        // - Same-geometry override across tags (`Ge2e4` -> `Re2e4`) and `[%cal Ge4e4]` + `[%csl Ye4]`
        // - Spaces around commas, duplicate/trailing commas, empty `[%cal]`/`[%csl]`, line-wrapped tags
        // - Adjacent tags without spaces (`[%csl Gd4][%cal Bf1c4]`)
        // - Unknown/malformed drawing tokens preserved in `extra_commands`
        // - Prose before, between, after, multiline with tag on its own line, `{`, `[Note]`, `[%]`
        let pgn = "\
1. e4 \
{ First sentence. [%eval 0.15] [%cal ge2e4, , Ge2e4, RE2E4, Oe7e5, Gi2e4, Ge2e9] [%cal ] [%csl ] } \
{ [%cal\nGe4e4,\nBf1c4] [%csl Ye4 , bD5 , Cz9, bad] [%csl Gd4][%cal Yg1f3] \
Line 1\n[%emt 0:00:03]\nLine 2 [Note] [%] {brace } *";

        let tree = parse_pgn(pgn).expect("valid PGN with complex drawing comments");
        let e4 = tree.main_line()[1];
        let ann = tree.annotations(e4).expect("e4 ann");

        assert_eq!(ann.eval.as_deref(), Some("0.15"));
        assert_eq!(
            ann.drawings,
            vec![
                // `ge2e4` -> `Ge2e4` -> overridden in place by `RE2E4`
                BoardDrawing::Arrow {
                    color: DrawingColor::Red,
                    from: Square::E2,
                    to: Square::E4,
                },
                // `Ge4e4` parsed as circle on e4 -> overridden in place by `Ye4`
                BoardDrawing::Circle {
                    color: DrawingColor::Yellow,
                    square: Square::E4,
                },
                BoardDrawing::Arrow {
                    color: DrawingColor::Blue,
                    from: Square::F1,
                    to: Square::C4,
                },
                BoardDrawing::Circle {
                    color: DrawingColor::Blue,
                    square: Square::D5,
                },
                BoardDrawing::Circle {
                    color: DrawingColor::Green,
                    square: Square::D4,
                },
                BoardDrawing::Arrow {
                    color: DrawingColor::Yellow,
                    from: Square::G1,
                    to: Square::F3,
                },
            ]
        );
        assert_eq!(
            ann.extra_commands,
            vec![
                CommentCommand::new("cal", "Oe7e5,Gi2e4,Ge2e9"),
                CommentCommand::new("csl", "Cz9,bad"),
                CommentCommand::new("emt", "0:00:03"),
            ]
        );
        assert_eq!(
            ann.comment,
            "First sentence. Line 1\nLine 2 [Note] [%] {brace"
        );

        // Verify round-trip preserves every drawing, extra command, and prose line.
        let serialized = tree.to_pgn();
        assert!(serialized.contains("[%cal Re2e4,Bf1c4,Yg1f3]"));
        assert!(serialized.contains("[%csl Ye4,Bd5,Gd4]"));
        assert!(serialized.contains("[%emt 0:00:03]"));
        let reparsed = parse_pgn(&serialized).expect("reparse complex drawings PGN");
        let rep_ann = reparsed.annotations(reparsed.main_line()[1]).expect("ann");
        assert_eq!(rep_ann.eval, ann.eval);
        assert_eq!(rep_ann.comment, ann.comment);
        assert_eq!(rep_ann.extra_commands, ann.extra_commands);
        assert_eq!(rep_ann.drawings.len(), ann.drawings.len());
        assert_eq!(reparsed.to_pgn(), serialized);
    }

    #[test]
    fn root_only_and_custom_fen_drawings_round_trip_cleanly() {
        // Headerless, moveless diagram with drawings only on root node.
        let mut diagram = GameTree::new();
        {
            let ann = diagram.annotations_mut(diagram.root()).expect("root ann");
            ann.toggle_drawing(BoardDrawing::Circle {
                color: DrawingColor::Green,
                square: Square::E4,
            });
            ann.toggle_drawing(BoardDrawing::Arrow {
                color: DrawingColor::Red,
                from: Square::E2,
                to: Square::E4,
            });
        }
        let pgn = diagram.to_pgn();
        assert_eq!(pgn, "{ [%csl Ge4] [%cal Re2e4] } *");
        let reparsed = parse_pgn(&pgn).expect("reparse root-only diagram");
        assert_eq!(
            reparsed.annotations(reparsed.root()).expect("root"),
            diagram.annotations(diagram.root()).expect("root")
        );

        // Custom Black-to-move FEN with root drawings, move drawings, and trailing post-variation drawings.
        let fen_pgn = "\
[SetUp \"1\"]
[FEN \"8/8/4k3/8/4P3/4K3/8/8 b - - 0 40\"]
[Result \"*\"]

{ [%csl Ge5,Yd4] [%cal Be6e5] Key opposition squares. }
40... Ke5 { [%eval 4.80] [%cal Ge6e5] } (40... Kd6 { [%csl Rd6] Loses immediately. }) { [%csl Ge4] Holds briefly. } *";
        let fen_tree = parse_pgn(fen_pgn).expect("custom FEN drawings PGN");
        let root_ann = fen_tree.annotations(fen_tree.root()).expect("root ann");
        assert_eq!(root_ann.comment, "Key opposition squares.");
        assert_eq!(root_ann.drawings.len(), 3);

        let ke5 = fen_tree.main_line()[1];
        let ke5_ann = fen_tree.annotations(ke5).expect("Ke5 ann");
        assert_eq!(ke5_ann.eval.as_deref(), Some("4.80"));
        assert_eq!(ke5_ann.comment, "Holds briefly.");
        assert_eq!(
            ke5_ann.drawings,
            vec![
                BoardDrawing::Arrow {
                    color: DrawingColor::Green,
                    from: Square::E6,
                    to: Square::E5,
                },
                BoardDrawing::Circle {
                    color: DrawingColor::Green,
                    square: Square::E4,
                },
            ]
        );

        let kd6 = fen_tree.node(fen_tree.root()).expect("root").children()[1];
        let kd6_ann = fen_tree.annotations(kd6).expect("Kd6 ann");
        assert_eq!(kd6_ann.comment, "Loses immediately.");
        assert_eq!(
            kd6_ann.drawings,
            vec![BoardDrawing::Circle {
                color: DrawingColor::Red,
                square: Square::D6,
            }]
        );

        let serialized = fen_tree.to_pgn();
        let fen_round_trip = parse_pgn(&serialized).expect("reparse custom FEN tree");
        assert_eq!(fen_round_trip, fen_tree);
        assert_eq!(fen_round_trip.to_pgn(), serialized);
    }
}

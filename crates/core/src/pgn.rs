//! PGN parsing into [`GameTree`] preserving headers, nested variations,
//! comments, NAGs, and `[%...]` comment commands (`[%clk]`, `[%eval]`,
//! `[%cal]`, `[%csl]`, plus unknown commands).

use std::io::Cursor;
use std::ops::ControlFlow;

use pgn_reader::{RawComment, RawTag, Reader, SanPlus, Skip, Visitor};
use shakmaty::{CastlingMode, Color, KnownOutcome, Outcome, Square};
use thiserror::Error;

use crate::annotations::{BoardDrawing, DrawingColor, Nag, NodeAnnotations};
use crate::error::CoreError;
use crate::fen::FenError;
use crate::tree::{GameNode, GameTree, NodeId};

const SUPPORTED_TAG_LINE_BYTES: usize = 4096;
const SUPPORTED_COMMENT_BYTES: usize = 4096;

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

/// Parse the first game from a PGN string into a [`GameTree`].
///
/// Use [`parse_pgn_games`] to parse all games in a multi-game PGN.
pub fn parse_pgn(input: &str) -> Result<GameTree, PgnError> {
    parse_pgn_first_bytes(input.as_bytes())
}

/// Parse all games from a single- or multi-game PGN string.
pub fn parse_pgn_games(input: &str) -> Result<Vec<GameTree>, PgnError> {
    parse_pgn_bytes(input.as_bytes())
}

/// Parse all games from raw PGN bytes (supporting UTF-8 and ISO-8859-1 fallback).
pub fn parse_pgn_bytes(input: &[u8]) -> Result<Vec<GameTree>, PgnError> {
    let mut reader = make_reader(input);
    let mut games = Vec::new();
    let mut game_index = 1usize;

    loop {
        let mut visitor = GameTreeVisitor::new(game_index);
        match reader.read_game(&mut visitor) {
            Ok(Some(Ok(tree))) => {
                games.push(tree);
                game_index += 1;
            }
            Ok(Some(Err(err))) => return Err(err),
            Ok(None) => break,
            Err(io_err) => {
                return Err(PgnError::Syntax {
                    game: game_index,
                    message: io_err.to_string(),
                });
            }
        }
    }

    if games.is_empty() {
        return Err(PgnError::EmptyInput);
    }

    Ok(games)
}

fn parse_pgn_first_bytes(input: &[u8]) -> Result<GameTree, PgnError> {
    let mut reader = make_reader(input);
    let mut visitor = GameTreeVisitor::new(1);
    match reader.read_game(&mut visitor) {
        Ok(Some(result)) => result,
        Ok(None) => Err(PgnError::EmptyInput),
        Err(io_err) => Err(PgnError::Syntax {
            game: 1,
            message: io_err.to_string(),
        }),
    }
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

struct GameTreeVisitor {
    game_index: usize,
}

impl GameTreeVisitor {
    const fn new(game_index: usize) -> Self {
        Self { game_index }
    }
}

impl Visitor for GameTreeVisitor {
    type Tags = Vec<(String, String)>;
    type Movetext = MovetextState;
    type Output = Result<GameTree, PgnError>;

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
        })
    }

    fn san(
        &mut self,
        movetext: &mut Self::Movetext,
        san_plus: SanPlus,
    ) -> ControlFlow<Self::Output> {
        movetext.saw_any_content = true;

        let Some(curr_node) = movetext.tree.node(movetext.current) else {
            return ControlFlow::Break(Err(PgnError::Syntax {
                game: self.game_index,
                message: "internal parser error: current node missing".to_string(),
            }));
        };
        let next_ply = curr_node.ply() + 1;
        let mv = match san_plus.san.to_move(curr_node.position().as_chess()) {
            Ok(mv) => mv,
            Err(_) => {
                return ControlFlow::Break(Err(PgnError::IllegalMove {
                    game: self.game_index,
                    ply: next_ply,
                    san: san_plus.to_string(),
                }));
            }
        };

        let next_id = match movetext.tree.add_move(movetext.current, mv) {
            Ok(id) => id,
            Err(_) => {
                return ControlFlow::Break(Err(PgnError::IllegalMove {
                    game: self.game_index,
                    ply: next_ply,
                    san: san_plus.to_string(),
                }));
            }
        };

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
        if let Ok(ann) = movetext.tree.annotations_mut(movetext.current) {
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

        let Some(frame) = movetext.variation_stack.pop() else {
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
        if !movetext.variation_stack.is_empty() {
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

        Ok(movetext.tree)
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
                    push_unique_drawing(annotations, drawing);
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
                    push_unique_drawing(annotations, drawing);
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

fn parse_cal_item(item: &str) -> Option<BoardDrawing> {
    let bytes = item.as_bytes();
    if bytes.len() != 5 {
        return None;
    }
    let color = DrawingColor::from_pgn_code(char::from(bytes[0]))?;
    let from = Square::from_ascii(&bytes[1..3]).ok()?;
    let to = Square::from_ascii(&bytes[3..5]).ok()?;
    Some(BoardDrawing::from_squares(color, from, to))
}

fn parse_csl_item(item: &str) -> Option<BoardDrawing> {
    let bytes = item.as_bytes();
    if bytes.len() != 3 {
        return None;
    }
    let color = DrawingColor::from_pgn_code(char::from(bytes[0]))?;
    let square = Square::from_ascii(&bytes[1..3]).ok()?;
    Some(BoardDrawing::Circle { color, square })
}

fn push_unique_drawing(annotations: &mut NodeAnnotations, drawing: BoardDrawing) {
    if !annotations.drawings.contains(&drawing) {
        annotations.drawings.push(drawing);
    }
}

fn push_prose_chunk(prose: &mut String, chunk: &str) {
    if chunk.is_empty() {
        return;
    }
    let ends_with_ws = prose.chars().last().is_some_and(char::is_whitespace);
    let to_push = if ends_with_ws {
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
        assert_eq!(e6_ann.nags, vec![Nag::WHITE_SLIGHT]);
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
        let games = parse_pgn_bytes(latin1).expect("latin1 pgn");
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
}

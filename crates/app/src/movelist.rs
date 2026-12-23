//! Pure-Rust projection of a [`GameTree`] into a presentational move list with
//! nested variations, wrapped variation lines, NAG glyphs, and click-to-jump lookup,
//! and into the running text of the Nibbler layout.

use std::collections::HashMap;

use luft_core::{Color, GameNode, GameTree, Nag, NodeId};

use crate::state::AppState;

/// Pixel height of a main-line move-pair row in the move list.
pub const MAIN_ROW_HEIGHT_PX: f32 = 28.0;
/// Pixel height of a wrapped variation row in the move list.
pub const VARIATION_ROW_HEIGHT_PX: f32 = 26.0;
/// Maximum display character budget for a depth-1 variation row before wrapping.
const BASE_VARIATION_LINE_CHARS: usize = 30;
/// Minimum display character budget for deeply nested variation rows.
const MIN_VARIATION_LINE_CHARS: usize = 16;

/// One clickable move token inside a variation row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MoveTokenView {
    pub node_id: NodeId,
    pub raw_id: i32,
    pub text: String,
    pub is_active: bool,
    pub has_comment: bool,
}

/// One visual row in the move list panel: either a 2-column main-line move pair
/// or a wrapped, indented variation row of clickable move tokens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MoveRowKind {
    MainPair {
        move_number: String,
        white_text: String,
        white_node: Option<NodeId>,
        white_active: bool,
        white_has_comment: bool,
        black_text: String,
        black_node: Option<NodeId>,
        black_active: bool,
        black_has_comment: bool,
    },
    VariationLine {
        indent_level: u8,
        tokens: Vec<MoveTokenView>,
    },
}

/// One row with precomputed vertical layout offset for auto-scrolling.
#[derive(Debug, Clone, PartialEq)]
pub struct MoveListRowView {
    pub kind: MoveRowKind,
    pub y_px: f32,
    pub height_px: f32,
}

/// Complete projected move-list panel state derived from [`AppState`].
#[derive(Debug, Clone, PartialEq)]
pub struct MoveListView {
    pub rows: Vec<MoveListRowView>,
    pub total_height_px: f32,
    pub active_row_index: Option<usize>,
    pub status_title: String,
    pub status_subtitle: String,
    pub is_at_root: bool,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    pub current_comment: String,
    pub current_move_nag: Option<Nag>,
    id_lookup: HashMap<i32, NodeId>,
}

impl MoveListView {
    /// Resolve a Slint integer move ID back to a validated [`NodeId`].
    pub fn resolve_raw_id(&self, raw_id: i32) -> Option<NodeId> {
        self.id_lookup.get(&raw_id).copied()
    }

    /// Return `(y_px, height_px)` of the row containing the active node, or `(0.0, MAIN_ROW_HEIGHT_PX)` at root.
    pub fn active_scroll_target(&self) -> (f32, f32) {
        if let Some(idx) = self.active_row_index
            && let Some(row) = self.rows.get(idx)
        {
            return (row.y_px, row.height_px);
        }
        (0.0, MAIN_ROW_HEIGHT_PX)
    }
}

/// Project `state`'s game tree and active node into a [`MoveListView`].
pub fn project_move_list(state: &AppState) -> MoveListView {
    let tree = state.tree();
    let current = state.current_node_id();
    let root = tree.root();

    let mut id_lookup = HashMap::new();
    if let Ok(raw) = i32::try_from(root.raw()) {
        id_lookup.insert(raw, root);
    }

    let mut raw_rows = Vec::new();
    build_main_line(tree, root, current, &mut raw_rows, &mut id_lookup);

    let mut rows = Vec::with_capacity(raw_rows.len());
    let mut y_px = 0.0_f32;
    let mut active_row_index = None;

    for kind in raw_rows {
        let (height_px, has_active) = match &kind {
            MoveRowKind::MainPair {
                white_active,
                black_active,
                ..
            } => (MAIN_ROW_HEIGHT_PX, *white_active || *black_active),
            MoveRowKind::VariationLine { tokens, .. } => (
                VARIATION_ROW_HEIGHT_PX,
                tokens.iter().any(|tok| tok.is_active),
            ),
        };
        if has_active {
            active_row_index = Some(rows.len());
        }
        rows.push(MoveListRowView {
            kind,
            y_px,
            height_px,
        });
        y_px += height_px;
    }

    let (status_title, status_subtitle) = build_status_header(state);
    let can_go_back = tree.parent(current).ok().flatten().is_some();
    let can_go_forward = tree.main_child(current).ok().flatten().is_some();
    let current_annotations = state.current_annotations();
    let current_comment = current_annotations.comment.clone();
    let current_move_nag = if current == root {
        None
    } else {
        current_annotations.move_nag()
    };

    MoveListView {
        rows,
        total_height_px: y_px,
        active_row_index,
        status_title,
        status_subtitle,
        is_at_root: current == root,
        can_go_back,
        can_go_forward,
        current_comment,
        current_move_nag,
        id_lookup,
    }
}

fn build_status_header(state: &AppState) -> (String, String) {
    let tree = state.tree();
    let current = state.current_node_id();
    let node = state.current_node();
    let pos = node.position();

    let title = if current == tree.root() {
        "Start position".to_string()
    } else if let Some((move_no, color, san_with_nags)) = move_display_parts(tree, node) {
        let sep = match color {
            Color::White => ".",
            Color::Black => "...",
        };
        format!("{move_no}{sep} {san_with_nags}")
    } else {
        "Position".to_string()
    };

    let mut tags = Vec::with_capacity(2);
    if pos.is_checkmate() {
        tags.push("Checkmate");
    } else if pos.is_stalemate() {
        tags.push("Stalemate");
    } else if pos.is_insufficient_material() {
        tags.push("Draw");
    } else if pos.is_check() {
        tags.push("Check");
    } else {
        tags.push(match pos.turn() {
            Color::White => "White to move",
            Color::Black => "Black to move",
        });
    }

    if current != tree.root() {
        if tree.is_on_main_line(current).unwrap_or(true) {
            tags.push("Main line");
        } else {
            tags.push("Variation");
        }
    }

    (title, tags.join(" · "))
}

/// Format `(fullmove_number, mover_color, san_plus_nags)` for a non-root node.
fn move_display_parts(tree: &GameTree, node: &GameNode) -> Option<(u32, Color, String)> {
    let parent_id = node.parent()?;
    let parent_pos = tree.node(parent_id)?.position();
    let incoming = node.incoming()?;
    let mut text = incoming.san.clone();
    for nag in &node.annotations().nags {
        if let Some(sym) = nag.symbol() {
            text.push_str(sym);
        } else {
            text.push_str(&format!(" ${}", nag.0));
        }
    }
    Some((parent_pos.fullmoves(), parent_pos.turn(), text))
}

fn node_has_comment(node: &GameNode) -> bool {
    !node.annotations().comment.trim().is_empty()
}

fn register_node_id(id_lookup: &mut HashMap<i32, NodeId>, id: NodeId) -> i32 {
    if let Ok(raw) = i32::try_from(id.raw()) {
        id_lookup.insert(raw, id);
        raw
    } else {
        -1
    }
}

fn build_main_line(
    tree: &GameTree,
    root: NodeId,
    current: NodeId,
    rows: &mut Vec<MoveRowKind>,
    id_lookup: &mut HashMap<i32, NodeId>,
) {
    let mut parent_id = root;

    while let Some(parent_node) = tree.node(parent_id) {
        let Some(&main_id) = parent_node.children().first() else {
            break;
        };
        let variations: Vec<NodeId> = parent_node.children().iter().skip(1).copied().collect();
        let Some(main_node) = tree.node(main_id) else {
            break;
        };
        let Some((move_no, mover_color, main_text)) = move_display_parts(tree, main_node) else {
            break;
        };
        register_node_id(id_lookup, main_id);

        let main_has_comment = node_has_comment(main_node);

        match mover_color {
            Color::White => {
                // If White's move has sibling variations, end the row with "..." and render those
                // variations immediately before Black's reply.
                if !variations.is_empty() {
                    rows.push(MoveRowKind::MainPair {
                        move_number: format!("{move_no}."),
                        white_text: main_text,
                        white_node: Some(main_id),
                        white_active: main_id == current,
                        white_has_comment: main_has_comment,
                        black_text: "...".to_string(),
                        black_node: None,
                        black_active: false,
                        black_has_comment: false,
                    });
                    for var_id in variations {
                        build_variation(tree, var_id, 1, current, rows, id_lookup);
                    }
                    parent_id = main_id;
                    continue;
                }

                // Pair White's move with Black's main reply if one exists.
                if let Some(&black_id) = main_node.children().first()
                    && let Some(black_node) = tree.node(black_id)
                    && let Some((_, Color::Black, black_text)) =
                        move_display_parts(tree, black_node)
                {
                    register_node_id(id_lookup, black_id);
                    let black_variations: Vec<NodeId> =
                        main_node.children().iter().skip(1).copied().collect();

                    rows.push(MoveRowKind::MainPair {
                        move_number: format!("{move_no}."),
                        white_text: main_text,
                        white_node: Some(main_id),
                        white_active: main_id == current,
                        white_has_comment: main_has_comment,
                        black_text,
                        black_node: Some(black_id),
                        black_active: black_id == current,
                        black_has_comment: node_has_comment(black_node),
                    });

                    for var_id in black_variations {
                        build_variation(tree, var_id, 1, current, rows, id_lookup);
                    }
                    parent_id = black_id;
                } else {
                    rows.push(MoveRowKind::MainPair {
                        move_number: format!("{move_no}."),
                        white_text: main_text,
                        white_node: Some(main_id),
                        white_active: main_id == current,
                        white_has_comment: main_has_comment,
                        black_text: String::new(),
                        black_node: None,
                        black_active: false,
                        black_has_comment: false,
                    });
                    parent_id = main_id;
                }
            }
            Color::Black => {
                // Black move starting a row (after a White-move variation or Black-to-move FEN).
                rows.push(MoveRowKind::MainPair {
                    move_number: format!("{move_no}."),
                    white_text: "...".to_string(),
                    white_node: None,
                    white_active: false,
                    white_has_comment: false,
                    black_text: main_text,
                    black_node: Some(main_id),
                    black_active: main_id == current,
                    black_has_comment: main_has_comment,
                });
                for var_id in variations {
                    build_variation(tree, var_id, 1, current, rows, id_lookup);
                }
                parent_id = main_id;
            }
        }
    }
}

fn build_variation(
    tree: &GameTree,
    start_id: NodeId,
    indent_level: u8,
    current: NodeId,
    rows: &mut Vec<MoveRowKind>,
    id_lookup: &mut HashMap<i32, NodeId>,
) {
    let mut pending_tokens: Vec<MoveTokenView> = Vec::new();
    let mut curr_id = Some(start_id);
    let mut force_move_number = true;
    let mut already_emitted_curr = false;

    while let Some(node_id) = curr_id {
        let Some(node) = tree.node(node_id) else {
            break;
        };

        if !already_emitted_curr {
            let Some((move_no, mover_color, san_text)) = move_display_parts(tree, node) else {
                break;
            };
            let raw_id = register_node_id(id_lookup, node_id);
            let token_text =
                format_variation_token(move_no, mover_color, &san_text, force_move_number);
            force_move_number = false;

            pending_tokens.push(MoveTokenView {
                node_id,
                raw_id,
                text: token_text,
                is_active: node_id == current,
                has_comment: node_has_comment(node),
            });
        }
        already_emitted_curr = false;

        let Some(&next_main) = node.children().first() else {
            break;
        };
        let sub_variations: Vec<NodeId> = node.children().iter().skip(1).copied().collect();

        if !sub_variations.is_empty() {
            // Emit the continuation move first so its sibling variations appear immediately after it.
            if let Some(next_node) = tree.node(next_main)
                && let Some((next_no, next_color, next_san)) = move_display_parts(tree, next_node)
            {
                let next_raw = register_node_id(id_lookup, next_main);
                let next_text =
                    format_variation_token(next_no, next_color, &next_san, force_move_number);
                pending_tokens.push(MoveTokenView {
                    node_id: next_main,
                    raw_id: next_raw,
                    text: next_text,
                    is_active: next_main == current,
                    has_comment: node_has_comment(next_node),
                });
                flush_wrapped_variation_tokens(indent_level, &mut pending_tokens, rows);

                let next_indent = indent_level.saturating_add(1);
                for sub_id in sub_variations {
                    build_variation(tree, sub_id, next_indent, current, rows, id_lookup);
                }

                // Resume inspection at `next_main` without re-emitting it so consecutive branches
                // off `next_main` are never skipped.
                curr_id = Some(next_main);
                already_emitted_curr = true;
                force_move_number = true;
                continue;
            }
        }

        curr_id = Some(next_main);
    }

    flush_wrapped_variation_tokens(indent_level, &mut pending_tokens, rows);
}

fn format_variation_token(
    move_no: u32,
    mover_color: Color,
    san_text: &str,
    force_move_number: bool,
) -> String {
    match mover_color {
        Color::White => format!("{move_no}. {san_text}"),
        Color::Black if force_move_number => format!("{move_no}... {san_text}"),
        Color::Black => san_text.to_string(),
    }
}

fn flush_wrapped_variation_tokens(
    indent_level: u8,
    tokens: &mut Vec<MoveTokenView>,
    rows: &mut Vec<MoveRowKind>,
) {
    if tokens.is_empty() {
        return;
    }

    let max_chars = BASE_VARIATION_LINE_CHARS
        .saturating_sub(usize::from(indent_level.saturating_sub(1)) * 3)
        .max(MIN_VARIATION_LINE_CHARS);

    let mut line: Vec<MoveTokenView> = Vec::new();
    let mut line_chars = 0usize;

    for tok in tokens.drain(..) {
        let tok_len = tok.text.chars().count();
        let added = if line.is_empty() {
            tok_len
        } else {
            tok_len + 2
        };

        if !line.is_empty() && line_chars + added > max_chars {
            rows.push(MoveRowKind::VariationLine {
                indent_level,
                tokens: std::mem::take(&mut line),
            });
            line_chars = tok_len;
            line.push(tok);
        } else {
            line_chars += added;
            line.push(tok);
        }
    }

    if !line.is_empty() {
        rows.push(MoveRowKind::VariationLine {
            indent_level,
            tokens: line,
        });
    }
}

/// One move of the running text. Which move is the current one is not part of it, so a step
/// through the game leaves the text and its line breaks alone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunningMoveView {
    pub raw_id: i32,
    pub text: String,
    /// Bracket of the variation that starts with this move, otherwise empty.
    pub opening: String,
    /// Brackets of all variations that end with this move.
    pub closing: String,
    pub is_main: bool,
    pub has_comment: bool,
}

/// Project all moves of `tree` in PGN order: variations stand in brackets after the move they
/// replace.
pub fn project_running_text(tree: &GameTree) -> Vec<RunningMoveView> {
    let mut moves = Vec::with_capacity(tree.len().saturating_sub(1));
    let root = tree.node(tree.root());
    if let Some(&first) = root.and_then(|root| root.children().first()) {
        push_running_line(tree, first, true, &mut moves);
    }
    moves
}

/// Append the line that starts with `first`, with the variations inside it.
fn push_running_line(
    tree: &GameTree,
    first: NodeId,
    is_main: bool,
    moves: &mut Vec<RunningMoveView>,
) {
    let mut next = Some(first);
    let mut force_move_number = true;

    while let Some(id) = next {
        let Some(node) = tree.node(id) else {
            return;
        };
        let Some((move_no, mover_color, san_text)) = move_display_parts(tree, node) else {
            return;
        };
        moves.push(RunningMoveView {
            raw_id: i32::try_from(id.raw()).unwrap_or(-1),
            text: format_variation_token(move_no, mover_color, &san_text, force_move_number),
            opening: String::new(),
            closing: String::new(),
            is_main,
            has_comment: node_has_comment(node),
        });
        force_move_number = false;

        // The first move of a variation is itself one of the alternatives, which the line around
        // it lists.
        let siblings = node
            .parent()
            .filter(|_| is_main || id != first)
            .and_then(|parent| tree.node(parent))
            .map_or(&[][..], GameNode::children);
        for &variation in siblings.iter().skip(1) {
            let start = moves.len();
            push_running_line(tree, variation, false, moves);
            if let Some(opening_move) = moves.get_mut(start) {
                opening_move.opening.push('(');
                if let Some(closing_move) = moves.last_mut() {
                    closing_move.closing.push(')');
                }
                force_move_number = true;
            }
        }
        next = node.children().first().copied();
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use luft_core::Nag;

    use super::*;
    use crate::action::Action;

    fn collect_all_row_node_ids(view: &MoveListView) -> Vec<NodeId> {
        let mut ids = Vec::new();
        for row in &view.rows {
            match &row.kind {
                MoveRowKind::MainPair {
                    white_node,
                    black_node,
                    ..
                } => {
                    if let Some(id) = *white_node {
                        ids.push(id);
                    }
                    if let Some(id) = *black_node {
                        ids.push(id);
                    }
                }
                MoveRowKind::VariationLine { tokens, .. } => {
                    ids.extend(tokens.iter().map(|t| t.node_id));
                }
            }
        }
        ids
    }

    #[test]
    fn empty_game_projects_start_position_header_and_zero_rows() {
        let state = AppState::new();
        let view = project_move_list(&state);
        assert!(view.rows.is_empty());
        assert!(view.is_at_root);
        assert!(!view.can_go_back);
        assert!(!view.can_go_forward);
        assert_eq!(view.status_title, "Start position");
        assert_eq!(view.status_subtitle, "White to move");
        assert_eq!(view.active_row_index, None);
        assert_eq!(view.resolve_raw_id(0), Some(state.tree().root()));
    }

    #[test]
    fn nested_variations_project_all_nodes_once_with_indentation_and_active_tracking() {
        let mut state = AppState::new();
        // 1. e4 e5 2. Nf3 Nc6
        //    (1... c5 2. Nf3 d6
        //       (2... Nc6 3. d4))
        //    (1... e6 2. d4)
        state.apply(Action::PlaySanMove("e4".to_string()));
        let e4 = state.current_node_id();
        state.apply(Action::SetMoveNag(Some(Nag::GOOD)));
        state.apply(Action::PlaySanMove("e5".to_string()));
        let e5 = state.current_node_id();
        state.apply(Action::PlaySanMove("Nf3".to_string()));
        let nf3_main = state.current_node_id();
        state.apply(Action::PlaySanMove("Nc6".to_string()));
        let nc6_main = state.current_node_id();

        // Sicilian variation with nested sub-variation.
        state.apply(Action::SelectNode(e4));
        state.apply(Action::PlaySanMove("c5".to_string()));
        let c5 = state.current_node_id();
        state.apply(Action::PlaySanMove("Nf3".to_string()));
        let nf3_sic = state.current_node_id();
        state.apply(Action::PlaySanMove("d6".to_string()));
        let d6_sic = state.current_node_id();
        state.apply(Action::SelectNode(nf3_sic));
        state.apply(Action::PlaySanMove("Nc6".to_string()));
        let nc6_sub = state.current_node_id();
        state.apply(Action::PlaySanMove("d4".to_string()));
        let d4_sub = state.current_node_id();

        // French variation.
        state.apply(Action::SelectNode(e4));
        state.apply(Action::PlaySanMove("e6".to_string()));
        let e6 = state.current_node_id();
        state.apply(Action::PlaySanMove("d4".to_string()));
        let d4_fr = state.current_node_id();

        // Select deep sub-variation node `d4_sub` and verify projection.
        state.apply(Action::SelectNode(d4_sub));
        let view = project_move_list(&state);
        assert!(!view.is_at_root);
        assert!(view.can_go_back);
        assert!(!view.can_go_forward);
        assert_eq!(view.status_title, "3. d4");
        assert!(view.status_subtitle.contains("Variation"));

        // Every non-root node in the tree appears exactly once.
        let ids = collect_all_row_node_ids(&view);
        let unique: HashSet<NodeId> = ids.iter().copied().collect();
        assert_eq!(ids.len(), state.tree().len() - 1);
        assert_eq!(unique.len(), ids.len());
        for expected in [
            e4, e5, nf3_main, nc6_main, c5, nf3_sic, d6_sic, nc6_sub, d4_sub, e6, d4_fr,
        ] {
            assert!(unique.contains(&expected));
            assert_eq!(view.resolve_raw_id(expected.raw() as i32), Some(expected));
        }

        // Row 0: `1. e4! e5`.
        match &view.rows[0].kind {
            MoveRowKind::MainPair {
                move_number,
                white_text,
                black_text,
                ..
            } => {
                assert_eq!(move_number, "1.");
                assert_eq!(white_text, "e4!");
                assert_eq!(black_text, "e5");
            }
            other => panic!("expected MainPair for row 0, got {other:?}"),
        }

        // Row 1: depth-1 Sicilian variation `1... c5 2. Nf3 d6`.
        match &view.rows[1].kind {
            MoveRowKind::VariationLine {
                indent_level,
                tokens,
            } => {
                assert_eq!(*indent_level, 1);
                let texts: Vec<&str> = tokens.iter().map(|t| t.text.as_str()).collect();
                assert_eq!(texts, vec!["1... c5", "2. Nf3", "d6"]);
            }
            other => panic!("expected depth-1 VariationLine, got {other:?}"),
        }

        // Row 2: depth-2 nested sub-variation `2... Nc6 3. d4` with `3. d4` active.
        match &view.rows[2].kind {
            MoveRowKind::VariationLine {
                indent_level,
                tokens,
            } => {
                assert_eq!(*indent_level, 2);
                let texts: Vec<&str> = tokens.iter().map(|t| t.text.as_str()).collect();
                assert_eq!(texts, vec!["2... Nc6", "3. d4"]);
                assert!(!tokens[0].is_active);
                assert!(tokens[1].is_active);
            }
            other => panic!("expected depth-2 VariationLine, got {other:?}"),
        }
        assert_eq!(view.active_row_index, Some(2));
        assert_eq!(
            view.active_scroll_target(),
            (
                MAIN_ROW_HEIGHT_PX + VARIATION_ROW_HEIGHT_PX,
                VARIATION_ROW_HEIGHT_PX
            )
        );

        // Row 3: depth-1 French variation `1... e6 2. d4`.
        match &view.rows[3].kind {
            MoveRowKind::VariationLine {
                indent_level,
                tokens,
            } => {
                assert_eq!(*indent_level, 1);
                let texts: Vec<&str> = tokens.iter().map(|t| t.text.as_str()).collect();
                assert_eq!(texts, vec!["1... e6", "2. d4"]);
            }
            other => panic!("expected depth-1 French VariationLine, got {other:?}"),
        }

        // Row 4: `2. Nf3 Nc6`.
        match &view.rows[4].kind {
            MoveRowKind::MainPair {
                move_number,
                white_text,
                black_text,
                ..
            } => {
                assert_eq!(move_number, "2.");
                assert_eq!(white_text, "Nf3");
                assert_eq!(black_text, "Nc6");
            }
            other => panic!("expected MainPair for move 2, got {other:?}"),
        }
    }

    #[test]
    fn white_move_variation_splits_pair_and_custom_black_fen_uses_true_move_numbers() {
        // White-move variation: 1. e4 (1. d4 d5) 1... e5.
        let mut state = AppState::new();
        state.apply(Action::PlaySanMove("e4".to_string()));
        state.apply(Action::PlaySanMove("e5".to_string()));
        state.apply(Action::FirstMove);
        state.apply(Action::PlaySanMove("d4".to_string()));
        state.apply(Action::PlaySanMove("d5".to_string()));

        let view = project_move_list(&state);
        assert_eq!(view.rows.len(), 3);
        match &view.rows[0].kind {
            MoveRowKind::MainPair {
                move_number,
                white_text,
                black_text,
                black_node,
                ..
            } => {
                assert_eq!(move_number, "1.");
                assert_eq!(white_text, "e4");
                assert_eq!(black_text, "...");
                assert_eq!(*black_node, None);
            }
            other => panic!("expected split White row, got {other:?}"),
        }
        assert!(matches!(
            view.rows[1].kind,
            MoveRowKind::VariationLine {
                indent_level: 1,
                ..
            }
        ));
        match &view.rows[2].kind {
            MoveRowKind::MainPair {
                move_number,
                white_text,
                white_node,
                black_text,
                ..
            } => {
                assert_eq!(move_number, "1.");
                assert_eq!(white_text, "...");
                assert_eq!(*white_node, None);
                assert_eq!(black_text, "e5");
            }
            other => panic!("expected resumed Black row, got {other:?}"),
        }

        // Custom FEN with Black to move on move 17.
        state.apply(Action::ApplySmartPaste(
            "rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR b KQkq - 0 17".to_string(),
        ));
        state.apply(Action::PlaySanMove("c5".to_string()));
        state.apply(Action::PlaySanMove("Nf3".to_string()));

        let fen_view = project_move_list(&state);
        assert_eq!(fen_view.rows.len(), 2);
        match &fen_view.rows[0].kind {
            MoveRowKind::MainPair {
                move_number,
                white_text,
                black_text,
                ..
            } => {
                assert_eq!(move_number, "17.");
                assert_eq!(white_text, "...");
                assert_eq!(black_text, "c5");
            }
            other => panic!("expected 17... c5 row, got {other:?}"),
        }
        match &fen_view.rows[1].kind {
            MoveRowKind::MainPair {
                move_number,
                white_text,
                black_text,
                ..
            } => {
                assert_eq!(move_number, "18.");
                assert_eq!(white_text, "Nf3");
                assert_eq!(black_text, "");
            }
            other => panic!("expected 18. Nf3 row, got {other:?}"),
        }
    }

    #[test]
    fn long_variation_wraps_across_multiple_rows_without_losing_moves() {
        let mut state = AppState::new();
        state.apply(Action::PlaySanMove("e4".to_string()));
        state.apply(Action::FirstMove);

        // Long variation starting at 1. d4 (8 plies).
        for san in ["d4", "d5", "c4", "e6", "Nc3", "Nf6", "Bg5", "Be7"] {
            state.apply(Action::PlaySanMove(san.to_string()));
        }

        let view = project_move_list(&state);
        let var_rows: Vec<_> = view
            .rows
            .iter()
            .filter(|r| matches!(r.kind, MoveRowKind::VariationLine { .. }))
            .collect();
        assert!(
            var_rows.len() >= 2,
            "expected long variation to wrap onto multiple lines"
        );
        // All 9 non-root moves (e4 + 8 variation plies) present.
        assert_eq!(collect_all_row_node_ids(&view).len(), 9);
    }

    #[test]
    fn consecutive_branch_points_inside_variation_preserve_every_node() {
        let mut state = AppState::new();
        state.apply(Action::PlaySanMove("e4".to_string()));
        let e4 = state.current_node_id();
        state.apply(Action::PlaySanMove("e5".to_string()));

        // Variation: 1... c5 2. Nf3 d6 (2... Nc6) 3. d4 (3. Bb5+)
        state.apply(Action::SelectNode(e4));
        state.apply(Action::PlaySanMove("c5".to_string()));
        state.apply(Action::PlaySanMove("Nf3".to_string()));
        let nf3 = state.current_node_id();
        state.apply(Action::PlaySanMove("d6".to_string()));
        let d6 = state.current_node_id();
        state.apply(Action::PlaySanMove("d4".to_string()));
        state.apply(Action::SelectNode(d6));
        state.apply(Action::PlaySanMove("Bb5+".to_string()));
        let bb5 = state.current_node_id();
        state.apply(Action::SelectNode(nf3));
        state.apply(Action::PlaySanMove("Nc6".to_string()));

        let view = project_move_list(&state);
        let ids = collect_all_row_node_ids(&view);
        let unique: HashSet<NodeId> = ids.iter().copied().collect();
        assert_eq!(ids.len(), state.tree().len() - 1);
        assert_eq!(unique.len(), ids.len());
        assert!(unique.contains(&bb5));
    }

    #[test]
    fn move_list_projects_comment_indicators_current_comment_and_move_nag() {
        let mut state = AppState::new();
        state.apply(Action::SetComment("Opening note".to_string()));
        let root_view = project_move_list(&state);
        assert_eq!(root_view.current_comment, "Opening note");
        assert_eq!(root_view.current_move_nag, None);

        state.apply(Action::PlaySanMove("e4".to_string()));
        let e4 = state.current_node_id();
        state.apply(Action::SetComment("Best by test".to_string()));
        state.apply(Action::SetMoveNag(Some(Nag::GOOD)));
        state.apply(Action::PlaySanMove("e5".to_string()));
        state.apply(Action::SetComment("   ".to_string())); // whitespace only

        state.apply(Action::SelectNode(e4));
        state.apply(Action::PlaySanMove("c5".to_string()));
        state.apply(Action::SetComment("Sicilian".to_string()));
        state.apply(Action::SetMoveNag(Some(Nag::INTERESTING)));

        let var_view = project_move_list(&state);
        assert_eq!(var_view.current_comment, "Sicilian");
        assert_eq!(var_view.current_move_nag, Some(Nag::INTERESTING));

        match &var_view.rows[0].kind {
            MoveRowKind::MainPair {
                white_text,
                white_has_comment,
                black_has_comment,
                ..
            } => {
                assert_eq!(white_text, "e4!");
                assert!(*white_has_comment);
                assert!(!*black_has_comment);
            }
            other => panic!("expected MainPair for row 0, got {other:?}"),
        }

        match &var_view.rows[1].kind {
            MoveRowKind::VariationLine { tokens, .. } => {
                assert_eq!(tokens[0].text, "1... c5!?");
                assert!(tokens[0].has_comment);
            }
            other => panic!("expected VariationLine for row 1, got {other:?}"),
        }
    }
    /// The running text as one string, like the user reads it.
    fn running_text(state: &AppState) -> String {
        let moves = project_running_text(state.tree());
        let words: Vec<String> = moves
            .iter()
            .map(|m| format!("{}{}{}", m.opening, m.text, m.closing))
            .collect();
        words.join(" ")
    }

    fn pasted(pgn: &str) -> AppState {
        let mut state = AppState::new();
        state.apply(Action::ApplySmartPaste(pgn.to_owned()));
        assert!(state.tree().len() > 1, "{pgn}");
        state
    }

    #[test]
    fn running_text_puts_nested_variations_in_brackets_with_their_move_numbers() {
        assert_eq!(running_text(&AppState::new()), "");

        for text in [
            "1. e4",
            "1. e4 e5 2. Nf3 Nc6",
            // An alternative to White's or Black's first move, and to the last one.
            "1. e4 (1. d4 d5) 1... e5 2. Nf3",
            "1. e4 e5 (1... c5) 2. Nf3 (2. Nc3)",
            // Two alternatives to the same move.
            "1. e4 e5 (1... c5 2. Nf3) (1... e6 2. d4 d5) 2. Nf3 Nc6",
            // Variations in variations: closed inside, at the end, and two at the same move.
            "1. e4 e5 (1... c5 2. Nf3 (2. Nc3 Nc6) 2... d6 3. d4) 2. Nf3",
            "1. e4 e5 (1... c5 2. Nf3 d6 (2... Nc6 3. d4 (3. Bb5))) 2. Nf3",
            "1. e4 (1. d4 d5 2. c4 (2. Nf3 Nf6) (2. Bf4 c5 (2... Nf6)) 2... e6) 1... e5",
        ] {
            assert_eq!(running_text(&pasted(&format!("{text} *"))), text);
        }

        // A position with Black to move keeps its number.
        let mut state = AppState::new();
        state.apply(Action::ApplySmartPaste(
            "rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR b KQkq - 0 17".to_owned(),
        ));
        for san in ["c5", "Nf3", "d6"] {
            state.apply(Action::PlaySanMove(san.to_owned()));
        }
        assert_eq!(running_text(&state), "17... c5 18. Nf3 d6");
    }

    #[test]
    fn running_text_has_every_move_once_in_the_order_of_the_saved_file() {
        for fixture in ["retry_check.pgn", "lichess_game.pgn", "lichess_study.pgn"] {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../tests/fixtures")
                .join(fixture);
            let state = pasted(&std::fs::read_to_string(path).expect("read fixture"));
            let tree = state.tree();
            let moves = project_running_text(tree);
            assert_eq!(moves.len(), tree.len() - 1, "{fixture}");
            let view = project_move_list(&state);
            let ids: HashSet<NodeId> = moves
                .iter()
                .map(|m| view.resolve_raw_id(m.raw_id).expect("known move"))
                .collect();
            assert_eq!(ids.len(), moves.len(), "{fixture}");
            for m in &moves {
                let id = view.resolve_raw_id(m.raw_id).expect("known move");
                assert_eq!(m.is_main, tree.is_on_main_line(id).expect("in the tree"));
            }

            // Without move numbers, which follow other rules around comments in a file.
            let words = |text: &str| -> Vec<String> {
                text.replace('(', " ( ")
                    .replace(')', " ) ")
                    .split_whitespace()
                    .filter(|word| !word.ends_with('.') && !word.starts_with('$'))
                    .map(|word| match word {
                        "(" | ")" => word,
                        // Without check, mate, and NAG signs.
                        _ => word.trim_end_matches(|c: char| !c.is_alphanumeric()),
                    })
                    .map(str::to_owned)
                    .collect()
            };
            let saved = luft_core::serialize_pgn(tree);
            let (_, movetext) = saved.split_once("\n\n").expect("headers");
            let without_comments: String = movetext
                .split('{')
                .map(|part| part.split_once('}').map_or(part, |(_, rest)| rest))
                .collect();
            let mut saved_words = words(&without_comments);
            saved_words.pop(); // The result.
            assert_eq!(words(&running_text(&state)), saved_words, "{fixture}");
        }
    }

    #[test]
    fn running_text_marks_the_main_line_comments_and_nags() {
        let state =
            pasted("1. e4! e5 $14 (1... c5?! { Sicilian } 2. Nf3) 2. Nf3 { [%eval 0.3] } *");
        let moves = project_running_text(state.tree());
        let marks: Vec<(&str, bool, bool)> = moves
            .iter()
            .map(|m| (m.text.as_str(), m.is_main, m.has_comment))
            .collect();
        assert_eq!(marks[0], ("1. e4!", true, false));
        assert!(marks[1].0.starts_with("e5") && marks[1].0.len() > 2);
        assert_eq!(marks[2], ("1... c5?!", false, true));
        assert_eq!(marks[3], ("2. Nf3", false, false));
        assert_eq!(marks[4], ("2. Nf3", true, false));
    }
}

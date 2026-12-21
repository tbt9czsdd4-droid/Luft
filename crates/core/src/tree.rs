//! Arena-backed chess game tree with stable `NodeId`s, nested variations,
//! navigation helpers, and per-node annotations.

use std::fmt;
use std::sync::Arc;

use shakmaty::{CastlingMode, Move, Outcome, Role, Square};

use crate::annotations::NodeAnnotations;
use crate::chess::{MoveRecord, PositionState};
use crate::error::CoreError;

/// Stable identifier for a node in a [`GameTree`].
///
/// IDs never shift across move additions, variation promotions, or deletions,
/// and deleted IDs are never reused within a tree so external caches (e.g.
/// per-node engine analysis) and UI selections remain valid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NodeId(u32);

impl NodeId {
    /// Numeric value of this identifier (useful for diagnostics and deterministic tests).
    pub const fn raw(self) -> u32 {
        self.0
    }
}

impl fmt::Display for NodeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{}", self.0)
    }
}

/// A single position node in a [`GameTree`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameNode {
    id: NodeId,
    parent: Option<NodeId>,
    ply: u32,
    incoming: Option<MoveRecord>,
    position: PositionState,
    children: Vec<NodeId>,
    annotations: NodeAnnotations,
}

impl GameNode {
    pub const fn id(&self) -> NodeId {
        self.id
    }

    pub const fn parent(&self) -> Option<NodeId> {
        self.parent
    }

    /// Number of half-moves (plies) from the tree's root position (`0` for root).
    pub const fn ply(&self) -> u32 {
        self.ply
    }

    /// Move that led from `parent` to this node (`None` for the root node).
    pub const fn incoming(&self) -> Option<&MoveRecord> {
        self.incoming.as_ref()
    }

    /// Board position at this node.
    pub const fn position(&self) -> &PositionState {
        &self.position
    }

    /// Child node IDs: `children[0]` is this line's continuation; `children[1..]` are variations.
    pub fn children(&self) -> &[NodeId] {
        &self.children
    }

    /// Per-node comments, NAGs, and user board drawings.
    pub const fn annotations(&self) -> &NodeAnnotations {
        &self.annotations
    }
}

/// A chess game tree supporting arbitrary nested variations, stable `NodeId`s,
/// Chess960-ready positions/moves, PGN header pairs, and per-node annotations.
///
/// Nodes are shared copy-on-write, so cloning a tree as an undo snapshot costs one pointer per
/// node and later edits only copy the nodes they touch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameTree {
    root: NodeId,
    root_fen: Option<String>,
    castling_mode: CastlingMode,
    headers: Vec<(String, String)>,
    result: Option<Outcome>,
    nodes: Vec<Option<Arc<GameNode>>>,
    live_count: usize,
}

impl Default for GameTree {
    fn default() -> Self {
        Self::new()
    }
}

impl GameTree {
    /// Create a new game starting from the standard chess initial position.
    pub fn new() -> Self {
        Self::from_position(PositionState::initial(), None)
    }

    /// Create a new game starting from a custom FEN (or Chess960 X-FEN / Shredder-FEN).
    pub fn from_fen(fen: &str, castling_mode: CastlingMode) -> Result<Self, CoreError> {
        let position = PositionState::from_fen(fen, castling_mode)?;
        Ok(Self::from_position_state(position))
    }

    /// Create a new game starting from an already-validated [`PositionState`].
    pub fn from_position_state(position: PositionState) -> Self {
        let normalized_fen = position.to_fen();
        let is_standard_start = position.castling_mode() == CastlingMode::Standard
            && position == PositionState::initial();
        let root_fen = if is_standard_start {
            None
        } else {
            Some(normalized_fen)
        };
        Self::from_position(position, root_fen)
    }

    fn from_position(position: PositionState, root_fen: Option<String>) -> Self {
        let root = NodeId(0);
        let castling_mode = position.castling_mode();
        let root_node = GameNode {
            id: root,
            parent: None,
            ply: 0,
            incoming: None,
            position,
            children: Vec::new(),
            annotations: NodeAnnotations::default(),
        };
        Self {
            root,
            root_fen,
            castling_mode,
            headers: Vec::new(),
            result: None,
            nodes: vec![Some(Arc::new(root_node))],
            live_count: 1,
        }
    }

    pub const fn root(&self) -> NodeId {
        self.root
    }

    /// `None` if the tree starts from standard `startpos`, or `Some(fen)` for a custom root FEN.
    pub fn root_fen(&self) -> Option<&str> {
        self.root_fen.as_deref()
    }

    pub const fn castling_mode(&self) -> CastlingMode {
        self.castling_mode
    }

    /// Number of live (non-deleted) nodes in the tree, including the root.
    pub const fn len(&self) -> usize {
        self.live_count
    }

    /// Always `false` since a `GameTree` always contains at least its root node.
    pub const fn is_empty(&self) -> bool {
        self.live_count == 0
    }

    /// PGN header tag pairs (e.g. `("White", "Carlsen")`).
    pub fn headers(&self) -> &[(String, String)] {
        &self.headers
    }

    /// Set or insert a PGN header tag value.
    pub fn set_header(&mut self, key: impl Into<String>, value: impl Into<String>) {
        let key = key.into();
        let value = value.into();
        if let Some((_, existing)) = self.headers.iter_mut().find(|(k, _)| *k == key) {
            *existing = value;
        } else {
            self.headers.push((key, value));
        }
    }

    /// Look up a PGN header tag value by exact key.
    pub fn header(&self, key: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    /// PGN game termination marker (`1-0`, `0-1`, `1/2-1/2`, or `*`), if recorded.
    pub const fn result(&self) -> Option<Outcome> {
        self.result
    }

    /// Set the PGN game termination marker.
    pub fn set_result(&mut self, result: Option<Outcome>) {
        self.result = result;
    }

    /// Serialize this game tree to a standard PGN string.
    pub fn to_pgn(&self) -> String {
        crate::pgn::serialize_pgn(self)
    }

    /// Returns true if `id` refers to a live node in this tree.
    pub fn contains(&self, id: NodeId) -> bool {
        self.node(id).is_some()
    }

    /// Borrow a live node by its stable `NodeId`.
    pub fn node(&self, id: NodeId) -> Option<&GameNode> {
        self.nodes.get(id.0 as usize).and_then(Option::as_deref)
    }

    fn node_checked(&self, id: NodeId) -> Result<&GameNode, CoreError> {
        self.node(id).ok_or(CoreError::InvalidNodeId(id))
    }

    fn node_mut_checked(&mut self, id: NodeId) -> Result<&mut GameNode, CoreError> {
        self.nodes
            .get_mut(id.0 as usize)
            .and_then(Option::as_mut)
            .map(Arc::make_mut)
            .ok_or(CoreError::InvalidNodeId(id))
    }

    /// Borrow a node's annotations.
    pub fn annotations(&self, id: NodeId) -> Result<&NodeAnnotations, CoreError> {
        Ok(&self.node_checked(id)?.annotations)
    }

    /// Mutably borrow a node's annotations (comments, NAGs, user drawings).
    pub fn annotations_mut(&mut self, id: NodeId) -> Result<&mut NodeAnnotations, CoreError> {
        Ok(&mut self.node_mut_checked(id)?.annotations)
    }

    /// Play `mv` from `parent`.
    ///
    /// If `parent` already has a child with the exact same `Move`, returns that
    /// existing child's `NodeId` without creating a duplicate variation.
    /// Otherwise appends a new child (becoming the main continuation if `parent`
    /// had no children, or a new variation if `parent` already had children).
    pub fn add_move(&mut self, parent: NodeId, mv: Move) -> Result<NodeId, CoreError> {
        let (existing, parent_pos, parent_ply) = {
            let parent_node = self.node_checked(parent)?;
            let existing = parent_node.children.iter().copied().find(|&child_id| {
                self.node(child_id)
                    .and_then(GameNode::incoming)
                    .is_some_and(|rec| rec.mv == mv)
            });
            (existing, parent_node.position.clone(), parent_node.ply)
        };

        if let Some(child_id) = existing {
            return Ok(child_id);
        }

        let (next_pos, record) = parent_pos.play(mv)?;
        Ok(self.push_child_node(parent, parent_ply, next_pos, record))
    }

    /// Play a `Move` already validated as legal at `parent` (e.g. from `San::to_move` during PGN
    /// parsing), reusing an existing identical child or appending a new node without re-checking
    /// move legality.
    pub(crate) fn add_legal_move(&mut self, parent: NodeId, mv: Move) -> Result<NodeId, CoreError> {
        let (existing, parent_ply) = {
            let parent_node = self.node_checked(parent)?;
            let existing = parent_node.children.iter().copied().find(|&child_id| {
                self.node(child_id)
                    .and_then(GameNode::incoming)
                    .is_some_and(|rec| rec.mv == mv)
            });
            (existing, parent_node.ply)
        };

        if let Some(child_id) = existing {
            return Ok(child_id);
        }

        let (next_pos, record) = self.node_checked(parent)?.position.play_legal_unchecked(mv);
        Ok(self.push_child_node(parent, parent_ply, next_pos, record))
    }

    fn push_child_node(
        &mut self,
        parent: NodeId,
        parent_ply: u32,
        position: PositionState,
        record: MoveRecord,
    ) -> NodeId {
        let new_id = NodeId(self.nodes.len() as u32);
        let new_node = GameNode {
            id: new_id,
            parent: Some(parent),
            ply: parent_ply + 1,
            incoming: Some(record),
            position,
            children: Vec::new(),
            annotations: NodeAnnotations::default(),
        };

        self.nodes.push(Some(Arc::new(new_node)));
        self.live_count += 1;
        // INVARIANT: `parent` was validated by the caller before pushing.
        if let Some(parent_node) = self
            .nodes
            .get_mut(parent.0 as usize)
            .and_then(Option::as_mut)
            .map(Arc::make_mut)
        {
            parent_node.children.push(new_id);
        }

        new_id
    }

    /// Resolve a UI click/drag `(from, to, promotion)` at `parent` and add/select the move.
    pub fn add_move_from_ui(
        &mut self,
        parent: NodeId,
        from: Square,
        to: Square,
        promotion: Option<Role>,
    ) -> Result<NodeId, CoreError> {
        let mv = self
            .node_checked(parent)?
            .position
            .resolve_ui_move(from, to, promotion)?;
        self.add_move(parent, mv)
    }

    /// Parse a UCI move string at `parent` and add/select the move.
    pub fn add_uci_move(&mut self, parent: NodeId, uci: &str) -> Result<NodeId, CoreError> {
        let mv = self.node_checked(parent)?.position.parse_uci(uci)?;
        self.add_move(parent, mv)
    }

    /// Parse a SAN move string at `parent` and add/select the move.
    pub fn add_san_move(&mut self, parent: NodeId, san: &str) -> Result<NodeId, CoreError> {
        let mv = self.node_checked(parent)?.position.parse_san(san)?;
        self.add_move(parent, mv)
    }

    /// Return `(index, sibling_count)` of `id` within its parent's children, or `None` for root.
    pub fn sibling_info(&self, id: NodeId) -> Result<Option<(usize, usize)>, CoreError> {
        let node = self.node_checked(id)?;
        let Some(parent_id) = node.parent else {
            return Ok(None);
        };
        let parent = self.node_checked(parent_id)?;
        let idx = parent.children.iter().position(|&c| c == id);
        Ok(idx.map(|i| (i, parent.children.len())))
    }

    /// Returns true if every step from `root` to `id` follows `children[0]`.
    pub fn is_on_main_line(&self, id: NodeId) -> Result<bool, CoreError> {
        let mut curr = self.node_checked(id)?;
        while let Some(parent_id) = curr.parent {
            let parent = self.node_checked(parent_id)?;
            if parent.children.first().copied() != Some(curr.id) {
                return Ok(false);
            }
            curr = parent;
        }
        Ok(true)
    }

    /// Return the nearest ancestor of `id` (including `id` itself) that diverges as a
    /// non-main variation (`index > 0` in its parent's `children`), or `None` if on the main line.
    pub fn variation_entry(&self, id: NodeId) -> Result<Option<NodeId>, CoreError> {
        let mut curr = self.node_checked(id)?;
        while let Some(parent_id) = curr.parent {
            let parent = self.node_checked(parent_id)?;
            if parent.children.first().copied() != Some(curr.id) {
                return Ok(Some(curr.id));
            }
            curr = parent;
        }
        Ok(None)
    }

    /// Promote the variation containing `id` up by one sibling slot (`Ctrl+Up`).
    ///
    /// Finds the variation's entry node (nearest non-main ancestor, or `id` itself)
    /// and swaps it one position earlier in its parent's `children`. Returns `Ok(true)`
    /// if the tree changed, or `Ok(false)` if `id` is already on the main line.
    pub fn promote_variation(&mut self, id: NodeId) -> Result<bool, CoreError> {
        let Some(entry_id) = self.variation_entry(id)? else {
            return Ok(false);
        };
        let Some(parent_id) = self.node_checked(entry_id)?.parent else {
            return Ok(false);
        };
        let parent = self.node_mut_checked(parent_id)?;
        if let Some(idx) = parent.children.iter().position(|&c| c == entry_id)
            && idx > 0
        {
            parent.children.swap(idx, idx - 1);
            return Ok(true);
        }
        Ok(false)
    }

    /// Promote the line containing `id` all the way to the game's main line (`Ctrl+L`).
    ///
    /// Works for arbitrarily nested variations: every branch point along the path from
    /// `root` to `id` moves the branch leading to `id` to `children[0]`, preserving the
    /// relative order of other siblings. All `NodeId`s stay unchanged.
    pub fn promote_to_main_line(&mut self, id: NodeId) -> Result<bool, CoreError> {
        let path = self.path_to_node(id)?;
        let mut changed = false;

        for pair in path.windows(2) {
            let parent_id = pair[0];
            let child_id = pair[1];
            let parent = self.node_mut_checked(parent_id)?;
            if let Some(idx) = parent.children.iter().position(|&c| c == child_id)
                && idx > 0
            {
                parent.children.remove(idx);
                parent.children.insert(0, child_id);
                changed = true;
            }
        }

        Ok(changed)
    }

    /// Delete `id` and its entire descendant subtree (`Ctrl+Backspace`), returning its parent `NodeId`.
    ///
    /// Surviving nodes keep their exact `NodeId`s; deleted IDs are tombstoned and never reused.
    pub fn delete_subtree(&mut self, id: NodeId) -> Result<NodeId, CoreError> {
        let node = self.node_checked(id)?;
        let Some(parent_id) = node.parent else {
            return Err(CoreError::CannotDeleteRoot);
        };

        let parent = self.node_mut_checked(parent_id)?;
        parent.children.retain(|&c| c != id);

        let mut stack = vec![id];
        while let Some(curr_id) = stack.pop() {
            if let Some(slot) = self.nodes.get_mut(curr_id.0 as usize)
                && let Some(removed) = slot.take()
            {
                self.live_count = self.live_count.saturating_sub(1);
                stack.extend_from_slice(&removed.children);
            }
        }

        Ok(parent_id)
    }

    /// Replace this tree with `snapshot` (an earlier or later clone of it), returning the tree
    /// as it was before the call.
    ///
    /// Every `NodeId` handed out by either version stays reserved: a move added after restoring
    /// gets a fresh ID, so caches keyed by `NodeId` can never describe a different position.
    pub fn restore(&mut self, mut snapshot: Self) -> Self {
        if snapshot.nodes.len() < self.nodes.len() {
            snapshot.nodes.resize(self.nodes.len(), None);
        }
        std::mem::replace(self, snapshot)
    }

    /// Parent node (`Left`), or `None` at the root.
    pub fn parent(&self, id: NodeId) -> Result<Option<NodeId>, CoreError> {
        Ok(self.node_checked(id)?.parent)
    }

    /// Main continuation child (`Right`), i.e. `children[0]`, or `None` at a leaf.
    pub fn main_child(&self, id: NodeId) -> Result<Option<NodeId>, CoreError> {
        Ok(self.node_checked(id)?.children.first().copied())
    }

    /// Follow `children[0]` from `id` to the end of its line (`End`).
    pub fn end_of_line(&self, id: NodeId) -> Result<NodeId, CoreError> {
        let mut curr = id;
        while let Some(next) = self.node_checked(curr)?.children.first().copied() {
            curr = next;
        }
        Ok(curr)
    }

    /// Previous sibling variation at the same move (`Up`), if any.
    pub fn prev_variation(&self, id: NodeId) -> Result<Option<NodeId>, CoreError> {
        let Some(parent_id) = self.node_checked(id)?.parent else {
            return Ok(None);
        };
        let parent = self.node_checked(parent_id)?;
        let Some(idx) = parent.children.iter().position(|&c| c == id) else {
            return Ok(None);
        };
        if idx > 0 {
            Ok(Some(parent.children[idx - 1]))
        } else {
            Ok(None)
        }
    }

    /// Next sibling variation at the same move (`Down`), if any.
    pub fn next_variation(&self, id: NodeId) -> Result<Option<NodeId>, CoreError> {
        let Some(parent_id) = self.node_checked(id)?.parent else {
            return Ok(None);
        };
        let parent = self.node_checked(parent_id)?;
        let Some(idx) = parent.children.iter().position(|&c| c == id) else {
            return Ok(None);
        };
        Ok(parent.children.get(idx + 1).copied())
    }

    /// Return the branching parent position where the current variation diverged (`Backspace`),
    /// or `None` if `id` is already on the main line.
    pub fn variation_branch_point(&self, id: NodeId) -> Result<Option<NodeId>, CoreError> {
        let Some(entry_id) = self.variation_entry(id)? else {
            return Ok(None);
        };
        Ok(self.node_checked(entry_id)?.parent)
    }

    /// Walk up from `id` to the nearest ancestor on the game's main line (`Ctrl+R`).
    ///
    /// Returns `id` itself if `id` is already on the main line.
    pub fn main_line_ancestor(&self, id: NodeId) -> Result<NodeId, CoreError> {
        let path = self.path_to_node(id)?;
        let mut last_main = self.root;
        for pair in path.windows(2) {
            let parent_id = pair[0];
            let child_id = pair[1];
            let parent = self.node_checked(parent_id)?;
            if parent.children.first().copied() == Some(child_id) {
                last_main = child_id;
            } else {
                break;
            }
        }
        Ok(last_main)
    }

    /// Full ordered path of `NodeId`s from `root` to `id` (inclusive).
    pub fn path_to_node(&self, id: NodeId) -> Result<Vec<NodeId>, CoreError> {
        let mut reversed = Vec::new();
        let mut curr = self.node_checked(id)?;
        reversed.push(curr.id);
        while let Some(parent_id) = curr.parent {
            curr = self.node_checked(parent_id)?;
            reversed.push(curr.id);
        }
        reversed.reverse();
        Ok(reversed)
    }

    /// Ordered `NodeId`s along the game's main line (`root` followed by `children[0]` to the end).
    pub fn main_line(&self) -> Vec<NodeId> {
        let mut line = Vec::new();
        let mut curr = Some(self.root);
        while let Some(id) = curr {
            line.push(id);
            curr = self.node(id).and_then(|n| n.children.first().copied());
        }
        line
    }

    /// Number of nodes along the game's main line (including `root`), without allocating.
    #[must_use]
    pub fn main_line_len(&self) -> usize {
        let mut count = 0;
        let mut curr = Some(self.root);
        while let Some(id) = curr {
            count += 1;
            curr = self.node(id).and_then(|n| n.children.first().copied());
        }
        count
    }

    /// Full UCI move history from `root` to `id` (empty for `root`).
    pub fn uci_moves_to_node(&self, id: NodeId) -> Result<Vec<String>, CoreError> {
        let path = self.path_to_node(id)?;
        let mut moves = Vec::with_capacity(path.len().saturating_sub(1));
        for &node_id in path.iter().skip(1) {
            if let Some(rec) = self.node_checked(node_id)?.incoming() {
                moves.push(rec.uci.clone());
            }
        }
        Ok(moves)
    }

    /// Build a complete UCI `position` command with full move history from root to `id`.
    ///
    /// Always emits `position startpos [moves ...]` or `position fen <root_fen> [moves ...]`
    /// so engines have complete repetition and 50-move history.
    pub fn uci_position_command(&self, id: NodeId) -> Result<String, CoreError> {
        let moves = self.uci_moves_to_node(id)?;
        let base = match self.root_fen() {
            Some(fen) => format!("position fen {fen}"),
            None => "position startpos".to_string(),
        };
        if moves.is_empty() {
            Ok(base)
        } else {
            Ok(format!("{base} moves {}", moves.join(" ")))
        }
    }

    /// Look up the deepest ECO opening matching `id` or any ancestor along its path to root.
    ///
    /// Preserves the last named opening once the game leaves book and returns `None` for
    /// Chess960 games, unmatched custom positions, the initial position, or invalid `NodeId`s.
    #[must_use]
    pub fn opening<'a>(
        &self,
        id: NodeId,
        index: &'a crate::openings::OpeningIndex,
    ) -> Option<&'a crate::openings::OpeningInfo> {
        index.lookup_tree(self, id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::annotations::{BoardDrawing, DrawingColor, Nag};

    #[test]
    fn add_move_deduplicates_and_creates_variations_with_stable_ids() {
        let mut tree = GameTree::new();
        let root = tree.root();
        assert_eq!(tree.len(), 1);
        assert_eq!(
            tree.uci_position_command(root).expect("root uci"),
            "position startpos"
        );

        let e4 = tree
            .add_move_from_ui(root, Square::E2, Square::E4, None)
            .expect("1. e4");
        let e4_again = tree.add_san_move(root, "e4").expect("1. e4 deduplicated");
        assert_eq!(e4, e4_again);
        assert_eq!(tree.len(), 2);

        let e5 = tree.add_uci_move(e4, "e7e5").expect("1... e5");
        let c5 = tree.add_san_move(e4, "c5").expect("1... c5 variation");
        let e6 = tree.add_san_move(e4, "e6").expect("1... e6 variation");

        assert_eq!(tree.node(e4).expect("e4 node").children(), &[e5, c5, e6]);
        assert_eq!(tree.sibling_info(e5).expect("sib"), Some((0, 3)));
        assert_eq!(tree.sibling_info(c5).expect("sib"), Some((1, 3)));
        assert_eq!(tree.sibling_info(e6).expect("sib"), Some((2, 3)));
        assert!(tree.is_on_main_line(e5).expect("main"));
        assert!(!tree.is_on_main_line(c5).expect("var"));

        assert_eq!(
            tree.uci_position_command(c5).expect("uci cmd"),
            "position startpos moves e2e4 c7c5"
        );
    }

    #[test]
    fn promote_variation_and_promote_deep_subvariation_preserve_all_node_ids() {
        // Build:
        // 1. e4 e5 2. Nf3 Nc6
        //        (1... c5 2. Nf3 d6
        //                 (2... Nc6 3. d4))
        //        (1... e6 2. d4)
        let mut tree = GameTree::new();
        let root = tree.root();
        let e4 = tree.add_san_move(root, "e4").expect("e4");
        let e5 = tree.add_san_move(e4, "e5").expect("e5");
        let nf3_main = tree.add_san_move(e5, "Nf3").expect("Nf3");
        let nc6_main = tree.add_san_move(nf3_main, "Nc6").expect("Nc6");

        let c5 = tree.add_san_move(e4, "c5").expect("c5");
        let nf3_sic = tree.add_san_move(c5, "Nf3").expect("Nf3");
        let d6_sic = tree.add_san_move(nf3_sic, "d6").expect("d6");
        let nc6_sub = tree.add_san_move(nf3_sic, "Nc6").expect("Nc6 sub");
        let d4_sub = tree.add_san_move(nc6_sub, "d4").expect("d4 sub");

        let e6 = tree.add_san_move(e4, "e6").expect("e6");
        let d4_fr = tree.add_san_move(e6, "d4").expect("d4 french");

        // Attach annotations to verify they stay bound to the same NodeId across promotions.
        tree.annotations_mut(d4_sub)
            .expect("ann")
            .set_comment("Open Sicilian");
        tree.annotations_mut(d4_sub)
            .expect("ann")
            .set_move_nag(Some(Nag::GOOD), false);
        tree.annotations_mut(d4_sub)
            .expect("ann")
            .toggle_drawing(BoardDrawing::from_squares(
                DrawingColor::Green,
                Square::D2,
                Square::D4,
            ));

        // Promote French (from deep inside at d4_fr) up one slot: [e5, c5, e6] -> [e5, e6, c5].
        assert!(tree.promote_variation(d4_fr).expect("promote french"));
        assert_eq!(tree.node(e4).expect("e4").children(), &[e5, e6, c5]);

        // Promoting a node already on the main line is a no-op.
        assert!(!tree.promote_variation(nc6_main).expect("main no-op"));

        // Promote deeply nested `d4_sub` all the way to the main line.
        assert!(tree.promote_to_main_line(d4_sub).expect("promote to main"));
        assert!(tree.is_on_main_line(d4_sub).expect("now main"));
        assert_eq!(tree.node(e4).expect("e4").children(), &[c5, e5, e6]);
        assert_eq!(
            tree.node(nf3_sic).expect("nf3_sic").children(),
            &[nc6_sub, d6_sic]
        );
        assert_eq!(
            tree.main_line(),
            vec![root, e4, c5, nf3_sic, nc6_sub, d4_sub]
        );

        // Verify annotations and original NodeIds remained completely stable.
        let ann = tree.annotations(d4_sub).expect("d4_sub still valid");
        assert_eq!(ann.comment, "Open Sicilian");
        assert_eq!(ann.nags, vec![Nag::GOOD]);
        assert_eq!(ann.drawings.len(), 1);
    }

    #[test]
    fn delete_subtree_tombstones_ids_never_reuses_them_and_preserves_siblings() {
        let mut tree = GameTree::new();
        let root = tree.root();
        assert_eq!(tree.delete_subtree(root), Err(CoreError::CannotDeleteRoot));

        let e4 = tree.add_san_move(root, "e4").expect("e4");
        let e5 = tree.add_san_move(e4, "e5").expect("e5");
        let nf3 = tree.add_san_move(e5, "Nf3").expect("Nf3");
        let c5 = tree.add_san_move(e4, "c5").expect("c5");
        let nc3 = tree.add_san_move(c5, "Nc3").expect("Nc3");
        assert_eq!(tree.len(), 6);

        // Delete 1... e5 (and its child 2. Nf3); parent is e4, c5 becomes main continuation.
        let parent = tree.delete_subtree(e5).expect("delete e5 subtree");
        assert_eq!(parent, e4);
        assert_eq!(tree.len(), 4);
        assert!(!tree.contains(e5));
        assert!(!tree.contains(nf3));
        assert!(tree.contains(c5));
        assert!(tree.contains(nc3));
        assert_eq!(tree.node(e4).expect("e4").children(), &[c5]);
        assert!(tree.is_on_main_line(nc3).expect("nc3 now main"));

        // Deleted NodeIds return InvalidNodeId on lookup/edit.
        assert_eq!(tree.parent(nf3), Err(CoreError::InvalidNodeId(nf3)));
        assert_eq!(tree.annotations_mut(e5), Err(CoreError::InvalidNodeId(e5)));

        // Re-adding 1... e5 allocates a fresh NodeId and NEVER aliases the deleted `e5` ID.
        let e5_new = tree.add_san_move(e4, "e5").expect("re-add e5");
        assert_ne!(e5_new, e5);
        assert_ne!(e5_new, nf3);
        assert_eq!(tree.len(), 5);
    }

    #[test]
    fn restoring_a_snapshot_brings_back_edits_and_never_reuses_node_ids() {
        let mut tree = GameTree::new();
        let e4 = tree.add_uci_move(tree.root(), "e2e4").expect("e4");
        let before = tree.clone();

        // Editing the live tree must not leak into the copy-on-write snapshot.
        let e5 = tree.add_uci_move(e4, "e7e5").expect("e5");
        tree.annotations_mut(e4)
            .expect("e4")
            .set_comment("king pawn");
        assert!(!before.contains(e5));
        assert_eq!(before.node(e4).expect("e4").children(), &[]);
        assert_eq!(before.annotations(e4).expect("e4").comment, "");

        let after = tree.restore(before);
        assert_eq!(tree.len(), 2);
        assert!(!tree.contains(e5));
        assert_eq!(tree.annotations(e4).expect("e4").comment, "");

        // A different move played after undoing never takes over the undone move's ID.
        let c5 = tree.add_uci_move(e4, "c7c5").expect("c5");
        assert_ne!(c5, e5);

        // Going forward again restores the original ID with its original position.
        tree.restore(after);
        assert!(!tree.contains(c5));
        assert_eq!(
            tree.node(e5)
                .and_then(GameNode::incoming)
                .map(|m| m.uci.as_str()),
            Some("e7e5")
        );
        let nf3 = tree.add_uci_move(e5, "g1f3").expect("Nf3");
        assert!(nf3 > c5);
    }

    #[test]
    fn navigation_helpers_cover_all_keyboard_actions() {
        let mut tree = GameTree::new();
        let root = tree.root();
        let e4 = tree.add_san_move(root, "e4").expect("e4");
        let e5 = tree.add_san_move(e4, "e5").expect("e5");
        let nf3 = tree.add_san_move(e5, "Nf3").expect("Nf3");

        let c5 = tree.add_san_move(e4, "c5").expect("c5");
        let d4_sic = tree.add_san_move(c5, "d4").expect("d4");
        let cxd4 = tree.add_san_move(d4_sic, "cxd4").expect("cxd4");
        let e6_sub = tree.add_san_move(d4_sic, "e6").expect("e6 sub");

        let e6 = tree.add_san_move(e4, "e6").expect("e6");

        // Left / Right / End
        assert_eq!(tree.parent(root).expect("parent"), None);
        assert_eq!(tree.parent(e5).expect("parent"), Some(e4));
        assert_eq!(tree.main_child(e4).expect("main_child"), Some(e5));
        assert_eq!(tree.end_of_line(root).expect("end"), nf3);
        assert_eq!(tree.end_of_line(c5).expect("end of c5"), cxd4);

        // Up / Down between sibling variations
        assert_eq!(tree.prev_variation(e5).expect("prev"), None);
        assert_eq!(tree.next_variation(e5).expect("next"), Some(c5));
        assert_eq!(tree.next_variation(c5).expect("next"), Some(e6));
        assert_eq!(tree.next_variation(e6).expect("next"), None);
        assert_eq!(tree.prev_variation(e6).expect("prev"), Some(c5));

        // Backspace -> variation branch point
        assert_eq!(tree.variation_branch_point(nf3).expect("main"), None);
        assert_eq!(tree.variation_branch_point(cxd4).expect("var"), Some(e4));
        assert_eq!(
            tree.variation_branch_point(e6_sub).expect("subvar"),
            Some(d4_sic)
        );

        // Ctrl+R -> nearest ancestor on main line
        assert_eq!(tree.main_line_ancestor(nf3).expect("already main"), nf3);
        assert_eq!(tree.main_line_ancestor(cxd4).expect("back to e4"), e4);
        assert_eq!(tree.main_line_ancestor(e6_sub).expect("back to e4"), e4);
    }

    #[test]
    fn custom_fen_and_chess960_tree_generate_full_uci_position_commands() {
        let fen960 = "rk2r3/pppppppp/8/8/8/8/PPPPPPPP/RK2R3 w AEae - 0 1";
        let mut tree = GameTree::from_fen(fen960, CastlingMode::Chess960).expect("960 tree");
        let stored_fen = tree.root_fen().expect("custom 960 root fen");
        assert_eq!(tree.castling_mode(), CastlingMode::Chess960);
        let reparsed = PositionState::from_fen(stored_fen, CastlingMode::Chess960)
            .expect("960 root fen round-trips");
        assert_eq!(&reparsed, tree.node(tree.root()).expect("root").position());

        let root = tree.root();
        let ooo = tree
            .add_move_from_ui(root, Square::B1, Square::A1, None)
            .expect("960 O-O-O");
        let black_oo = tree.add_uci_move(ooo, "b8e8").expect("black 960 O-O");

        let cmd = tree.uci_position_command(black_oo).expect("uci cmd");
        assert!(cmd.starts_with("position fen "));
        assert!(cmd.ends_with(" moves b1a1 b8e8"));

        // PGN header storage
        tree.set_header("Variant", "Chess960");
        tree.set_header("White", "Player A");
        tree.set_header("White", "Player B");
        assert_eq!(tree.header("Variant"), Some("Chess960"));
        assert_eq!(tree.header("White"), Some("Player B"));
        assert_eq!(tree.headers().len(), 2);
    }

    #[test]
    fn main_line_len_matches_main_line_without_allocating() {
        let mut tree = GameTree::new();
        let root = tree.root();
        assert_eq!(tree.main_line_len(), 1);
        assert_eq!(tree.main_line_len(), tree.main_line().len());

        let e4 = tree.add_san_move(root, "e4").expect("e4");
        let e5 = tree.add_san_move(e4, "e5").expect("e5");
        let c5 = tree.add_san_move(e4, "c5").expect("c5 variation");
        let _nf3 = tree.add_san_move(e5, "Nf3").expect("Nf3");
        assert_eq!(tree.main_line_len(), 4);
        assert_eq!(tree.main_line_len(), tree.main_line().len());

        // Deleting `e5` promotes its sibling `c5` to main child (root -> e4 -> c5 = 3).
        tree.delete_subtree(e5).expect("delete e5");
        assert_eq!(tree.main_line_len(), 3);
        assert_eq!(tree.main_line_len(), tree.main_line().len());

        tree.delete_subtree(c5).expect("delete c5");
        assert_eq!(tree.main_line_len(), 2);
        assert_eq!(tree.main_line_len(), tree.main_line().len());
    }
}

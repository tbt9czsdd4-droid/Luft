//! Headless application state, single-dispatch reducer (`AppState::apply`), and UI/worker [`Effect`]s.
//!
//! `AppState` owns the game tree, active node cursor, board interaction state, and view toggles,
//! with zero dependency on Slint windows or background threads so all state transitions can be
//! verified deterministically in headless unit tests.

use luft_core::{
    CastlingMode, Color, CoreError, GameNode, GameTree, NodeAnnotations, NodeId, PositionState,
    Role, Square,
};

use crate::action::Action;

/// Active pawn promotion prompt awaiting the user's piece choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PendingPromotion {
    pub from: Square,
    pub to: Square,
    pub color: Color,
}

/// Side effects emitted by [`AppState::apply`] for the UI shell and background workers to perform.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// Board visuals changed (position, orientation, selection, legal targets, pending promotion,
    /// user drawings, or overlay toggles).
    SyncBoard,
    /// Game tree structure, annotations, or active node changed; refresh the move list panel.
    SyncMoveList,
    /// Active position changed to `NodeId`; downstream observers (e.g. engine search in M3+) should follow.
    PositionChanged(NodeId),
    /// The entire game tree was replaced (e.g. `NewGame` or `LoadFen`); external per-node caches must clear.
    GameReplaced,
    /// Copy plain text (e.g. FEN or PGN) to the system clipboard.
    CopyToClipboard(String),
    /// Non-fatal user-facing error or warning message (e.g. invalid FEN or illegal move).
    ShowError(String),
}

/// Single source of truth for Luft's UI-thread application state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppState {
    tree: GameTree,
    current: NodeId,
    board_flipped: bool,
    selected_square: Option<Square>,
    pending_promotion: Option<PendingPromotion>,
    show_engine_arrows: bool,
    show_eval_bar: bool,
    dirty: bool,
}

impl Default for AppState {
    fn default() -> Self {
        Self::new()
    }
}

impl AppState {
    /// Create a fresh `AppState` starting at the standard initial position.
    pub fn new() -> Self {
        Self::from_tree(GameTree::new())
    }

    /// Create an `AppState` backed by an existing [`GameTree`], positioned at its root.
    pub fn from_tree(tree: GameTree) -> Self {
        let current = tree.root();
        Self {
            tree,
            current,
            board_flipped: false,
            selected_square: None,
            pending_promotion: None,
            show_engine_arrows: true,
            show_eval_bar: true,
            dirty: false,
        }
    }

    /// Borrow the underlying [`GameTree`].
    pub const fn tree(&self) -> &GameTree {
        &self.tree
    }

    /// Stable `NodeId` of the currently displayed node.
    pub const fn current_node_id(&self) -> NodeId {
        self.current
    }

    /// Currently displayed [`GameNode`].
    pub fn current_node(&self) -> &GameNode {
        // INVARIANT: `self.current` is initialised to `tree.root()` and only ever updated to
        // validated live `NodeId`s in `self.tree` (or the new `root` on game replacement).
        #[allow(clippy::expect_used)]
        self.tree
            .node(self.current)
            .expect("AppState::current must always reference a live node in AppState::tree")
    }

    /// Chess position at the current node.
    pub fn current_position(&self) -> &PositionState {
        self.current_node().position()
    }

    /// Per-node annotations (comments, NAGs, user drawings) at the current node.
    pub fn current_annotations(&self) -> &NodeAnnotations {
        self.current_node().annotations()
    }

    /// True if Black is oriented at the bottom of the board.
    pub const fn board_flipped(&self) -> bool {
        self.board_flipped
    }

    /// Currently selected origin square for click-click move input, if any.
    pub const fn selected_square(&self) -> Option<Square> {
        self.selected_square
    }

    /// Active promotion picker request, if any.
    pub const fn pending_promotion(&self) -> Option<PendingPromotion> {
        self.pending_promotion
    }

    /// Whether engine analysis arrows are enabled.
    pub const fn show_engine_arrows(&self) -> bool {
        self.show_engine_arrows
    }

    /// Whether the evaluation bar is enabled.
    pub const fn show_eval_bar(&self) -> bool {
        self.show_eval_bar
    }

    /// True if the current game has unsaved edits since creation/load.
    pub const fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// Legal destination squares for the currently selected square (for UI legal-move dots).
    pub fn legal_targets_for_selection(&self) -> Vec<Square> {
        match self.selected_square {
            Some(from) => self.current_position().legal_targets_from(from),
            None => Vec::new(),
        }
    }

    /// Origin and destination squares of the last played move for board highlights, if not at root.
    pub fn last_move_squares(&self) -> Option<(Square, Square)> {
        let mode = self.tree.castling_mode();
        self.current_node()
            .incoming()
            .map(|rec| (rec.from_square(), rec.highlight_to_square(mode)))
    }

    /// Checked king's square in the current position, if the side to move is in check.
    pub fn checked_king_square(&self) -> Option<Square> {
        self.current_position().checked_king_square()
    }

    /// Apply a single [`Action`] to `self` and return the resulting ordered [`Effect`]s.
    pub fn apply(&mut self, action: Action) -> Vec<Effect> {
        match action {
            Action::NewGame => self.replace_game(GameTree::new()),
            Action::LoadFen { fen, castling_mode } => self.load_fen(&fen, castling_mode),
            Action::CopyFen => vec![Effect::CopyToClipboard(self.current_position().to_fen())],
            Action::CopyPgn => vec![Effect::CopyToClipboard(self.tree.to_pgn())],

            Action::ClickSquare(square) => self.click_square(square),
            Action::PlayMove {
                from,
                to,
                promotion,
            } => self.play_ui_move(from, to, promotion),
            Action::ChoosePromotion(role) => self.choose_promotion(role),
            Action::PlayUciMove(uci) => self.play_uci_move(&uci),
            Action::PlaySanMove(san) => self.play_san_move(&san),
            Action::CancelInteraction => self.cancel_interaction(),

            Action::PrevMove => {
                let target = self
                    .tree
                    .parent(self.current)
                    .ok()
                    .flatten()
                    .unwrap_or(self.current);
                self.navigate_to(target)
            }
            Action::NextMove => {
                let target = self
                    .tree
                    .main_child(self.current)
                    .ok()
                    .flatten()
                    .unwrap_or(self.current);
                self.navigate_to(target)
            }
            Action::FirstMove => self.navigate_to(self.tree.root()),
            Action::LastMove => {
                let target = self.tree.end_of_line(self.current).unwrap_or(self.current);
                self.navigate_to(target)
            }
            Action::PrevVariation => {
                let target = self
                    .tree
                    .prev_variation(self.current)
                    .ok()
                    .flatten()
                    .unwrap_or(self.current);
                self.navigate_to(target)
            }
            Action::NextVariation => {
                let target = self
                    .tree
                    .next_variation(self.current)
                    .ok()
                    .flatten()
                    .unwrap_or(self.current);
                self.navigate_to(target)
            }
            Action::VariationBranchPoint => {
                let target = self
                    .tree
                    .variation_branch_point(self.current)
                    .ok()
                    .flatten()
                    .unwrap_or(self.current);
                self.navigate_to(target)
            }
            Action::ReturnToMainLine => {
                let target = self
                    .tree
                    .main_line_ancestor(self.current)
                    .unwrap_or(self.current);
                self.navigate_to(target)
            }
            Action::SelectNode(id) => {
                if self.tree.contains(id) {
                    self.navigate_to(id)
                } else {
                    vec![Effect::ShowError(CoreError::InvalidNodeId(id).to_string())]
                }
            }

            Action::PromoteVariation => match self.tree.promote_variation(self.current) {
                Ok(true) => {
                    self.dirty = true;
                    vec![Effect::SyncMoveList]
                }
                Ok(false) => Vec::new(),
                Err(err) => vec![Effect::ShowError(err.to_string())],
            },
            Action::PromoteToMainLine => match self.tree.promote_to_main_line(self.current) {
                Ok(true) => {
                    self.dirty = true;
                    vec![Effect::SyncMoveList]
                }
                Ok(false) => Vec::new(),
                Err(err) => vec![Effect::ShowError(err.to_string())],
            },
            Action::DeleteFromHere => self.delete_from_here(),

            Action::ToggleDrawing(drawing) => {
                if let Ok(annotations) = self.tree.annotations_mut(self.current) {
                    annotations.toggle_drawing(drawing);
                    self.dirty = true;
                    vec![Effect::SyncBoard]
                } else {
                    Vec::new()
                }
            }
            Action::ClearDrawings => {
                if let Ok(annotations) = self.tree.annotations_mut(self.current)
                    && !annotations.drawings.is_empty()
                {
                    annotations.clear_drawings();
                    self.dirty = true;
                    vec![Effect::SyncBoard]
                } else {
                    Vec::new()
                }
            }
            Action::SetMoveNag(nag) => {
                if self.current == self.tree.root() {
                    return Vec::new();
                }
                if let Ok(annotations) = self.tree.annotations_mut(self.current) {
                    let before = annotations.nags.clone();
                    annotations.set_move_nag(nag, true);
                    if annotations.nags != before {
                        self.dirty = true;
                        return vec![Effect::SyncMoveList];
                    }
                }
                Vec::new()
            }
            Action::SetComment(comment) => {
                if let Ok(annotations) = self.tree.annotations_mut(self.current)
                    && annotations.comment != comment
                {
                    annotations.set_comment(comment);
                    self.dirty = true;
                    return vec![Effect::SyncMoveList];
                }
                Vec::new()
            }

            Action::FlipBoard => {
                self.board_flipped = !self.board_flipped;
                vec![Effect::SyncBoard]
            }
            Action::ToggleArrows => {
                self.show_engine_arrows = !self.show_engine_arrows;
                vec![Effect::SyncBoard]
            }
            Action::ToggleEvalBar => {
                self.show_eval_bar = !self.show_eval_bar;
                vec![Effect::SyncBoard]
            }
        }
    }

    fn clear_interaction_state(&mut self) -> bool {
        let had_interaction = self.selected_square.is_some() || self.pending_promotion.is_some();
        self.selected_square = None;
        self.pending_promotion = None;
        had_interaction
    }

    fn cancel_interaction(&mut self) -> Vec<Effect> {
        if self.clear_interaction_state() {
            vec![Effect::SyncBoard]
        } else {
            Vec::new()
        }
    }

    fn replace_game(&mut self, tree: GameTree) -> Vec<Effect> {
        self.tree = tree;
        self.current = self.tree.root();
        self.selected_square = None;
        self.pending_promotion = None;
        self.dirty = false;
        vec![
            Effect::GameReplaced,
            Effect::PositionChanged(self.current),
            Effect::SyncBoard,
            Effect::SyncMoveList,
        ]
    }

    fn load_fen(&mut self, fen: &str, castling_mode: CastlingMode) -> Vec<Effect> {
        match GameTree::from_fen(fen, castling_mode) {
            Ok(tree) => self.replace_game(tree),
            Err(err) => vec![Effect::ShowError(err.to_string())],
        }
    }

    fn navigate_to(&mut self, target: NodeId) -> Vec<Effect> {
        let cleared = self.clear_interaction_state();
        if target == self.current {
            return if cleared {
                vec![Effect::SyncBoard]
            } else {
                Vec::new()
            };
        }

        self.current = target;
        vec![
            Effect::PositionChanged(target),
            Effect::SyncBoard,
            Effect::SyncMoveList,
        ]
    }

    fn click_square(&mut self, square: Square) -> Vec<Effect> {
        // Clicking the board while a promotion picker is open dismisses the picker.
        if self.pending_promotion.is_some() {
            self.pending_promotion = None;
            self.selected_square = None;
            return vec![Effect::SyncBoard];
        }

        let position = self.current_position();
        let side_to_move = position.turn();

        let Some(from) = self.selected_square else {
            let is_own_piece = position
                .piece_at(square)
                .is_some_and(|piece| piece.color == side_to_move);
            if is_own_piece {
                self.selected_square = Some(square);
                return vec![Effect::SyncBoard];
            }
            return Vec::new();
        };

        if square == from {
            self.selected_square = None;
            return vec![Effect::SyncBoard];
        }

        if position.needs_promotion(from, square) {
            self.selected_square = None;
            self.pending_promotion = Some(PendingPromotion {
                from,
                to: square,
                color: side_to_move,
            });
            return vec![Effect::SyncBoard];
        }

        // Attempt a move BEFORE re-selecting a friendly piece so king-onto-rook castling works
        // in both Standard and Chess960 modes.
        if let Ok(mv) = position.resolve_ui_move(from, square, None) {
            self.selected_square = None;
            let len_before = self.tree.len();
            return match self.tree.add_move(self.current, mv) {
                Ok(next_id) => self.finish_move(next_id, len_before),
                Err(err) => vec![Effect::SyncBoard, Effect::ShowError(err.to_string())],
            };
        }

        let is_own_piece = position
            .piece_at(square)
            .is_some_and(|piece| piece.color == side_to_move);
        if is_own_piece {
            self.selected_square = Some(square);
        } else {
            self.selected_square = None;
        }
        vec![Effect::SyncBoard]
    }

    fn play_ui_move(&mut self, from: Square, to: Square, promotion: Option<Role>) -> Vec<Effect> {
        let had_interaction = self.clear_interaction_state();

        let position = self.current_position();
        if promotion.is_none() && position.needs_promotion(from, to) {
            self.pending_promotion = Some(PendingPromotion {
                from,
                to,
                color: position.turn(),
            });
            return vec![Effect::SyncBoard];
        }

        let len_before = self.tree.len();
        match self
            .tree
            .add_move_from_ui(self.current, from, to, promotion)
        {
            Ok(next_id) => self.finish_move(next_id, len_before),
            Err(err) => {
                let mut effects = Vec::new();
                if had_interaction {
                    effects.push(Effect::SyncBoard);
                }
                effects.push(Effect::ShowError(err.to_string()));
                effects
            }
        }
    }

    fn choose_promotion(&mut self, role: Role) -> Vec<Effect> {
        let Some(pending) = self.pending_promotion.take() else {
            return Vec::new();
        };
        self.selected_square = None;

        let len_before = self.tree.len();
        match self
            .tree
            .add_move_from_ui(self.current, pending.from, pending.to, Some(role))
        {
            Ok(next_id) => self.finish_move(next_id, len_before),
            Err(err) => vec![Effect::SyncBoard, Effect::ShowError(err.to_string())],
        }
    }

    fn play_uci_move(&mut self, uci: &str) -> Vec<Effect> {
        let had_interaction = self.clear_interaction_state();
        let len_before = self.tree.len();
        match self.tree.add_uci_move(self.current, uci) {
            Ok(next_id) => self.finish_move(next_id, len_before),
            Err(err) => {
                let mut effects = Vec::new();
                if had_interaction {
                    effects.push(Effect::SyncBoard);
                }
                effects.push(Effect::ShowError(err.to_string()));
                effects
            }
        }
    }

    fn play_san_move(&mut self, san: &str) -> Vec<Effect> {
        let had_interaction = self.clear_interaction_state();
        let len_before = self.tree.len();
        match self.tree.add_san_move(self.current, san) {
            Ok(next_id) => self.finish_move(next_id, len_before),
            Err(err) => {
                let mut effects = Vec::new();
                if had_interaction {
                    effects.push(Effect::SyncBoard);
                }
                effects.push(Effect::ShowError(err.to_string()));
                effects
            }
        }
    }

    fn finish_move(&mut self, next_id: NodeId, len_before: usize) -> Vec<Effect> {
        if self.tree.len() > len_before {
            self.dirty = true;
        }
        self.current = next_id;
        vec![
            Effect::PositionChanged(next_id),
            Effect::SyncBoard,
            Effect::SyncMoveList,
        ]
    }

    fn delete_from_here(&mut self) -> Vec<Effect> {
        if self.current == self.tree.root() {
            return self.cancel_interaction();
        }

        match self.tree.delete_subtree(self.current) {
            Ok(parent_id) => {
                self.clear_interaction_state();
                self.current = parent_id;
                self.dirty = true;
                vec![
                    Effect::PositionChanged(parent_id),
                    Effect::SyncBoard,
                    Effect::SyncMoveList,
                ]
            }
            Err(err) => vec![Effect::ShowError(err.to_string())],
        }
    }
}

#[cfg(test)]
mod tests {
    use luft_core::{BoardDrawing, DrawingColor, Nag};

    use super::*;
    use crate::keymap::{Key, KeyChord, Keymap};

    fn dispatch_key(state: &mut AppState, keymap: &Keymap, chord: KeyChord) -> Vec<Effect> {
        let action = keymap
            .lookup(chord, false)
            .expect("expected shortcut to be bound")
            .clone();
        state.apply(action)
    }

    #[test]
    fn click_click_selection_moves_castling_and_cancel() {
        let mut state = AppState::new();
        assert!(!state.is_dirty());
        assert_eq!(state.last_move_squares(), None);

        // Clicking an empty or opponent square when nothing is selected is a no-op.
        assert!(state.apply(Action::ClickSquare(Square::E4)).is_empty());
        assert!(state.apply(Action::ClickSquare(Square::E7)).is_empty());
        assert_eq!(state.selected_square(), None);

        // Select e2 -> exposes legal targets e3, e4.
        assert_eq!(
            state.apply(Action::ClickSquare(Square::E2)),
            vec![Effect::SyncBoard]
        );
        assert_eq!(state.selected_square(), Some(Square::E2));
        let targets = state.legal_targets_for_selection();
        assert_eq!(targets.len(), 2);
        assert!(targets.contains(&Square::E3));
        assert!(targets.contains(&Square::E4));

        // Clicking another friendly piece switches selection; clicking same square deselects.
        assert_eq!(
            state.apply(Action::ClickSquare(Square::D2)),
            vec![Effect::SyncBoard]
        );
        assert_eq!(state.selected_square(), Some(Square::D2));
        assert_eq!(
            state.apply(Action::ClickSquare(Square::D2)),
            vec![Effect::SyncBoard]
        );
        assert_eq!(state.selected_square(), None);

        // Cancel when idle is a no-op; cancel when selected clears selection.
        assert!(state.apply(Action::CancelInteraction).is_empty());
        state.apply(Action::ClickSquare(Square::E2));
        assert_eq!(
            state.apply(Action::CancelInteraction),
            vec![Effect::SyncBoard]
        );
        assert_eq!(state.selected_square(), None);

        // Play 1. e4 via click-click.
        state.apply(Action::ClickSquare(Square::E2));
        let effects = state.apply(Action::ClickSquare(Square::E4));
        let e4_id = state.current_node_id();
        assert_eq!(
            effects,
            vec![
                Effect::PositionChanged(e4_id),
                Effect::SyncBoard,
                Effect::SyncMoveList,
            ]
        );
        assert!(state.is_dirty());
        assert_eq!(state.selected_square(), None);
        assert_eq!(state.last_move_squares(), Some((Square::E2, Square::E4)));

        // Replaying an existing move from a clean tree does not mark dirty or duplicate nodes.
        let existing_tree = state.tree().clone();
        let mut clean_state = AppState::from_tree(existing_tree);
        assert!(!clean_state.is_dirty());
        clean_state.apply(Action::ClickSquare(Square::E2));
        clean_state.apply(Action::ClickSquare(Square::E4));
        assert_eq!(clean_state.current_node_id(), e4_id);
        assert_eq!(clean_state.tree().len(), 2);
        assert!(!clean_state.is_dirty());

        // Standard castling via click-click: king onto rook (e1 -> h1) castles rather than reselecting h1.
        let mut castle_state = AppState::new();
        castle_state.apply(Action::LoadFen {
            fen: "r3k2r/8/8/8/8/8/8/R3K2R w KQkq - 0 1".to_string(),
            castling_mode: CastlingMode::Standard,
        });
        castle_state.apply(Action::ClickSquare(Square::E1));
        let effects = castle_state.apply(Action::ClickSquare(Square::H1));
        assert!(matches!(effects.first(), Some(Effect::PositionChanged(_))));
        assert_eq!(
            castle_state
                .current_node()
                .incoming()
                .map(|m| m.san.as_str()),
            Some("O-O")
        );
        assert_eq!(
            castle_state.last_move_squares(),
            Some((Square::E1, Square::G1))
        );

        // Chess960 castling via click-click (b1 -> a1).
        castle_state.apply(Action::LoadFen {
            fen: "rk2r3/pppppppp/8/8/8/8/PPPPPPPP/RK2R3 w AEae - 0 1".to_string(),
            castling_mode: CastlingMode::Chess960,
        });
        castle_state.apply(Action::ClickSquare(Square::B1));
        castle_state.apply(Action::ClickSquare(Square::A1));
        assert_eq!(
            castle_state
                .current_node()
                .incoming()
                .map(|m| m.san.as_str()),
            Some("O-O-O")
        );
        assert_eq!(
            castle_state.last_move_squares(),
            Some((Square::B1, Square::A1))
        );
    }

    #[test]
    fn promotion_flow_via_click_play_move_and_cancel() {
        let mut state = AppState::new();
        let effects = state.apply(Action::LoadFen {
            fen: "7k/P7/8/8/8/8/8/7K w - - 0 1".to_string(),
            castling_mode: CastlingMode::Standard,
        });
        assert_eq!(effects.first(), Some(&Effect::GameReplaced));
        let root = state.current_node_id();

        // PlayMove with promotion=None enters pending promotion state.
        let effects = state.apply(Action::PlayMove {
            from: Square::A7,
            to: Square::A8,
            promotion: None,
        });
        assert_eq!(effects, vec![Effect::SyncBoard]);
        assert_eq!(
            state.pending_promotion(),
            Some(PendingPromotion {
                from: Square::A7,
                to: Square::A8,
                color: Color::White,
            })
        );
        assert_eq!(state.current_node_id(), root);

        // Clicking any square on the board while picker is open dismisses it.
        assert_eq!(
            state.apply(Action::ClickSquare(Square::H1)),
            vec![Effect::SyncBoard]
        );
        assert_eq!(state.pending_promotion(), None);

        // Trigger promotion via click-click and choose Queen.
        state.apply(Action::ClickSquare(Square::A7));
        assert_eq!(
            state.apply(Action::ClickSquare(Square::A8)),
            vec![Effect::SyncBoard]
        );
        assert!(state.pending_promotion().is_some());

        let effects = state.apply(Action::ChoosePromotion(Role::Queen));
        let promo_q = state.current_node_id();
        assert_eq!(
            effects,
            vec![
                Effect::PositionChanged(promo_q),
                Effect::SyncBoard,
                Effect::SyncMoveList,
            ]
        );
        assert_eq!(state.pending_promotion(), None);
        assert_eq!(
            state.current_node().incoming().map(|m| m.san.as_str()),
            Some("a8=Q+")
        );
        assert_eq!(state.checked_king_square(), Some(Square::H8));

        // Direct underpromotion via PlayMove creates a sibling variation without opening picker.
        state.apply(Action::PrevMove);
        let effects = state.apply(Action::PlayMove {
            from: Square::A7,
            to: Square::A8,
            promotion: Some(Role::Knight),
        });
        assert!(matches!(effects.first(), Some(Effect::PositionChanged(_))));
        assert_eq!(state.pending_promotion(), None);
        assert_eq!(
            state.current_node().incoming().map(|m| m.san.as_str()),
            Some("a8=N")
        );

        // Invalid promotion choice clears picker and reports an error.
        state.apply(Action::PrevMove);
        state.apply(Action::PlayMove {
            from: Square::A7,
            to: Square::A8,
            promotion: None,
        });
        let err_effects = state.apply(Action::ChoosePromotion(Role::King));
        assert_eq!(state.pending_promotion(), None);
        assert_eq!(err_effects.first(), Some(&Effect::SyncBoard));
        assert!(matches!(err_effects.get(1), Some(Effect::ShowError(_))));
    }

    #[test]
    fn keyboard_navigation_and_nested_variation_edits_via_keymap_and_state() {
        let keymap = Keymap::default();
        let mut state = AppState::new();
        let root = state.current_node_id();

        // Build:
        // 1. e4 e5 2. Nf3 Nc6
        //        (1... c5 2. Nf3 d6
        //                 (2... Nc6 3. d4))
        //        (1... e6 2. d4)
        state.apply(Action::PlaySanMove("e4".to_string()));
        let e4 = state.current_node_id();
        state.apply(Action::PlaySanMove("e5".to_string()));
        let e5 = state.current_node_id();
        state.apply(Action::PlaySanMove("Nf3".to_string()));
        let nf3_main = state.current_node_id();
        state.apply(Action::PlaySanMove("Nc6".to_string()));
        let nc6_main = state.current_node_id();

        // Back to e4 and enter Sicilian variation.
        assert_eq!(
            state.apply(Action::SelectNode(e4)),
            vec![
                Effect::PositionChanged(e4),
                Effect::SyncBoard,
                Effect::SyncMoveList,
            ]
        );
        state.apply(Action::PlayUciMove("c7c5".to_string()));
        let c5 = state.current_node_id();
        state.apply(Action::PlaySanMove("Nf3".to_string()));
        let nf3_sic = state.current_node_id();
        state.apply(Action::PlaySanMove("d6".to_string()));
        let d6_sic = state.current_node_id();

        // Sub-variation 2... Nc6 3. d4 inside Sicilian.
        dispatch_key(&mut state, &keymap, KeyChord::unmodified(Key::Left));
        assert_eq!(state.current_node_id(), nf3_sic);
        state.apply(Action::PlaySanMove("Nc6".to_string()));
        let nc6_sub = state.current_node_id();
        state.apply(Action::PlaySanMove("d4".to_string()));
        let d4_sub = state.current_node_id();

        // Backspace jumps to sub-variation branch point (`nf3_sic`), not all the way to `e4`.
        dispatch_key(&mut state, &keymap, KeyChord::unmodified(Key::Backspace));
        assert_eq!(state.current_node_id(), nf3_sic);

        // Ctrl+R jumps all the way to the nearest ancestor on the main line (`e4`).
        state.apply(Action::SelectNode(d4_sub));
        dispatch_key(&mut state, &keymap, KeyChord::primary(Key::char('r')));
        assert_eq!(state.current_node_id(), e4);

        // Add French variation 1... e6 2. d4.
        state.apply(Action::PlaySanMove("e6".to_string()));
        let e6 = state.current_node_id();
        state.apply(Action::PlaySanMove("d4".to_string()));
        let d4_fr = state.current_node_id();

        // Home / End / Left / Right navigation.
        dispatch_key(&mut state, &keymap, KeyChord::unmodified(Key::Home));
        assert_eq!(state.current_node_id(), root);
        // Left at root is a no-op.
        assert!(dispatch_key(&mut state, &keymap, KeyChord::unmodified(Key::Left)).is_empty());

        dispatch_key(&mut state, &keymap, KeyChord::unmodified(Key::End));
        assert_eq!(state.current_node_id(), nc6_main);
        // Right at leaf is a no-op; Backspace and Ctrl+R on main line are no-ops.
        assert!(dispatch_key(&mut state, &keymap, KeyChord::unmodified(Key::Right)).is_empty());
        assert!(dispatch_key(&mut state, &keymap, KeyChord::unmodified(Key::Backspace)).is_empty());
        assert!(dispatch_key(&mut state, &keymap, KeyChord::primary(Key::char('r'))).is_empty());

        // Step back to e5, then cycle variations with Down / Up: e5 -> c5 -> e6 -> c5 -> e5.
        state.apply(Action::SelectNode(e5));
        assert!(dispatch_key(&mut state, &keymap, KeyChord::unmodified(Key::Up)).is_empty());
        dispatch_key(&mut state, &keymap, KeyChord::unmodified(Key::Down));
        assert_eq!(state.current_node_id(), c5);
        dispatch_key(&mut state, &keymap, KeyChord::unmodified(Key::Down));
        assert_eq!(state.current_node_id(), e6);
        assert!(dispatch_key(&mut state, &keymap, KeyChord::unmodified(Key::Down)).is_empty());
        dispatch_key(&mut state, &keymap, KeyChord::unmodified(Key::Up));
        assert_eq!(state.current_node_id(), c5);

        // Promote French variation up one slot from deep inside (`d4_fr`): [e5, c5, e6] -> [e5, e6, c5].
        state.apply(Action::SelectNode(d4_fr));
        let effects = dispatch_key(&mut state, &keymap, KeyChord::primary(Key::Up));
        assert_eq!(effects, vec![Effect::SyncMoveList]);
        assert_eq!(state.current_node_id(), d4_fr);
        assert_eq!(
            state.tree().node(e4).expect("e4 exists").children(),
            &[e5, e6, c5]
        );

        // Promote deeply nested `d4_sub` all the way to the main line (`Ctrl+L`).
        state.apply(Action::SelectNode(d4_sub));
        let effects = dispatch_key(&mut state, &keymap, KeyChord::primary(Key::char('l')));
        assert_eq!(effects, vec![Effect::SyncMoveList]);
        assert_eq!(
            state.tree().main_line(),
            vec![root, e4, c5, nf3_sic, nc6_sub, d4_sub]
        );
        // Promoting again when already on main line is a no-op.
        assert!(dispatch_key(&mut state, &keymap, KeyChord::primary(Key::char('l'))).is_empty());
        assert!(dispatch_key(&mut state, &keymap, KeyChord::primary(Key::Up)).is_empty());
        assert_eq!(
            state.tree().node(nf3_sic).expect("nf3_sic").children(),
            &[nc6_sub, d6_sic]
        );

        // Delete subtree (`Ctrl+Backspace`) at `nf3_main`: removes nf3_main & nc6_main, moves to `e5`.
        state.apply(Action::SelectNode(nf3_main));
        let effects = dispatch_key(&mut state, &keymap, KeyChord::primary(Key::Backspace));
        assert_eq!(
            effects,
            vec![
                Effect::PositionChanged(e5),
                Effect::SyncBoard,
                Effect::SyncMoveList,
            ]
        );
        assert_eq!(state.current_node_id(), e5);
        assert!(!state.tree().contains(nf3_main));
        assert!(!state.tree().contains(nc6_main));

        // Selecting a deleted NodeId fails gracefully with ShowError.
        let err = state.apply(Action::SelectNode(nc6_main));
        assert!(matches!(err.as_slice(), [Effect::ShowError(_)]));
        assert_eq!(state.current_node_id(), e5);

        // Ctrl+Backspace at root is a safe no-op.
        dispatch_key(&mut state, &keymap, KeyChord::unmodified(Key::Home));
        assert!(dispatch_key(&mut state, &keymap, KeyChord::primary(Key::Backspace)).is_empty());
        assert_eq!(state.current_node_id(), root);
    }

    #[test]
    fn view_toggles_annotations_and_game_replacement() {
        let mut state = AppState::new();
        assert!(!state.board_flipped());
        assert!(state.show_engine_arrows());
        assert!(state.show_eval_bar());

        assert_eq!(state.apply(Action::FlipBoard), vec![Effect::SyncBoard]);
        assert!(state.board_flipped());
        assert_eq!(state.apply(Action::ToggleArrows), vec![Effect::SyncBoard]);
        assert!(!state.show_engine_arrows());
        assert_eq!(state.apply(Action::ToggleEvalBar), vec![Effect::SyncBoard]);
        assert!(!state.show_eval_bar());

        // Move NAG on root is ignored; ClearDrawings when empty is a no-op.
        assert!(state.apply(Action::SetMoveNag(Some(Nag::GOOD))).is_empty());
        assert!(state.apply(Action::ClearDrawings).is_empty());

        // Play 1. e4 and test drawings, NAGs, and comments.
        state.apply(Action::PlaySanMove("e4".to_string()));
        let arrow = BoardDrawing::from_squares(DrawingColor::Green, Square::E2, Square::E4);
        assert_eq!(
            state.apply(Action::ToggleDrawing(arrow)),
            vec![Effect::SyncBoard]
        );
        assert_eq!(state.current_annotations().drawings, vec![arrow]);
        assert_eq!(state.apply(Action::ClearDrawings), vec![Effect::SyncBoard]);
        assert!(state.current_annotations().drawings.is_empty());

        assert_eq!(
            state.apply(Action::SetMoveNag(Some(Nag::GOOD))),
            vec![Effect::SyncMoveList]
        );
        assert_eq!(state.current_annotations().nags, vec![Nag::GOOD]);
        // Repeating the same NAG toggles it off.
        assert_eq!(
            state.apply(Action::SetMoveNag(Some(Nag::GOOD))),
            vec![Effect::SyncMoveList]
        );
        assert!(state.current_annotations().nags.is_empty());

        assert_eq!(
            state.apply(Action::SetComment("Best by test".to_string())),
            vec![Effect::SyncMoveList]
        );
        assert_eq!(state.current_annotations().comment, "Best by test");
        assert!(
            state
                .apply(Action::SetComment("Best by test".to_string()))
                .is_empty()
        );

        // Invalid FEN leaves existing game untouched and emits a clear, specific ShowError.
        let before_id = state.current_node_id();
        let err = state.apply(Action::LoadFen {
            fen: "not a valid fen".to_string(),
            castling_mode: CastlingMode::Standard,
        });
        assert!(matches!(
            err.as_slice(),
            [Effect::ShowError(msg)] if msg.contains("invalid FEN:") && msg.contains("8 ranks")
        ));
        assert_eq!(state.current_node_id(), before_id);

        // CopyFen emits CopyToClipboard with the current position's FEN without mutating state.
        let expected_fen = state.current_position().to_fen();
        assert_eq!(
            state.apply(Action::CopyFen),
            vec![Effect::CopyToClipboard(expected_fen)]
        );
        assert_eq!(state.current_node_id(), before_id);

        // CopyPgn emits CopyToClipboard with the full serialized PGN (including comment) without mutating state.
        let expected_pgn = state.tree().to_pgn();
        assert_eq!(expected_pgn, "1. e4 { Best by test } *");
        assert_eq!(
            state.apply(Action::CopyPgn),
            vec![Effect::CopyToClipboard(expected_pgn)]
        );
        assert_eq!(state.current_node_id(), before_id);

        // NewGame resets tree, cursor, dirty flag, and emits GameReplaced.
        let effects = state.apply(Action::NewGame);
        let new_root = state.tree().root();
        assert_eq!(
            effects,
            vec![
                Effect::GameReplaced,
                Effect::PositionChanged(new_root),
                Effect::SyncBoard,
                Effect::SyncMoveList,
            ]
        );
        assert_eq!(state.tree().len(), 1);
        assert_eq!(state.current_node_id(), new_root);
        assert!(!state.is_dirty());
        // View preferences like board flip survive NewGame.
        assert!(state.board_flipped());
    }
}

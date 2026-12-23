//! Move classification and auto-annotation for [`GameTree`].
//!
//! Moves are classified strictly by expected score `E` lost (see [`Eval::expected_score`])
//! so alpha-beta and MCTS engines share one consistent scale. Generated annotations
//! (`[%eval]`, move NAGs, short notes, and best-line variations) are tagged via a compact
//! `[%luft ...]` PGN comment command so they survive PGN round-trips and can be stripped in
//! one action without ever overwriting or deleting user-authored annotations.

use shakmaty::{Color, Move};

use crate::annotations::{CommentCommand, Nag, NodeAnnotations};
use crate::chess::PositionState;
use crate::error::CoreError;
use crate::eval::{Eval, Score, Wdl};
use crate::tree::{GameNode, GameTree, NodeId};

/// PGN `[%...]` command name used to tag Luft-generated annotations (`[%luft ...]`).
pub const AUTO_TAG_COMMAND: &str = "luft";

/// Default maximum length (in plies) of an auto-generated best-line variation.
pub const DEFAULT_MAX_VARIATION_PLIES: usize = 8;

/// Expected-score (`E`) loss thresholds used to classify played moves.
///
/// A move with `loss >= blunder` is classified as [`MoveClassification::Blunder`] (`??`),
/// `>= mistake` as [`MoveClassification::Mistake`] (`?`), and `>= inaccuracy` as
/// [`MoveClassification::Inaccuracy`] (`?!`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClassificationThresholds {
    /// Minimum `E` lost for an inaccuracy (`?!`, `$6`). Default: `0.05`.
    pub inaccuracy: f64,
    /// Minimum `E` lost for a mistake (`?`, `$2`). Default: `0.10`.
    pub mistake: f64,
    /// Minimum `E` lost for a blunder (`??`, `$4`). Default: `0.20`.
    pub blunder: f64,
}

impl ClassificationThresholds {
    pub const DEFAULT_INACCURACY: f64 = 0.05;
    pub const DEFAULT_MISTAKE: f64 = 0.10;
    pub const DEFAULT_BLUNDER: f64 = 0.20;

    /// Returns a sanitized copy with finite thresholds clamped to `[0.0, 1.0]` and
    /// ordered `inaccuracy <= mistake <= blunder`.
    #[must_use]
    pub fn normalized(self) -> Self {
        let inaccuracy = sanitize_threshold(self.inaccuracy, Self::DEFAULT_INACCURACY);
        let mistake = sanitize_threshold(self.mistake, Self::DEFAULT_MISTAKE).max(inaccuracy);
        let blunder = sanitize_threshold(self.blunder, Self::DEFAULT_BLUNDER).max(mistake);
        Self {
            inaccuracy,
            mistake,
            blunder,
        }
    }
}

impl Default for ClassificationThresholds {
    fn default() -> Self {
        Self {
            inaccuracy: Self::DEFAULT_INACCURACY,
            mistake: Self::DEFAULT_MISTAKE,
            blunder: Self::DEFAULT_BLUNDER,
        }
    }
}

fn sanitize_threshold(value: f64, fallback: f64) -> f64 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        fallback
    }
}

/// Classification of a played move based on expected score `E` lost.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MoveClassification {
    /// Played move matched the engine's best move or lost less than `thresholds.inaccuracy`.
    Ok,
    /// Lost at least `thresholds.inaccuracy` expected score (`?!`, `$6`).
    Inaccuracy,
    /// Lost at least `thresholds.mistake` expected score (`?`, `$2`).
    Mistake,
    /// Lost at least `thresholds.blunder` expected score (`??`, `$4`).
    Blunder,
}

impl MoveClassification {
    /// Returns true for `Inaccuracy`, `Mistake`, and `Blunder`.
    #[must_use]
    pub const fn is_error(self) -> bool {
        !matches!(self, Self::Ok)
    }

    /// Standard PGN move-assessment NAG for this classification, if any.
    #[must_use]
    pub const fn nag(self) -> Option<Nag> {
        match self {
            Self::Ok => None,
            Self::Inaccuracy => Some(Nag::DUBIOUS),
            Self::Mistake => Some(Nag::MISTAKE),
            Self::Blunder => Some(Nag::BLUNDER),
        }
    }

    /// Short English label used in generated move notes.
    #[must_use]
    pub const fn label(self) -> Option<&'static str> {
        match self {
            Self::Ok => None,
            Self::Inaccuracy => Some("Inaccuracy"),
            Self::Mistake => Some("Mistake"),
            Self::Blunder => Some("Blunder"),
        }
    }

    pub(crate) const fn from_nag_code(code: u8) -> Option<Self> {
        match code {
            6 => Some(Self::Inaccuracy),
            2 => Some(Self::Mistake),
            4 => Some(Self::Blunder),
            _ => None,
        }
    }
}

/// Classification result and expected-score loss for one played move.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MoveAssessment {
    pub classification: MoveClassification,
    /// Expected score `E` lost by the moving side (`0.0` when `played_is_best` or no drop).
    pub expected_score_loss: f64,
}

/// Compute expected score `E` lost by `mover` when transitioning from `before` to `after`.
///
/// Returns `None` if either evaluation has no derivable expected score `E`. Negative deltas
/// (where search noise makes `after` look slightly better than `before`) are clamped to `0.0`.
#[must_use]
pub fn expected_score_loss(before: &Eval, after: &Eval, mover: Color) -> Option<f64> {
    let e_before = before.expected_score_for(mover)?;
    let e_after = after.expected_score_for(mover)?;
    Some((e_before - e_after).max(0.0))
}

/// Small floating-point tolerance so exact decimal permille deltas (e.g. `0.70 - 0.65`)
/// meet their intended threshold despite IEEE-754 rounding (`0.04999999999999993`).
const THRESHOLD_EPS: f64 = 1e-12;

/// Classify a move solely from its expected score loss (`E` lost, in `[0, 1]`).
#[must_use]
pub fn classify_loss(loss: f64, thresholds: ClassificationThresholds) -> MoveClassification {
    if !loss.is_finite() || loss < 0.0 {
        return MoveClassification::Ok;
    }
    let t = thresholds.normalized();
    if loss + THRESHOLD_EPS >= t.blunder {
        MoveClassification::Blunder
    } else if loss + THRESHOLD_EPS >= t.mistake {
        MoveClassification::Mistake
    } else if loss + THRESHOLD_EPS >= t.inaccuracy {
        MoveClassification::Inaccuracy
    } else {
        MoveClassification::Ok
    }
}

/// Classify a move played by `mover` given White-POV evaluations before and after the move.
///
/// If `played_is_best` is `true`, the move is always classified as [`MoveClassification::Ok`]
/// with `0.0` loss even if search-depth horizon effects shifted the raw evaluation between plies.
#[must_use]
pub fn classify_move(
    before: &Eval,
    after: &Eval,
    mover: Color,
    played_is_best: bool,
    thresholds: ClassificationThresholds,
) -> Option<MoveAssessment> {
    let raw_loss = expected_score_loss(before, after, mover)?;
    if played_is_best {
        return Some(MoveAssessment {
            classification: MoveClassification::Ok,
            expected_score_loss: 0.0,
        });
    }
    Some(MoveAssessment {
        classification: classify_loss(raw_loss, thresholds),
        expected_score_loss: raw_loss,
    })
}

/// Synthesize a White-POV [`Eval`] for a game-over board position (checkmate, stalemate, or
/// insufficient material), or `None` if the game is still ongoing.
#[must_use]
pub fn eval_for_terminal_position(pos: &PositionState) -> Option<Eval> {
    if pos.is_checkmate() {
        return Some(Eval {
            score: Some(Score::Mate {
                winner: !pos.turn(),
                moves: 0,
            }),
            ..Eval::default()
        });
    }
    if pos.is_stalemate() || pos.is_insufficient_material() {
        return Some(Eval {
            score: Some(Score::Cp(0)),
            wdl: Some(Wdl {
                win: 0,
                draw: 1000,
                loss: 0,
            }),
            ..Eval::default()
        });
    }
    None
}

/// Format the concise auto-generated note for a classified error move (e.g. `"Mistake. Nc6 was best."`).
#[must_use]
pub fn format_auto_note(
    classification: MoveClassification,
    best_san: Option<&str>,
) -> Option<String> {
    let label = classification.label()?;
    match best_san.map(str::trim).filter(|s| !s.is_empty()) {
        Some(san) => Some(format!("{label}. {san} was best.")),
        None => Some(format!("{label}.")),
    }
}

/// Best-line engine evaluation for a single position node, used as input to auto-annotation.
#[derive(Debug, Clone, PartialEq)]
pub struct PositionAnalysis {
    /// Best-move evaluation of this position (White POV).
    pub eval: Eval,
    /// Principal variation starting from this position, as UCI moves (`best_pv[0]` is best move).
    pub best_pv: Vec<String>,
}

/// Options controlling what auto-annotation emits into a [`GameTree`].
#[derive(Debug, Clone, PartialEq)]
pub struct AutoAnnotateOptions {
    pub thresholds: ClassificationThresholds,
    /// Emit `[%eval ...]` tags on annotated move nodes.
    pub emit_eval: bool,
    /// Emit move-assessment NAGs (`?!`, `?`, `??`) on classified error moves.
    pub emit_nags: bool,
    /// Emit short prose notes (e.g. `"Mistake. Nc6 was best."`) on classified error moves.
    pub emit_notes: bool,
    /// Insert best-line sibling variations at classified error moves.
    pub emit_variations: bool,
    /// Maximum number of plies inserted for each best-line variation.
    pub max_variation_plies: usize,
}

impl Default for AutoAnnotateOptions {
    fn default() -> Self {
        Self {
            thresholds: ClassificationThresholds::default(),
            emit_eval: true,
            emit_nags: true,
            emit_notes: true,
            emit_variations: true,
            max_variation_plies: DEFAULT_MAX_VARIATION_PLIES,
        }
    }
}

/// Result of auto-annotating a single move node.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MoveAnnotationOutcome {
    pub node_id: NodeId,
    pub assessment: Option<MoveAssessment>,
    pub eval_added: bool,
    pub nag_added: Option<Nag>,
    pub note_added: bool,
    pub variation_root: Option<NodeId>,
}

/// Totals of [`annotate_move`] over several moves.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct AutoAnnotateSummary {
    pub annotated_moves: usize,
    pub evals_added: usize,
    pub inaccuracies: usize,
    pub mistakes: usize,
    pub blunders: usize,
    pub notes_added: usize,
    pub variations_added: usize,
}

/// Aggregate summary returned by [`strip_auto_annotations`].
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct StripAutoAnnotationsSummary {
    pub evals_removed: usize,
    pub nags_removed: usize,
    pub notes_removed: usize,
    pub variations_removed: usize,
    pub variation_nodes_removed: usize,
    pub tags_removed: usize,
}

impl StripAutoAnnotationsSummary {
    /// Returns true if no auto-annotations or tags were found to remove.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.evals_removed == 0
            && self.nags_removed == 0
            && self.notes_removed == 0
            && self.variations_removed == 0
            && self.variation_nodes_removed == 0
            && self.tags_removed == 0
    }
}

/// Auto-annotate a single move node (`parent -> child_id`) without overwriting user annotations.
///
/// - `child_analysis` supplies the evaluation after the move (`[%eval]`). For game-over positions
///   without engine output, [`eval_for_terminal_position`] is used automatically.
/// - `parent_analysis` supplies the pre-move evaluation and best PV used for move classification,
///   NAGs, short notes, and best-line variations.
/// - Calling `annotate_move` again on a previously auto-annotated move replaces only Luft's
///   earlier auto-generated pieces while keeping user comments, NAGs, `[%eval]`s, drawings,
///   clocks, and variations untouched.
pub fn annotate_move(
    tree: &mut GameTree,
    child_id: NodeId,
    parent_analysis: Option<&PositionAnalysis>,
    child_analysis: Option<&PositionAnalysis>,
    options: &AutoAnnotateOptions,
) -> Result<MoveAnnotationOutcome, CoreError> {
    let mut outcome = MoveAnnotationOutcome {
        node_id: child_id,
        assessment: None,
        eval_added: false,
        nag_added: None,
        note_added: false,
        variation_root: None,
    };

    let (parent_id, played_mv, child_pos) = {
        let node = tree
            .node(child_id)
            .ok_or(CoreError::InvalidNodeId(child_id))?;
        let Some(parent_id) = node.parent() else {
            return Ok(outcome);
        };
        let Some(incoming) = node.incoming() else {
            return Ok(outcome);
        };
        (parent_id, incoming.mv, node.position().clone())
    };

    let (parent_pos, is_main_child) = {
        let parent = tree
            .node(parent_id)
            .ok_or(CoreError::InvalidNodeId(parent_id))?;
        (
            parent.position().clone(),
            parent.children().first().copied() == Some(child_id),
        )
    };

    let after_eval = child_analysis
        .map(|a| a.eval)
        .or_else(|| eval_for_terminal_position(&child_pos));

    let recomputing_eval = options.emit_eval && after_eval.is_some();
    let recomputing_class = parent_analysis.is_some() && after_eval.is_some();

    let mut tag = {
        let ann = tree.annotations_mut(child_id)?;
        let mut tag = take_auto_tag(ann);
        if recomputing_eval {
            strip_tagged_eval(ann, &mut tag);
        }
        if recomputing_class {
            strip_tagged_nag(ann, &mut tag);
            strip_tagged_note(ann, &mut tag);
        }
        tag
    };

    // When re-evaluating a parent's main move, prune any prior untouched auto-variation siblings
    // at that branch point so repeated runs stay idempotent without piling up stale lines.
    if recomputing_class && is_main_child {
        strip_parent_auto_variations(tree, parent_id);
    }

    // 1. Emit `[%eval ...]` without overwriting an existing user/imported `[%eval]`.
    if let Some(after) = after_eval
        && options.emit_eval
        && let Some(pgn_eval) = after.to_pgn_eval()
    {
        let ann = tree.annotations_mut(child_id)?;
        if ann.eval.is_none() {
            ann.set_eval(Some(pgn_eval.clone()));
            tag.eval = Some(pgn_eval);
            outcome.eval_added = true;
        }
    }

    // 2. Classify move and emit NAG, short note, and best-line variation on errors.
    if let (Some(pa), Some(after)) = (parent_analysis, after_eval) {
        let best_info = resolve_best_move(&parent_pos, pa.best_pv.first().map(String::as_str));
        let played_is_best = best_info.as_ref().is_some_and(|(mv, _)| *mv == played_mv);
        let mover = parent_pos.turn();
        let assessment = classify_move(&pa.eval, &after, mover, played_is_best, options.thresholds);
        outcome.assessment = assessment;

        if let Some(assess) = assessment
            && assess.classification.is_error()
        {
            let best_san = best_info.as_ref().map(|(_, san)| san.as_str());

            // 2a. Move-assessment NAG (preserve any user move NAG `$1`..`$6`).
            if options.emit_nags
                && let Some(nag) = assess.classification.nag()
            {
                let ann = tree.annotations_mut(child_id)?;
                if ann.move_nag().is_none() {
                    ann.set_move_nag(Some(nag), false);
                    tag.nag = Some(nag.0);
                    outcome.nag_added = Some(nag);
                }
            }

            // 2b. Short prose note (append cleanly after any user prose; avoid duplicates).
            if options.emit_notes
                && let Some(note_text) = format_auto_note(assess.classification, best_san)
            {
                let ann = tree.annotations_mut(child_id)?;
                if find_note_span(&ann.comment, &note_text).is_none() {
                    append_note(&mut ann.comment, &note_text);
                    tag.note = Some((assess.classification, best_san.map(str::to_owned)));
                    outcome.note_added = true;
                }
            }

            // 2c. Best-line sibling variation (skip if parent already has a variation for best move).
            if options.emit_variations
                && options.max_variation_plies > 0
                && let Some((first_best_mv, _)) = best_info
                && first_best_mv != played_mv
                && !parent_has_move_child(tree, parent_id, first_best_mv)
            {
                outcome.variation_root = insert_auto_variation(
                    tree,
                    parent_id,
                    &pa.best_pv,
                    options.max_variation_plies,
                )?;
            }
        }
    }

    let ann = tree.annotations_mut(child_id)?;
    write_auto_tag(ann, &tag);
    Ok(outcome)
}

/// Returns true if any live node in `tree` carries a Luft auto-annotation tag (`[%luft ...]`).
#[must_use]
pub fn has_auto_annotations(tree: &GameTree) -> bool {
    let mut stack = vec![tree.root()];
    while let Some(id) = stack.pop() {
        let Some(node) = tree.node(id) else {
            continue;
        };
        if node
            .annotations()
            .extra_commands
            .iter()
            .any(|cmd| cmd.name == AUTO_TAG_COMMAND)
        {
            return true;
        }
        stack.extend_from_slice(node.children());
    }
    false
}

/// Remove all Luft-generated annotations (`[%eval]`, NAGs, short notes, best-line variations,
/// and `[%luft ...]` tags) from `tree` in one action, leaving all user-authored annotations,
/// edits, and variations intact.
pub fn strip_auto_annotations(tree: &mut GameTree) -> StripAutoAnnotationsSummary {
    let mut summary = StripAutoAnnotationsSummary::default();
    let post_order = collect_post_order(tree);
    let mut auto_vars: Vec<(NodeId, usize)> = Vec::new();

    // Pass 1: strip auto-generated evals, NAGs, notes, and `[%luft ...]` tags on every node.
    for node_id in post_order {
        let Ok(ann) = tree.annotations_mut(node_id) else {
            continue;
        };
        let had_tag = ann
            .extra_commands
            .iter()
            .any(|cmd| cmd.name == AUTO_TAG_COMMAND);
        if !had_tag {
            continue;
        }
        let mut tag = take_auto_tag(ann);
        summary.tags_removed += 1;

        if strip_tagged_eval(ann, &mut tag) {
            summary.evals_removed += 1;
        }
        if strip_tagged_nag(ann, &mut tag) {
            summary.nags_removed += 1;
        }
        if strip_tagged_note(ann, &mut tag) {
            summary.notes_removed += 1;
        }
        if let Some(var_len) = tag.var_len {
            auto_vars.push((node_id, var_len));
        }
    }

    // Pass 2: prune untouched auto-generated variations (deepest first).
    for (var_root, var_len) in auto_vars {
        let (nodes_removed, root_removed) = prune_auto_variation(tree, var_root, var_len);
        summary.variation_nodes_removed += nodes_removed;
        if root_removed {
            summary.variations_removed += 1;
        }
    }

    summary
}

/// Best line saved in the game for the position before `move_id`, as UCI moves, if the move is
/// not the best one itself.
///
/// Recognises the variation added by [`annotate_move`] and the note `"<move> was best."`, which
/// both Luft and Lichess write. Other variations do not count, as they may show anything. A note
/// without a matching variation gives a line of one move.
#[must_use]
pub fn saved_best_line(tree: &GameTree, move_id: NodeId) -> Option<Vec<String>> {
    let node = tree.node(move_id)?;
    let played = node.incoming()?.mv;
    let parent = tree.node(node.parent()?)?;
    let find_sibling = |wanted: &dyn Fn(&GameNode) -> bool| {
        parent
            .children()
            .iter()
            .copied()
            .filter(|&id| id != move_id)
            .find(|&id| tree.node(id).is_some_and(wanted))
    };

    if let Some(id) = find_sibling(&|sibling| is_auto_variation(sibling.annotations())) {
        return Some(uci_line_from(tree, id));
    }
    let best = move_named_best(&node.annotations().comment, parent.position())?;
    if best == played {
        return None;
    }
    let is_best = |sibling: &GameNode| sibling.incoming().is_some_and(|rec| rec.mv == best);
    match find_sibling(&is_best) {
        Some(id) => Some(uci_line_from(tree, id)),
        None => {
            let (_, record) = parent.position().play(best).ok()?;
            Some(vec![record.uci])
        }
    }
}

fn is_auto_variation(ann: &NodeAnnotations) -> bool {
    let mut tag = AutoTag::default();
    for cmd in &ann.extra_commands {
        if cmd.name == AUTO_TAG_COMMAND {
            tag.merge_from_str(&cmd.value);
        }
    }
    tag.var_len.is_some()
}

/// The legal move `<move>` of a note `"<move> was best"` in `comment` (see [`format_auto_note`]).
fn move_named_best(comment: &str, position: &PositionState) -> Option<Move> {
    comment.match_indices(" was best").find_map(|(end, _)| {
        let san = comment[..end].split_whitespace().next_back()?;
        position.parse_san(san).ok()
    })
}

/// UCI moves from `first` (inclusive) to the end of its line.
fn uci_line_from(tree: &GameTree, first: NodeId) -> Vec<String> {
    let mut line = Vec::new();
    let mut next = tree.node(first);
    while let Some(node) = next {
        line.extend(node.incoming().map(|record| record.uci.clone()));
        next = node.children().first().and_then(|&id| tree.node(id));
    }
    line
}

fn resolve_best_move(parent_pos: &PositionState, best_uci: Option<&str>) -> Option<(Move, String)> {
    let uci = best_uci?.trim();
    if uci.is_empty() {
        return None;
    }
    let mv = parent_pos.parse_uci(uci).ok()?;
    let (_, record) = parent_pos.play(mv).ok()?;
    Some((mv, record.san))
}

fn parent_has_move_child(tree: &GameTree, parent_id: NodeId, mv: Move) -> bool {
    let Some(parent) = tree.node(parent_id) else {
        return false;
    };
    parent.children().iter().any(|&child_id| {
        tree.node(child_id)
            .and_then(GameNode::incoming)
            .is_some_and(|rec| rec.mv == mv)
    })
}

fn insert_auto_variation(
    tree: &mut GameTree,
    parent_id: NodeId,
    best_pv: &[String],
    max_plies: usize,
) -> Result<Option<NodeId>, CoreError> {
    let mut curr = parent_id;
    let mut var_root: Option<NodeId> = None;
    let mut inserted = 0usize;

    for uci in best_pv.iter().take(max_plies) {
        let next_mv = {
            let Some(curr_node) = tree.node(curr) else {
                break;
            };
            match curr_node.position().parse_uci(uci) {
                Ok(mv) => mv,
                Err(_) => break,
            }
        };
        let next_id = tree.add_move(curr, next_mv)?;
        if var_root.is_none() {
            var_root = Some(next_id);
        }
        curr = next_id;
        inserted += 1;
    }

    if let Some(root_id) = var_root
        && inserted > 0
    {
        let ann = tree.annotations_mut(root_id)?;
        let mut tag = take_auto_tag(ann);
        tag.var_len = Some(inserted);
        write_auto_tag(ann, &tag);
    }

    Ok(var_root)
}

fn strip_parent_auto_variations(tree: &mut GameTree, parent_id: NodeId) {
    let siblings: Vec<NodeId> = tree
        .node(parent_id)
        .map(|n| n.children().iter().skip(1).copied().collect())
        .unwrap_or_default();

    for sib_id in siblings {
        let var_len = {
            let Ok(ann) = tree.annotations_mut(sib_id) else {
                continue;
            };
            let mut tag = take_auto_tag(ann);
            let var_len = tag.var_len.take();
            write_auto_tag(ann, &tag);
            var_len
        };
        if let Some(len) = var_len {
            prune_auto_variation(tree, sib_id, len);
        }
    }
}

/// Prune untouched auto-generated nodes in a variation chain `[var_root, ..., len]`, walking from
/// the tail back toward `var_root`. Stops as soon as any node has user annotations, remaining
/// children (user extensions or sub-variations), or has been promoted onto the main line.
fn prune_auto_variation(tree: &mut GameTree, var_root: NodeId, var_len: usize) -> (usize, bool) {
    if var_len == 0 || !tree.contains(var_root) {
        return (0, false);
    }
    if tree.is_on_main_line(var_root).unwrap_or(true) {
        return (0, false);
    }

    let mut chain = Vec::with_capacity(var_len);
    let mut curr = Some(var_root);
    while chain.len() < var_len {
        let Some(id) = curr else {
            break;
        };
        chain.push(id);
        curr = tree.node(id).and_then(|n| n.children().first().copied());
    }

    let mut deleted = 0usize;
    for id in chain.into_iter().rev() {
        let can_delete = tree.node(id).is_some_and(|node| {
            node.parent().is_some()
                && node.children().is_empty()
                && node.annotations().is_empty()
                && !tree.is_on_main_line(id).unwrap_or(true)
        });
        if !can_delete {
            break;
        }
        if tree.delete_subtree(id).is_ok() {
            deleted += 1;
        } else {
            break;
        }
    }

    (deleted, !tree.contains(var_root))
}

fn collect_post_order(tree: &GameTree) -> Vec<NodeId> {
    let mut out = Vec::with_capacity(tree.len());
    let mut stack: Vec<(NodeId, bool)> = vec![(tree.root(), false)];
    while let Some((id, visited)) = stack.pop() {
        if visited {
            out.push(id);
            continue;
        }
        let Some(node) = tree.node(id) else {
            continue;
        };
        stack.push((id, true));
        for &child in node.children().iter().rev() {
            stack.push((child, false));
        }
    }
    out
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct AutoTag {
    eval: Option<String>,
    nag: Option<u8>,
    note: Option<(MoveClassification, Option<String>)>,
    var_len: Option<usize>,
}

impl AutoTag {
    fn is_empty(&self) -> bool {
        self.eval.is_none() && self.nag.is_none() && self.note.is_none() && self.var_len.is_none()
    }

    fn encode(&self) -> String {
        let mut parts = Vec::new();
        if let Some(eval) = &self.eval {
            parts.push(format!("eval={eval}"));
        }
        if let Some(nag) = self.nag {
            parts.push(format!("nag={nag}"));
        }
        if let Some((class, best_san)) = &self.note
            && let Some(nag) = class.nag()
        {
            match best_san.as_deref().filter(|s| !s.is_empty()) {
                Some(san) => parts.push(format!("note={}:{san}", nag.0)),
                None => parts.push(format!("note={}", nag.0)),
            }
        }
        if let Some(var_len) = self.var_len
            && var_len > 0
        {
            parts.push(format!("var={var_len}"));
        }
        parts.join(";")
    }

    fn merge_from_str(&mut self, value: &str) {
        for part in value.split(';').map(str::trim).filter(|s| !s.is_empty()) {
            let Some((key, val)) = part.split_once('=') else {
                continue;
            };
            let key = key.trim();
            let val = val.trim();
            match key {
                "eval" if !val.is_empty() => {
                    self.eval = Some(val.to_owned());
                }
                "nag" => {
                    if let Ok(code) = val.parse::<u8>() {
                        self.nag = Some(code);
                    }
                }
                "note" => {
                    let (code_str, best_san) = match val.split_once(':') {
                        Some((c, san)) => {
                            let san = san.trim();
                            let san = if san.is_empty() {
                                None
                            } else {
                                Some(san.to_owned())
                            };
                            (c.trim(), san)
                        }
                        None => (val, None),
                    };
                    if let Ok(code) = code_str.parse::<u8>()
                        && let Some(class) = MoveClassification::from_nag_code(code)
                    {
                        self.note = Some((class, best_san));
                    }
                }
                "var" => {
                    if let Ok(len) = val.parse::<usize>()
                        && len > 0
                    {
                        self.var_len = Some(len);
                    }
                }
                _ => {}
            }
        }
    }
}

fn take_auto_tag(ann: &mut NodeAnnotations) -> AutoTag {
    let mut tag = AutoTag::default();
    ann.extra_commands.retain(|cmd| {
        if cmd.name == AUTO_TAG_COMMAND {
            tag.merge_from_str(&cmd.value);
            false
        } else {
            true
        }
    });
    tag
}

fn write_auto_tag(ann: &mut NodeAnnotations, tag: &AutoTag) {
    ann.extra_commands
        .retain(|cmd| cmd.name != AUTO_TAG_COMMAND);
    if !tag.is_empty() {
        ann.extra_commands
            .push(CommentCommand::new(AUTO_TAG_COMMAND, tag.encode()));
    }
}

fn strip_tagged_eval(ann: &mut NodeAnnotations, tag: &mut AutoTag) -> bool {
    let Some(expected) = tag.eval.take() else {
        return false;
    };
    if ann.eval.as_deref().map(str::trim) == Some(expected.as_str()) {
        ann.eval = None;
        true
    } else {
        false
    }
}

fn strip_tagged_nag(ann: &mut NodeAnnotations, tag: &mut AutoTag) -> bool {
    let Some(code) = tag.nag.take() else {
        return false;
    };
    ann.remove_nag(Nag(code))
}

fn strip_tagged_note(ann: &mut NodeAnnotations, tag: &mut AutoTag) -> bool {
    let Some((class, best_san)) = tag.note.take() else {
        return false;
    };
    let Some(note_text) = format_auto_note(class, best_san.as_deref()) else {
        return false;
    };
    remove_auto_note(&mut ann.comment, &note_text)
}

fn append_note(comment: &mut String, note: &str) {
    let trimmed = comment.trim_end();
    if trimmed.is_empty() {
        comment.clear();
        comment.push_str(note);
    } else {
        comment.truncate(trimmed.len());
        comment.push('\n');
        comment.push_str(note);
    }
}

fn find_note_span(comment: &str, note: &str) -> Option<(usize, usize)> {
    if note.is_empty() {
        return None;
    }
    let mut search_from = 0usize;
    let mut last_match = None;
    while let Some(rel) = comment[search_from..].find(note) {
        let start = search_from + rel;
        let end = start + note.len();
        let left_ok = comment[..start]
            .chars()
            .next_back()
            .is_none_or(char::is_whitespace);
        let right_ok = comment[end..]
            .chars()
            .next()
            .is_none_or(char::is_whitespace);
        if left_ok && right_ok {
            last_match = Some((start, end));
        }
        search_from = start + note.len();
    }
    last_match
}

fn remove_auto_note(comment: &mut String, note: &str) -> bool {
    let Some((start, end)) = find_note_span(comment, note) else {
        return false;
    };
    let before = &comment[..start];
    let after = &comment[end..];
    let new_comment = if before.trim().is_empty() {
        after.trim_start_matches([' ', '\t', '\n']).to_owned()
    } else if after.trim().is_empty() {
        before.trim_end_matches([' ', '\t', '\n']).to_owned()
    } else if before.ends_with('\n') || after.starts_with('\n') {
        format!(
            "{}\n{}",
            before.trim_end_matches([' ', '\t', '\n']),
            after.trim_start_matches([' ', '\t', '\n'])
        )
    } else {
        format!(
            "{} {}",
            before.trim_end_matches([' ', '\t']),
            after.trim_start_matches([' ', '\t'])
        )
    };
    *comment = new_comment;
    true
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use shakmaty::{CastlingMode, Square};

    use super::*;
    use crate::annotations::{BoardDrawing, DrawingColor};
    use crate::pgn::{parse_pgn, serialize_pgn};

    /// Annotates `nodes` one after the other, as a whole-game analysis does.
    fn annotate_nodes(
        tree: &mut GameTree,
        nodes: &[NodeId],
        analyses: &HashMap<NodeId, PositionAnalysis>,
        options: &AutoAnnotateOptions,
    ) -> Result<AutoAnnotateSummary, CoreError> {
        let mut summary = AutoAnnotateSummary::default();

        for &node_id in nodes {
            let parent_id = {
                let node = tree
                    .node(node_id)
                    .ok_or(CoreError::InvalidNodeId(node_id))?;
                node.parent()
            };
            let Some(parent_id) = parent_id else {
                continue;
            };

            let parent_analysis = analyses.get(&parent_id);
            let child_analysis = analyses.get(&node_id);
            if parent_analysis.is_none()
                && child_analysis.is_none()
                && tree
                    .node(node_id)
                    .and_then(|n| eval_for_terminal_position(n.position()))
                    .is_none()
            {
                continue;
            }

            let outcome = annotate_move(tree, node_id, parent_analysis, child_analysis, options)?;
            if outcome.eval_added
                || outcome.nag_added.is_some()
                || outcome.note_added
                || outcome.variation_root.is_some()
                || outcome.assessment.is_some()
            {
                summary.annotated_moves += 1;
            }
            if outcome.eval_added {
                summary.evals_added += 1;
            }
            if let Some(assess) = outcome.assessment {
                match assess.classification {
                    MoveClassification::Ok => {}
                    MoveClassification::Inaccuracy => summary.inaccuracies += 1,
                    MoveClassification::Mistake => summary.mistakes += 1,
                    MoveClassification::Blunder => summary.blunders += 1,
                }
            }
            if outcome.note_added {
                summary.notes_added += 1;
            }
            if outcome.variation_root.is_some() {
                summary.variations_added += 1;
            }
        }

        Ok(summary)
    }

    fn eval_wdl(win: u16, draw: u16, loss: u16) -> Eval {
        Eval {
            score: Some(Score::Cp(0)),
            wdl: Some(Wdl { win, draw, loss }),
            ..Eval::default()
        }
    }

    fn eval_cp(cp: i32) -> Eval {
        Eval {
            score: Some(Score::Cp(cp)),
            ..Eval::default()
        }
    }

    fn eval_mate(winner: Color, moves: u32) -> Eval {
        Eval {
            score: Some(Score::Mate { winner, moves }),
            ..Eval::default()
        }
    }

    fn analysis(eval: Eval, pv: &[&str]) -> PositionAnalysis {
        PositionAnalysis {
            eval,
            best_pv: pv.iter().map(|s| (*s).to_owned()).collect(),
        }
    }

    #[test]
    fn classifies_moves_by_expected_score_loss_for_both_sides_and_mates() {
        let thresholds = ClassificationThresholds::default();

        // White loses 0.049 -> Ok; 0.05 -> Inaccuracy; 0.10 -> Mistake; 0.20 -> Blunder.
        let before_w = eval_wdl(500, 400, 100); // E = 0.700
        let ok_w = eval_wdl(451, 400, 149); // E = 0.651, loss = 0.049
        let inacc_w = eval_wdl(450, 400, 150); // E = 0.650, loss = 0.050
        let mistake_w = eval_wdl(400, 400, 200); // E = 0.600, loss = 0.100
        let blunder_w = eval_wdl(300, 400, 300); // E = 0.500, loss = 0.200
        let better_w = eval_wdl(550, 400, 50); // E = 0.750, negative delta clamped to 0.0

        assert_eq!(
            classify_move(&before_w, &ok_w, Color::White, false, thresholds)
                .expect("ok")
                .classification,
            MoveClassification::Ok
        );
        assert_eq!(
            classify_move(&before_w, &inacc_w, Color::White, false, thresholds)
                .expect("inacc")
                .classification,
            MoveClassification::Inaccuracy
        );
        assert_eq!(
            classify_move(&before_w, &mistake_w, Color::White, false, thresholds)
                .expect("mistake")
                .classification,
            MoveClassification::Mistake
        );
        assert_eq!(
            classify_move(&before_w, &blunder_w, Color::White, false, thresholds)
                .expect("blunder")
                .classification,
            MoveClassification::Blunder
        );
        let gain = classify_move(&before_w, &better_w, Color::White, false, thresholds)
            .expect("clamped gain");
        assert_eq!(gain.classification, MoveClassification::Ok);
        assert_eq!(gain.expected_score_loss, 0.0);

        // Playing the engine's best move is never flagged even if depth drift lowers eval.
        let best_drift =
            classify_move(&before_w, &blunder_w, Color::White, true, thresholds).expect("best");
        assert_eq!(best_drift.classification, MoveClassification::Ok);
        assert_eq!(best_drift.expected_score_loss, 0.0);

        // Black's expected score is (1 - E_white): White going from E=0.50 to E=0.72 loses 0.22 for Black.
        let before_b = eval_wdl(300, 400, 300); // White E = 0.50, Black E = 0.50
        let after_b = eval_wdl(520, 400, 80); // White E = 0.72, Black E = 0.28 -> loss 0.22
        let black_blunder =
            classify_move(&before_b, &after_b, Color::Black, false, thresholds).expect("black");
        assert_eq!(black_blunder.classification, MoveClassification::Blunder);
        assert!((black_blunder.expected_score_loss - 0.22).abs() < 1e-9);

        // MCTS Q-only evaluation works through E = (Q + 1) / 2.
        let q_before = Eval {
            q: Some(0.40), // White E = 0.70
            ..Eval::default()
        };
        let q_after = Eval {
            q: Some(0.16), // White E = 0.58 -> loss = 0.12
            ..Eval::default()
        };
        assert_eq!(
            classify_move(&q_before, &q_after, Color::White, false, thresholds)
                .expect("q")
                .classification,
            MoveClassification::Mistake
        );

        // Mate transitions: missing mate is a blunder, walking into mate is a blunder,
        // already getting mated stays Ok (0.0 -> 0.0).
        assert_eq!(
            classify_move(
                &eval_mate(Color::White, 2),
                &eval_cp(50),
                Color::White,
                false,
                thresholds
            )
            .expect("missed mate")
            .classification,
            MoveClassification::Blunder
        );
        assert_eq!(
            classify_move(
                &eval_cp(0),
                &eval_mate(Color::Black, 3),
                Color::White,
                false,
                thresholds
            )
            .expect("walked into mate")
            .classification,
            MoveClassification::Blunder
        );
        assert_eq!(
            classify_move(
                &eval_mate(Color::Black, 4),
                &eval_mate(Color::Black, 2),
                Color::White,
                false,
                thresholds
            )
            .expect("already mated")
            .classification,
            MoveClassification::Ok
        );

        // Missing eval returns None.
        assert_eq!(
            classify_move(
                &Eval::default(),
                &eval_cp(0),
                Color::White,
                false,
                thresholds
            ),
            None
        );

        // Custom and malformed thresholds normalize cleanly.
        let strict = ClassificationThresholds {
            inaccuracy: 0.02,
            mistake: 0.06,
            blunder: 0.12,
        };
        assert_eq!(classify_loss(0.03, strict), MoveClassification::Inaccuracy);
        assert_eq!(classify_loss(0.07, strict), MoveClassification::Mistake);
        assert_eq!(classify_loss(0.13, strict), MoveClassification::Blunder);

        let messy = ClassificationThresholds {
            inaccuracy: f64::NAN,
            mistake: 0.02, // below default inaccuracy 0.05 -> clamped up to 0.05
            blunder: -1.0, // clamped to 0.0 then up to 0.05
        }
        .normalized();
        assert_eq!(messy.inaccuracy, 0.05);
        assert_eq!(messy.mistake, 0.05);
        assert_eq!(messy.blunder, 0.05);
    }

    #[test]
    fn terminal_positions_produce_expected_evals() {
        // Fool's mate: White is checkmated -> Black wins (E = 0.0).
        let mut tree = GameTree::new();
        let f3 = tree.add_san_move(tree.root(), "f3").expect("f3");
        let e5 = tree.add_san_move(f3, "e5").expect("e5");
        let g4 = tree.add_san_move(e5, "g4").expect("g4");
        let qh4 = tree.add_san_move(g4, "Qh4#").expect("Qh4#");
        let mate_eval = eval_for_terminal_position(tree.node(qh4).expect("qh4").position())
            .expect("checkmate eval");
        assert_eq!(
            mate_eval.score,
            Some(Score::Mate {
                winner: Color::Black,
                moves: 0
            })
        );
        assert_eq!(mate_eval.expected_score(), Some(0.0));
        assert_eq!(mate_eval.to_pgn_eval(), None);

        // Ongoing position returns None.
        assert_eq!(
            eval_for_terminal_position(tree.node(g4).expect("g4").position()),
            None
        );

        // Stalemate and insufficient material -> draw (E = 0.5).
        let stalemate =
            PositionState::from_fen("7k/5Q2/6K1/8/8/8/8/8 b - - 0 1", CastlingMode::Standard)
                .expect("stalemate fen");
        let stale_eval = eval_for_terminal_position(&stalemate).expect("stalemate eval");
        assert_eq!(stale_eval.expected_score(), Some(0.5));
        assert_eq!(stale_eval.to_pgn_eval().as_deref(), Some("0.00"));

        let kk = PositionState::from_fen("7k/8/8/8/8/8/8/K7 w - - 0 1", CastlingMode::Standard)
            .expect("k vs k");
        assert_eq!(
            eval_for_terminal_position(&kk)
                .expect("insufficient material")
                .expected_score(),
            Some(0.5)
        );
    }

    #[test]
    fn annotates_game_round_trips_through_pgn_and_strips_cleanly() {
        // 1. e4 e5 2. Nf3 d6 3. Bc4 Bg4?! 4. Nc3 g6? 5. Nxe5 Bxd1?? 6. Bxf7+ Ke7 7. Nd5#
        let mut tree = GameTree::new();
        let root = tree.root();
        let e4 = tree.add_san_move(root, "e4").expect("e4");
        let e5 = tree.add_san_move(e4, "e5").expect("e5");
        let nf3 = tree.add_san_move(e5, "Nf3").expect("Nf3");
        let d6 = tree.add_san_move(nf3, "d6").expect("d6");
        let bc4 = tree.add_san_move(d6, "Bc4").expect("Bc4");
        let bg4 = tree.add_san_move(bc4, "Bg4").expect("Bg4");
        let nc3 = tree.add_san_move(bg4, "Nc3").expect("Nc3");
        let g6 = tree.add_san_move(nc3, "g6").expect("g6");
        let nxe5 = tree.add_san_move(g6, "Nxe5").expect("Nxe5");
        let bxd1 = tree.add_san_move(nxe5, "Bxd1").expect("Bxd1");
        let bxf7 = tree.add_san_move(bxd1, "Bxf7+").expect("Bxf7+");
        let ke7 = tree.add_san_move(bxf7, "Ke7").expect("Ke7");
        let nd5 = tree.add_san_move(ke7, "Nd5#").expect("Nd5#");

        let original_pgn = serialize_pgn(&tree);

        let mut analyses = HashMap::new();
        analyses.insert(root, analysis(eval_cp(20), &["e2e4", "e7e5"]));
        analyses.insert(e4, analysis(eval_cp(18), &["e7e5", "g1f3"]));
        analyses.insert(e5, analysis(eval_cp(22), &["g1f3", "b8c6"]));
        analyses.insert(nf3, analysis(eval_cp(19), &["b8c6", "f1b5"]));
        analyses.insert(d6, analysis(eval_cp(48), &["d2d4", "e5d4"]));
        analyses.insert(
            bc4,
            analysis(eval_cp(42), &["f8e7", "d2d4", "e5d4", "f3d4", "g8f6"]),
        );
        // Bg4 loses ~0.068 E for Black -> Inaccuracy (?!)
        analyses.insert(bg4, analysis(eval_cp(120), &["b1c3", "g8f6"]));
        analyses.insert(nc3, analysis(eval_cp(115), &["b8c6", "h2h3", "g4h5"]));
        // g6 loses ~0.16 E for Black -> Mistake (?)
        analyses.insert(g6, analysis(eval_cp(310), &["f3e5", "d6e5"]));
        analyses.insert(nxe5, analysis(eval_cp(305), &["d6e5", "d1g4", "g8f6"]));
        // Bxd1 walks into #2 -> Blunder (??)
        analyses.insert(
            bxd1,
            analysis(eval_mate(Color::White, 2), &["c4f7", "e8e7", "c3d5"]),
        );
        analyses.insert(
            bxf7,
            analysis(eval_mate(Color::White, 1), &["e8e7", "c3d5"]),
        );
        analyses.insert(ke7, analysis(eval_mate(Color::White, 1), &["c3d5"]));
        // Intentionally omit `nd5` (terminal checkmate) to verify terminal eval synthesis.

        let main_line = tree.main_line();
        let options = AutoAnnotateOptions {
            max_variation_plies: 3,
            ..AutoAnnotateOptions::default()
        };
        let summary = annotate_nodes(&mut tree, &main_line, &analyses, &options).expect("annotate");

        assert!(has_auto_annotations(&tree));
        assert_eq!(summary.inaccuracies, 1);
        assert_eq!(summary.mistakes, 1);
        assert_eq!(summary.blunders, 1);
        assert_eq!(summary.notes_added, 3);
        assert_eq!(summary.variations_added, 3);
        // 12 non-terminal moves receive [%eval]; checkmate `nd5` intentionally omits [%eval].
        assert_eq!(summary.evals_added, 12);

        // Verify Bg4 (Inaccuracy), g6 (Mistake), Bxd1 (Blunder), and Nd5# (Ok, no eval).
        let bg4_ann = tree.annotations(bg4).expect("bg4 ann");
        assert_eq!(bg4_ann.eval.as_deref(), Some("1.20"));
        assert_eq!(bg4_ann.move_nag(), Some(Nag::DUBIOUS));
        assert_eq!(bg4_ann.comment, "Inaccuracy. Be7 was best.");
        // Best-line variation capped to max_variation_plies = 3: (3... Be7 4. d4 exd4).
        let bg4_var = tree.node(bc4).expect("bc4").children()[1];
        assert_eq!(
            tree.node(bg4_var).expect("var").incoming().expect("in").san,
            "Be7"
        );
        let var_len = tree
            .path_to_node(tree.end_of_line(bg4_var).expect("eol"))
            .expect("path")
            .len()
            - tree.path_to_node(bc4).expect("parent path").len();
        assert_eq!(var_len, 3);

        let g6_ann = tree.annotations(g6).expect("g6 ann");
        assert_eq!(g6_ann.move_nag(), Some(Nag::MISTAKE));
        assert_eq!(g6_ann.comment, "Mistake. Nc6 was best.");

        let bxd1_ann = tree.annotations(bxd1).expect("bxd1 ann");
        assert_eq!(bxd1_ann.eval.as_deref(), Some("#2"));
        assert_eq!(bxd1_ann.move_nag(), Some(Nag::BLUNDER));
        assert_eq!(bxd1_ann.comment, "Blunder. dxe5 was best.");

        let nd5_ann = tree.annotations(nd5).expect("nd5 ann");
        assert_eq!(nd5_ann.eval, None);
        assert_eq!(nd5_ann.move_nag(), None);
        assert!(nd5_ann.comment.is_empty());

        // Round-trip through PGN and strip auto-annotations after reload.
        let annotated_pgn = serialize_pgn(&tree);
        let mut reloaded = parse_pgn(&annotated_pgn).expect("reparse annotated pgn");
        assert!(has_auto_annotations(&reloaded));

        let stripped = strip_auto_annotations(&mut reloaded);
        assert!(!stripped.is_empty());
        assert_eq!(stripped.evals_removed, 12);
        assert_eq!(stripped.nags_removed, 3);
        assert_eq!(stripped.notes_removed, 3);
        assert_eq!(stripped.variations_removed, 3);
        assert!(!has_auto_annotations(&reloaded));
        assert_eq!(serialize_pgn(&reloaded), original_pgn);
    }

    #[test]
    fn preserves_all_user_annotations_and_variations_across_annotate_and_strip() {
        let mut tree = GameTree::new();
        let root = tree.root();
        let e4 = tree.add_san_move(root, "e4").expect("e4");
        let e5 = tree.add_san_move(e4, "e5").expect("e5");
        let f4 = tree.add_san_move(e5, "f4").expect("f4");
        let bc5 = tree.add_san_move(f4, "Bc5").expect("Bc5");

        // User-authored annotations on `f4` and `bc5`:
        {
            let ann = tree.annotations_mut(f4).expect("f4 ann");
            ann.set_comment("King's Gambit!");
            ann.set_move_nag(Some(Nag::INTERESTING), false);
            ann.add_nag(Nag(14));
            ann.set_eval(Some("0.15".to_owned()));
            ann.clock = Some("0:05:00".to_owned());
            ann.toggle_drawing(BoardDrawing::from_squares(
                DrawingColor::Green,
                Square::F2,
                Square::F4,
            ));
        }
        {
            let ann = tree.annotations_mut(bc5).expect("bc5 ann");
            ann.set_comment("Declining the gambit");
            ann.add_nag(Nag(10));
        }
        // User already entered a manual variation `(2... exf4 3. Nf3)` at `f4`.
        let user_exf4 = tree.add_san_move(f4, "exf4").expect("manual exf4");
        let _user_nf3 = tree.add_san_move(user_exf4, "Nf3").expect("manual Nf3");
        tree.annotations_mut(user_exf4)
            .expect("ann")
            .set_comment("Accepted line");

        let before_pgn = serialize_pgn(&tree);

        let mut analyses = HashMap::new();
        // Make `f4` look like a Mistake (best move `Nf3`) and `bc5` a Blunder (best move `exf4`).
        analyses.insert(e5, analysis(eval_wdl(500, 400, 100), &["g1f3", "b8c6"])); // E=0.70
        analyses.insert(f4, analysis(eval_wdl(380, 400, 220), &["e5f4", "g1f3"])); // E=0.58 (loss 0.12)
        analyses.insert(bc5, analysis(eval_wdl(650, 300, 50), &["g1f3", "d7d6"])); // Black E=0.42 -> 0.20 (loss 0.22)

        let main_line = tree.main_line();
        annotate_nodes(
            &mut tree,
            &main_line,
            &analyses,
            &AutoAnnotateOptions::default(),
        )
        .expect("annotate");

        // On `f4`: user's eval ("0.15"), move NAG (`!?`), positional NAG (`+=`), clock, drawing,
        // and prose are preserved; auto note is appended cleanly and Nf3 variation added.
        let f4_ann = tree.annotations(f4).expect("f4");
        assert_eq!(f4_ann.eval.as_deref(), Some("0.15"));
        assert_eq!(f4_ann.move_nag(), Some(Nag::INTERESTING));
        assert!(f4_ann.nags.contains(&Nag(14)));
        assert_eq!(f4_ann.clock.as_deref(), Some("0:05:00"));
        assert_eq!(f4_ann.drawings.len(), 1);
        assert_eq!(f4_ann.comment, "King's Gambit!\nMistake. Nf3 was best.");
        assert_eq!(tree.node(e5).expect("e5").children().len(), 2);

        // On `bc5`: user's positional NAG (`=`) is preserved alongside auto `$4` (`??`),
        // user's prose is preserved with auto note appended, and user's existing `(2... exf4)`
        // variation was NOT duplicated or overwritten!
        let bc5_ann = tree.annotations(bc5).expect("bc5");
        assert_eq!(bc5_ann.move_nag(), Some(Nag::BLUNDER));
        assert!(bc5_ann.nags.contains(&Nag(10)));
        assert_eq!(
            bc5_ann.comment,
            "Declining the gambit\nBlunder. exf4 was best."
        );
        assert_eq!(tree.node(f4).expect("f4").children(), &[bc5, user_exf4]);
        assert_eq!(
            tree.annotations(user_exf4).expect("user var").comment,
            "Accepted line"
        );

        // Strip after PGN round-trip restores the exact pre-annotation game.
        let mut reloaded = parse_pgn(&serialize_pgn(&tree)).expect("reparse");
        strip_auto_annotations(&mut reloaded);
        assert!(!has_auto_annotations(&reloaded));
        assert_eq!(serialize_pgn(&reloaded), before_pgn);
    }

    #[test]
    fn stripping_respects_user_edits_made_after_auto_annotation() {
        let mut tree = GameTree::new();
        let root = tree.root();
        let e4 = tree.add_san_move(root, "e4").expect("e4");
        let e5 = tree.add_san_move(e4, "e5").expect("e5");
        let qh5 = tree.add_san_move(e5, "Qh5").expect("Qh5");
        let g6 = tree.add_san_move(qh5, "g6").expect("g6");

        let mut analyses = HashMap::new();
        analyses.insert(
            e5,
            analysis(eval_wdl(500, 400, 100), &["g1f3", "b8c6", "f1b5", "a7a6"]),
        );
        analyses.insert(
            qh5,
            analysis(eval_wdl(350, 400, 250), &["b8c6", "f1c4", "g7g6"]),
        );
        analyses.insert(g6, analysis(eval_wdl(700, 250, 50), &["h5e5", "d8e7"]));

        let main_line = tree.main_line();
        annotate_nodes(
            &mut tree,
            &main_line,
            &analyses,
            &AutoAnnotateOptions::default(),
        )
        .expect("annotate");

        // 1. On `qh5`, user changes the auto `$2` (`?`) to `$5` (`!?`) and appends their own comment.
        tree.annotations_mut(qh5)
            .expect("qh5 ann")
            .set_move_nag(Some(Nag::INTERESTING), false);
        let qh5_comment = format!(
            "{}\nMy own follow-up note",
            tree.annotations(qh5).expect("qh5").comment
        );
        tree.annotations_mut(qh5)
            .expect("qh5 ann")
            .set_comment(qh5_comment);

        // 2. Inside `qh5`'s auto-variation `(2. Nf3 Nc6 3. Bb5 a6)`, user adds a comment on `2... Nc6`.
        let nf3_var = tree.node(e5).expect("e5").children()[1];
        let nc6_var = tree.main_child(nf3_var).expect("c").expect("nc6");
        let bb5_var = tree.main_child(nc6_var).expect("c").expect("bb5");
        let a6_var = tree.main_child(bb5_var).expect("c").expect("a6");
        tree.annotations_mut(nc6_var)
            .expect("nc6 ann")
            .set_comment("Solid defense");

        // 3. On `g6`, user replaces the auto-note with their own text and promotes its auto-variation
        // `(2... Nc6 3. Bc4 g6)` to the main line!
        tree.annotations_mut(g6)
            .expect("g6 ann")
            .set_comment("Completely rewrote this note");
        let nc6_black_var = tree.node(qh5).expect("qh5").children()[1];
        tree.promote_to_main_line(nc6_black_var)
            .expect("promote auto var");

        // Strip auto-annotations!
        strip_auto_annotations(&mut tree);
        assert!(!has_auto_annotations(&tree));

        // Check 1: user's `$5` survived and only the auto-note was removed, keeping user follow-up.
        let qh5_ann = tree.annotations(qh5).expect("qh5");
        assert_eq!(qh5_ann.move_nag(), Some(Nag::INTERESTING));
        assert_eq!(qh5_ann.comment, "My own follow-up note");

        // Check 2: commented prefix `(2. Nf3 Nc6 { Solid defense })` survived, untouched tail pruned!
        assert!(tree.contains(nf3_var));
        assert!(tree.contains(nc6_var));
        assert!(!tree.contains(bb5_var));
        assert!(!tree.contains(a6_var));
        assert_eq!(
            tree.annotations(nc6_var).expect("nc6").comment,
            "Solid defense"
        );

        // Check 3: user's rewritten note on `g6` AND promoted main-line `nc6_black_var` survived!
        assert_eq!(
            tree.annotations(g6).expect("g6").comment,
            "Completely rewrote this note"
        );
        assert!(tree.contains(nc6_black_var));
        assert!(tree.is_on_main_line(nc6_black_var).expect("still main"));
    }

    #[test]
    fn reannotation_is_idempotent_and_supports_backwards_streaming() {
        let mut tree = GameTree::new();
        let root = tree.root();
        let e4 = tree.add_san_move(root, "e4").expect("e4");
        let e5 = tree.add_san_move(e4, "e5").expect("e5");
        let d4 = tree.add_san_move(e5, "d4").expect("d4");
        tree.annotations_mut(d4)
            .expect("ann")
            .set_comment("Center Game");

        let opts = AutoAnnotateOptions::default();

        // Simulate backwards streaming: `d4` finishes before `e5`.
        let d4_pass1 = analysis(eval_wdl(380, 400, 220), &["e5d4"]); // E = 0.58
        annotate_move(&mut tree, d4, None, Some(&d4_pass1), &opts).expect("backwards step 1");
        assert_eq!(
            tree.annotations(d4).expect("d4").eval.as_deref(),
            Some("0.00")
        );
        assert_eq!(tree.annotations(d4).expect("d4").move_nag(), None);

        // Now `e5` finishes -> re-run `annotate_move` on `d4` with both parent & child analyses.
        let e5_pass1 = analysis(eval_wdl(500, 400, 100), &["g1f3", "b8c6"]); // E = 0.70 -> loss 0.12 (Mistake)
        annotate_move(&mut tree, d4, Some(&e5_pass1), Some(&d4_pass1), &opts)
            .expect("backwards step 2");
        assert_eq!(
            tree.annotations(d4).expect("d4").move_nag(),
            Some(Nag::MISTAKE)
        );
        assert_eq!(
            tree.annotations(d4).expect("d4").comment,
            "Center Game\nMistake. Nf3 was best."
        );
        assert_eq!(tree.node(e5).expect("e5").children().len(), 2);

        // Pass 2 (deeper search): says `d4` is a Blunder and `Bc4` is best instead of `Nf3`!
        let e5_pass2 = analysis(eval_wdl(550, 400, 50), &["f1c4", "g8f6"]); // E = 0.75
        let d4_pass2 = analysis(eval_wdl(300, 400, 300), &["e5d4"]); // E = 0.50 -> loss 0.25 (Blunder)
        annotate_move(&mut tree, d4, Some(&e5_pass2), Some(&d4_pass2), &opts).expect("re-annotate");

        // No duplicate notes, no stale Nf3 variation, updated to Blunder + Bc4 variation!
        let d4_ann = tree.annotations(d4).expect("d4");
        assert_eq!(d4_ann.move_nag(), Some(Nag::BLUNDER));
        assert_eq!(d4_ann.comment, "Center Game\nBlunder. Bc4 was best.");
        let siblings = tree.node(e5).expect("e5").children();
        assert_eq!(siblings.len(), 2);
        assert_eq!(
            tree.node(siblings[1])
                .expect("new var")
                .incoming()
                .expect("in")
                .san,
            "Bc4"
        );
    }

    #[test]
    fn chess960_best_line_castling_and_invalid_pv_tail_are_handled_cleanly() {
        let fen960 = "rk2r3/pppppppp/8/8/8/8/PPPPPPPP/RK2R3 w AEae - 0 1";
        let mut tree = GameTree::from_fen(fen960, CastlingMode::Chess960).expect("960");
        let root = tree.root();
        let a3 = tree.add_san_move(root, "a3").expect("a3");

        // Best move is 960 queenside castle `b1a1` (`O-O-O`), followed by an invalid UCI move
        // to confirm partial PV insertion stops cleanly without failing.
        let root_analysis = analysis(eval_wdl(550, 400, 50), &["b1a1", "notamove"]);
        let a3_analysis = analysis(eval_wdl(300, 400, 300), &["b8e8"]);

        let outcome = annotate_move(
            &mut tree,
            a3,
            Some(&root_analysis),
            Some(&a3_analysis),
            &AutoAnnotateOptions::default(),
        )
        .expect("960 annotate");

        assert_eq!(
            outcome.assessment.expect("assess").classification,
            MoveClassification::Blunder
        );
        assert_eq!(
            tree.annotations(a3).expect("a3").comment,
            "Blunder. O-O-O was best."
        );
        let var_root = outcome.variation_root.expect("960 best variation");
        assert_eq!(
            tree.node(var_root)
                .expect("var")
                .incoming()
                .expect("in")
                .san,
            "O-O-O"
        );
        assert!(tree.node(var_root).expect("var").children().is_empty());

        strip_auto_annotations(&mut tree);
        assert!(!tree.contains(var_root));
        assert!(tree.annotations(a3).expect("a3").is_empty());
    }

    #[test]
    fn stripping_preserves_user_extensions_and_subvariations_inside_auto_variations() {
        let mut tree = GameTree::new();
        let root = tree.root();
        let e4 = tree.add_san_move(root, "e4").expect("e4");
        let e5 = tree.add_san_move(e4, "e5").expect("e5");
        let a3 = tree.add_san_move(e5, "a3").expect("a3");
        let a6 = tree.add_san_move(a3, "a6").expect("a6");

        let mut analyses = HashMap::new();
        analyses.insert(e5, analysis(eval_wdl(500, 400, 100), &["g1f3", "b8c6"]));
        analyses.insert(a3, analysis(eval_wdl(350, 400, 250), &["g8f6", "b1c3"]));
        analyses.insert(a6, analysis(eval_wdl(650, 300, 50), &["g1f3"]));

        let main_line = tree.main_line();
        annotate_nodes(
            &mut tree,
            &main_line,
            &analyses,
            &AutoAnnotateOptions::default(),
        )
        .expect("annotate");

        // Extension past auto-variation tail on `(2. Nf3 Nc6)`: user adds `3. Bb5`.
        let nf3_var = tree.node(e5).expect("e5").children()[1];
        let nc6_var = tree.main_child(nf3_var).expect("c").expect("nc6");
        let user_bb5 = tree.add_san_move(nc6_var, "Bb5").expect("user ext");

        // Sub-variation inside `(2... Nf6 3. Nc3)`: user adds `(3. d4)` under `2... Nf6`.
        let nf6_var = tree.node(a3).expect("a3").children()[1];
        let nc3_var = tree.main_child(nf6_var).expect("c").expect("nc3");
        let user_d4 = tree.add_san_move(nf6_var, "d4").expect("user subvar");

        strip_auto_annotations(&mut tree);
        assert!(!has_auto_annotations(&tree));

        // User-extended variation survives completely.
        assert!(tree.contains(nf3_var));
        assert!(tree.contains(nc6_var));
        assert!(tree.contains(user_bb5));

        // User sub-variation survives while untouched auto continuation `3. Nc3` is pruned.
        assert!(tree.contains(nf6_var));
        assert!(tree.contains(user_d4));
        assert!(!tree.contains(nc3_var));
    }

    #[test]
    fn options_disable_individual_outputs_and_empty_pv_emits_label_only_note() {
        let mut tree = GameTree::new();
        let root = tree.root();
        let f3 = tree.add_san_move(root, "f3").expect("f3");

        let root_a = analysis(eval_wdl(500, 400, 100), &[]);
        let f3_a = analysis(eval_wdl(250, 400, 350), &[]);

        let opts = AutoAnnotateOptions {
            emit_eval: false,
            emit_nags: false,
            emit_notes: true,
            emit_variations: true,
            ..AutoAnnotateOptions::default()
        };

        let outcome = annotate_move(&mut tree, f3, Some(&root_a), Some(&f3_a), &opts)
            .expect("annotate empty pv");
        assert!(!outcome.eval_added);
        assert_eq!(outcome.nag_added, None);
        assert!(outcome.note_added);
        assert_eq!(outcome.variation_root, None);
        assert_eq!(tree.annotations(f3).expect("f3").eval, None);
        assert!(tree.annotations(f3).expect("f3").nags.is_empty());
        assert_eq!(tree.annotations(f3).expect("f3").comment, "Blunder.");

        // Existing matching prose (e.g. imported Lichess note) is neither duplicated nor stripped.
        strip_auto_annotations(&mut tree);
        assert!(tree.annotations(f3).expect("f3").is_empty());

        tree.annotations_mut(f3)
            .expect("ann")
            .set_comment("Blunder.");
        let outcome2 = annotate_move(&mut tree, f3, Some(&root_a), Some(&f3_a), &opts)
            .expect("re-annotate with existing note");
        assert!(!outcome2.note_added);
        assert_eq!(tree.annotations(f3).expect("f3").comment, "Blunder.");

        strip_auto_annotations(&mut tree);
        assert_eq!(tree.annotations(f3).expect("f3").comment, "Blunder.");
    }

    #[test]
    fn saved_best_line_needs_an_auto_variation_or_a_best_move_note() {
        fn lines(pgn: &str) -> Vec<Option<Vec<String>>> {
            let tree = parse_pgn(pgn).expect("valid PGN");
            tree.main_line()
                .into_iter()
                .skip(1)
                .map(|id| saved_best_line(&tree, id))
                .collect()
        }
        let line = |moves: &str| Some(moves.split(' ').map(str::to_owned).collect::<Vec<_>>());

        // Lichess: the note names the move, its variation gives the line.
        assert_eq!(
            lines(
                "1. e4 f6? { Mistake. e5 was best. } (1... c5 2. Nf3) (1... e5 2. Nf3 Nc6) \
                 2. a3?? { Blunder. d4 was best. } *"
            ),
            [None, line("e7e5 g1f3 b8c6"), line("d2d4")]
        );
        // Luft's own variation needs no note.
        assert_eq!(
            lines("1. e4 f6? (1... c5) (1... e5 { [%luft var=2] } 2. Nf3) *"),
            [None, line("e7e5 g1f3")]
        );
        // Neither other variations, nor notes naming no legal move or the played one, count.
        assert_eq!(
            lines(
                "1. e4? (1. d4 d5) 1... f6? { That was best. } (1... e5) \
                 2. d4? { d4 was best. } (2. Nc3) *"
            ),
            [None, None, None]
        );
    }

    #[test]
    fn saved_best_line_survives_annotating_saving_and_loading() {
        let mut tree = parse_pgn("1. e4 f6 *").expect("valid PGN");
        let line = tree.main_line();
        let analyses = HashMap::from([
            (line[1], analysis(eval_cp(20), &["e7e5", "g1f3"])),
            (line[2], analysis(eval_cp(400), &["d2d4"])),
        ]);
        annotate_nodes(&mut tree, &line, &analyses, &AutoAnnotateOptions::default())
            .expect("annotate");

        let loaded = parse_pgn(&serialize_pgn(&tree)).expect("round trip");
        let expected = Some(vec!["e7e5".to_owned(), "g1f3".to_owned()]);
        assert_eq!(saved_best_line(&tree, line[2]), expected);
        assert_eq!(saved_best_line(&loaded, loaded.main_line()[2]), expected);
    }
}

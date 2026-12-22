//! Move-number vs evaluation (`E`) graph across the game's main line.
//!
//! Computes all plot geometry, midline-split advantage fills, error-NAG markers, X-axis move
//! ticks, hover/active readouts, and click hit-testing in pure Rust so `.slint` stays strictly
//! presentational.
//!
//! Evaluation sources per main-line node, in priority order:
//! 1. Live / cached engine analysis ([`AnalysisCache`]) — preserves full WDL / Q precision.
//! 2. PGN `[%eval ...]` tag on the node ([`Eval::from_pgn_eval`]) — works immediately on loaded
//!    or pasted annotated PGNs with no engine running.
//! 3. Terminal board outcome ([`eval_for_terminal_position`]) — caps checkmate/stalemate endings
//!    at `1.0` / `0.0` / `0.5` once the game has at least one engine or PGN evaluation.

use std::fmt::Write as _;

use luft_core::{
    Color, Eval, GameReport, GameTree, MoveClassification, NodeId, eval_for_terminal_position,
    game_report,
};

use crate::analysis::{AnalysisCache, NodeAnalysis};
use crate::arrows::{compact_score, winrate};

/// Width of the evaluation graph SVG path viewbox.
pub const EVAL_GRAPH_VIEWBOX_WIDTH: f32 = 1000.0;
/// Height of the evaluation graph SVG path viewbox.
pub const EVAL_GRAPH_VIEWBOX_HEIGHT: f32 = 200.0;
/// Vertical padding inside the viewbox (15%) so extreme scores (`E = 1.0` / `0.0`) and
/// cursor/NAG markers have clean headroom from the plot borders.
const PLOT_PAD_Y: f32 = 30.0;
/// Minimum expected-score vertical span so near-equal games stay readable without over-zooming.
const MIN_E_SPAN: f64 = 0.28;
/// Opposite-side cushion fraction around `E = 0.5` for strictly one-sided games so the 50%
/// midline sits comfortably inside the plot instead of hugging the edge.
const ONE_SIDED_CUSHION_RATIO: f64 = 0.14;
/// Minimum normalized horizontal separation between consecutive X-axis tick labels.
const MIN_TICK_X_GAP: f32 = 0.14;

/// Kind of highlight dot rendered on top of the evaluation curve.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EvalGraphMarkerKind {
    /// Isolated evaluated node without an adjacent evaluated neighbour.
    Point,
    /// Inaccuracy (`?!`, `$6`).
    Inaccuracy,
    /// Mistake (`?`, `$2`).
    Mistake,
    /// Blunder (`??`, `$4`).
    Blunder,
}

impl EvalGraphMarkerKind {
    /// Integer code passed to Slint (`0` = neutral point, `1` = `?!`, `2` = `?`, `3` = `??`).
    #[must_use]
    pub const fn code(self) -> i32 {
        match self {
            Self::Point => 0,
            Self::Inaccuracy => 1,
            Self::Mistake => 2,
            Self::Blunder => 3,
        }
    }

    const fn from_classification(classification: MoveClassification) -> Option<Self> {
        match classification {
            MoveClassification::Ok => None,
            MoveClassification::Inaccuracy => Some(Self::Inaccuracy),
            MoveClassification::Mistake => Some(Self::Mistake),
            MoveClassification::Blunder => Some(Self::Blunder),
        }
    }
}

/// One node along the main line, used for hit-testing clicks/hovers and header readouts.
#[derive(Debug, Clone, PartialEq)]
pub struct EvalGraphPoint {
    pub node_id: NodeId,
    /// Normalized horizontal position in `0.0..=1.0`.
    pub x: f32,
    /// Normalized vertical position in `0.0..=1.0` (matching the viewbox), when evaluated.
    pub y: Option<f32>,
    /// White-POV expected score `E` in `0.0..=1.0`, when evaluated.
    pub expected_score: Option<f64>,
    /// Resolved White-POV evaluation, when available.
    pub eval: Option<Eval>,
    /// Human-readable move label (`"Start"`, `"1. e4"`, `"14... Nc6"`).
    pub move_label: String,
    /// Compact White-POV score + `E%` readout (`"+1.4 (68%)"`, `"#3 (100%)"`, or `""`).
    pub eval_label: String,
    /// Error-NAG severity on this move, if any.
    pub error_kind: Option<EvalGraphMarkerKind>,
}

/// Highlight marker dot rendered on the evaluation graph.
#[derive(Debug, Clone, PartialEq)]
pub struct EvalGraphMarker {
    /// Normalized horizontal position in `0.0..=1.0`.
    pub x: f32,
    /// Normalized vertical position in `0.0..=1.0`.
    pub y: f32,
    pub kind: EvalGraphMarkerKind,
}

/// X-axis move-number tick label.
#[derive(Debug, Clone, PartialEq)]
pub struct EvalGraphTick {
    /// Normalized horizontal position in `0.0..=1.0`.
    pub x: f32,
    /// Move number string (e.g. `"1"`, `"10"`, `"20"`, `"30"`, `"40"`).
    pub label: String,
}

/// Presentational header readout for the active or hovered point.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EvalGraphReadout {
    pub left: String,
    pub right: String,
}

/// Complete projected evaluation graph for the game's main line.
#[derive(Debug, Clone, PartialEq)]
pub struct EvalGraphView {
    /// `true` when the main line has at least one move and at least one engine or PGN evaluation.
    pub visible: bool,
    /// All main-line nodes in ply order (from root to final main-line move).
    pub points: Vec<EvalGraphPoint>,
    /// SVG path commands for White-advantage fills (`E >= 0.5` down to midline).
    pub white_area_commands: String,
    /// SVG path commands for Black-advantage fills (`E <= 0.5` up to midline).
    pub black_area_commands: String,
    /// SVG path commands for the main evaluation curve stroke.
    pub line_commands: String,
    /// Normalized Y (`0.0..=1.0`) of the `E = 0.5` equal midline under the dynamic vertical scale.
    pub midline_y: f32,
    /// Normalized Y (`0.0..=1.0`) of the `E = 0.75` guide line when inside the plotted scale.
    pub guide_75_y: Option<f32>,
    /// Normalized Y (`0.0..=1.0`) of the `E = 0.25` guide line when inside the plotted scale.
    pub guide_25_y: Option<f32>,
    /// Highlight dots for error NAGs and isolated single-point evaluations.
    pub markers: Vec<EvalGraphMarker>,
    /// X-axis move-number tick labels.
    pub ticks: Vec<EvalGraphTick>,
    /// Active cursor normalized X (`0.0..=1.0`).
    pub cursor_x: f32,
    /// Active cursor normalized Y (`0.0..=1.0`) when on the main line and evaluated.
    pub cursor_y: Option<f32>,
    /// `true` when the current node is on the main line (`false` inside a variation).
    pub cursor_on_main_line: bool,
    /// Index into `points` for the active node (or nearest main-line ancestor in a variation).
    pub active_index: usize,
    /// Accuracy and mistake counts of both sides, once the whole main line is evaluated. Uses the
    /// same evaluations and mistake marks as the graph itself.
    pub report: Option<GameReport>,
}

impl Default for EvalGraphView {
    fn default() -> Self {
        Self {
            visible: false,
            points: Vec::new(),
            white_area_commands: String::new(),
            black_area_commands: String::new(),
            line_commands: String::new(),
            midline_y: 0.5,
            guide_75_y: None,
            guide_25_y: None,
            markers: Vec::new(),
            ticks: Vec::new(),
            cursor_x: 0.0,
            cursor_y: None,
            cursor_on_main_line: false,
            active_index: 0,
            report: None,
        }
    }
}

impl EvalGraphView {
    /// Map a normalized horizontal fraction (`0.0..=1.0`) to the nearest main-line point index.
    #[must_use]
    pub fn index_for_x(&self, x_norm: f32) -> Option<usize> {
        let len = self.points.len();
        if len == 0 {
            return None;
        }
        if len == 1 {
            return Some(0);
        }
        let clamped = if x_norm.is_finite() {
            x_norm.clamp(0.0, 1.0)
        } else {
            0.0
        };
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let idx = (clamped * (len - 1) as f32).round() as usize;
        Some(idx.min(len - 1))
    }

    /// Map a normalized horizontal fraction (`0.0..=1.0`) to the nearest main-line [`NodeId`].
    #[must_use]
    pub fn node_at_x(&self, x_norm: f32) -> Option<NodeId> {
        self.index_for_x(x_norm)
            .and_then(|idx| self.points.get(idx))
            .map(|p| p.node_id)
    }

    /// Whether the displayed position is the last of the main line and the only one that still
    /// lacks an evaluation, as after playing a move at the end of an evaluated game.
    #[must_use]
    pub fn lacks_only_active_end(&self) -> bool {
        let Some((last, earlier)) = self.points.split_last() else {
            return false;
        };
        self.cursor_on_main_line
            && self.active_index == earlier.len()
            && last.eval.is_none()
            && earlier.iter().skip(1).all(|point| point.eval.is_some())
    }

    /// Compute the compact header readout for `hovered_index` (or the active cursor when `None`).
    #[must_use]
    pub fn readout(&self, hovered_index: Option<usize>) -> EvalGraphReadout {
        if !self.visible || self.points.is_empty() {
            return EvalGraphReadout::default();
        }
        if let Some(idx) = hovered_index
            && let Some(point) = self.points.get(idx)
        {
            return EvalGraphReadout {
                left: point.move_label.clone(),
                right: if point.eval_label.is_empty() {
                    "—".to_owned()
                } else {
                    point.eval_label.clone()
                },
            };
        }
        let Some(point) = self.points.get(self.active_index) else {
            return EvalGraphReadout::default();
        };
        let left = if self.cursor_on_main_line {
            format!("Eval · {}", point.move_label)
        } else {
            format!("Main line · {}", point.move_label)
        };
        EvalGraphReadout {
            left,
            right: point.eval_label.clone(),
        }
    }
}

/// Evaluation of every main-line position in ply order, from the sources listed in the module
/// documentation. `None` when no position has an engine or PGN evaluation.
fn main_line_evals(
    tree: &GameTree,
    main_line: &[NodeId],
    analysis: &AnalysisCache,
) -> Option<Vec<Option<Eval>>> {
    let has_score = |eval: &Eval| eval.expected_score().is_some();
    let mut has_real_eval = false;
    let evals = main_line
        .iter()
        .map(|&node_id| {
            let node = tree.node(node_id)?;
            let real_eval = analysis
                .get(node_id)
                .and_then(NodeAnalysis::best_line)
                .and_then(|line| line.best_eval())
                .filter(has_score)
                .or_else(|| {
                    node.annotations()
                        .eval
                        .as_deref()
                        .and_then(Eval::from_pgn_eval)
                        .filter(has_score)
                });
            if real_eval.is_some() {
                has_real_eval = true;
                return real_eval;
            }
            // Interior nodes have at least one legal child so they cannot be checkmate or
            // stalemate; only check O(1) insufficient material without legal-move generation.
            if node.children().is_empty() || node.position().is_insufficient_material() {
                eval_for_terminal_position(node.position()).filter(has_score)
            } else {
                None
            }
        })
        .collect();
    has_real_eval.then_some(evals)
}

/// Average accuracy in whole percent; `100%` is kept for sides that lost nothing at all.
#[must_use]
pub fn format_accuracy(accuracy: Option<f64>) -> String {
    match accuracy {
        Some(accuracy) if accuracy < 100.0 => format!("{:.0}%", accuracy.min(99.0)),
        Some(_) => "100%".to_owned(),
        None => "—".to_owned(),
    }
}

/// Project the main-line evaluation graph from `tree`, `current` node, and engine `analysis`.
#[must_use]
pub fn project_eval_graph(
    tree: &GameTree,
    current: NodeId,
    analysis: &AnalysisCache,
) -> EvalGraphView {
    let main_line = tree.main_line();
    if main_line.len() <= 1 {
        return EvalGraphView::default();
    }
    let Some(evals) = main_line_evals(tree, &main_line, analysis) else {
        return EvalGraphView::default();
    };
    let report = game_report(tree, &evals);

    let last_idx = main_line.len() - 1;
    let resolved_scores: Vec<Option<f64>> = evals
        .iter()
        .map(|eval| {
            eval.and_then(|e| e.expected_score())
                .map(|e| e.clamp(0.0, 1.0))
        })
        .collect();
    let y_scale = YScale::from_scores(resolved_scores.iter().copied().flatten());
    let midline_vb = y_scale.y_vb(0.5);
    let midline_y = y_scale.y_norm(0.5);
    let guide_75_y = y_scale.guide_y_norm(0.75);
    let guide_25_y = y_scale.guide_y_norm(0.25);

    let mut points = Vec::with_capacity(main_line.len());
    for (idx, ((node_id, eval), expected_score)) in main_line
        .into_iter()
        .zip(evals)
        .zip(resolved_scores)
        .enumerate()
    {
        let x = idx as f32 / last_idx as f32;
        let y = expected_score.map(|e| y_scale.y_norm(e));
        let move_label = format_main_line_move_label(tree, node_id);
        let eval_label = eval.map(format_graph_eval).unwrap_or_default();
        let error_kind = if idx == 0 {
            None
        } else {
            tree.node(node_id)
                .and_then(|n| n.annotations().marked_mistake())
                .and_then(EvalGraphMarkerKind::from_classification)
        };

        points.push(EvalGraphPoint {
            node_id,
            x,
            y,
            expected_score,
            eval,
            move_label,
            eval_label,
            error_kind,
        });
    }

    let (white_area_commands, black_area_commands, line_commands, isolated_indices) =
        build_curve_paths(&points, midline_vb);

    let mut markers = Vec::new();
    for (idx, point) in points.iter().enumerate() {
        let Some(y) = point.y else {
            continue;
        };
        if let Some(kind) = point.error_kind {
            markers.push(EvalGraphMarker {
                x: point.x,
                y,
                kind,
            });
        } else if isolated_indices.contains(&idx) {
            markers.push(EvalGraphMarker {
                x: point.x,
                y,
                kind: EvalGraphMarkerKind::Point,
            });
        }
    }

    let ticks = build_move_ticks(tree, &points);

    let main_ancestor = tree.main_line_ancestor(current).unwrap_or(tree.root());
    let cursor_on_main_line = main_ancestor == current;
    let active_index = points
        .iter()
        .position(|p| p.node_id == main_ancestor)
        .unwrap_or(0);
    let active_point = &points[active_index];
    let cursor_x = active_point.x;
    let cursor_y = if cursor_on_main_line {
        active_point.y
    } else {
        None
    };

    EvalGraphView {
        visible: true,
        points,
        white_area_commands,
        black_area_commands,
        line_commands,
        midline_y,
        guide_75_y,
        guide_25_y,
        markers,
        ticks,
        cursor_x,
        cursor_y,
        cursor_on_main_line,
        active_index,
        report,
    }
}

/// Dynamic vertical scale for expected score `E` in `[0, 1]`.
///
/// Auto-fits `[min_e, max_e]` around the game's evaluations (always including `E = 0.5` with a
/// minimum span and a small opposite-side cushion for strictly one-sided games) and leaves
/// [`PLOT_PAD_Y`] headroom at top and bottom so `100%`/`0%` lines and cursor dots never clip.
#[derive(Debug, Clone, Copy)]
struct YScale {
    min_e: f64,
    max_e: f64,
}

impl YScale {
    fn from_scores(scores: impl IntoIterator<Item = f64>) -> Self {
        let mut min_e = 0.5_f64;
        let mut max_e = 0.5_f64;
        for e in scores {
            let e = e.clamp(0.0, 1.0);
            min_e = min_e.min(e);
            max_e = max_e.max(e);
        }

        let mut lo = min_e.min(0.5);
        let mut hi = max_e.max(0.5);
        let mut span = hi - lo;
        if span < MIN_E_SPAN {
            let extra = (MIN_E_SPAN - span) / 2.0;
            lo -= extra;
            hi += extra;
            span = hi - lo;
        }
        if lo >= 0.5 - 1e-6 {
            lo = 0.5 - ONE_SIDED_CUSHION_RATIO * span;
        }
        if hi <= 0.5 + 1e-6 {
            hi = 0.5 + ONE_SIDED_CUSHION_RATIO * span;
        }
        lo = lo.clamp(0.0, 1.0);
        hi = hi.clamp(0.0, 1.0);
        if hi - lo < 1e-6 {
            return Self {
                min_e: 0.0,
                max_e: 1.0,
            };
        }
        Self {
            min_e: lo,
            max_e: hi,
        }
    }

    /// Viewbox Y coordinate for White's expected score `E` (`max_e` at top pad, `min_e` at bottom pad).
    fn y_vb(self, e: f64) -> f32 {
        #[allow(clippy::cast_possible_truncation)]
        let t = ((e - self.min_e) / (self.max_e - self.min_e)).clamp(0.0, 1.0) as f32;
        let usable = EVAL_GRAPH_VIEWBOX_HEIGHT - 2.0 * PLOT_PAD_Y;
        PLOT_PAD_Y + (1.0 - t) * usable
    }

    /// Normalized Y coordinate in `0.0..=1.0`.
    fn y_norm(self, e: f64) -> f32 {
        self.y_vb(e) / EVAL_GRAPH_VIEWBOX_HEIGHT
    }

    /// Normalized Y coordinate for an optional reference guide (`0.75` or `0.25`) if it falls
    /// cleanly inside the visible scale.
    fn guide_y_norm(self, e: f64) -> Option<f32> {
        if e <= self.min_e + 1e-4 || e >= self.max_e - 1e-4 {
            return None;
        }
        let y = self.y_norm(e);
        (y > 0.04 && y < 0.96).then_some(y)
    }
}

/// Compact White-POV readout for the graph header: `"+1.4 (68%)"`, `"#3 (100%)"`, or `"55%"`.
fn format_graph_eval(eval: Eval) -> String {
    let pct = winrate(eval);
    if eval.score.is_some() {
        format!("{} ({pct}%)", compact_score(eval))
    } else {
        format!("{pct}%")
    }
}

fn format_main_line_move_label(tree: &GameTree, node_id: NodeId) -> String {
    let Some(node) = tree.node(node_id) else {
        return "Start".to_owned();
    };
    let Some(incoming) = node.incoming() else {
        return "Start".to_owned();
    };
    let Some(parent_id) = node.parent() else {
        return incoming.san.clone();
    };
    let Some(parent) = tree.node(parent_id) else {
        return incoming.san.clone();
    };
    let move_num = parent.position().fullmoves();
    match parent.position().turn() {
        Color::White => format!("{move_num}. {}", incoming.san),
        Color::Black => format!("{move_num}... {}", incoming.san),
    }
}

#[derive(Debug, Clone, Copy)]
struct VbPoint {
    x: f32,
    y: f32,
}

/// Build SVG path strings for White advantage fill, Black advantage fill, curve stroke,
/// and return the indices of isolated evaluated points (runs of length 1).
fn build_curve_paths(
    points: &[EvalGraphPoint],
    midline_y: f32,
) -> (String, String, String, Vec<usize>) {
    let mut white_area = String::new();
    let mut black_area = String::new();
    let mut line = String::new();
    let mut isolated = Vec::new();

    let mut run: Vec<(usize, VbPoint)> = Vec::new();

    for (idx, pt) in points.iter().enumerate() {
        if let Some(y_norm) = pt.y {
            run.push((
                idx,
                VbPoint {
                    x: pt.x * EVAL_GRAPH_VIEWBOX_WIDTH,
                    y: y_norm * EVAL_GRAPH_VIEWBOX_HEIGHT,
                },
            ));
        } else if !run.is_empty() {
            flush_run(
                &run,
                midline_y,
                &mut white_area,
                &mut black_area,
                &mut line,
                &mut isolated,
            );
            run.clear();
        }
    }
    if !run.is_empty() {
        flush_run(
            &run,
            midline_y,
            &mut white_area,
            &mut black_area,
            &mut line,
            &mut isolated,
        );
    }

    (white_area, black_area, line, isolated)
}

fn flush_run(
    run: &[(usize, VbPoint)],
    midline_y: f32,
    white_area: &mut String,
    black_area: &mut String,
    line: &mut String,
    isolated: &mut Vec<usize>,
) {
    if run.len() == 1 {
        isolated.push(run[0].0);
        return;
    }

    // 1. Stroke polyline across this contiguous run.
    for (i, (_, pt)) in run.iter().enumerate() {
        let cmd = if i == 0 {
            if line.is_empty() { "M" } else { " M" }
        } else {
            " L"
        };
        let _ = write!(line, "{cmd} {:.1} {:.1}", pt.x, pt.y);
    }

    // 2. Insert exact midline crossings so White/Black fills meet cleanly with zero overlap.
    let mut expanded: Vec<VbPoint> = Vec::with_capacity(run.len() * 2);
    for (_, pt) in run {
        if let Some(&prev) = expanded.last() {
            let crosses = (prev.y < midline_y && pt.y > midline_y)
                || (prev.y > midline_y && pt.y < midline_y);
            if crosses {
                let t = (midline_y - prev.y) / (pt.y - prev.y);
                let xm = prev.x + t * (pt.x - prev.x);
                expanded.push(VbPoint {
                    x: xm,
                    y: midline_y,
                });
            }
        }
        expanded.push(*pt);
    }

    // 3. Emit one closed polygon per maximal White excursion (y <= midline_y, some y < midline_y).
    emit_side_polygons(&expanded, midline_y, true, white_area);
    // 4. Emit one closed polygon per maximal Black excursion (y >= midline_y, some y > midline_y).
    emit_side_polygons(&expanded, midline_y, false, black_area);
}

fn emit_side_polygons(expanded: &[VbPoint], midline_y: f32, white_side: bool, out: &mut String) {
    let mut i = 0;
    while i < expanded.len() {
        let on_side = |p: VbPoint| {
            if white_side {
                p.y <= midline_y
            } else {
                p.y >= midline_y
            }
        };
        let strict_side = |p: VbPoint| {
            if white_side {
                p.y < midline_y - 0.05
            } else {
                p.y > midline_y + 0.05
            }
        };

        if !on_side(expanded[i]) {
            i += 1;
            continue;
        }
        let start = i;
        let mut has_area = false;
        while i < expanded.len() && on_side(expanded[i]) {
            if strict_side(expanded[i]) {
                has_area = true;
            }
            i += 1;
        }
        let slice = &expanded[start..i];
        if has_area && slice.len() >= 2 {
            let first = slice[0];
            let last = slice[slice.len() - 1];
            let prefix = if out.is_empty() { "M" } else { " M" };
            let _ = write!(out, "{prefix} {:.1} {:.1}", first.x, midline_y);
            for pt in slice {
                let _ = write!(out, " L {:.1} {:.1}", pt.x, pt.y);
            }
            let _ = write!(out, " L {:.1} {:.1} Z", last.x, midline_y);
        }
    }
}

/// Build evenly spaced X-axis move-number tick labels that never collide on narrow panels.
fn build_move_ticks(tree: &GameTree, points: &[EvalGraphPoint]) -> Vec<EvalGraphTick> {
    // Collect `(fullmove_number, x)` for the first ply of each full move on the main line.
    let mut moves: Vec<(u32, f32)> = Vec::new();
    for pt in points.iter().skip(1) {
        let Some(node) = tree.node(pt.node_id) else {
            continue;
        };
        let Some(parent_id) = node.parent() else {
            continue;
        };
        let Some(parent) = tree.node(parent_id) else {
            continue;
        };
        let mv = parent.position().fullmoves();
        if moves.last().is_none_or(|&(prev, _)| prev != mv) {
            moves.push((mv, pt.x));
        }
    }

    let Some(&(first_mv, first_x)) = moves.first() else {
        return Vec::new();
    };
    let Some(&(last_mv, last_x)) = moves.last() else {
        return Vec::new();
    };
    if first_mv == last_mv {
        return vec![EvalGraphTick {
            x: first_x,
            label: first_mv.to_string(),
        }];
    }

    let span = last_mv.saturating_sub(first_mv);
    let step = [1_u32, 2, 5, 10, 20, 25, 50, 100]
        .into_iter()
        .find(|&s| span / s <= 5)
        .unwrap_or(100);

    let mut ticks = vec![EvalGraphTick {
        x: first_x,
        label: first_mv.to_string(),
    }];

    for &(mv, x) in &moves {
        if mv <= first_mv || mv >= last_mv {
            continue;
        }
        if !mv.is_multiple_of(step) {
            continue;
        }
        let prev_x = ticks.last().map_or(-1.0, |t| t.x);
        if x - prev_x >= MIN_TICK_X_GAP && last_x - x >= MIN_TICK_X_GAP {
            ticks.push(EvalGraphTick {
                x,
                label: mv.to_string(),
            });
        }
    }

    if let Some(prev) = ticks.last()
        && last_x - prev.x >= MIN_TICK_X_GAP * 0.75
    {
        ticks.push(EvalGraphTick {
            x: last_x,
            label: last_mv.to_string(),
        });
    }

    ticks
}

#[cfg(test)]
mod tests {
    use super::*;
    use luft_core::{CastlingMode, EngineKind, Nag, Score, Wdl, parse_pgn};
    use luft_engine::{
        EngineEvent, EngineIdentity, EngineLine, SearchAction, SearchConfig, SearchId, SearchInfo,
        SearchKind, SearchLimit, SearchMachine, SearchRequest, parse_line,
    };

    fn mint_search_id() -> SearchId {
        let tree = GameTree::new();
        let mut machine = SearchMachine::new(SearchConfig::default());
        machine.set_desired(
            SearchRequest::for_node(&tree, tree.root(), SearchLimit::Infinite).expect("root"),
        );
        let identity = EngineIdentity {
            pid: 1,
            name: None,
            author: None,
            kind: EngineKind::AlphaBeta,
            options: Vec::new(),
            show_hidden: false,
            skipped_options: Vec::new(),
        };
        machine
            .handle_event(&EngineEvent::Ready {
                identity,
                restarts: 0,
            })
            .into_iter()
            .find_map(|a| match a {
                SearchAction::Started { search, .. } => Some(search),
                _ => None,
            })
            .expect("search started")
    }

    fn cache_eval(
        cache: &mut AnalysisCache,
        node: NodeId,
        search: SearchId,
        uci: &str,
        eval: Eval,
    ) {
        let EngineLine::Info(info) = parse_line(&format!("info depth 18 multipv 1 pv {uci}"))
        else {
            panic!("info parse failed");
        };
        cache.apply(&SearchAction::Started {
            search,
            node,
            kind: SearchKind::Normal,
        });
        cache.apply(&SearchAction::Info(SearchInfo {
            search,
            node,
            kind: SearchKind::Normal,
            info,
            eval: Some(eval),
        }));
    }

    fn cache_cp(cache: &mut AnalysisCache, node: NodeId, search: SearchId, uci: &str, cp: i32) {
        cache_eval(
            cache,
            node,
            search,
            uci,
            Eval {
                score: Some(Score::Cp(cp)),
                ..Eval::default()
            },
        );
    }

    #[test]
    fn hidden_for_empty_or_unevaluated_games_including_bare_checkmate() {
        let empty = GameTree::new();
        let cache = AnalysisCache::new();
        assert!(!project_eval_graph(&empty, empty.root(), &cache).visible);

        // Fool's Mate with no engine cache and no `[%eval]` tags stays hidden.
        let mut fools = GameTree::new();
        let mut curr = fools.root();
        for san in ["f3", "e5", "g4", "Qh4#"] {
            curr = fools.add_san_move(curr, san).expect("legal move");
        }
        assert!(!project_eval_graph(&fools, curr, &cache).visible);
    }

    #[test]
    fn projects_pgn_eval_and_cache_with_cache_priority_and_terminal_fallback() {
        let mut tree = GameTree::new();
        let root = tree.root();
        let f3 = tree.add_san_move(root, "f3").expect("f3");
        let e5 = tree.add_san_move(f3, "e5").expect("e5");
        let g4 = tree.add_san_move(e5, "g4").expect("g4");
        let qh4 = tree.add_san_move(g4, "Qh4#").expect("Qh4#");

        // PGN `[%eval]` on `f3` and `g4`, nothing on `qh4` (terminal checkmate).
        tree.annotations_mut(f3)
            .expect("ann")
            .set_eval(Some("-0.50".to_owned()));
        tree.annotations_mut(g4)
            .expect("ann")
            .set_eval(Some("#-1".to_owned()));
        tree.annotations_mut(g4)
            .expect("ann")
            .set_move_nag(Some(Nag::BLUNDER), false);

        // Live cache overrides PGN `[%eval]` on `f3` with WDL-backed evaluation.
        let mut cache = AnalysisCache::new();
        cache.set_kind(EngineKind::AlphaBeta);
        let search = mint_search_id();
        cache_eval(
            &mut cache,
            f3,
            search,
            "e7e5",
            Eval {
                score: Some(Score::Cp(-60)),
                wdl: Some(Wdl {
                    win: 100,
                    draw: 600,
                    loss: 300,
                }),
                ..Eval::default()
            },
        );

        let view = project_eval_graph(&tree, qh4, &cache);
        assert!(view.visible);
        assert_eq!(view.points.len(), 5);

        // Root unevaluated; `f3` uses cache WDL (E = 0.40), not PGN -0.50.
        assert!(view.points[0].expected_score.is_none());
        let f3_e = view.points[1].expected_score.expect("f3 eval");
        assert!((f3_e - 0.40).abs() < 1e-6);

        // `e5` unevaluated (gap), `g4` mate for Black (E = 0.0), `qh4` terminal checkmate (E = 0.0).
        assert!(view.points[2].expected_score.is_none());
        assert_eq!(view.points[3].expected_score, Some(0.0));
        assert_eq!(view.points[4].expected_score, Some(0.0));
        assert_eq!(view.points[4].move_label, "2... Qh4#");

        // Blunder marker on `g4`, isolated point marker on `f3`.
        assert!(
            view.markers
                .iter()
                .any(|m| m.kind == EvalGraphMarkerKind::Blunder && (m.x - 0.75).abs() < 1e-4)
        );
        assert!(
            view.markers
                .iter()
                .any(|m| m.kind == EvalGraphMarkerKind::Point && (m.x - 0.25).abs() < 1e-4)
        );

        // Curve connects `g4` -> `qh4`, with Black advantage fill and no White fill.
        assert!(!view.line_commands.is_empty());
        assert!(view.white_area_commands.is_empty());
        assert!(!view.black_area_commands.is_empty());
    }

    #[test]
    fn midline_crossing_splits_white_and_black_area_polygons_cleanly() {
        let mut tree = GameTree::new();
        let root = tree.root();
        let e4 = tree.add_san_move(root, "e4").expect("e4");
        let e5 = tree.add_san_move(e4, "e5").expect("e5");
        let qh5 = tree.add_san_move(e5, "Qh5").expect("Qh5");

        let mut cache = AnalysisCache::new();
        let search = mint_search_id();
        cache_cp(&mut cache, root, search, "e2e4", 200); // White better (y < 100)
        cache_cp(&mut cache, e4, search, "e7e5", -200); // Black better (y > 100)
        cache_cp(&mut cache, e5, search, "g1f3", 0); // Equal (y == 100)
        cache_cp(&mut cache, qh5, search, "b8c6", 300); // White better again (y < 100)

        let view = project_eval_graph(&tree, e4, &cache);
        assert!(view.visible);
        assert!(!view.white_area_commands.is_empty());
        assert!(!view.black_area_commands.is_empty());
        // Midline crossing between root (x=0, +200) and e4 (x=333.3, -200) sits symmetrically at
        // x ~166.7 on the dynamically positioned midline.
        let midline_vb = view.midline_y * EVAL_GRAPH_VIEWBOX_HEIGHT;
        let crossing = format!("166.7 {midline_vb:.1}");
        assert!(
            view.white_area_commands.contains(&crossing),
            "white polygon should meet midline at {crossing}: {}",
            view.white_area_commands
        );
        assert!(
            view.black_area_commands.contains(&crossing),
            "black polygon should start at midline {crossing}: {}",
            view.black_area_commands
        );
    }

    #[test]
    fn dynamic_scale_shifts_midline_for_one_sided_games_and_preserves_top_bottom_headroom() {
        // Strictly White-dominant game (`+0.20` -> `#1`, E in ~[0.52, 1.0]):
        // midline shifts below center, 100% stays cleanly padded at `PLOT_PAD_Y` (y = 0.15).
        let mut tree = GameTree::new();
        let root = tree.root();
        let e4 = tree.add_san_move(root, "e4").expect("e4");
        let e5 = tree.add_san_move(e4, "e5").expect("e5");
        let qh5 = tree.add_san_move(e5, "Qh5").expect("Qh5");

        tree.annotations_mut(e4)
            .expect("ann")
            .set_eval(Some("0.20".to_owned()));
        tree.annotations_mut(e5)
            .expect("ann")
            .set_eval(Some("1.50".to_owned()));
        tree.annotations_mut(qh5)
            .expect("ann")
            .set_eval(Some("#1".to_owned()));

        let cache = AnalysisCache::new();
        let white_view = project_eval_graph(&tree, qh5, &cache);
        assert!(white_view.visible);
        assert!(
            white_view.midline_y > 0.70 && white_view.midline_y < 0.84,
            "midline should shift down with a small bottom cushion, got {}",
            white_view.midline_y
        );
        let top_y = white_view.points[3].y.expect("mate y");
        assert!(
            (top_y - PLOT_PAD_Y / EVAL_GRAPH_VIEWBOX_HEIGHT).abs() < 1e-4,
            "100% point should sit at top headroom pad (0.15), got {top_y}"
        );
        assert!(white_view.guide_75_y.is_some());
        assert!(white_view.guide_25_y.is_none());

        // Close positional game (`-0.80` to `+0.90`, E in ~[0.43, 0.58]):
        // zooms in symmetrically around 0.5 with at least `MIN_E_SPAN` so swings remain legible.
        let mut close = GameTree::new();
        let r = close.root();
        let m1 = close.add_san_move(r, "d4").expect("d4");
        let m2 = close.add_san_move(m1, "d5").expect("d5");
        close
            .annotations_mut(m1)
            .expect("ann")
            .set_eval(Some("-0.80".to_owned()));
        close
            .annotations_mut(m2)
            .expect("ann")
            .set_eval(Some("0.90".to_owned()));
        let close_view = project_eval_graph(&close, m2, &cache);
        let y_low = close_view.points[1].y.expect("m1 y");
        let y_high = close_view.points[2].y.expect("m2 y");
        assert!(
            y_low - y_high > 0.30,
            "close game should dynamically zoom in so swings fill the plot (delta = {})",
            y_low - y_high
        );
        assert!(close_view.guide_75_y.is_none());
        assert!(close_view.guide_25_y.is_none());
    }

    #[test]
    fn variation_cursor_tracks_main_line_ancestor_and_hit_testing_maps_clicks() {
        let mut tree = GameTree::new();
        let root = tree.root();
        let e4 = tree.add_san_move(root, "e4").expect("e4");
        let e5 = tree.add_san_move(e4, "e5").expect("e5");
        let nf3 = tree.add_san_move(e5, "Nf3").expect("nf3");
        // Side variation off `e4`.
        let c5 = tree.add_san_move(e4, "c5").expect("c5");
        let nf3_var = tree.add_san_move(c5, "Nf3").expect("nf3 var");

        tree.annotations_mut(e4)
            .expect("ann")
            .set_eval(Some("0.25".to_owned()));
        tree.annotations_mut(e5)
            .expect("ann")
            .set_eval(Some("0.15".to_owned()));
        tree.annotations_mut(nf3)
            .expect("ann")
            .set_eval(Some("0.30".to_owned()));

        let cache = AnalysisCache::new();
        let view = project_eval_graph(&tree, nf3_var, &cache);
        assert!(view.visible);
        assert!(!view.cursor_on_main_line);
        assert_eq!(view.active_index, 1); // `e4` is main-line ancestor
        assert!(view.cursor_y.is_none());
        let readout = view.readout(None);
        assert_eq!(readout.left, "Main line · 1. e4");
        assert!(readout.right.starts_with("+0.3"));

        // Click hit-testing across `[0.0, 1.0]` resolves to root, e4, e5, nf3.
        assert_eq!(view.node_at_x(0.0), Some(root));
        assert_eq!(view.node_at_x(0.33), Some(e4));
        assert_eq!(view.node_at_x(0.67), Some(e5));
        assert_eq!(view.node_at_x(1.0), Some(nf3));
        assert_eq!(view.node_at_x(-0.5), Some(root));
        assert_eq!(view.node_at_x(1.5), Some(nf3));

        // Hover readout overrides active cursor readout.
        let hover = view.readout(Some(2));
        assert_eq!(hover.left, "1... e5");
    }

    #[test]
    fn move_ticks_scale_cleanly_for_long_games_and_custom_fen_move_numbers() {
        // 30-move game (60 plies).
        let mut tree = GameTree::new();
        let mut curr = tree.root();
        for _ in 0..30 {
            curr = tree.add_san_move(curr, "Nf3").expect("Nf3");
            curr = tree.add_san_move(curr, "Nf6").expect("Nf6");
            curr = tree.add_san_move(curr, "Ng1").expect("Ng1");
            curr = tree.add_san_move(curr, "Ng8").expect("Ng8");
        }
        tree.annotations_mut(curr)
            .expect("ann")
            .set_eval(Some("0.00".to_owned()));

        let cache = AnalysisCache::new();
        let view = project_eval_graph(&tree, curr, &cache);
        assert!(view.visible);
        assert!(view.ticks.len() >= 3 && view.ticks.len() <= 7);
        assert_eq!(view.ticks.first().map(|t| t.label.as_str()), Some("1"));
        assert_eq!(view.ticks.last().map(|t| t.label.as_str()), Some("60"));
        for pair in view.ticks.windows(2) {
            assert!(
                pair[1].x - pair[0].x >= MIN_TICK_X_GAP * 0.74,
                "ticks {:?} and {:?} are too close",
                pair[0],
                pair[1]
            );
        }

        // Custom FEN starting at move 25 with Black to move.
        let mut custom = GameTree::from_fen(
            "rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR b KQkq - 0 25",
            CastlingMode::Standard,
        )
        .expect("custom fen");
        let m1 = custom.add_san_move(custom.root(), "e5").expect("25... e5");
        let m2 = custom.add_san_move(m1, "Nf3").expect("26. Nf3");
        custom
            .annotations_mut(m2)
            .expect("ann")
            .set_eval(Some("0.20".to_owned()));
        let custom_view = project_eval_graph(&custom, m2, &cache);
        assert_eq!(custom_view.points[1].move_label, "25... e5");
        assert_eq!(custom_view.points[2].move_label, "26. Nf3");
        assert_eq!(
            custom_view.ticks.first().map(|t| t.label.as_str()),
            Some("25")
        );
        assert_eq!(
            custom_view.ticks.last().map(|t| t.label.as_str()),
            Some("26")
        );
    }

    #[test]
    fn report_uses_the_same_evaluations_and_marks_as_the_graph() {
        let pgn = include_str!("../../../tests/fixtures/lichess_game.pgn");
        let mut tree = parse_pgn(pgn).expect("fixture");
        let mut cache = AnalysisCache::new();

        // Imported evaluations are enough; only the start and the final checkmate lack a tag.
        let view = project_eval_graph(&tree, tree.root(), &cache);
        let report = view.report.expect("report");
        let marks = |kind| {
            let marked = view.points.iter().filter(|p| p.error_kind == Some(kind));
            marked.count()
        };
        let black = report.black;
        assert_eq!(black.inaccuracies, 1);
        assert_eq!(black.mistakes, 1);
        assert_eq!(black.blunders, 1);
        assert_eq!(marks(EvalGraphMarkerKind::Inaccuracy), 1);
        assert_eq!(marks(EvalGraphMarkerKind::Mistake), 1);
        assert_eq!(marks(EvalGraphMarkerKind::Blunder), 1);
        assert_eq!(report.white.inaccuracies + report.white.mistakes, 0);
        assert!(report.white.accuracy > black.accuracy);

        // Engine analysis overrides the imported evaluation, as in the graph.
        let e4 = tree.main_line()[1];
        cache_cp(&mut cache, e4, mint_search_id(), "e7e5", -300);
        let analysed = project_eval_graph(&tree, e4, &cache)
            .report
            .expect("report");
        assert!(analysed.white.accuracy < report.white.accuracy);

        // One missing evaluation hides the report but not the graph.
        let nf3 = tree.main_line()[3];
        tree.annotations_mut(nf3).expect("node").set_eval(None);
        let incomplete = project_eval_graph(&tree, nf3, &cache);
        assert!(incomplete.visible);
        assert_eq!(incomplete.report, None);
        assert!(!incomplete.lacks_only_active_end());
    }

    #[test]
    fn no_report_without_any_real_evaluation() {
        // Bare kings: every position is a known draw, but nothing was analysed.
        let fen = "4k3/8/8/8/8/8/8/4K3 w - - 0 1";
        let mut tree = GameTree::from_fen(fen, CastlingMode::Standard).expect("fen");
        let kd2 = tree.add_san_move(tree.root(), "Kd2").expect("Kd2");
        let cache = AnalysisCache::new();
        let view = project_eval_graph(&tree, kd2, &cache);
        assert!(!view.visible);
        assert_eq!(view.report, None);
    }

    #[test]
    fn detects_a_new_last_move_that_awaits_its_evaluation() {
        let mut tree = GameTree::new();
        let e4 = tree.add_san_move(tree.root(), "e4").expect("e4");
        let e5 = tree.add_san_move(e4, "e5").expect("e5");
        let mut cache = AnalysisCache::new();
        cache_cp(&mut cache, e4, mint_search_id(), "e7e5", 20);

        assert!(project_eval_graph(&tree, e5, &cache).lacks_only_active_end());
        assert!(!project_eval_graph(&tree, e4, &cache).lacks_only_active_end());
        let nf3 = tree.add_san_move(e5, "Nf3").expect("Nf3");
        assert!(!project_eval_graph(&tree, nf3, &cache).lacks_only_active_end());
    }

    #[test]
    fn accuracy_is_rounded_but_never_up_to_a_perfect_score() {
        assert_eq!(format_accuracy(Some(100.0)), "100%");
        assert_eq!(format_accuracy(Some(99.9)), "99%");
        assert_eq!(format_accuracy(Some(86.6)), "87%");
        assert_eq!(format_accuracy(Some(0.0)), "0%");
        assert_eq!(format_accuracy(None), "—");
    }
}

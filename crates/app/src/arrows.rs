//! Engine arrows: ranking, filtering, colour classes, draw order, and board geometry.
//!
//! Follows Nibbler's `81_arrows.js` (GPL-3.0) behaviour:
//! - Candidates come from [`NodeAnalysis::ranked_lines`] (alpha-beta by `multipv`, MCTS by `N`).
//! - MCTS arrows need a visit share of at least 1%; alpha-beta arrows are dropped once they lose
//!   0.10 expected score against the best line. The best line always gets an arrow.
//! - Colour by expected-score loss vs the best line, from the side to move's point of view:
//!   best, good (`< 0.02`), bad (`< 0.04`), terrible.
//! - Only the best-ranked arrow to a square owns the head square (label + one-click move);
//!   arrows are returned longest (Manhattan) first so long arrows sit underneath, ties with
//!   fewer visits first.
//! - Castling arrows run king -> king destination; knight arrows are straight.
//!
//! Luft draws them lichess-style rather than Nibbler-style (user choice, M4.5): one
//! semi-transparent outline per arrow (round tail, shaft, pointed head), slimmer than lichess,
//! the best arrow widest and the others thinning with their loss.
//!
//! [`arrow_layer`] turns the arrows into paint-ordered paths, head labels ([`ArrowLabel`], small
//! pills at the head base), and the one-click moves of the head squares.
//!
//! Luft's played-move arrow (optional) differs from Nibbler: when the move actually played next
//! is not one of the kept engine arrows it is still drawn, in its own [`ArrowClass::NextMove`]
//! colour; when it is, the engine arrow is only marked [`EngineArrow::is_next_move`].

use std::cmp::Reverse;
use std::collections::HashSet;

use luft_core::{
    Color, EngineKind, Eval, Move, PositionState, Score, Square, standard_castle_king_dest,
};
use serde::{Deserialize, Serialize};

use crate::analysis::{AnalysisLine, NodeAnalysis};
use crate::board::square_to_grid;

/// Side of the square viewbox the arrow geometry is expressed in (100 units per square).
pub const ARROW_VIEWBOX_SIZE: f32 = 800.0;
const SQUARE_SIZE: f32 = ARROW_VIEWBOX_SIZE / 8.0;
/// Shaft width of the best arrow in viewbox units (10% of a square).
pub const ARROW_BEST_WIDTH: f32 = 10.0;
/// Shaft width of other arrows without loss; they thin linearly to [`ARROW_MIN_WIDTH`] at
/// [`ARROW_WIDTH_LOSS_RANGE`] expected-score loss.
pub const ARROW_MAX_WIDTH: f32 = 8.0;
/// Thinnest shaft width in viewbox units.
pub const ARROW_MIN_WIDTH: f32 = 4.0;
/// Shaft width of an arrow whose loss is unknown (no score, or not an engine line).
pub const ARROW_UNKNOWN_LOSS_WIDTH: f32 = 6.0;
/// Loss at which non-best arrows reach [`ARROW_MIN_WIDTH`] (alpha-beta's hiding threshold).
pub const ARROW_WIDTH_LOSS_RANGE: f64 = 0.10;
/// Alpha of every engine arrow fill (70%).
pub const ARROW_ALPHA: u8 = 179;
/// Pointed head: length and half base are 3x and 1.8x the shaft width, at least these.
const HEAD_MIN_LENGTH: f32 = 24.0;
const HEAD_MIN_HALF_BASE: f32 = 13.0;
/// Gap between the head tip and the centre of the target square.
const TIP_GAP: f32 = 2.0;

/// Colour class of an engine arrow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArrowClass {
    /// The engine's best move.
    Best,
    /// Loses less than [`ArrowOptions::good_max_loss`] expected score.
    Good,
    /// Loses less than [`ArrowOptions::bad_max_loss`] expected score.
    Bad,
    /// Loses more.
    Terrible,
    /// The move played next in the game, shown although it is not one of the engine arrows.
    NextMove,
}

impl ArrowClass {
    /// Fill colour as `0xRRGGBB` (Nibbler's palette); drawn at [`ARROW_ALPHA`].
    #[must_use]
    pub const fn rgb(self) -> u32 {
        match self {
            Self::Best => 0x66_aa_aa,
            Self::Good => 0x66_aa_66,
            Self::Bad => 0xcc_cc_66,
            Self::Terrible => 0xcc_66_66,
            Self::NextMove => 0xcc_99_66,
        }
    }
}

/// What the arrowhead label shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArrowLabel {
    /// Engine score, compact (`+0.3`, `-12`, `#5`, `#-3`).
    #[default]
    Score,
    /// Expected score in whole percent (`54`); `100`/`0` only for mates.
    Winrate,
    /// Share of the node's visits in whole percent (MCTS; alpha-beta falls back to the score).
    Visits,
    /// Lc0 policy in whole percent (falls back to the score without verbose stats).
    Policy,
    /// 1-based rank of the line (= analysis panel row).
    Rank,
    /// Plain heads.
    None,
}

impl ArrowLabel {
    /// Every label type in menu order.
    pub const ALL: [Self; 6] = [
        Self::Score,
        Self::Winrate,
        Self::Visits,
        Self::Policy,
        Self::Rank,
        Self::None,
    ];

    /// Menu / Preferences title.
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::Score => "Score",
            Self::Winrate => "Winrate",
            Self::Visits => "Visits % (Lc0)",
            Self::Policy => "Policy (Lc0)",
            Self::Rank => "Rank",
            Self::None => "None",
        }
    }

    /// Serialized TOML value matching `#[serde(rename_all = "snake_case")]`.
    #[must_use]
    pub const fn as_toml_str(self) -> &'static str {
        match self {
            Self::Score => "score",
            Self::Winrate => "winrate",
            Self::Visits => "visits",
            Self::Policy => "policy",
            Self::Rank => "rank",
            Self::None => "none",
        }
    }
}

/// Filter thresholds and the optional played-move arrow.
#[derive(Debug, Clone, PartialEq)]
pub struct ArrowOptions {
    /// MCTS: minimum share of the node's visits (`N / total`) for an arrow.
    pub mcts_min_visit_share: f64,
    /// Alpha-beta: arrows losing this much expected score (or more) are hidden.
    pub alpha_beta_max_loss: f64,
    /// Loss below this is [`ArrowClass::Good`].
    pub good_max_loss: f64,
    /// Loss below this (and not good) is [`ArrowClass::Bad`]; the rest is terrible.
    pub bad_max_loss: f64,
    /// The move played next in the game, if the played-move arrow is enabled.
    pub next_move: Option<Move>,
}

impl Default for ArrowOptions {
    fn default() -> Self {
        Self {
            mcts_min_visit_share: 0.01,
            alpha_beta_max_loss: 0.10,
            good_max_loss: 0.02,
            bad_max_loss: 0.04,
            next_move: None,
        }
    }
}

/// One arrow to draw, in board squares.
#[derive(Debug, Clone, PartialEq)]
pub struct EngineArrow {
    pub mv: Move,
    /// UCI move (the engine's notation for engine lines).
    pub uci: String,
    /// Index into [`NodeAnalysis::ranked_lines`] (= analysis panel row); `None` if not a line.
    pub rank: Option<usize>,
    pub from: Square,
    /// Where the arrow ends (castling: the king's destination).
    pub to: Square,
    pub class: ArrowClass,
    /// Whether this arrow owns the head square `to` (best-ranked arrow to it): its label is
    /// drawn and a click there plays it.
    pub has_head: bool,
    /// Expected-score loss against the best line (side to move); `None` if unknown.
    pub loss: Option<f64>,
    /// Whether this is the move played next in the game.
    pub is_next_move: bool,
    /// Visit count `N` (MCTS lines only).
    pub visits: Option<u64>,
}

/// Engine arrows for `analysis` of `position`, in draw order (first = bottom).
#[must_use]
pub fn engine_arrows(
    analysis: &NodeAnalysis,
    position: &PositionState,
    options: &ArrowOptions,
) -> Vec<EngineArrow> {
    let turn = position.turn();
    let mover_e = |line: &AnalysisLine| line.best_eval().and_then(|e| e.expected_score_for(turn));
    let total = analysis.total_visits().filter(|&n| n > 0);
    let mut best_e = None;
    let mut seen: Vec<Move> = Vec::new();
    let mut arrows = Vec::new();

    for (rank, line) in analysis.ranked_lines().into_iter().enumerate() {
        let Ok(mv) = position.parse_uci(&line.first_move) else {
            continue;
        };
        if seen.contains(&mv) {
            // A stale alpha-beta slot can repeat a move of a better slot.
            continue;
        }
        let is_best = seen.is_empty();
        seen.push(mv);
        let e = mover_e(line);
        if is_best {
            best_e = e;
        }
        let known_loss = match (best_e, e) {
            (Some(best), Some(e)) => Some(best - e),
            _ => None,
        };
        let loss = known_loss.unwrap_or(0.0);
        let kept = is_best
            || match analysis.kind {
                EngineKind::AlphaBeta => loss < options.alpha_beta_max_loss,
                #[allow(clippy::cast_precision_loss)] // ratio only
                EngineKind::Mcts => match (line.visits(), total) {
                    (Some(n), Some(total)) if n > 0 => {
                        n as f64 / total as f64 >= options.mcts_min_visit_share
                    }
                    _ => false,
                },
            };
        let is_next_move = options.next_move == Some(mv);
        let class = if is_best {
            ArrowClass::Best
        } else if !kept {
            ArrowClass::NextMove
        } else if loss < options.good_max_loss {
            ArrowClass::Good
        } else if loss < options.bad_max_loss {
            ArrowClass::Bad
        } else {
            ArrowClass::Terrible
        };
        if kept || is_next_move {
            arrows.push(arrow(
                mv,
                line.first_move.clone(),
                Some(rank),
                class,
                line.visits(),
            ));
            if let Some(last) = arrows.last_mut() {
                last.loss = if is_best { Some(0.0) } else { known_loss };
                last.is_next_move = is_next_move;
            }
        }
    }

    if let Some(next) = options.next_move
        && !seen.contains(&next)
        && position.legal_moves().contains(&next)
    {
        let uci = next.to_uci(position.castling_mode()).to_string();
        let mut next_arrow = arrow(next, uci, None, ArrowClass::NextMove, None);
        next_arrow.is_next_move = true;
        arrows.push(next_arrow);
    }

    // Heads go to the best-ranked arrow per target square, decided before reordering.
    let mut heads = HashSet::new();
    for arrow in &mut arrows {
        arrow.has_head = heads.insert(arrow.to);
    }
    arrows.sort_by_key(|a| (Reverse(manhattan(a.from, a.to)), a.visits.unwrap_or(0)));
    arrows
}

fn arrow(
    mv: Move,
    uci: String,
    rank: Option<usize>,
    class: ArrowClass,
    visits: Option<u64>,
) -> EngineArrow {
    let (from, to) = endpoints(mv);
    EngineArrow {
        mv,
        uci,
        rank,
        from,
        to,
        class,
        has_head: false,
        loss: None,
        is_next_move: false,
        visits,
    }
}

impl EngineArrow {
    /// Shaft width in viewbox units: the best arrow is widest, others thin with their loss.
    #[must_use]
    pub fn width(&self) -> f32 {
        if self.class == ArrowClass::Best {
            return ARROW_BEST_WIDTH;
        }
        match self.loss {
            #[allow(clippy::cast_possible_truncation)] // fraction in 0..=1
            Some(loss) => {
                let t = (loss / ARROW_WIDTH_LOSS_RANGE).clamp(0.0, 1.0) as f32;
                ARROW_MAX_WIDTH - (ARROW_MAX_WIDTH - ARROW_MIN_WIDTH) * t
            }
            None => ARROW_UNKNOWN_LOSS_WIDTH,
        }
    }
}

/// Drawn endpoints: castling runs king -> king destination (the rook square if the king stays,
/// which only happens in Chess960).
fn endpoints(mv: Move) -> (Square, Square) {
    match mv {
        Move::Castle { king, rook } => {
            let dest = standard_castle_king_dest(king, rook);
            (king, if dest == king { rook } else { dest })
        }
        other => (other.from().unwrap_or_else(|| other.to()), other.to()),
    }
}

fn manhattan(a: Square, b: Square) -> u32 {
    let file = |s: Square| i32::from(u8::from(s.file()));
    let rank = |s: Square| i32::from(u8::from(s.rank()));
    (file(a) - file(b)).unsigned_abs() + (rank(a) - rank(b)).unsigned_abs()
}

/// Slint `Path` outline of one arrow in a [`ARROW_VIEWBOX_SIZE`] square viewbox.
#[derive(Debug, Clone, PartialEq)]
pub struct ArrowShape {
    /// One closed outline (round tail, shaft, pointed head), so a translucent fill stays even.
    pub path: String,
    /// Centre of the head base (where shaft and head meet), in viewbox units.
    pub head_base: (f32, f32),
}

/// Geometry of `arrow` for the board orientation (`flipped` = Black at the bottom); `None` if
/// it starts and ends on the same square.
#[must_use]
pub fn arrow_shape(arrow: &EngineArrow, flipped: bool) -> Option<ArrowShape> {
    let (x1, y1) = square_centre(arrow.from, flipped);
    let (x2, y2) = square_centre(arrow.to, flipped);
    let length = (x2 - x1).hypot(y2 - y1);
    if length <= TIP_GAP + 1.0 {
        return None;
    }
    let (ux, uy) = ((x2 - x1) / length, (y2 - y1) / length);
    // Left-hand normal (screen coordinates, y down).
    let (nx, ny) = (-uy, ux);
    let width = arrow.width();
    let half = width / 2.0;
    let head_length = (3.0 * width)
        .max(HEAD_MIN_LENGTH)
        .min((length - TIP_GAP) / 2.0);
    let half_base = (1.8 * width).max(HEAD_MIN_HALF_BASE);
    let (tx, ty) = (x2 - ux * TIP_GAP, y2 - uy * TIP_GAP);
    let (bx, by) = (tx - ux * head_length, ty - uy * head_length);
    let pt = |x: f32, y: f32| format!("{x:.1} {y:.1}");
    let path = format!(
        "M {} L {} L {} L {} L {} L {} A {half:.1} {half:.1} 0 0 0 {} Z",
        pt(bx + nx * half, by + ny * half),
        pt(bx + nx * half_base, by + ny * half_base),
        pt(tx, ty),
        pt(bx - nx * half_base, by - ny * half_base),
        pt(bx - nx * half, by - ny * half),
        pt(x1 - nx * half, y1 - ny * half),
        pt(x1 + nx * half, y1 + ny * half),
    );
    Some(ArrowShape {
        path,
        head_base: (bx, by),
    })
}

/// A label pill drawn centred on an arrow's head base.
#[derive(Debug, Clone, PartialEq)]
pub struct HeadLabel {
    /// Head base centre in board fractions (`0..1`, left to right, top to bottom).
    pub x: f32,
    pub y: f32,
    pub text: String,
    /// Class of the labelled arrow (pill colour).
    pub class: ArrowClass,
}

/// Everything the engine-arrow layer of the board needs.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ArrowLayer {
    /// `Path` commands and their class in paint order (one outline per arrow).
    pub paths: Vec<(String, ArrowClass)>,
    /// Head labels (painted above the paths).
    pub labels: Vec<HeadLabel>,
    /// Move (UCI) played by a click on each head square.
    pub head_moves: Vec<(Square, String)>,
}

/// Arrows of `analysis` for the board: geometry for the orientation, head labels (formatted from
/// `pov`'s point of view), and one-click moves.
#[must_use]
pub fn arrow_layer(
    analysis: &NodeAnalysis,
    position: &PositionState,
    options: &ArrowOptions,
    label: ArrowLabel,
    pov: Color,
    flipped: bool,
) -> ArrowLayer {
    let arrows = engine_arrows(analysis, position, options);
    let lines = analysis.ranked_lines();
    let total = analysis.total_visits().filter(|&n| n > 0);
    let mut layer = ArrowLayer::default();
    for arrow in &arrows {
        let Some(shape) = arrow_shape(arrow, flipped) else {
            continue;
        };
        layer.paths.push((shape.path, arrow.class));
        if arrow.has_head {
            let line = arrow.rank.and_then(|rank| lines.get(rank).copied());
            let text = label_text(arrow, line, total, label, pov);
            if !text.is_empty() {
                let (x, y) = shape.head_base;
                layer.labels.push(HeadLabel {
                    x: x / ARROW_VIEWBOX_SIZE,
                    y: y / ARROW_VIEWBOX_SIZE,
                    text,
                    class: arrow.class,
                });
            }
            layer.head_moves.push((arrow.to, arrow.uci.clone()));
        }
    }
    layer
}

/// Head label of `arrow` (`line` = its analysis line, `total` = the node's visits).
fn label_text(
    arrow: &EngineArrow,
    line: Option<&AnalysisLine>,
    total: Option<u64>,
    label: ArrowLabel,
    pov: Color,
) -> String {
    let Some(line) = line else {
        return String::new();
    };
    let score = || {
        line.best_eval()
            .map(|eval| compact_score_for(eval, pov))
            .unwrap_or_default()
    };
    match label {
        ArrowLabel::None => String::new(),
        ArrowLabel::Score => score(),
        ArrowLabel::Winrate => line
            .best_eval()
            .map(|eval| winrate_for(eval, pov))
            .unwrap_or_default(),
        #[allow(clippy::cast_precision_loss)] // display only
        ArrowLabel::Visits => match (line.visits(), total) {
            (Some(n), Some(total)) => format!("{:.0}", 100.0 * n as f64 / total as f64),
            _ => score(),
        },
        ArrowLabel::Policy => line
            .stats
            .as_ref()
            .and_then(|s| s.p_percent)
            .map_or_else(score, |p| format!("{p:.0}")),
        ArrowLabel::Rank => arrow.rank.map(|r| (r + 1).to_string()).unwrap_or_default(),
    }
}

/// White-POV score short enough for a head: tenths of a pawn below 10, whole pawns above.
pub(crate) fn compact_score(eval: Eval) -> String {
    compact_score_for(eval, Color::White)
}

/// Score from `pov`'s point of view, short enough for an arrowhead.
pub(crate) fn compact_score_for(eval: Eval, pov: Color) -> String {
    match eval.score {
        Some(Score::Cp(cp)) => {
            let cp = match pov {
                Color::White => cp,
                Color::Black => cp.saturating_neg(),
            };
            let tenths = (f64::from(cp) / 10.0).round();
            if tenths == 0.0 {
                "0.0".to_owned()
            } else if tenths.abs() < 100.0 {
                format!("{:+.1}", tenths / 10.0)
            } else {
                format!("{:+.0}", f64::from(cp) / 100.0)
            }
        }
        Some(Score::Mate { winner, moves }) => {
            if winner == pov {
                format!("#{moves}")
            } else {
                format!("#-{moves}")
            }
        }
        None => winrate_for(eval, pov),
    }
}

/// White-POV expected score in whole percent; `100` and `0` are kept for mates.
pub(crate) fn winrate(eval: Eval) -> String {
    winrate_for(eval, Color::White)
}

/// Expected score in whole percent from `pov`'s point of view; `100` and `0` are kept for mates.
pub(crate) fn winrate_for(eval: Eval, pov: Color) -> String {
    let Some(e) = eval.expected_score_for(pov) else {
        return String::new();
    };
    let mate = |side| matches!(eval.score, Some(Score::Mate { winner, .. }) if winner == side);
    let percent = (e * 100.0).round();
    let percent = if percent >= 100.0 && !mate(pov) {
        99.0
    } else if percent <= 0.0 && !mate(!pov) {
        1.0
    } else {
        percent
    };
    format!("{percent:.0}")
}

fn square_centre(square: Square, flipped: bool) -> (f32, f32) {
    let (col, row) = square_to_grid(square, flipped);
    (
        (f32::from(col) + 0.5) * SQUARE_SIZE,
        (f32::from(row) + 0.5) * SQUARE_SIZE,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use luft_core::{CastlingMode, Eval, GameTree, Score};
    use luft_engine::{VerboseMoveStats, VerboseTarget};

    fn line(uci: &str, multipv: u32, cp: Option<i32>, visits: Option<u64>) -> AnalysisLine {
        AnalysisLine {
            first_move: uci.to_owned(),
            multipv: Some(multipv),
            pv: vec![uci.to_owned()],
            eval: cp.map(|cp| Eval {
                score: Some(Score::Cp(cp)),
                ..Eval::default()
            }),
            depth: Some(20),
            seldepth: None,
            stats: visits.map(|n| VerboseMoveStats {
                target: VerboseTarget::Move(uci.to_owned()),
                n,
                in_flight: None,
                p_percent: None,
                wl: None,
                d: None,
                m: None,
                q: None,
                u: None,
                s: None,
                v: None,
                bound: None,
            }),
            stats_eval: None,
        }
    }

    /// White-POV centipawns whose expected score is `e` for White.
    fn cp_for_white_e(e: f64) -> i32 {
        #[allow(clippy::cast_possible_truncation)] // test helper, small values
        let cp = ((e / (1.0 - e)).ln() / luft_core::CP_LOGISTIC_SLOPE).round() as i32;
        cp
    }

    fn analysis(kind: EngineKind, lines: Vec<AnalysisLine>) -> NodeAnalysis {
        NodeAnalysis {
            kind,
            search: None,
            running: true,
            lines,
            depth: None,
            seldepth: None,
            nodes: None,
            nps: None,
            root_visits: None,
        }
    }

    fn summary(arrows: &[EngineArrow]) -> Vec<(String, ArrowClass, bool)> {
        arrows
            .iter()
            .map(|a| (a.uci.clone(), a.class, a.has_head))
            .collect()
    }

    fn position(fen: &str) -> PositionState {
        PositionState::from_fen(fen, CastlingMode::Standard).expect("valid fen")
    }

    #[test]
    fn alpha_beta_arrows_are_coloured_by_expected_score_loss_and_big_losses_hidden() {
        let base = 0.60;
        let cp = |loss: f64| Some(cp_for_white_e(base - loss));
        let lines = vec![
            line("e2e4", 1, cp(0.0), None),
            line("d2d4", 2, cp(0.01), None),
            line("c2c4", 3, cp(0.03), None),
            line("g1f3", 4, cp(0.06), None),
            line("b1c3", 5, cp(0.15), None),
            // Stale slot repeating a better slot's move.
            line("e2e4", 6, cp(0.0), None),
        ];
        let arrows = engine_arrows(
            &analysis(EngineKind::AlphaBeta, lines),
            &PositionState::initial(),
            &ArrowOptions::default(),
        );
        let mut by_rank: Vec<_> = arrows
            .iter()
            .map(|a| (a.rank, a.uci.as_str(), a.class))
            .collect();
        by_rank.sort_by_key(|(rank, ..)| *rank);
        assert_eq!(
            by_rank,
            [
                (Some(0), "e2e4", ArrowClass::Best),
                (Some(1), "d2d4", ArrowClass::Good),
                (Some(2), "c2c4", ArrowClass::Bad),
                (Some(3), "g1f3", ArrowClass::Terrible),
            ]
        );
    }

    #[test]
    fn loss_is_measured_for_the_side_to_move() {
        // Black to move: White-POV scores rising means Black's moves get worse.
        let pos = position("rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR b KQkq - 0 1");
        let lines = vec![
            line("e7e5", 1, Some(cp_for_white_e(0.45)), None),
            line("c7c5", 2, Some(cp_for_white_e(0.46)), None),
            line("a7a6", 3, Some(cp_for_white_e(0.48)), None),
        ];
        let arrows = engine_arrows(
            &analysis(EngineKind::AlphaBeta, lines),
            &pos,
            &ArrowOptions::default(),
        );
        let classes: Vec<_> = arrows.iter().map(|a| (a.uci.as_str(), a.class)).collect();
        assert!(classes.contains(&("e7e5", ArrowClass::Best)));
        assert!(classes.contains(&("c7c5", ArrowClass::Good)));
        assert!(classes.contains(&("a7a6", ArrowClass::Bad)));
    }

    #[test]
    fn mcts_arrows_need_one_percent_of_visits_except_the_best() {
        let lines = vec![
            line("e2e4", 1, None, Some(600)),
            line("d2d4", 2, None, Some(390)),
            line("c2c4", 3, None, Some(10)),
            line("a2a3", 4, None, Some(9)),
            line("h2h3", 5, None, None),
        ];
        let mut node = analysis(EngineKind::Mcts, lines);
        node.root_visits = Some(1000);
        let arrows = engine_arrows(&node, &PositionState::initial(), &ArrowOptions::default());
        let mut kept: Vec<_> = arrows.iter().map(|a| a.uci.as_str()).collect();
        kept.sort_unstable();
        assert_eq!(kept, ["c2c4", "d2d4", "e2e4"]);

        // The best (most visited) move keeps its arrow even below the threshold.
        let mut sparse = analysis(EngineKind::Mcts, vec![line("e2e4", 1, None, Some(5))]);
        sparse.root_visits = Some(1000);
        let arrows = engine_arrows(&sparse, &PositionState::initial(), &ArrowOptions::default());
        assert_eq!(
            summary(&arrows),
            [("e2e4".to_owned(), ArrowClass::Best, true)]
        );
    }

    #[test]
    fn one_head_per_target_square_and_longest_arrows_first() {
        // After 1. e4 e5. Manhattan lengths: Qh5 8, Bc4 6, Qf3 4, Nf3 3, Ne2 3.
        let pos = position("rnbqkbnr/pppp1ppp/8/4p3/4P3/8/PPPP1PPP/RNBQKBNR w KQkq - 0 2");
        let lines = vec![
            line("g1f3", 1, None, Some(500)),
            line("d1h5", 2, None, Some(200)),
            line("f1c4", 3, None, Some(150)),
            line("d1f3", 4, None, Some(100)),
            line("g1e2", 5, None, Some(50)),
        ];
        let mut node = analysis(EngineKind::Mcts, lines);
        node.root_visits = Some(1000);
        // Lines illegal in the position (here: all but Nf3 from the start) are skipped.
        let arrows = engine_arrows(&node, &PositionState::initial(), &ArrowOptions::default());
        assert_eq!(
            summary(&arrows),
            [("g1f3".to_owned(), ArrowClass::Best, true)]
        );

        let arrows = engine_arrows(&node, &pos, &ArrowOptions::default());
        assert_eq!(
            arrows
                .iter()
                .map(|a| (a.uci.as_str(), a.has_head))
                .collect::<Vec<_>>(),
            [
                ("d1h5", true),
                ("f1c4", true),
                // f3 already belongs to the better-ranked Nf3.
                ("d1f3", false),
                // Equal length: fewer visits underneath.
                ("g1e2", true),
                ("g1f3", true),
            ]
        );
    }

    #[test]
    fn castling_arrows_end_on_the_kings_destination() {
        let pos = position("r3k2r/8/8/8/8/8/8/R3K2R w KQkq - 0 1");
        let lines = vec![
            line("e1g1", 1, Some(20), None),
            line("e1c1", 2, Some(15), None),
        ];
        let arrows = engine_arrows(
            &analysis(EngineKind::AlphaBeta, lines),
            &pos,
            &ArrowOptions::default(),
        );
        let ends: Vec<_> = arrows.iter().map(|a| (a.from, a.to)).collect();
        assert!(ends.contains(&(Square::E1, Square::G1)));
        assert!(ends.contains(&(Square::E1, Square::C1)));

        // Chess960 with the king already on g1: the arrow points at the castling rook.
        let pos960 = PositionState::from_fen(
            "1r4kr/8/8/8/8/8/8/1R4KR w HBhb - 0 1",
            CastlingMode::Chess960,
        )
        .expect("960 fen");
        let castle = pos960
            .legal_moves()
            .into_iter()
            .find(|m| matches!(m, Move::Castle { rook, .. } if *rook == Square::H1))
            .expect("kingside castling is legal");
        assert_eq!(endpoints(castle), (Square::G1, Square::H1));
    }

    #[test]
    fn played_move_is_marked_forced_through_filters_or_added() {
        let base = 0.55;
        let lines = vec![
            line("e2e4", 1, Some(cp_for_white_e(base)), None),
            line("d2d4", 2, Some(cp_for_white_e(base - 0.01)), None),
            line("f2f3", 3, Some(cp_for_white_e(base - 0.20)), None),
        ];
        let node = analysis(EngineKind::AlphaBeta, lines);
        let root = PositionState::initial();
        let next = |uci: &str| ArrowOptions {
            next_move: Some(root.parse_uci(uci).expect("legal")),
            ..ArrowOptions::default()
        };
        let find =
            |arrows: &[EngineArrow], uci: &str| arrows.iter().find(|a| a.uci == uci).cloned();

        // Off by default: f2f3 (loss 0.20) is hidden, nothing is marked.
        let arrows = engine_arrows(&node, &root, &ArrowOptions::default());
        assert!(find(&arrows, "f2f3").is_none());
        assert!(arrows.iter().all(|a| !a.is_next_move));

        // Played move among the kept arrows: keeps its class, only marked.
        let arrows = engine_arrows(&node, &root, &next("d2d4"));
        let d4 = find(&arrows, "d2d4").expect("d4 arrow");
        assert_eq!(
            (d4.class, d4.is_next_move, d4.rank),
            (ArrowClass::Good, true, Some(1))
        );

        // Played move filtered out: shown anyway in the played-move colour.
        let arrows = engine_arrows(&node, &root, &next("f2f3"));
        let f3 = find(&arrows, "f2f3").expect("f3 arrow");
        assert_eq!(
            (f3.class, f3.is_next_move, f3.rank),
            (ArrowClass::NextMove, true, Some(2))
        );

        // Played move the engine never mentioned: added without a rank.
        let arrows = engine_arrows(&node, &root, &next("g1f3"));
        let nf3 = find(&arrows, "g1f3").expect("Nf3 arrow");
        assert_eq!(
            (nf3.class, nf3.rank, nf3.has_head),
            (ArrowClass::NextMove, None, true)
        );
        assert_eq!(arrows.len(), 3);

        // Played castling move from the game tree is matched to the engine's `e1g1`.
        let mut tree = GameTree::new();
        let mut node_id = tree.root();
        for uci in ["e2e4", "e7e5", "g1f3", "b8c6", "f1c4", "g8f6"] {
            node_id = tree.add_uci_move(node_id, uci).expect("legal");
        }
        let pos = tree.node(node_id).expect("node").position().clone();
        let castle = pos.parse_uci("e1g1").expect("castling");
        let lines = vec![line("e1g1", 1, Some(30), None)];
        let arrows = engine_arrows(
            &analysis(EngineKind::AlphaBeta, lines),
            &pos,
            &ArrowOptions {
                next_move: Some(castle),
                ..ArrowOptions::default()
            },
        );
        assert_eq!(arrows.len(), 1);
        assert!(arrows[0].is_next_move);
        assert_eq!(arrows[0].class, ArrowClass::Best);
    }

    #[test]
    fn widths_shrink_with_loss_and_best_is_widest() {
        let base = 0.55;
        let lines = vec![
            line("e2e4", 1, Some(cp_for_white_e(base)), None),
            line("d2d4", 2, Some(cp_for_white_e(base)), None),
            line("c2c4", 3, Some(cp_for_white_e(base - 0.05)), None),
            line("f2f3", 4, Some(cp_for_white_e(base - 0.30)), None),
            line("b2b3", 5, None, None),
        ];
        let root = PositionState::initial();
        let options = ArrowOptions {
            alpha_beta_max_loss: 1.0,
            next_move: Some(root.parse_uci("g1f3").expect("legal")),
            ..ArrowOptions::default()
        };
        let arrows = engine_arrows(&analysis(EngineKind::AlphaBeta, lines), &root, &options);
        let width = |uci: &str| {
            arrows
                .iter()
                .find(|a| a.uci == uci)
                .map(EngineArrow::width)
                .expect("arrow")
        };
        assert!((width("e2e4") - ARROW_BEST_WIDTH).abs() < 1e-6);
        assert!((width("d2d4") - ARROW_MAX_WIDTH).abs() < 0.05);
        // Half the loss range: half way between the widths (rounding of `cp` aside).
        assert!((width("c2c4") - 6.0).abs() < 0.1, "{}", width("c2c4"));
        assert!((width("f2f3") - ARROW_MIN_WIDTH).abs() < 1e-6);
        // No score (b3) or no line at all (the played Nf3): middle width.
        assert!((width("b2b3") - ARROW_UNKNOWN_LOSS_WIDTH).abs() < 1e-6);
        assert!((width("g1f3") - ARROW_UNKNOWN_LOSS_WIDTH).abs() < 1e-6);
    }

    #[test]
    fn shape_is_one_outline_following_board_orientation() {
        let root = PositionState::initial();
        let e4 = arrow(
            root.parse_uci("e2e4").expect("legal"),
            "e2e4".to_owned(),
            Some(0),
            ArrowClass::Best,
            None,
        );

        // White at the bottom: e2 centre (450, 650), e4 centre (450, 450). Width 10: head 30
        // long and 36 wide, tip 2 short of the centre, round tail around e2's centre.
        let shape = arrow_shape(&e4, false).expect("shape");
        assert_eq!(
            shape.path,
            "M 455.0 482.0 L 468.0 482.0 L 450.0 452.0 L 432.0 482.0 L 445.0 482.0 \
             L 445.0 650.0 A 5.0 5.0 0 0 0 455.0 650.0 Z"
        );
        assert_eq!(shape.head_base, (450.0, 482.0));

        // Flipped: e2 centre (350, 150), e4 centre (350, 350).
        let flipped = arrow_shape(&e4, true).expect("shape");
        assert!(
            flipped
                .path
                .starts_with("M 345.0 318.0 L 332.0 318.0 L 350.0 348.0"),
            "{}",
            flipped.path
        );

        // Thin arrows keep a visible head.
        let mut thin = e4.clone();
        thin.class = ArrowClass::Terrible;
        thin.loss = Some(1.0);
        let thin = arrow_shape(&thin, false).expect("shape");
        assert!(
            thin.path
                .contains("L 463.0 476.0 L 450.0 452.0 L 437.0 476.0"),
            "{}",
            thin.path
        );
    }

    #[test]
    fn layer_paints_one_outline_per_arrow_with_labels_and_head_moves() {
        let mut lines = vec![
            line("g1f3", 1, Some(31), Some(600)),
            line("e2e4", 2, Some(-4), Some(300)),
            line("d2d4", 3, None, Some(100)),
        ];
        if let Some(stats) = lines[0].stats.as_mut() {
            stats.p_percent = Some(41.6);
        }
        let mut node = analysis(EngineKind::Mcts, lines);
        node.root_visits = Some(1000);
        let root = PositionState::initial();
        let layer = |label| {
            arrow_layer(
                &node,
                &root,
                &ArrowOptions::default(),
                label,
                Color::White,
                false,
            )
        };

        let score = layer(ArrowLabel::Score);
        // One translucent outline per arrow, in draw order.
        assert_eq!(score.paths.len(), 3);
        assert!(
            score
                .paths
                .iter()
                .all(|(c, _)| c.matches(" A ").count() == 1)
        );
        assert_eq!(
            score.head_moves,
            // Draw order: equal lengths put fewer visits (d4) first.
            [
                (Square::F3, "g1f3".to_owned()),
                (Square::D4, "d2d4".to_owned()),
                (Square::E4, "e2e4".to_owned()),
            ]
        );
        let texts = |layer: &ArrowLayer| {
            layer
                .labels
                .iter()
                .map(|l| l.text.clone())
                .collect::<Vec<_>>()
        };
        // d4 has no score at all: no label.
        assert_eq!(texts(&score), ["+0.3", "0.0"]);
        // Labels sit on the head base, in the arrow's class.
        let base = arrow_shape(
            engine_arrows(&node, &root, &ArrowOptions::default())
                .iter()
                .find(|a| a.uci == "g1f3")
                .expect("Nf3"),
            false,
        )
        .expect("shape")
        .head_base;
        assert_eq!(
            (score.labels[0].x, score.labels[0].y, score.labels[0].class),
            (
                base.0 / ARROW_VIEWBOX_SIZE,
                base.1 / ARROW_VIEWBOX_SIZE,
                ArrowClass::Best
            )
        );

        assert_eq!(texts(&layer(ArrowLabel::Visits)), ["60", "10", "30"]);
        assert_eq!(texts(&layer(ArrowLabel::Rank)), ["1", "3", "2"]);
        // Without verbose policy the score stands in.
        assert_eq!(texts(&layer(ArrowLabel::Policy)), ["42", "0.0"]);
        assert_eq!(texts(&layer(ArrowLabel::Winrate)), ["53", "50"]);
        assert!(layer(ArrowLabel::None).labels.is_empty());

        // Alpha-beta has no visits: the visit label falls back to the score.
        let ab = analysis(EngineKind::AlphaBeta, vec![line("e2e4", 1, Some(25), None)]);
        let ab_layer = arrow_layer(
            &ab,
            &root,
            &ArrowOptions::default(),
            ArrowLabel::Visits,
            Color::White,
            false,
        );
        assert_eq!(texts(&ab_layer), ["+0.3"]);

        // Black POV flips score and winrate labels.
        let black_score = arrow_layer(
            &node,
            &root,
            &ArrowOptions::default(),
            ArrowLabel::Score,
            Color::Black,
            false,
        );
        assert_eq!(texts(&black_score), ["-0.3", "0.0"]);
        let black_wr = arrow_layer(
            &node,
            &root,
            &ArrowOptions::default(),
            ArrowLabel::Winrate,
            Color::Black,
            false,
        );
        assert_eq!(texts(&black_wr), ["47", "50"]);
    }

    #[test]
    fn head_scores_are_compact_and_winrates_keep_certainty_for_mates() {
        let cp = |cp| Eval {
            score: Some(Score::Cp(cp)),
            ..Eval::default()
        };
        let mate = |winner, moves| Eval {
            score: Some(Score::Mate { winner, moves }),
            ..Eval::default()
        };
        let shown: Vec<_> = [cp(0), cp(-4), cp(34), cp(35), cp(-149), cp(994), cp(1260)]
            .into_iter()
            .map(compact_score)
            .collect();
        assert_eq!(shown, ["0.0", "0.0", "+0.3", "+0.4", "-1.5", "+9.9", "+13"]);
        assert_eq!(compact_score(mate(Color::White, 5)), "#5");
        assert_eq!(compact_score(mate(Color::Black, 2)), "#-2");

        assert_eq!(winrate(cp(5000)), "99");
        assert_eq!(winrate(cp(-5000)), "1");
        assert_eq!(winrate(mate(Color::White, 3)), "100");
        assert_eq!(winrate(mate(Color::Black, 3)), "0");
        assert_eq!(winrate(Eval::default()), "");
    }

    #[test]
    fn arrow_colours_follow_nibblers_palette() {
        assert_eq!(ArrowClass::Best.rgb(), 0x66aaaa);
        assert_eq!(ArrowClass::Good.rgb(), 0x66aa66);
        assert_eq!(ArrowClass::Bad.rgb(), 0xcccc66);
        assert_eq!(ArrowClass::Terrible.rgb(), 0xcc6666);
        assert_eq!(ArrowClass::NextMove.rgb(), 0xcc9966);
    }
}

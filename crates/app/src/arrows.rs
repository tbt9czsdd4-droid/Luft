//! Engine arrows: ranking, filtering, colour classes, draw order, and board geometry.
//!
//! Follows Nibbler's `81_arrows.js` (GPL-3.0) behaviour:
//! - Candidates come from [`NodeAnalysis::ranked_lines`] (alpha-beta by `multipv`, MCTS by `N`).
//! - MCTS arrows need a visit share of at least 1%; alpha-beta arrows are dropped once they lose
//!   0.10 expected score against the best line. The best line always gets an arrow.
//! - Colour by expected-score loss vs the best line, from the side to move's point of view:
//!   best, good (`< 0.02`), bad (`< 0.04`), terrible.
//! - Only the best-ranked arrow to a square gets the head (circle + label); arrows are returned
//!   longest (Manhattan) first so long arrows sit underneath, ties with fewer visits first.
//! - Castling arrows run king -> king destination; knight arrows are straight.
//!
//! Luft's played-move arrow (optional) differs from Nibbler: when the move actually played next
//! is not one of the kept engine arrows it is still drawn, in its own [`ArrowClass::NextMove`]
//! colour; when it is, the engine arrow is only marked [`EngineArrow::is_next_move`].

use std::cmp::Reverse;
use std::collections::HashSet;

use luft_core::{EngineKind, Move, PositionState, Square, standard_castle_king_dest};

use crate::analysis::{AnalysisLine, NodeAnalysis};
use crate::board::square_to_grid;

/// Side of the square viewbox the arrow geometry is expressed in (100 units per square).
pub const ARROW_VIEWBOX_SIZE: f32 = 800.0;
const SQUARE_SIZE: f32 = ARROW_VIEWBOX_SIZE / 8.0;
/// Shaft width in viewbox units (Nibbler: 8 px on 80 px squares).
pub const ARROW_SHAFT_WIDTH: f32 = 10.0;
/// Head circle radius in viewbox units (Nibbler: 12 px on 80 px squares).
pub const ARROW_HEAD_RADIUS: f32 = 15.0;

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
    /// Whether this arrow owns the head on `to` (best-ranked arrow to that square).
    pub has_head: bool,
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
        let loss = match (best_e, e) {
            (Some(best), Some(e)) => best - e,
            _ => 0.0,
        };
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
        is_next_move: false,
        visits,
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

/// Slint `Path` commands for one arrow in a [`ARROW_VIEWBOX_SIZE`] square viewbox.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArrowShapes {
    /// Shaft rectangle from the centre of `from` to the centre of `to` (empty if they match).
    pub shaft: String,
    /// Head circle on the centre of `to`, if the arrow owns the head.
    pub head: Option<String>,
}

/// Geometry of `arrow` for the board orientation (`flipped` = Black at the bottom).
#[must_use]
pub fn arrow_shapes(arrow: &EngineArrow, flipped: bool) -> ArrowShapes {
    let (x1, y1) = square_centre(arrow.from, flipped);
    let (x2, y2) = square_centre(arrow.to, flipped);
    let (dx, dy) = (x2 - x1, y2 - y1);
    let length = dx.hypot(dy);
    let shaft = if length < 1.0 {
        String::new()
    } else {
        // Perpendicular offset of half the shaft width.
        let half = ARROW_SHAFT_WIDTH / 2.0;
        let (px, py) = (-dy / length * half, dx / length * half);
        format!(
            "M {:.1} {:.1} L {:.1} {:.1} L {:.1} {:.1} L {:.1} {:.1} Z",
            x1 + px,
            y1 + py,
            x2 + px,
            y2 + py,
            x2 - px,
            y2 - py,
            x1 - px,
            y1 - py
        )
    };
    let head = arrow.has_head.then(|| {
        let r = ARROW_HEAD_RADIUS;
        format!(
            "M {:.1} {y2:.1} A {r:.1} {r:.1} 0 1 0 {:.1} {y2:.1} A {r:.1} {r:.1} 0 1 0 {:.1} {y2:.1} Z",
            x2 - r,
            x2 + r,
            x2 - r
        )
    });
    ArrowShapes { shaft, head }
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
    fn shapes_follow_board_orientation_and_head_ownership() {
        let root = PositionState::initial();
        let mut e4 = arrow(
            root.parse_uci("e2e4").expect("legal"),
            "e2e4".to_owned(),
            Some(0),
            ArrowClass::Best,
            None,
        );
        e4.has_head = true;

        // White at the bottom: e2 centre (450, 650), e4 centre (450, 450).
        let shapes = arrow_shapes(&e4, false);
        assert_eq!(
            shapes.shaft,
            "M 455.0 650.0 L 455.0 450.0 L 445.0 450.0 L 445.0 650.0 Z"
        );
        assert_eq!(
            shapes.head.as_deref(),
            Some("M 435.0 450.0 A 15.0 15.0 0 1 0 465.0 450.0 A 15.0 15.0 0 1 0 435.0 450.0 Z")
        );

        // Flipped: e2 centre (350, 150), e4 centre (350, 350).
        let flipped = arrow_shapes(&e4, true);
        assert!(
            flipped.shaft.starts_with("M 345.0 150.0 L 345.0 350.0"),
            "{}",
            flipped.shaft
        );
        assert!(
            flipped
                .head
                .as_deref()
                .is_some_and(|h| h.contains("335.0 350.0"))
        );

        e4.has_head = false;
        assert_eq!(arrow_shapes(&e4, false).head, None);
    }
}

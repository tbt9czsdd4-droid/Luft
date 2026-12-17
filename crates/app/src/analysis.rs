//! Per-node engine analysis cache and its text projection.
//!
//! The cache is keyed by stable [`NodeId`]s and fed with the analysis [`SearchAction`]s of the
//! search state machine. Every score is already in White's point of view; the text helpers
//! display it that way (`+0.35` = White is better).

use std::collections::HashMap;

use luft_core::{Color, EngineKind, Eval, NodeId, PositionState, Score};
use luft_engine::{SearchAction, SearchId, VerboseMoveStats, VerboseTarget};

/// One candidate move: an `info ... pv` line and, for MCTS engines, its verbose statistics.
#[derive(Debug, Clone, PartialEq)]
pub struct AnalysisLine {
    /// First move of the line (UCI); also the key for MCTS engines.
    pub first_move: String,
    pub multipv: Option<u32>,
    /// Principal variation (UCI moves, starting with `first_move`).
    pub pv: Vec<String>,
    /// Score of the `info` line (White POV).
    pub eval: Option<Eval>,
    pub depth: Option<u32>,
    pub seldepth: Option<u32>,
    /// Lc0 `VerboseMoveStats` for this move (root side-to-move POV values).
    pub stats: Option<VerboseMoveStats>,
    /// WDL / Q of `stats` (White POV).
    pub stats_eval: Option<Eval>,
}

impl AnalysisLine {
    fn new(first_move: &str) -> Self {
        Self {
            first_move: first_move.to_owned(),
            multipv: None,
            pv: vec![first_move.to_owned()],
            eval: None,
            depth: None,
            seldepth: None,
            stats: None,
            stats_eval: None,
        }
    }

    /// Visit count `N` (MCTS engines only).
    #[must_use]
    pub fn visits(&self) -> Option<u64> {
        self.stats.as_ref().map(|s| s.n)
    }

    /// Best available evaluation: the `info` score, else the verbose-stats WDL / Q.
    #[must_use]
    pub fn best_eval(&self) -> Option<Eval> {
        self.eval.or(self.stats_eval)
    }
}

/// Everything known about one analysed position.
#[derive(Debug, Clone, PartialEq)]
pub struct NodeAnalysis {
    pub kind: EngineKind,
    /// Latest search of this node.
    pub search: Option<SearchId>,
    /// Whether that search is still running.
    pub running: bool,
    pub lines: Vec<AnalysisLine>,
    pub depth: Option<u32>,
    pub seldepth: Option<u32>,
    pub nodes: Option<u64>,
    pub nps: Option<u64>,
    /// Visits of the searched node from Lc0's `node` verbose line.
    pub root_visits: Option<u64>,
}

impl NodeAnalysis {
    fn new(kind: EngineKind) -> Self {
        Self {
            kind,
            search: None,
            running: false,
            lines: Vec::new(),
            depth: None,
            seldepth: None,
            nodes: None,
            nps: None,
            root_visits: None,
        }
    }

    /// Lines best first: by `multipv` for alpha-beta, by visit count `N` for MCTS.
    #[must_use]
    pub fn ranked_lines(&self) -> Vec<&AnalysisLine> {
        let mut lines: Vec<&AnalysisLine> = self.lines.iter().collect();
        let multipv = |l: &AnalysisLine| l.multipv.unwrap_or(u32::MAX);
        match self.kind {
            EngineKind::AlphaBeta => lines.sort_by_key(|l| multipv(l)),
            EngineKind::Mcts => lines.sort_by(|a, b| {
                b.visits()
                    .cmp(&a.visits())
                    .then_with(|| multipv(a).cmp(&multipv(b)))
            }),
        }
        lines
    }

    #[must_use]
    pub fn best_line(&self) -> Option<&AnalysisLine> {
        let multipv = |l: &AnalysisLine| l.multipv.unwrap_or(u32::MAX);
        match self.kind {
            EngineKind::AlphaBeta => self.lines.iter().min_by_key(|l| multipv(l)),
            EngineKind::Mcts => self.lines.iter().min_by(|a, b| {
                b.visits()
                    .cmp(&a.visits())
                    .then_with(|| multipv(a).cmp(&multipv(b)))
            }),
        }
    }

    /// Total visits: the `node` line, else the sum over moves (MCTS only).
    #[must_use]
    pub fn total_visits(&self) -> Option<u64> {
        self.root_visits.or_else(|| {
            let mut visits = self
                .lines
                .iter()
                .filter_map(AnalysisLine::visits)
                .peekable();
            visits.peek()?;
            Some(visits.sum())
        })
    }

    fn line_mut(&mut self, first_move: &str) -> &mut AnalysisLine {
        let index = match self.lines.iter().position(|l| l.first_move == first_move) {
            Some(index) => index,
            None => {
                self.lines.push(AnalysisLine::new(first_move));
                self.lines.len() - 1
            }
        };
        &mut self.lines[index]
    }

    fn slot_mut(&mut self, multipv: u32, first_move: &str) -> &mut AnalysisLine {
        let index = match self
            .lines
            .iter()
            .position(|l| l.multipv.unwrap_or(1) == multipv)
        {
            Some(index) => index,
            None => {
                self.lines.push(AnalysisLine::new(first_move));
                self.lines.len() - 1
            }
        };
        &mut self.lines[index]
    }
}

/// Analysis of every searched node of the current game, for one engine.
#[derive(Debug, Clone, PartialEq)]
pub struct AnalysisCache {
    kind: EngineKind,
    nodes: HashMap<NodeId, NodeAnalysis>,
}

impl Default for AnalysisCache {
    fn default() -> Self {
        Self::new()
    }
}

impl AnalysisCache {
    #[must_use]
    pub fn new() -> Self {
        Self {
            kind: EngineKind::AlphaBeta,
            nodes: HashMap::new(),
        }
    }

    /// Forgets everything (new game tree, other engine).
    pub fn clear(&mut self) {
        self.nodes.clear();
    }

    /// Sets the engine kind for new entries; a different kind clears the cache.
    pub fn set_kind(&mut self, kind: EngineKind) {
        if kind != self.kind {
            self.kind = kind;
            self.clear();
        }
    }

    #[must_use]
    pub fn get(&self, node: NodeId) -> Option<&NodeAnalysis> {
        self.nodes.get(&node)
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Records one analysis action; returns the node whose analysis changed, if any.
    pub fn apply(&mut self, action: &SearchAction) -> Option<NodeId> {
        let kind = self.kind;
        match action {
            SearchAction::Started { search, node } => {
                let entry = self
                    .nodes
                    .entry(*node)
                    .or_insert_with(|| NodeAnalysis::new(kind));
                if kind == EngineKind::AlphaBeta {
                    // Alpha-beta restarts from depth 1 (refilled from the hash at once);
                    // MCTS engines reuse their tree, so their lines stay valid.
                    *entry = NodeAnalysis::new(kind);
                }
                entry.search = Some(*search);
                entry.running = true;
                Some(*node)
            }
            SearchAction::Ended { search, node, .. } => {
                let entry = self.nodes.get_mut(node)?;
                if entry.search != Some(*search) {
                    return None;
                }
                entry.running = false;
                Some(*node)
            }
            SearchAction::Info(info) => {
                let entry = self.current_entry(info.node, info.search)?;
                let raw = &info.info;
                let headline = kind == EngineKind::Mcts || raw.multipv.unwrap_or(1) == 1;
                if headline {
                    entry.depth = raw.depth.or(entry.depth);
                    entry.seldepth = raw.seldepth.or(entry.seldepth);
                }
                entry.nodes = raw.nodes.or(entry.nodes);
                entry.nps = raw.nps.or(entry.nps);
                let Some(first) = raw.pv.first() else {
                    return Some(info.node);
                };
                let line = match kind {
                    EngineKind::AlphaBeta => entry.slot_mut(raw.multipv.unwrap_or(1), first),
                    EngineKind::Mcts => entry.line_mut(first),
                };
                first.clone_into(&mut line.first_move);
                line.multipv = raw.multipv.or(Some(1));
                line.pv.clone_from(&raw.pv);
                line.eval = info.eval.or(line.eval);
                line.depth = raw.depth;
                line.seldepth = raw.seldepth;
                Some(info.node)
            }
            SearchAction::VerboseStats(verbose) => {
                let entry = self.current_entry(verbose.node, verbose.search)?;
                match &verbose.stats.target {
                    VerboseTarget::Node => entry.root_visits = Some(verbose.stats.n),
                    VerboseTarget::Move(uci) => {
                        let line = entry.line_mut(uci);
                        line.stats = Some(verbose.stats.clone());
                        line.stats_eval = verbose.eval;
                    }
                }
                Some(verbose.node)
            }
            SearchAction::Send(_) | SearchAction::EngineError(_) => None,
        }
    }

    /// The entry of `node`, if `search` is its latest search.
    fn current_entry(&mut self, node: NodeId, search: SearchId) -> Option<&mut NodeAnalysis> {
        self.nodes
            .get_mut(&node)
            .filter(|entry| entry.search == Some(search))
    }
}

/// White-POV score text: `+0.35`, `-1.20`, `0.00`, `#3` (White mates), `#-3` (Black mates);
/// falls back to the expected score (`E 54%`) when only WDL / Q is known.
#[must_use]
pub fn format_score(eval: &Eval) -> Option<String> {
    format_score_for(eval, Color::White)
}

/// Score text formatted from `pov`'s point of view (`+0.35` means `pov` is better).
#[must_use]
pub fn format_score_for(eval: &Eval, pov: Color) -> Option<String> {
    match eval.score {
        Some(Score::Cp(0)) => Some("0.00".to_owned()),
        Some(Score::Cp(cp)) => {
            let cp = match pov {
                Color::White => cp,
                Color::Black => cp.saturating_neg(),
            };
            Some(format!("{:+.2}", f64::from(cp) / 100.0))
        }
        Some(Score::Mate { winner, moves }) => Some(if winner == pov {
            format!("#{moves}")
        } else {
            format!("#-{moves}")
        }),
        None => eval
            .expected_score_for(pov)
            .map(|e| format!("E {:.0}%", e * 100.0)),
    }
}

/// Compact count: `950`, `12.3k`, `4.5M`, `1.2G`.
#[must_use]
pub fn format_count(n: u64) -> String {
    #[allow(clippy::cast_precision_loss)] // display only
    let x = n as f64;
    if n < 1_000 {
        n.to_string()
    } else if n < 1_000_000 {
        format!("{:.1}k", x / 1e3)
    } else if n < 1_000_000_000 {
        format!("{:.1}M", x / 1e6)
    } else {
        format!("{:.1}G", x / 1e9)
    }
}

/// One move of a displayed principal variation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PvMoveView {
    /// SAN with its move number where one is shown (`12. e4`, `12... e5`, `Nf3`).
    pub text: String,
    /// The move in UCI notation.
    pub uci: String,
}

/// Up to `max` moves of a UCI `pv` as numbered SAN moves, stopping at the first illegal move.
#[must_use]
pub fn san_line_moves(position: &PositionState, pv: &[String], max: usize) -> Vec<PvMoveView> {
    let mut out = Vec::new();
    let mut pos = position.clone();
    for (i, uci) in pv.iter().take(max).enumerate() {
        let Ok(mv) = pos.parse_uci(uci) else { break };
        let Ok((next, record)) = pos.play(mv) else {
            break;
        };
        let text = match pos.turn() {
            Color::White => format!("{}. {}", pos.fullmoves(), record.san),
            Color::Black if i == 0 => format!("{}... {}", pos.fullmoves(), record.san),
            Color::Black => record.san.clone(),
        };
        out.push(PvMoveView {
            text,
            uci: uci.clone(),
        });
        pos = next;
    }
    out
}

/// Up to `max` moves of a UCI `pv` as numbered SAN (`12. e4 e5 13. Nf3`, `12... e5 13. Nf3`),
/// stopping at the first illegal move.
#[must_use]
pub fn format_san_line(position: &PositionState, pv: &[String], max: usize) -> String {
    san_line_moves(position, pv, max)
        .into_iter()
        .map(|m| m.text)
        .collect::<Vec<_>>()
        .join(" ")
}

/// Search progress text: `depth 24/38 · 1.2M n/s` (alpha-beta) or `N 15.4k · 7.5k n/s` (MCTS).
#[must_use]
pub fn format_progress(analysis: &NodeAnalysis) -> String {
    let mut parts = Vec::new();
    match analysis.kind {
        EngineKind::AlphaBeta => {
            if let Some(depth) = analysis.depth {
                parts.push(match analysis.seldepth {
                    Some(sel) => format!("depth {depth}/{sel}"),
                    None => format!("depth {depth}"),
                });
            }
        }
        EngineKind::Mcts => {
            if let Some(n) = analysis.total_visits().or(analysis.nodes) {
                parts.push(format!("N {}", format_count(n)));
            }
        }
    }
    if let Some(nps) = analysis.nps.filter(|_| analysis.running) {
        parts.push(format!("{} n/s", format_count(nps)));
    }
    parts.join(" · ")
}

/// One row of the analysis panel (already formatted for display).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnalysisRowView {
    /// First move in UCI notation (for later click/hover actions).
    pub uci: String,
    /// White-POV score (`+0.35`, `#-3`), or empty if unknown.
    pub score: String,
    /// Alpha-beta: `24/31` (depth/seldepth). MCTS: share of visits, `45.3%`.
    pub stat: String,
    /// Principal variation as numbered SAN moves (legal prefix, at most `pv_moves`).
    pub moves: Vec<PvMoveView>,
    /// Lc0 statistics (`N 1.5k  P 30.0%  Q +0.050 ...`), empty unless requested and available.
    pub stats: String,
}

impl AnalysisRowView {
    /// The principal variation as one line of text (`1. e4 e5 2. Nf3`).
    #[must_use]
    pub fn pv_text(&self) -> String {
        self.moves
            .iter()
            .map(|m| m.text.as_str())
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// UCI moves of the first `plies` displayed moves (all of them for `0`).
    #[must_use]
    pub fn uci_prefix(&self, plies: usize) -> Vec<String> {
        let n = if plies == 0 { self.moves.len() } else { plies };
        self.moves.iter().take(n).map(|m| m.uci.clone()).collect()
    }
}

/// Ranked panel rows (at most `max_rows`, PVs cut to `pv_moves`); `with_stats` adds Lc0 stats.
/// Scores and Lc0 `Q`/`V` are formatted from `pov`'s point of view.
#[must_use]
pub fn project_analysis_rows(
    analysis: &NodeAnalysis,
    position: &PositionState,
    max_rows: usize,
    pv_moves: usize,
    with_stats: bool,
    pov: Color,
) -> Vec<AnalysisRowView> {
    let total = analysis.total_visits().filter(|&n| n > 0);
    analysis
        .ranked_lines()
        .into_iter()
        .take(max_rows)
        .map(|line| {
            let stat = match analysis.kind {
                EngineKind::AlphaBeta => match (line.depth, line.seldepth) {
                    (Some(depth), Some(sel)) => format!("{depth}/{sel}"),
                    (Some(depth), None) => depth.to_string(),
                    _ => String::new(),
                },
                EngineKind::Mcts => match (line.visits(), total) {
                    #[allow(clippy::cast_precision_loss)] // display only
                    (Some(n), Some(total)) => format!("{:.1}%", n as f64 * 100.0 / total as f64),
                    _ => String::new(),
                },
            };
            AnalysisRowView {
                uci: line.first_move.clone(),
                score: line
                    .best_eval()
                    .as_ref()
                    .and_then(|eval| format_score_for(eval, pov))
                    .unwrap_or_default(),
                stat,
                moves: san_line_moves(position, &line.pv, pv_moves),
                stats: if with_stats {
                    format_lc0_stats(line, position.turn(), pov)
                } else {
                    String::new()
                },
            }
        })
        .collect()
}

/// `N 1.5k  P 30.0%  Q +0.050  D 0.552  M 185  U 0.200  S 0.010  V +0.040`; Q and V in `pov`'s
/// point of view (Lc0 reports them for `side_to_move`), the rest as reported. Empty without stats.
#[must_use]
pub fn format_lc0_stats(line: &AnalysisLine, side_to_move: Color, pov: Color) -> String {
    let Some(stats) = &line.stats else {
        return String::new();
    };
    let oriented = |v: f64| if side_to_move == pov { v } else { -v };
    let mut parts = vec![format!("N {}", format_count(stats.n))];
    let mut push = |label: &str, value: Option<String>| {
        if let Some(value) = value {
            parts.push(format!("{label} {value}"));
        }
    };
    push("P", stats.p_percent.map(|p| format!("{p:.1}%")));
    push("Q", stats.q.map(|q| format!("{:+.3}", oriented(q))));
    push("D", stats.d.map(|d| format!("{d:.3}")));
    push("M", stats.m.map(|m| format!("{m:.0}")));
    push("U", stats.u.map(|u| format!("{u:.3}")));
    push("S", stats.s.map(|s| format!("{s:+.3}")));
    push("V", stats.v.map(|v| format!("{:+.3}", oriented(v))));
    parts.join("  ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use luft_core::{GameTree, ScoreBound, UciEval, UciScore, Wdl};
    use luft_engine::{EngineLine, SearchConfig, SearchMachine, SearchRequest};
    use luft_engine::{SearchEnd, SearchInfo, SearchVerboseStats, parse_line};

    /// A started search on the root (White to move).
    fn started(cache: &mut AnalysisCache) -> (NodeId, SearchId) {
        let node = GameTree::new().root();
        let search = first_search_id();
        cache.apply(&SearchAction::Started { search, node });
        (node, search)
    }

    fn first_search_id() -> SearchId {
        // `SearchId` has no public constructor: mint one through a real state machine.
        let tree = GameTree::new();
        let mut machine = SearchMachine::new(SearchConfig::default());
        machine.set_desired(
            SearchRequest::for_node(&tree, tree.root(), luft_engine::SearchLimit::Infinite)
                .expect("root"),
        );
        let identity = luft_engine::EngineIdentity {
            pid: 1,
            name: None,
            author: None,
            kind: EngineKind::AlphaBeta,
            options: Vec::new(),
            show_hidden: false,
            skipped_options: Vec::new(),
        };
        machine
            .handle_event(&luft_engine::EngineEvent::Ready {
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

    fn info(node: NodeId, search: SearchId, text: &str) -> SearchAction {
        let EngineLine::Info(info) = parse_line(text) else {
            panic!("not an info line: {text}");
        };
        let eval = info.eval().map(|e| e.to_white_pov(Color::White));
        SearchAction::Info(SearchInfo {
            search,
            node,
            info,
            eval,
        })
    }

    fn verbose(node: NodeId, search: SearchId, text: &str) -> SearchAction {
        let EngineLine::VerboseMoveStats(stats) = parse_line(text) else {
            panic!("not a verbose line: {text}");
        };
        let eval = stats.eval().map(|e| e.to_white_pov(Color::White));
        SearchAction::VerboseStats(SearchVerboseStats {
            search,
            node,
            stats,
            eval,
        })
    }

    #[test]
    fn alpha_beta_lines_fill_multipv_slots_and_restart_clears_them() {
        let mut cache = AnalysisCache::new();
        let (node, search) = started(&mut cache);
        cache.apply(&info(
            node,
            search,
            "info depth 10 seldepth 14 multipv 1 score cp 30 nodes 5000 nps 900000 pv e2e4 e7e5",
        ));
        cache.apply(&info(
            node,
            search,
            "info depth 10 seldepth 14 multipv 2 score cp 20 pv d2d4 d7d5",
        ));
        // A new best move at the next depth replaces slot 1 rather than adding a line.
        cache.apply(&info(
            node,
            search,
            "info depth 11 seldepth 15 multipv 1 score cp 35 pv d2d4 g8f6",
        ));
        cache.apply(&info(
            node,
            search,
            "info depth 11 currmove e2e4 currmovenumber 1",
        ));

        let analysis = cache.get(node).expect("analysis");
        let ranked: Vec<_> = analysis
            .ranked_lines()
            .iter()
            .map(|l| l.pv.join(" "))
            .collect();
        assert_eq!(ranked, ["d2d4 g8f6", "d2d4 d7d5"]);
        assert_eq!((analysis.depth, analysis.seldepth), (Some(11), Some(15)));
        assert_eq!(analysis.nps, Some(900_000));
        assert!(analysis.running);

        cache.apply(&SearchAction::Ended {
            search,
            node,
            end: SearchEnd::Stopped,
        });
        assert!(!cache.get(node).expect("analysis").running);
        cache.apply(&SearchAction::Started { search, node });
        assert!(cache.get(node).expect("analysis").lines.is_empty());
    }

    #[test]
    fn output_of_an_older_search_is_ignored() {
        let mut cache = AnalysisCache::new();
        let (node, search) = started(&mut cache);
        cache.clear();
        assert_eq!(
            cache.apply(&info(node, search, "info depth 5 score cp 1 pv e2e4")),
            None
        );
        assert!(cache.is_empty());
    }

    #[test]
    fn mcts_lines_are_keyed_by_move_and_ranked_by_visits() {
        let mut cache = AnalysisCache::new();
        cache.set_kind(EngineKind::Mcts);
        let (node, search) = started(&mut cache);
        cache.apply(&info(
            node,
            search,
            "info depth 7 nodes 1542 score cp 3 wdl 170 646 184 multipv 1 pv e2e4 e7e5",
        ));
        cache.apply(&info(
            node,
            search,
            "info depth 7 nodes 1542 score cp -2 multipv 2 pv d2d4 d7d5",
        ));
        cache.apply(&verbose(node, search, "info string d2d4  (293 ) N:     900 (+ 1) (P: 30.0%) (WL: 0.05) (D: 0.552) (M: 184.9) (Q: 0.05) (U: 0.2) (S: 0.01) (V: 0.04) "));
        cache.apply(&verbose(node, search, "info string e2e4  (322 ) N:     600 (+ 1) (P: 40.0%) (WL: 0.06) (D: 0.552) (M: 184.9) (Q: 0.06) (U: 0.2) (S: 0.01) (V: 0.04) "));
        cache.apply(&verbose(node, search, "info string node  (  20) N:    1542 (+139) (P: 99.99%) (WL: 0.05) (D: 0.640) (M: 195.8) (Q: 0.05) (V: 0.04) "));

        let analysis = cache.get(node).expect("analysis");
        let ranked: Vec<_> = analysis
            .ranked_lines()
            .iter()
            .map(|l| l.first_move.as_str())
            .collect();
        assert_eq!(ranked, ["d2d4", "e2e4"]);
        assert_eq!(analysis.total_visits(), Some(1542));
        assert_eq!(format_progress(analysis), "N 1.5k");
        assert_eq!(
            analysis
                .best_line()
                .and_then(AnalysisLine::best_eval)
                .and_then(|e| e.score),
            Some(Score::Cp(-2))
        );
        // MCTS engines keep their lines when a search restarts on the node.
        cache.apply(&SearchAction::Started { search, node });
        assert_eq!(cache.get(node).expect("analysis").lines.len(), 2);
        // Switching engine kind clears everything.
        cache.set_kind(EngineKind::AlphaBeta);
        assert!(cache.is_empty());
    }

    #[test]
    fn scores_are_shown_from_whites_point_of_view() {
        let black = |score| {
            UciEval {
                score: Some(score),
                ..UciEval::default()
            }
            .to_white_pov(Color::Black)
        };
        assert_eq!(
            format_score(&black(UciScore::Cp(35))).as_deref(),
            Some("-0.35")
        );
        assert_eq!(
            format_score(&black(UciScore::Cp(-120))).as_deref(),
            Some("+1.20")
        );
        assert_eq!(
            format_score(&black(UciScore::Cp(0))).as_deref(),
            Some("0.00")
        );
        assert_eq!(
            format_score(&black(UciScore::Mate(3))).as_deref(),
            Some("#-3")
        );
        assert_eq!(
            format_score(&black(UciScore::Mate(-2))).as_deref(),
            Some("#2")
        );
        let wdl_only = Eval {
            wdl: Some(Wdl {
                win: 500,
                draw: 400,
                loss: 100,
            }),
            bound: ScoreBound::Exact,
            ..Eval::default()
        };
        assert_eq!(format_score(&wdl_only).as_deref(), Some("E 70%"));
        assert_eq!(format_score(&Eval::default()), None);
    }

    #[test]
    fn counts_and_san_lines_are_formatted() {
        assert_eq!(format_count(950), "950");
        assert_eq!(format_count(12_345), "12.3k");
        assert_eq!(format_count(4_500_000), "4.5M");
        assert_eq!(format_count(1_200_000_000), "1.2G");

        let mut tree = GameTree::new();
        let e4 = tree.add_uci_move(tree.root(), "e2e4").expect("e4");
        let root = tree.node(tree.root()).expect("root").position().clone();
        let after_e4 = tree.node(e4).expect("e4").position().clone();
        let pv: Vec<String> = ["e2e4", "e7e5", "g1f3"].map(String::from).to_vec();
        assert_eq!(format_san_line(&root, &pv, 8), "1. e4 e5 2. Nf3");
        assert_eq!(format_san_line(&root, &pv, 2), "1. e4 e5");
        let black_pv: Vec<String> = ["e7e5", "g1f3", "zz99"].map(String::from).to_vec();
        assert_eq!(format_san_line(&after_e4, &black_pv, 8), "1... e5 2. Nf3");
    }

    #[test]
    fn rows_are_ranked_capped_and_formatted() {
        let mut cache = AnalysisCache::new();
        let (node, search) = started(&mut cache);
        for (k, pv) in ["e2e4 e7e5 g1f3", "d2d4 d7d5", "c2c4 e7e5"]
            .iter()
            .enumerate()
        {
            cache.apply(&info(
                node,
                search,
                &format!(
                    "info depth 20 seldepth 30 multipv {} score cp {} pv {pv}",
                    k + 1,
                    30 - 10 * i32::try_from(k).expect("small")
                ),
            ));
        }
        let analysis = cache.get(node).expect("analysis");
        let root = PositionState::initial();
        let rows = project_analysis_rows(analysis, &root, 2, 2, true, Color::White);
        let mv = |text: &str, uci: &str| PvMoveView {
            text: text.to_owned(),
            uci: uci.to_owned(),
        };
        assert_eq!(
            rows,
            [
                AnalysisRowView {
                    uci: "e2e4".to_owned(),
                    score: "+0.30".to_owned(),
                    stat: "20/30".to_owned(),
                    moves: vec![mv("1. e4", "e2e4"), mv("e5", "e7e5")],
                    stats: String::new(),
                },
                AnalysisRowView {
                    uci: "d2d4".to_owned(),
                    score: "+0.20".to_owned(),
                    stat: "20/30".to_owned(),
                    moves: vec![mv("1. d4", "d2d4"), mv("d5", "d7d5")],
                    stats: String::new(),
                },
            ]
        );
        assert_eq!(rows[0].pv_text(), "1. e4 e5");
        assert_eq!(rows[0].uci_prefix(1), ["e2e4"]);
        assert_eq!(rows[0].uci_prefix(0), ["e2e4", "e7e5"]);
        assert_eq!(rows[0].uci_prefix(9), ["e2e4", "e7e5"]);
    }

    #[test]
    fn lc0_stats_show_q_and_v_from_whites_point_of_view() {
        let EngineLine::VerboseMoveStats(stats) = parse_line(
            "info string e7e5  (322 ) N:    1234 (+ 1) (P: 12.5%) (WL: 0.06) (D: 0.500) \
             (M: 90.4) (Q: 0.06) (U: 0.123) (S: -0.02) (V: -0.04) ",
        ) else {
            panic!("verbose line");
        };
        let mut line = AnalysisLine::new("e7e5");
        assert_eq!(format_lc0_stats(&line, Color::Black, Color::White), "");
        line.stats = Some(stats);
        // Black to move: Lc0's Q +0.06 / V -0.04 are Black's; White sees -0.06 / +0.04.
        assert_eq!(
            format_lc0_stats(&line, Color::Black, Color::White),
            "N 1.2k  P 12.5%  Q -0.060  D 0.500  M 90  U 0.123  S -0.020  V +0.040"
        );
        // Side-to-move POV (Black) keeps Lc0's Q +0.06 / V -0.04 signs.
        assert_eq!(
            format_lc0_stats(&line, Color::Black, Color::Black),
            "N 1.2k  P 12.5%  Q +0.060  D 0.500  M 90  U 0.123  S -0.020  V -0.040"
        );
        assert!(format_lc0_stats(&line, Color::White, Color::White).contains("Q +0.060"));
    }
}

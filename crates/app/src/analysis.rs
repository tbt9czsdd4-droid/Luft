//! Per-node engine analysis cache and its text projection.
//!
//! The cache is keyed by stable [`NodeId`]s and fed with the analysis [`SearchAction`]s of the
//! search state machine. Every score is already in White's point of view; the text helpers
//! display it that way (`+0.35` = White is better).

use std::collections::HashMap;

use luft_core::{Color, EngineKind, Eval, NodeId, NullMoveError, PositionState, Score};
use luft_engine::{SearchAction, SearchEnd, SearchId, SearchKind, VerboseMoveStats, VerboseTarget};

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

    /// The line of slot `multipv`, about to be updated for `first_move`. If that move has another
    /// slot, the two lines trade places, so that the move losing its slot keeps its last result:
    /// a search that ends within an iteration may not report it again.
    fn slot_mut(&mut self, multipv: u32, first_move: &str) -> &mut AnalysisLine {
        let slot = |l: &AnalysisLine| l.multipv.unwrap_or(1);
        let index = match self.lines.iter().position(|l| slot(l) == multipv) {
            Some(index) => match self.lines.iter().position(|l| l.first_move == first_move) {
                Some(known) if known != index => {
                    self.lines[index].multipv = self.lines[known].multipv;
                    known
                }
                _ => index,
            },
            None => {
                self.lines.push(AnalysisLine::new(first_move));
                self.lines.len() - 1
            }
        };
        &mut self.lines[index]
    }

    /// Whether this newer alpha-beta search is at least as deep as `shown` in every line, so
    /// showing it instead loses nothing.
    fn has_caught_up_with(&self, shown: &Self) -> bool {
        self.depth > shown.depth
            || shown.lines.iter().all(|old| {
                self.lines
                    .iter()
                    .any(|new| new.multipv == old.multipv && new.depth >= old.depth)
            })
    }
}

/// Analysis of every searched node of the current game, for one engine.
///
/// Restricted (`searchmoves`) and null-move threat searches are stored in dedicated transient
/// slots so they never overwrite or pollute normal per-node cache entries.
///
/// An alpha-beta engine restarts from depth 1 when a node is revisited. Its new search is
/// collected in the `catching_up` slot, and [`AnalysisCache::get`] keeps returning the earlier
/// analysis until the new one is as deep or has completed.
#[derive(Debug, Clone, PartialEq)]
pub struct AnalysisCache {
    kind: EngineKind,
    nodes: HashMap<NodeId, NodeAnalysis>,
    catching_up: Option<(NodeId, NodeAnalysis)>,
    restricted: Option<(NodeId, NodeAnalysis)>,
    threat: Option<(NodeId, NodeAnalysis)>,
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
            catching_up: None,
            restricted: None,
            threat: None,
        }
    }

    /// Forgets everything (new game tree, other engine), including transient restricted and
    /// threat analyses.
    pub fn clear(&mut self) {
        self.nodes.clear();
        self.catching_up = None;
        self.restricted = None;
        self.threat = None;
    }

    /// Drops the transient `searchmoves`-restricted analysis without affecting normal cache entries.
    pub fn clear_restricted(&mut self) {
        self.restricted = None;
    }

    /// Drops the transient null-move threat analysis without affecting normal cache entries.
    pub fn clear_threat(&mut self) {
        self.threat = None;
    }

    /// Sets the engine kind for new entries; a different kind clears the cache.
    pub fn set_kind(&mut self, kind: EngineKind) {
        if kind != self.kind {
            self.kind = kind;
            self.clear();
        }
    }

    /// Normal (unrestricted) cached analysis for `node`, if any.
    #[must_use]
    pub fn get(&self, node: NodeId) -> Option<&NodeAnalysis> {
        self.nodes.get(&node)
    }

    /// The newer search of `node` that is still shallower than the analysis returned by
    /// [`Self::get`], if any.
    #[must_use]
    pub fn catching_up(&self, node: NodeId) -> Option<&NodeAnalysis> {
        self.catching_up
            .as_ref()
            .and_then(|(n, entry)| (*n == node).then_some(entry))
    }

    /// Transient `searchmoves`-restricted analysis for `node`, if the latest restricted search
    /// belongs to `node`.
    #[must_use]
    pub fn restricted(&self, node: NodeId) -> Option<&NodeAnalysis> {
        self.restricted
            .as_ref()
            .and_then(|(n, entry)| (*n == node).then_some(entry))
    }

    /// Transient null-move opponent-threat analysis for `node`, if the latest threat search
    /// belongs to `node`.
    #[must_use]
    pub fn threat(&self, node: NodeId) -> Option<&NodeAnalysis> {
        self.threat
            .as_ref()
            .and_then(|(n, entry)| (*n == node).then_some(entry))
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
        let engine_kind = self.kind;
        match action {
            SearchAction::Started { search, node, kind } => {
                match kind {
                    SearchKind::Normal => {
                        self.catching_up = None;
                        let entry = self
                            .nodes
                            .entry(*node)
                            .or_insert_with(|| NodeAnalysis::new(engine_kind));
                        // Alpha-beta restarts from depth 1, so its new lines wait until they are
                        // as good as the known ones; MCTS engines reuse their tree and go on.
                        let entry =
                            if engine_kind == EngineKind::AlphaBeta && !entry.lines.is_empty() {
                                entry.running = false;
                                let newer = NodeAnalysis::new(engine_kind);
                                &mut self.catching_up.insert((*node, newer)).1
                            } else {
                                entry
                            };
                        entry.search = Some(*search);
                        entry.running = true;
                    }
                    SearchKind::Restricted => {
                        // Restricted searches always start clean so changing `searchmoves`
                        // never mixes lines from a previous filter (even for MCTS).
                        let mut entry = NodeAnalysis::new(engine_kind);
                        entry.search = Some(*search);
                        entry.running = true;
                        self.restricted = Some((*node, entry));
                    }
                    SearchKind::Threat => {
                        let mut entry = NodeAnalysis::new(engine_kind);
                        entry.search = Some(*search);
                        entry.running = true;
                        self.threat = Some((*node, entry));
                    }
                }
                Some(*node)
            }
            SearchAction::Ended {
                search,
                node,
                kind,
                end,
            } => {
                let entry = self.current_entry(*node, *search, *kind)?;
                entry.running = false;
                if *kind == SearchKind::Normal
                    && let Some((node, newer)) = self.catching_up.take()
                    && matches!(end, SearchEnd::Completed { .. })
                    && !newer.lines.is_empty()
                {
                    // A finished search is the final word; an interrupted one is dropped.
                    self.nodes.insert(node, newer);
                }
                Some(*node)
            }
            SearchAction::Info(info) => {
                let entry = self.current_entry(info.node, info.search, info.kind)?;
                let raw = &info.info;
                let headline = engine_kind == EngineKind::Mcts || raw.multipv.unwrap_or(1) == 1;
                if headline {
                    entry.depth = raw.depth.or(entry.depth);
                    entry.seldepth = raw.seldepth.or(entry.seldepth);
                }
                entry.nodes = raw.nodes.or(entry.nodes);
                entry.nps = raw.nps.or(entry.nps);
                let Some(first) = raw.pv.first() else {
                    return Some(info.node);
                };
                let line = match engine_kind {
                    EngineKind::AlphaBeta => entry.slot_mut(raw.multipv.unwrap_or(1), first),
                    EngineKind::Mcts => entry.line_mut(first),
                };
                first.clone_into(&mut line.first_move);
                line.multipv = raw.multipv.or(Some(1));
                line.pv.clone_from(&raw.pv);
                line.eval = info.eval.or(line.eval);
                line.depth = raw.depth;
                line.seldepth = raw.seldepth;
                if info.kind == SearchKind::Normal {
                    self.show_newer_if_caught_up();
                }
                Some(info.node)
            }
            SearchAction::VerboseStats(verbose) => {
                let entry = self.current_entry(verbose.node, verbose.search, verbose.kind)?;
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

    /// Replaces the shown analysis with the newer search once that is as deep.
    fn show_newer_if_caught_up(&mut self) {
        if let Some((node, newer)) = self.catching_up.take_if(|(node, newer)| {
            self.nodes
                .get(node)
                .is_none_or(|shown| newer.has_caught_up_with(shown))
        }) {
            self.nodes.insert(node, newer);
        }
    }

    /// The entry of `(node, kind)`, if `search` is its latest search.
    fn current_entry(
        &mut self,
        node: NodeId,
        search: SearchId,
        search_kind: SearchKind,
    ) -> Option<&mut NodeAnalysis> {
        match search_kind {
            SearchKind::Normal => match &mut self.catching_up {
                Some((n, entry)) if *n == node => Some(entry),
                _ => self.nodes.get_mut(&node),
            }
            .filter(|entry| entry.search == Some(search)),
            SearchKind::Restricted => self
                .restricted
                .as_mut()
                .filter(|(n, entry)| *n == node && entry.search == Some(search))
                .map(|(_, entry)| entry),
            SearchKind::Threat => self
                .threat
                .as_mut()
                .filter(|(n, entry)| *n == node && entry.search == Some(search))
                .map(|(_, entry)| entry),
        }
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

/// Progress of a search that is still shallower than the shown analysis:
/// `depth 12 of 24 · 1.2M n/s`.
#[must_use]
pub fn format_catch_up_progress(shown: &NodeAnalysis, newer: &NodeAnalysis) -> String {
    let mut parts = Vec::new();
    if let Some(target) = shown.depth {
        parts.push(format!("depth {} of {target}", newer.depth.unwrap_or(0)));
    }
    if let Some(nps) = newer.nps {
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

/// Visual tone for the active `searchmoves` filter pill in the analysis panel header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchFocusBannerKind {
    /// No active filter (banner hidden).
    None,
    /// Focusing on a chosen subset of candidate moves.
    Focus,
    /// Excluding one or more moves while at least one legal move remains.
    Exclude,
    /// Every legal move in the current position is excluded (search paused).
    AllExcluded,
}

impl SearchFocusBannerKind {
    /// Integer discriminant projected to Slint UI properties.
    #[must_use]
    pub const fn code(self) -> i32 {
        match self {
            Self::None => 0,
            Self::Focus => 1,
            Self::Exclude => 2,
            Self::AllExcluded => 3,
        }
    }
}

/// Per-position candidate-move filter (`go ... searchmoves ...`), strictly transient.
///
/// Resets automatically whenever the displayed position changes or a new game is loaded.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum SearchFocus {
    /// Normal unrestricted analysis of all legal moves.
    #[default]
    All,
    /// Search only this subset of canonical legal UCI moves (insertion order, deduplicated).
    Focus(Vec<String>),
    /// Search all legal moves except this set of canonical legal UCI moves (insertion order, deduplicated).
    Exclude(Vec<String>),
}

/// Validate and canonicalize `uci` into `position`'s castling-mode UCI notation (`None` if illegal).
#[must_use]
pub fn canonicalize_legal_uci(position: &PositionState, uci: &str) -> Option<String> {
    let mv = position.parse_uci(uci.trim()).ok()?;
    let (_, rec) = position.play(mv).ok()?;
    Some(rec.uci)
}

/// Format a legal UCI move in `position` as SAN (e.g. `"e4"`, `"Nf3"`, `"O-O"`), falling back to
/// the trimmed UCI string if the move is not legal in `position`.
#[must_use]
pub fn format_uci_san(position: &PositionState, uci: &str) -> String {
    let trimmed = uci.trim();
    position
        .parse_uci(trimmed)
        .ok()
        .and_then(|mv| position.play(mv).ok())
        .map_or_else(|| trimmed.to_owned(), |(_, rec)| rec.san)
}

impl SearchFocus {
    /// True when any Focus or Exclude filter is active on the current position.
    #[must_use]
    pub const fn is_active(&self) -> bool {
        !matches!(self, Self::All)
    }

    /// True when focusing on an explicit subset of moves.
    #[must_use]
    pub const fn is_focus(&self) -> bool {
        matches!(self, Self::Focus(_))
    }

    /// True when excluding a set of moves.
    #[must_use]
    pub const fn is_exclude(&self) -> bool {
        matches!(self, Self::Exclude(_))
    }

    /// Canonical UCI moves listed in the active Focus or Exclude filter (empty for `All`).
    #[must_use]
    pub fn moves(&self) -> &[String] {
        match self {
            Self::All => &[],
            Self::Focus(moves) | Self::Exclude(moves) => moves.as_slice(),
        }
    }

    /// True when this filter focuses exclusively on `uci` (canonicalized against `position`).
    #[must_use]
    pub fn is_sole_focus(&self, position: &PositionState, uci: &str) -> bool {
        let Some(canonical) = canonicalize_legal_uci(position, uci) else {
            return false;
        };
        matches!(self, Self::Focus(moves) if moves.len() == 1 && moves[0] == canonical)
    }

    /// Replace the active filter with `Focus([uci])`.
    ///
    /// Returns `None` if `uci` is illegal in `position`, `Some(false)` if unchanged, or
    /// `Some(true)` if the filter changed.
    pub fn focus_only(&mut self, position: &PositionState, uci: &str) -> Option<bool> {
        let canonical = canonicalize_legal_uci(position, uci)?;
        let next = Self::Focus(vec![canonical]);
        if *self == next {
            Some(false)
        } else {
            *self = next;
            Some(true)
        }
    }

    /// Add `uci` to the focused subset (switching from `All`/`Exclude` into `Focus([uci])`).
    ///
    /// Returns `None` if `uci` is illegal in `position`, `Some(false)` if already present, or
    /// `Some(true)` if the filter changed.
    pub fn add_focus(&mut self, position: &PositionState, uci: &str) -> Option<bool> {
        let canonical = canonicalize_legal_uci(position, uci)?;
        match self {
            Self::Focus(moves) => {
                if moves.contains(&canonical) {
                    Some(false)
                } else {
                    moves.push(canonical);
                    Some(true)
                }
            }
            Self::All | Self::Exclude(_) => {
                *self = Self::Focus(vec![canonical]);
                Some(true)
            }
        }
    }

    /// Exclude `uci` from the search.
    ///
    /// - In `All`: switches to `Exclude([uci])`.
    /// - In `Exclude(moves)`: appends `uci` if not already excluded.
    /// - In `Focus(moves)`: removes `uci` when other focused moves remain, or switches to
    ///   `Exclude([uci])` when `uci` was the sole focused move.
    ///
    /// Returns `None` if `uci` is illegal in `position`, `Some(false)` if unchanged, or
    /// `Some(true)` if the filter changed.
    pub fn exclude_move(&mut self, position: &PositionState, uci: &str) -> Option<bool> {
        let canonical = canonicalize_legal_uci(position, uci)?;
        match self {
            Self::All => {
                *self = Self::Exclude(vec![canonical]);
                Some(true)
            }
            Self::Exclude(moves) => {
                if moves.contains(&canonical) {
                    Some(false)
                } else {
                    moves.push(canonical);
                    Some(true)
                }
            }
            Self::Focus(moves) => {
                let Some(pos) = moves.iter().position(|m| m == &canonical) else {
                    return Some(false);
                };
                if moves.len() > 1 {
                    moves.remove(pos);
                } else {
                    *self = Self::Exclude(vec![canonical]);
                }
                Some(true)
            }
        }
    }

    /// Reset to unrestricted [`SearchFocus::All`]; returns `true` if a filter was active.
    pub fn clear(&mut self) -> bool {
        if self.is_active() {
            *self = Self::All;
            true
        } else {
            false
        }
    }

    /// Compute the allowed canonical legal UCI moves for `position`, or `None` when unrestricted.
    ///
    /// Returns `Some(vec![])` when an active filter leaves zero legal moves to search.
    #[must_use]
    pub fn allowed_moves(&self, position: &PositionState) -> Option<Vec<String>> {
        match self {
            Self::All => None,
            Self::Focus(moves) => {
                let mut allowed = Vec::new();
                for uci in moves {
                    if let Some(canonical) = canonicalize_legal_uci(position, uci)
                        && !allowed.contains(&canonical)
                    {
                        allowed.push(canonical);
                    }
                }
                allowed.sort();
                Some(allowed)
            }
            Self::Exclude(excluded) => {
                let mut allowed: Vec<String> = position
                    .legal_uci_moves()
                    .into_iter()
                    .filter(|m| !excluded.contains(m))
                    .collect();
                allowed.sort();
                Some(allowed)
            }
        }
    }

    /// True when the position has legal moves but the active filter excludes all of them.
    #[must_use]
    pub fn all_legal_moves_excluded(&self, position: &PositionState) -> bool {
        !position.is_game_over() && self.allowed_moves(position).is_some_and(|m| m.is_empty())
    }

    /// Visual tone for the analysis header filter pill.
    #[must_use]
    pub fn banner_kind(&self, position: &PositionState) -> SearchFocusBannerKind {
        if !self.is_active() {
            return SearchFocusBannerKind::None;
        }
        if self.all_legal_moves_excluded(position) {
            return SearchFocusBannerKind::AllExcluded;
        }
        match self {
            Self::All => SearchFocusBannerKind::None,
            Self::Focus(_) => SearchFocusBannerKind::Focus,
            Self::Exclude(_) => SearchFocusBannerKind::Exclude,
        }
    }

    /// Compact human-readable label for the analysis header filter pill (empty when `All`).
    #[must_use]
    pub fn banner_label(&self, position: &PositionState) -> String {
        const MAX_SHOWN: usize = 4;
        if !self.is_active() {
            return String::new();
        }
        if self.all_legal_moves_excluded(position) {
            return "All legal moves excluded".to_owned();
        }
        let (prefix, moves) = match self {
            Self::All => return String::new(),
            Self::Focus(moves) => ("Focus", moves.as_slice()),
            Self::Exclude(moves) => ("Exclude", moves.as_slice()),
        };
        let sans: Vec<String> = moves
            .iter()
            .take(MAX_SHOWN)
            .map(|uci| format_uci_san(position, uci))
            .collect();
        if moves.len() > MAX_SHOWN {
            let extra = moves.len() - MAX_SHOWN;
            format!("{prefix} ({}): {}, +{extra}", moves.len(), sans.join(", "))
        } else {
            format!("{prefix}: {}", sans.join(", "))
        }
    }
}

/// Plies of the opponent's threat line shown in the analysis-header threat readout.
pub const THREAT_PV_PLIES: usize = 3;

/// The null-move position searched by "Show Threat" (opponent to move, en passant cleared), or
/// `None` when `position` is in check, finished, or leaves the opponent without legal moves.
#[must_use]
pub fn threat_position(position: &PositionState) -> Option<PositionState> {
    position
        .null_move()
        .ok()
        .filter(|null| !null.is_game_over())
}

/// Short non-fatal status note explaining why "Show Threat" cannot run on `position`, or `None`
/// when a null-move threat search is possible.
#[must_use]
pub fn threat_unavailable_reason(position: &PositionState) -> Option<&'static str> {
    match position.null_move() {
        Err(NullMoveError::InCheck) => Some("Show Threat is unavailable while in check."),
        Err(NullMoveError::GameOver) => Some("Show Threat is unavailable: the game is over."),
        Ok(null) if null.is_game_over() => {
            Some("Show Threat is unavailable: the opponent has no legal moves.")
        }
        Ok(_) => None,
    }
}

/// Compact analysis-header threat readout for the displayed `position` (the real position, not
/// the null-move one): `Threat: 12... Nxf2 13. Rxf2 Qxf2 · -1.35 · depth 18`, `Threat: searching…`
/// before the first line arrives. Scores are formatted from `pov`'s point of view.
#[must_use]
pub fn threat_banner_label(
    threat: Option<&NodeAnalysis>,
    position: &PositionState,
    pov: Color,
) -> String {
    let Some(null) = threat_position(position) else {
        return "Threat: unavailable".to_owned();
    };
    let Some((analysis, line)) =
        threat.and_then(|a| a.ranked_lines().first().copied().map(|line| (a, line)))
    else {
        return "Threat: searching…".to_owned();
    };
    let mut parts = vec![format_san_line(&null, &line.pv, THREAT_PV_PLIES)];
    if let Some(score) = line
        .best_eval()
        .as_ref()
        .and_then(|e| format_score_for(e, pov))
    {
        parts.push(score);
    }
    let progress = format_progress(analysis);
    if !progress.is_empty() {
        parts.push(progress);
    }
    parts.retain(|p| !p.is_empty());
    if parts.is_empty() {
        "Threat: searching…".to_owned()
    } else {
        format!("Threat: {}", parts.join(" · "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use luft_core::{CastlingMode, GameTree, ScoreBound, UciEval, UciScore, Wdl};
    use luft_engine::{EngineLine, SearchConfig, SearchMachine, SearchRequest};
    use luft_engine::{SearchEnd, SearchInfo, SearchVerboseStats, parse_line};

    /// A started search on the root (White to move).
    fn started(cache: &mut AnalysisCache) -> (NodeId, SearchId) {
        let node = GameTree::new().root();
        let search = first_search_id();
        cache.apply(&SearchAction::Started {
            search,
            node,
            kind: SearchKind::Normal,
        });
        (node, search)
    }

    fn first_search_id() -> SearchId {
        mint_search_ids(1)[0]
    }

    fn mint_search_ids(count: usize) -> Vec<SearchId> {
        // `SearchId` has no public constructor: mint sequential ids through a real state machine.
        let mut tree = GameTree::new();
        let mut node = tree.root();
        let moves = ["g1f3", "g8f6", "f3g1", "f6g8"];
        let mut machine = SearchMachine::new(SearchConfig::default());
        let identity = luft_engine::EngineIdentity {
            pid: 1,
            name: None,
            author: None,
            kind: EngineKind::AlphaBeta,
            options: Vec::new(),
            show_hidden: false,
            skipped_options: Vec::new(),
        };
        machine.handle_event(&luft_engine::EngineEvent::Ready {
            identity,
            restarts: 0,
        });
        let mut ids = Vec::with_capacity(count);
        for i in 0..count {
            let req = SearchRequest::for_node(&tree, node, luft_engine::SearchLimit::Infinite)
                .expect("node");
            let mut actions = machine.set_desired(req);
            if i > 0 {
                actions.extend(
                    machine
                        .handle_event(&luft_engine::EngineEvent::Line(parse_line("bestmove g1f3"))),
                );
            }
            let id = actions
                .into_iter()
                .find_map(|a| match a {
                    SearchAction::Started { search, .. } => Some(search),
                    _ => None,
                })
                .expect("search started");
            ids.push(id);
            node = tree
                .add_uci_move(node, moves[i % moves.len()])
                .expect("shuffle move");
        }
        ids
    }

    fn info_with_kind(
        node: NodeId,
        search: SearchId,
        kind: SearchKind,
        side: Color,
        text: &str,
    ) -> SearchAction {
        let EngineLine::Info(info) = parse_line(text) else {
            panic!("not an info line: {text}");
        };
        let eval = info.eval().map(|e| e.to_white_pov(side));
        SearchAction::Info(SearchInfo {
            search,
            node,
            kind,
            info,
            eval,
        })
    }

    fn info(node: NodeId, search: SearchId, text: &str) -> SearchAction {
        info_with_kind(node, search, SearchKind::Normal, Color::White, text)
    }

    fn verbose_with_kind(
        node: NodeId,
        search: SearchId,
        kind: SearchKind,
        side: Color,
        text: &str,
    ) -> SearchAction {
        let EngineLine::VerboseMoveStats(stats) = parse_line(text) else {
            panic!("not a verbose line: {text}");
        };
        let eval = stats.eval().map(|e| e.to_white_pov(side));
        SearchAction::VerboseStats(SearchVerboseStats {
            search,
            node,
            kind,
            stats,
            eval,
        })
    }

    fn verbose(node: NodeId, search: SearchId, text: &str) -> SearchAction {
        verbose_with_kind(node, search, SearchKind::Normal, Color::White, text)
    }

    #[test]
    fn alpha_beta_lines_fill_multipv_slots() {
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
        // A new best move at the next depth takes slot 1; the old one keeps its result in slot 2.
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
        assert_eq!(ranked, ["d2d4 g8f6", "e2e4 e7e5"]);
        assert_eq!((analysis.depth, analysis.seldepth), (Some(11), Some(15)));
        assert_eq!(analysis.nps, Some(900_000));
        assert!(analysis.running);

        cache.apply(&SearchAction::Ended {
            search,
            node,
            kind: SearchKind::Normal,
            end: SearchEnd::Stopped,
        });
        assert!(!cache.get(node).expect("analysis").running);
    }

    fn start(cache: &mut AnalysisCache, node: NodeId, search: SearchId) {
        cache.apply(&SearchAction::Started {
            search,
            node,
            kind: SearchKind::Normal,
        });
    }

    fn end(cache: &mut AnalysisCache, node: NodeId, search: SearchId, end: SearchEnd) {
        cache.apply(&SearchAction::Ended {
            search,
            node,
            kind: SearchKind::Normal,
            end,
        });
    }

    fn completed() -> SearchEnd {
        SearchEnd::Completed {
            best: Some("e2e4".to_owned()),
            ponder: None,
        }
    }

    /// A stopped depth 12 search with two lines, then a second search of the same node.
    fn revisited(cache: &mut AnalysisCache) -> (NodeId, SearchId, NodeAnalysis) {
        let ids = mint_search_ids(2);
        let node = GameTree::new().root();
        start(cache, node, ids[0]);
        for line in [
            "info depth 12 multipv 1 score cp 30 pv e2e4 e7e5",
            "info depth 12 multipv 2 score cp 20 pv d2d4 d7d5",
        ] {
            cache.apply(&info(node, ids[0], line));
        }
        end(cache, node, ids[0], SearchEnd::Stopped);
        let earlier = cache.get(node).expect("analysis").clone();
        start(cache, node, ids[1]);
        (node, ids[1], earlier)
    }

    #[test]
    fn revisited_node_keeps_earlier_lines_until_every_line_is_as_deep() {
        let mut cache = AnalysisCache::new();
        let (node, search, earlier) = revisited(&mut cache);
        assert_eq!(cache.get(node), Some(&earlier));
        let newer = cache.catching_up(node).expect("catching up");
        assert_eq!(format_catch_up_progress(&earlier, newer), "depth 0 of 12");

        for line in [
            "info depth 11 multipv 1 score cp 40 nps 1200000 pv c2c4 e7e5",
            "info depth 11 multipv 2 score cp 35 pv g1f3 d7d5",
            "info depth 12 currmove c2c4 currmovenumber 1",
            // Only the first of two lines is as deep yet.
            "info depth 12 multipv 1 score cp 41 pv c2c4 e7e5",
        ] {
            assert_eq!(cache.apply(&info(node, search, line)), Some(node));
            assert_eq!(cache.get(node), Some(&earlier), "after {line}");
        }
        let newer = cache.catching_up(node).expect("catching up");
        assert_eq!(
            format_catch_up_progress(&earlier, newer),
            "depth 12 of 12 · 1.2M n/s"
        );

        cache.apply(&info(
            node,
            search,
            "info depth 12 multipv 2 score cp 36 pv g1f3 d7d5",
        ));
        assert!(cache.catching_up(node).is_none());
        let shown = cache.get(node).expect("analysis");
        assert_eq!((shown.search, shown.running), (Some(search), true));
        assert_eq!(shown.best_line().expect("line").first_move, "c2c4");
        assert_eq!(shown.lines.len(), 2);

        // From here on the search updates the shown lines directly.
        cache.apply(&info(
            node,
            search,
            "info depth 13 multipv 1 score cp 50 pv b1c3 e7e5",
        ));
        let shown = cache.get(node).expect("analysis");
        assert_eq!(shown.best_line().expect("line").first_move, "b1c3");
    }

    #[test]
    fn deeper_search_with_fewer_lines_still_replaces_the_earlier_one() {
        let mut cache = AnalysisCache::new();
        let (node, search, _) = revisited(&mut cache);
        cache.apply(&info(
            node,
            search,
            "info depth 13 multipv 1 score cp 41 pv c2c4 e7e5",
        ));
        assert!(cache.catching_up(node).is_none());
        assert_eq!(cache.get(node).expect("analysis").lines.len(), 1);
    }

    #[test]
    fn unfinished_shallower_search_is_dropped_and_a_finished_one_is_shown() {
        let shallow = "info depth 5 multipv 1 score cp 1 pv c2c4 e7e5";
        for (reason, replaces) in [
            (SearchEnd::Stopped, false),
            (SearchEnd::Lost, false),
            (completed(), true),
        ] {
            let mut cache = AnalysisCache::new();
            let (node, search, earlier) = revisited(&mut cache);
            cache.apply(&info(node, search, shallow));
            end(&mut cache, node, search, reason.clone());
            assert!(cache.catching_up(node).is_none());
            let shown = cache.get(node).expect("analysis");
            assert!(!shown.running);
            assert_eq!(shown != &earlier, replaces, "{reason:?}");
        }

        // A search that finishes without a line has nothing better to show.
        let mut cache = AnalysisCache::new();
        let (node, search, earlier) = revisited(&mut cache);
        end(&mut cache, node, search, completed());
        assert_eq!(cache.get(node), Some(&earlier));
    }

    #[test]
    fn clearing_the_cache_also_forgets_a_search_that_is_catching_up() {
        let mut cache = AnalysisCache::new();
        let (node, search, _) = revisited(&mut cache);
        cache.clear();
        assert!(cache.get(node).is_none());
        assert!(cache.catching_up(node).is_none());
        let line = "info depth 20 multipv 1 score cp 1 pv c2c4";
        assert_eq!(cache.apply(&info(node, search, line)), None);

        // The next search has nothing to catch up with.
        start(&mut cache, node, search);
        assert!(cache.catching_up(node).is_none());
        assert!(cache.get(node).expect("analysis").running);
    }

    #[test]
    fn mcts_restart_keeps_updating_the_shown_lines() {
        let mut cache = AnalysisCache::new();
        cache.set_kind(EngineKind::Mcts);
        let (node, search, _) = revisited(&mut cache);
        assert!(cache.catching_up(node).is_none());
        let shown = cache.get(node).expect("analysis");
        assert_eq!((shown.search, shown.running), (Some(search), true));
        assert_eq!(shown.lines.len(), 2);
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
        cache.apply(&SearchAction::Started {
            search,
            node,
            kind: SearchKind::Normal,
        });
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

    #[test]
    fn restricted_and_threat_results_are_isolated_from_normal_node_cache() {
        let mut cache = AnalysisCache::new();
        let mut tree = GameTree::new();
        let root = tree.root();
        let e4 = tree.add_uci_move(root, "e2e4").expect("e4");
        let ids = mint_search_ids(4);
        let (s_norm, s_rest, s_threat, s_rest2) = (ids[0], ids[1], ids[2], ids[3]);

        // 1. Seed normal analysis on `root`.
        cache.apply(&SearchAction::Started {
            search: s_norm,
            node: root,
            kind: SearchKind::Normal,
        });
        cache.apply(&info(
            root,
            s_norm,
            "info depth 18 multipv 1 score cp 35 pv e2e4 e7e5",
        ));
        cache.apply(&info(
            root,
            s_norm,
            "info depth 18 multipv 2 score cp 20 pv d2d4 d7d5",
        ));
        cache.apply(&SearchAction::Ended {
            search: s_norm,
            node: root,
            kind: SearchKind::Normal,
            end: SearchEnd::Stopped,
        });
        let normal_snapshot = cache.get(root).expect("normal cached").clone();
        assert_eq!(normal_snapshot.lines.len(), 2);
        assert!(!normal_snapshot.running);

        // 2. Run a restricted (`searchmoves`) search on the SAME node `root`.
        cache.apply(&SearchAction::Started {
            search: s_rest,
            node: root,
            kind: SearchKind::Restricted,
        });
        cache.apply(&info_with_kind(
            root,
            s_rest,
            SearchKind::Restricted,
            Color::White,
            "info depth 14 multipv 1 score cp 5 pv c2c4 e7e5",
        ));
        // Normal cache is completely untouched!
        assert_eq!(cache.get(root), Some(&normal_snapshot));
        assert_eq!(cache.len(), 1);
        let rest = cache.restricted(root).expect("restricted present");
        assert!(rest.running);
        assert_eq!(
            rest.best_line().map(|l| l.first_move.as_str()),
            Some("c2c4")
        );
        assert_eq!(cache.restricted(e4), None);

        // 3. Run a null-move threat search on `root` (Black to move -> +250 cp = -250 White POV).
        cache.apply(&SearchAction::Started {
            search: s_threat,
            node: root,
            kind: SearchKind::Threat,
        });
        cache.apply(&info_with_kind(
            root,
            s_threat,
            SearchKind::Threat,
            Color::Black,
            "info depth 10 multipv 1 score cp 250 pv d8h4",
        ));
        cache.apply(&SearchAction::Ended {
            search: s_threat,
            node: root,
            kind: SearchKind::Threat,
            end: SearchEnd::Stopped,
        });
        assert_eq!(cache.get(root), Some(&normal_snapshot));
        let threat = cache.threat(root).expect("threat present");
        assert!(!threat.running);
        assert_eq!(
            threat.best_line().map(|l| l.first_move.as_str()),
            Some("d8h4")
        );
        assert_eq!(
            threat
                .best_line()
                .and_then(AnalysisLine::best_eval)
                .and_then(|e| e.score),
            Some(Score::Cp(-250))
        );
        assert_eq!(cache.threat(e4), None);

        // 4. Stale restricted search info is ignored once a newer restricted search starts.
        cache.apply(&SearchAction::Started {
            search: s_rest2,
            node: root,
            kind: SearchKind::Restricted,
        });
        assert_eq!(
            cache.apply(&info_with_kind(
                root,
                s_rest,
                SearchKind::Restricted,
                Color::White,
                "info depth 15 multipv 1 score cp 10 pv c2c4",
            )),
            None
        );
        assert!(cache.restricted(root).expect("fresh").lines.is_empty());

        // 5. Clearing transient slots leaves normal cache intact; clear() clears everything.
        cache.clear_restricted();
        cache.clear_threat();
        assert_eq!(cache.restricted(root), None);
        assert_eq!(cache.threat(root), None);
        assert_eq!(cache.get(root), Some(&normal_snapshot));

        cache.clear();
        assert!(cache.is_empty());
        assert_eq!(cache.get(root), None);
    }

    #[test]
    fn mcts_restricted_restart_starts_fresh_without_touching_normal_tree_cache() {
        let mut cache = AnalysisCache::new();
        cache.set_kind(EngineKind::Mcts);
        let root = GameTree::new().root();
        let ids = mint_search_ids(3);
        let (s_norm, s_rest1, s_rest2) = (ids[0], ids[1], ids[2]);

        cache.apply(&SearchAction::Started {
            search: s_norm,
            node: root,
            kind: SearchKind::Normal,
        });
        cache.apply(&verbose(
            root,
            s_norm,
            "info string e2e4  (322 ) N:     600 (+ 1) (P: 40.0%) (WL: 0.06) (D: 0.552) (M: 184.9) (Q: 0.06) (U: 0.2) (S: 0.01) (V: 0.04) ",
        ));
        let normal_before = cache.get(root).expect("normal").clone();

        cache.apply(&SearchAction::Started {
            search: s_rest1,
            node: root,
            kind: SearchKind::Restricted,
        });
        cache.apply(&verbose_with_kind(
            root,
            s_rest1,
            SearchKind::Restricted,
            Color::White,
            "info string d2d4  (293 ) N:     300 (+ 1) (P: 30.0%) (WL: 0.05) (D: 0.552) (M: 184.9) (Q: 0.05) (U: 0.2) (S: 0.01) (V: 0.04) ",
        ));
        assert_eq!(cache.get(root), Some(&normal_before));
        assert_eq!(cache.restricted(root).expect("rest1").lines.len(), 1);

        // Changing restricted search on the same node resets the restricted slot even for MCTS.
        cache.apply(&SearchAction::Started {
            search: s_rest2,
            node: root,
            kind: SearchKind::Restricted,
        });
        assert!(cache.restricted(root).expect("rest2").lines.is_empty());
        assert_eq!(cache.get(root), Some(&normal_before));
    }

    #[test]
    fn search_focus_transitions_chess960_and_banner_formatting() {
        let start = PositionState::initial();
        let mut focus = SearchFocus::default();
        assert!(!focus.is_active());
        assert_eq!(focus.allowed_moves(&start), None);
        assert_eq!(focus.banner_kind(&start), SearchFocusBannerKind::None);
        assert_eq!(focus.banner_label(&start), "");

        // Illegal moves are rejected without changing state.
        assert_eq!(focus.focus_only(&start, "e2e5"), None);
        assert_eq!(focus.exclude_move(&start, "notamove"), None);
        assert!(!focus.is_active());

        // Focus only on e4, then add d4 to focus.
        assert_eq!(focus.focus_only(&start, "e2e4"), Some(true));
        assert_eq!(focus.focus_only(&start, "e2e4"), Some(false));
        assert!(focus.is_sole_focus(&start, "e2e4"));
        assert_eq!(focus.banner_kind(&start), SearchFocusBannerKind::Focus);
        assert_eq!(focus.banner_label(&start), "Focus: e4");
        assert_eq!(focus.allowed_moves(&start), Some(vec!["e2e4".to_owned()]));

        assert_eq!(focus.add_focus(&start, "d2d4"), Some(true));
        assert_eq!(focus.add_focus(&start, "d2d4"), Some(false));
        assert!(!focus.is_sole_focus(&start, "e2e4"));
        assert_eq!(focus.banner_label(&start), "Focus: e4, d4");
        assert_eq!(
            focus.allowed_moves(&start),
            Some(vec!["d2d4".to_owned(), "e2e4".to_owned()])
        );

        // Excluding one move from a multi-move Focus shrinks Focus; excluding the last focused
        // move switches cleanly into Exclude([move]).
        assert_eq!(focus.exclude_move(&start, "e2e4"), Some(true));
        assert_eq!(focus, SearchFocus::Focus(vec!["d2d4".to_owned()]));
        assert_eq!(focus.exclude_move(&start, "d2d4"), Some(true));
        assert_eq!(focus, SearchFocus::Exclude(vec!["d2d4".to_owned()]));
        assert_eq!(focus.banner_kind(&start), SearchFocusBannerKind::Exclude);
        assert_eq!(focus.banner_label(&start), "Exclude: d4");

        // Excluding > 4 moves formats compactly with `+N`.
        for uci in ["e2e4", "g1f3", "c2c4", "b1c3"] {
            assert_eq!(focus.exclude_move(&start, uci), Some(true));
        }
        assert_eq!(
            focus.banner_label(&start),
            "Exclude (5): d4, e4, Nf3, c4, +1"
        );
        let allowed = focus.allowed_moves(&start).expect("allowed moves");
        assert_eq!(allowed.len(), 15);
        assert!(!allowed.contains(&"e2e4".to_owned()));
        assert!(!allowed.contains(&"d2d4".to_owned()));

        assert!(focus.clear());
        assert!(!focus.clear());
        assert!(!focus.is_active());

        // All legal moves excluded detection on a 2-legal-move endgame position.
        let two_moves = PositionState::from_fen(
            "7k/8/5K2/8/8/8/P7/8 b - - 0 1",
            luft_core::CastlingMode::Standard,
        )
        .expect("two-move fen");
        let mut legal = two_moves.legal_uci_moves();
        legal.sort();
        assert_eq!(legal, vec!["h8g8".to_owned(), "h8h7".to_owned()]);
        assert_eq!(focus.exclude_move(&two_moves, "h8g8"), Some(true));
        assert!(!focus.all_legal_moves_excluded(&two_moves));
        assert_eq!(
            focus.allowed_moves(&two_moves),
            Some(vec!["h8h7".to_owned()])
        );
        assert_eq!(focus.exclude_move(&two_moves, "h8h7"), Some(true));
        assert!(focus.all_legal_moves_excluded(&two_moves));
        assert_eq!(focus.allowed_moves(&two_moves), Some(Vec::new()));
        assert_eq!(
            focus.banner_kind(&two_moves),
            SearchFocusBannerKind::AllExcluded
        );
        assert_eq!(focus.banner_label(&two_moves), "All legal moves excluded");

        // Chess960 castling canonicalizes to king-onto-rook UCI (`e1h1`) and formats SAN `O-O`.
        let c960 = PositionState::from_fen(
            "r3k2r/8/8/8/8/8/8/R3K2R w KQkq - 0 1",
            luft_core::CastlingMode::Chess960,
        )
        .expect("chess960 fen");
        let mut c960_focus = SearchFocus::All;
        assert_eq!(c960_focus.focus_only(&c960, "e1h1"), Some(true));
        assert_eq!(c960_focus.moves(), &["e1h1".to_owned()]);
        assert_eq!(c960_focus.banner_label(&c960), "Focus: O-O");
        assert_eq!(format_uci_san(&c960, "e1h1"), "O-O");
    }

    #[test]
    fn threat_readout_formats_the_opponents_line_from_the_display_pov() {
        // Black to move after 1. e4 e5 2. Qh5 Nc6 3. Bc4: passing allows Qxf7#.
        let tree = GameTree::from_fen(
            "r1bqkbnr/pppp1ppp/2n5/4p2Q/2B1P3/8/PPPP1PPP/RNB1K1NR b KQkq - 3 3",
            CastlingMode::Standard,
        )
        .expect("fen");
        let root = tree.root();
        let position = tree.node(root).expect("root").position().clone();
        assert_eq!(threat_unavailable_reason(&position), None);
        let null = threat_position(&position).expect("threat position");
        assert_eq!(null.turn(), Color::White);

        let mut cache = AnalysisCache::new();
        assert_eq!(
            threat_banner_label(cache.threat(root), &position, Color::White),
            "Threat: searching…"
        );
        let search = mint_search_ids(1)[0];
        cache.apply(&SearchAction::Started {
            search,
            node: root,
            kind: SearchKind::Threat,
        });
        assert_eq!(
            threat_banner_label(cache.threat(root), &position, Color::White),
            "Threat: searching…"
        );
        cache.apply(&info_with_kind(
            root,
            search,
            SearchKind::Threat,
            Color::White,
            "info depth 12 seldepth 4 multipv 1 score mate 1 pv h5f7",
        ));
        assert_eq!(
            threat_banner_label(cache.threat(root), &position, Color::White),
            "Threat: 4. Qxf7# · #1 · depth 12/4"
        );
        // Side-to-move POV (Black) shows the threat as bad for the side to move.
        assert_eq!(
            threat_banner_label(cache.threat(root), &position, Color::Black),
            "Threat: 4. Qxf7# · #-1 · depth 12/4"
        );
        // The normal per-node cache entry is never created by the threat search.
        assert!(cache.get(root).is_none());

        // Longer lines are capped at `THREAT_PV_PLIES`.
        cache.apply(&info_with_kind(
            root,
            search,
            SearchKind::Threat,
            Color::White,
            "info depth 13 multipv 1 score cp 180 pv c4f7 e8e7 h5g5 g8f6",
        ));
        assert_eq!(
            threat_banner_label(cache.threat(root), &position, Color::White),
            "Threat: 4. Bxf7+ Ke7 5. Qg5+ · +1.80 · depth 13/4"
        );

        // In-check positions are unavailable.
        let in_check =
            PositionState::from_fen("4k3/8/8/8/8/8/4r3/4K3 w - - 0 1", CastlingMode::Standard)
                .expect("fen");
        assert!(threat_position(&in_check).is_none());
        assert_eq!(
            threat_banner_label(None, &in_check, Color::White),
            "Threat: unavailable"
        );
        assert!(threat_unavailable_reason(&in_check).is_some());
    }
}

//! Batch whole-game analysis planning, state machine, and non-blocking runner.
//!
//! Splits batch game analysis into three composable layers (all UI-free):
//!
//! - [`BatchPlan`]: validates [`BatchOptions`] (move range, sides, direction, per-move limit)
//!   against a [`GameTree`] and [`EngineKind`], computes the selected [`BatchTargetMove`]s and
//!   deduplicated non-terminal [`BatchStep`]s in the chosen direction (backwards by default for
//!   alpha-beta hash reuse; forwards by default for MCTS subtree reuse).
//! - [`BatchCoordinator`]: pure, zero-I/O state machine that drives a [`SearchMachine`] through a
//!   [`BatchPlan`], tracks best-line [`PositionAnalysis`] (by `multipv 1` for alpha-beta and by
//!   highest visit count `N` for MCTS), reports [`BatchProgress`], recovers from engine restarts,
//!   and handles cancellation cleanly without emitting truncated searches.
//! - [`BatchRunner`]: non-blocking worker-thread driver around [`EngineProcess`], [`SearchMachine`],
//!   and [`BatchCoordinator`] that streams [`BatchEvent`]s over an `mpsc` channel.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use luft_core::{
    CastlingMode, Color, CoreError, EngineKind, Eval, GameTree, NodeId, PositionAnalysis,
};
use thiserror::Error;

use crate::parse::VerboseTarget;
use crate::process::{
    EngineError, EngineEvent, EngineIdentity, EngineProcess, EngineSpec, UciLogEntry,
};
use crate::search::{
    SearchAction, SearchConfig, SearchEnd, SearchId, SearchInfo, SearchKind, SearchLimit,
    SearchMachine, SearchRequest, SearchVerboseStats,
};
use crate::wake::{EngineWaker, EventSender, WakeEvent, WakePriority};

/// Polling cadence inside [`BatchRunner`]'s worker thread while awaiting engine output or cancel.
const RUNNER_POLL_INTERVAL: Duration = Duration::from_millis(15);

/// Errors returned when validating or launching a batch game analysis.
#[derive(Debug, Error)]
pub enum BatchError {
    #[error(transparent)]
    Core(#[from] CoreError),
    #[error(transparent)]
    Engine(#[from] EngineError),
    #[error("invalid move range {start}..={end} (move numbers must be >= 1 with start <= end)")]
    InvalidMoveRange { start: u32, end: u32 },
    #[error("invalid batch search limit: {0}")]
    InvalidLimit(&'static str),
    #[error("depth limit is only supported for alpha-beta engines; use movetime or nodes for MCTS")]
    DepthUnsupportedForMcts,
    #[error("invalid line for batch analysis: {0}")]
    InvalidLine(&'static str),
    #[error("failed to start batch analysis worker thread: {0}")]
    WorkerThread(#[source] std::io::Error),
}

/// Which player's moves to analyse.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BatchSides {
    #[default]
    Both,
    White,
    Black,
}

impl BatchSides {
    /// Returns true if moves played by `color` are included.
    #[must_use]
    pub const fn includes(self, color: Color) -> bool {
        match self {
            Self::Both => true,
            Self::White => matches!(color, Color::White),
            Self::Black => matches!(color, Color::Black),
        }
    }
}

/// Concrete traversal order of positions in a [`BatchPlan`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolvedDirection {
    /// Root towards the end of the game (default for MCTS subtree reuse).
    Forwards,
    /// End of the game towards the root (default for alpha-beta transposition-table reuse).
    Backwards,
}

impl ResolvedDirection {
    /// Recommended direction for `kind`: backwards for alpha-beta, forwards for MCTS.
    #[must_use]
    pub const fn default_for(kind: EngineKind) -> Self {
        match kind {
            EngineKind::AlphaBeta => Self::Backwards,
            EngineKind::Mcts => Self::Forwards,
        }
    }
}

/// Requested traversal direction for batch analysis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BatchDirection {
    /// Backwards for alpha-beta (hash reuse), forwards for MCTS (subtree reuse).
    #[default]
    Auto,
    Forwards,
    Backwards,
}

impl BatchDirection {
    /// Resolve `Auto` into a concrete direction for `kind`.
    #[must_use]
    pub const fn resolve(self, kind: EngineKind) -> ResolvedDirection {
        match self {
            Self::Auto => ResolvedDirection::default_for(kind),
            Self::Forwards => ResolvedDirection::Forwards,
            Self::Backwards => ResolvedDirection::Backwards,
        }
    }
}

/// Per-position search limit for batch analysis (always finite).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatchLimit {
    /// Fixed wall-clock time per position in milliseconds (`go movetime <ms>`).
    MoveTimeMs(u64),
    /// Fixed search depth (`go depth <d>`); supported for alpha-beta engines only.
    Depth(u32),
    /// Fixed node / playout count (`go nodes <n>`).
    Nodes(u64),
}

impl Default for BatchLimit {
    fn default() -> Self {
        Self::MoveTimeMs(1_000)
    }
}

impl BatchLimit {
    /// Returns true if this limit variant is meaningful for `kind`.
    #[must_use]
    pub const fn is_supported_for(self, kind: EngineKind) -> bool {
        !matches!((self, kind), (Self::Depth(_), EngineKind::Mcts))
    }

    /// Validates that the limit is strictly positive (independent of engine kind).
    pub fn validate_nonzero(self) -> Result<(), BatchError> {
        match self {
            Self::MoveTimeMs(0) => Err(BatchError::InvalidLimit("movetime must be greater than 0")),
            Self::Depth(0) => Err(BatchError::InvalidLimit("depth must be greater than 0")),
            Self::Nodes(0) => Err(BatchError::InvalidLimit("nodes must be greater than 0")),
            Self::MoveTimeMs(_) | Self::Depth(_) | Self::Nodes(_) => Ok(()),
        }
    }

    /// Validates that the limit is strictly positive and supported by `kind`.
    pub fn validate_for_kind(self, kind: EngineKind) -> Result<(), BatchError> {
        self.validate_nonzero()?;
        if !self.is_supported_for(kind) {
            return Err(BatchError::DepthUnsupportedForMcts);
        }
        Ok(())
    }

    /// Converts to the underlying [`SearchLimit`] sent to UCI `go`.
    #[must_use]
    pub const fn to_search_limit(self) -> SearchLimit {
        match self {
            Self::MoveTimeMs(ms) => SearchLimit::MoveTimeMs(ms),
            Self::Depth(depth) => SearchLimit::Depth(depth),
            Self::Nodes(nodes) => SearchLimit::Nodes(nodes),
        }
    }
}

/// Inclusive 1-based fullmove range (e.g. moves `10..=30`, or open-ended on either side).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MoveRange {
    /// Inclusive first fullmove number (`None` = start of game).
    pub start_move: Option<u32>,
    /// Inclusive last fullmove number (`None` = end of game).
    pub end_move: Option<u32>,
}

impl MoveRange {
    /// Analyse the entire line from first move to last move.
    #[must_use]
    pub const fn all() -> Self {
        Self {
            start_move: None,
            end_move: None,
        }
    }

    /// Analyse fullmoves `start..=end` (inclusive, 1-based).
    #[must_use]
    pub const fn between(start: u32, end: u32) -> Self {
        Self {
            start_move: Some(start),
            end_move: Some(end),
        }
    }

    /// Analyse from fullmove `start` through the end of the game.
    #[must_use]
    pub const fn from(start: u32) -> Self {
        Self {
            start_move: Some(start),
            end_move: None,
        }
    }

    /// Analyse from the start of the game through fullmove `end` (inclusive).
    #[must_use]
    pub const fn through(end: u32) -> Self {
        Self {
            start_move: None,
            end_move: Some(end),
        }
    }

    /// Validates that explicit bounds are `>= 1` and `start <= end`.
    pub fn validate(self) -> Result<(), BatchError> {
        if let Some(0) = self.start_move {
            return Err(BatchError::InvalidMoveRange {
                start: 0,
                end: self.end_move.unwrap_or(0),
            });
        }
        if let Some(0) = self.end_move {
            return Err(BatchError::InvalidMoveRange {
                start: self.start_move.unwrap_or(1),
                end: 0,
            });
        }
        if let (Some(start), Some(end)) = (self.start_move, self.end_move)
            && start > end
        {
            return Err(BatchError::InvalidMoveRange { start, end });
        }
        Ok(())
    }

    /// Returns true if `move_number` falls within this range.
    #[must_use]
    pub const fn contains(self, move_number: u32) -> bool {
        if let Some(start) = self.start_move
            && move_number < start
        {
            return false;
        }
        if let Some(end) = self.end_move
            && move_number > end
        {
            return false;
        }
        true
    }
}

/// Configuration for a batch game-analysis run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BatchOptions {
    pub range: MoveRange,
    pub sides: BatchSides,
    pub direction: BatchDirection,
    pub limit: BatchLimit,
    /// Send `ucinewgame` before starting the first position search.
    pub send_new_game: bool,
}

impl BatchOptions {
    /// Validates range and non-zero limit without requiring an [`EngineKind`].
    pub fn validate_basic(&self) -> Result<(), BatchError> {
        self.range.validate()?;
        self.limit.validate_nonzero()?;
        Ok(())
    }

    /// Validates range, limit, and engine-kind compatibility (rejects `Depth` for MCTS).
    pub fn validate_for_kind(&self, kind: EngineKind) -> Result<(), BatchError> {
        self.range.validate()?;
        self.limit.validate_for_kind(kind)?;
        Ok(())
    }
}

/// One played move selected by the batch options (range + sides).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BatchTargetMove {
    /// Position before the move.
    pub parent: NodeId,
    /// Position after the move (the move node itself).
    pub node: NodeId,
    /// 1-based fullmove number of the move (from `parent.position().fullmoves()`).
    pub move_number: u32,
    /// Side that played the move (`parent.position().turn()`).
    pub mover: Color,
    /// True if `node` is game over (checkmate, stalemate, insufficient material) and skipped by
    /// the engine; [`luft_core::eval_for_terminal_position`] supplies its eval instead.
    pub child_is_terminal: bool,
}

/// One position scheduled for engine search.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchStep {
    pub node: NodeId,
    pub request: SearchRequest,
}

/// Resolved, engine-kind-validated plan of positions to search and moves to annotate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchPlan {
    pub kind: EngineKind,
    pub direction: ResolvedDirection,
    pub limit: BatchLimit,
    /// Selected moves in chronological order along the analysed line.
    pub target_moves: Vec<BatchTargetMove>,
    /// Deduplicated, non-terminal engine search requests ordered according to `direction`.
    pub steps: Vec<BatchStep>,
    /// Needed positions omitted from `steps` because they are already game over.
    pub skipped_terminal_nodes: Vec<NodeId>,
}

impl BatchPlan {
    /// Builds a batch plan for the main line of `tree`.
    pub fn for_main_line(
        tree: &GameTree,
        options: &BatchOptions,
        kind: EngineKind,
    ) -> Result<Self, BatchError> {
        let line = tree.main_line();
        Self::for_line(tree, &line, options, kind)
    }

    /// Builds a batch plan for an explicit parent-to-child chain of `NodeId`s in `tree`.
    pub fn for_line(
        tree: &GameTree,
        line: &[NodeId],
        options: &BatchOptions,
        kind: EngineKind,
    ) -> Result<Self, BatchError> {
        options.validate_for_kind(kind)?;
        let snapshot = LineSnapshot::capture(tree, line)?;
        snapshot.build_plan(options, kind)
    }

    /// Total number of positions scheduled to be searched by the engine.
    #[must_use]
    pub fn total_steps(&self) -> usize {
        self.steps.len()
    }

    /// Returns true if no engine searches are required.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }

    /// Chronological list of selected move `NodeId`s (for [`luft_core::annotate_nodes`]).
    #[must_use]
    pub fn target_move_ids(&self) -> Vec<NodeId> {
        self.target_moves.iter().map(|m| m.node).collect()
    }
}

/// Lightweight, `Send`-safe snapshot of one contiguous line in a [`GameTree`].
///
/// Allows deferring [`BatchDirection::Auto`] and [`BatchLimit`] engine-kind resolution until
/// [`EngineEvent::Ready`] arrives without cloning the whole `GameTree`.
#[derive(Debug, Clone)]
struct LineSnapshot {
    castling_mode: CastlingMode,
    nodes: Vec<LineNodeSnapshot>,
}

#[derive(Debug, Clone)]
struct LineNodeSnapshot {
    node: NodeId,
    uci_position: String,
    turn: Color,
    fullmoves: u32,
    is_game_over: bool,
}

impl LineSnapshot {
    fn capture(tree: &GameTree, line: &[NodeId]) -> Result<Self, BatchError> {
        if line.is_empty() {
            return Err(BatchError::InvalidLine(
                "line must contain at least one node",
            ));
        }
        let mut nodes = Vec::with_capacity(line.len());
        let mut prev_id: Option<NodeId> = None;
        for &node_id in line {
            let node = tree
                .node(node_id)
                .ok_or(CoreError::InvalidNodeId(node_id))?;
            if let Some(expected_parent) = prev_id
                && node.parent() != Some(expected_parent)
            {
                return Err(BatchError::InvalidLine(
                    "nodes must form a contiguous parent-to-child chain",
                ));
            }
            let pos = node.position();
            nodes.push(LineNodeSnapshot {
                node: node_id,
                uci_position: tree.uci_position_command(node_id)?,
                turn: pos.turn(),
                fullmoves: pos.fullmoves(),
                is_game_over: pos.is_game_over(),
            });
            prev_id = Some(node_id);
        }
        Ok(Self {
            castling_mode: tree.castling_mode(),
            nodes,
        })
    }

    fn build_plan(
        &self,
        options: &BatchOptions,
        kind: EngineKind,
    ) -> Result<BatchPlan, BatchError> {
        options.validate_for_kind(kind)?;
        let direction = options.direction.resolve(kind);
        let search_limit = options.limit.to_search_limit();

        let mut target_moves = Vec::new();
        let mut needed: HashSet<NodeId> = HashSet::new();

        for pair in self.nodes.windows(2) {
            let parent = &pair[0];
            let child = &pair[1];
            let move_number = parent.fullmoves;
            let mover = parent.turn;
            if options.range.contains(move_number) && options.sides.includes(mover) {
                target_moves.push(BatchTargetMove {
                    parent: parent.node,
                    node: child.node,
                    move_number,
                    mover,
                    child_is_terminal: child.is_game_over,
                });
                needed.insert(parent.node);
                needed.insert(child.node);
            }
        }

        let mut steps = Vec::new();
        let mut skipped_terminal_nodes = Vec::new();
        for entry in &self.nodes {
            if !needed.contains(&entry.node) {
                continue;
            }
            if entry.is_game_over {
                skipped_terminal_nodes.push(entry.node);
            } else {
                steps.push(BatchStep {
                    node: entry.node,
                    request: SearchRequest {
                        node: entry.node,
                        position: entry.uci_position.clone(),
                        side_to_move: entry.turn,
                        castling_mode: self.castling_mode,
                        limit: search_limit,
                        searchmoves: Vec::new(),
                        min_multipv: None,
                        kind: SearchKind::Normal,
                    },
                });
            }
        }

        if direction == ResolvedDirection::Backwards {
            steps.reverse();
        }

        Ok(BatchPlan {
            kind,
            direction,
            limit: options.limit,
            target_moves,
            steps,
            skipped_terminal_nodes,
        })
    }
}

/// Progress snapshot of a running or finished batch analysis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BatchProgress {
    /// Number of positions whose searches have completed.
    pub completed: usize,
    /// Total number of positions scheduled in the plan.
    pub total: usize,
    /// Position currently being searched, if any.
    pub current_node: Option<NodeId>,
    /// 0-based index of the current position in [`BatchPlan::steps`], if running.
    pub current_index: Option<usize>,
}

impl BatchProgress {
    /// Fraction of scheduled positions completed, in `[0.0, 1.0]`.
    #[must_use]
    pub fn fraction(self) -> f64 {
        if self.total == 0 {
            1.0
        } else {
            (self.completed as f64 / self.total as f64).clamp(0.0, 1.0)
        }
    }
}

/// Finalised best-line analysis of one completed batch position.
#[derive(Debug, Clone, PartialEq)]
pub struct BatchPositionResult {
    pub node: NodeId,
    pub search: SearchId,
    /// Best-line White-POV evaluation and UCI PV ready for [`luft_core::annotate_move`].
    pub analysis: Option<PositionAnalysis>,
    /// `bestmove` reported by the engine, if any.
    pub best_move: Option<String>,
    pub depth: Option<u32>,
    pub nodes: Option<u64>,
}

/// Terminal outcome of a batch game-analysis run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BatchOutcome {
    /// Every scheduled position completed normally.
    Completed { completed: usize, total: usize },
    /// Stopped by caller cancellation; previously completed positions remain valid.
    Cancelled { completed: usize, total: usize },
    /// Aborted due to invalid engine-kind options, engine error, or unrecoverable crash.
    Failed {
        error: String,
        completed: usize,
        total: usize,
    },
}

/// Lifecycle state of a [`BatchCoordinator`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatchState {
    /// Waiting for [`BatchCoordinator::start`] or engine [`EngineEvent::Ready`].
    WaitingForEngine,
    /// Actively iterating through [`BatchPlan::steps`].
    Running,
    /// Cancellation requested; `stop` was sent and we are waiting for `bestmove`.
    Cancelling,
    /// Batch ended (`Completed`, `Cancelled`, or `Failed`).
    Finished,
}

/// High-level events produced by [`BatchCoordinator`] and [`BatchRunner`].
#[derive(Debug, Clone, PartialEq)]
pub enum BatchEvent {
    /// Engine identity resolved and batch plan constructed (emitted once before step 0).
    Started {
        plan: BatchPlan,
        progress: BatchProgress,
    },
    /// Forwarded non-`Send` [`SearchAction`] (`Started`, `Info`, `VerboseStats`, `Ended`,
    /// `EngineError`) emitted by [`BatchRunner`] so callers can populate their per-node cache.
    Search(SearchAction),
    /// Raw UCI traffic line emitted by [`BatchRunner`] while engine I/O logging is enabled.
    IoLog(UciLogEntry),
    /// Progress changed (step started or finished).
    Progress(BatchProgress),
    /// One position finished searching cleanly.
    PositionCompleted(BatchPositionResult),
    /// Batch analysis ended (terminal event).
    Finished(BatchOutcome),
}

impl WakeEvent for BatchEvent {
    fn wake_priority(&self) -> WakePriority {
        match self {
            Self::Finished(_) => WakePriority::Urgent,
            // [`BatchRunner`] starts the next search itself; the owner only displays these.
            Self::Started { .. }
            | Self::Search(_)
            | Self::IoLog(_)
            | Self::Progress(_)
            | Self::PositionCompleted(_) => WakePriority::Routine,
        }
    }
}

/// Result of one [`BatchCoordinator`] transition.
#[derive(Debug, Default)]
pub struct BatchStepOutput {
    /// Follow-up [`SearchAction`]s produced by driving [`SearchMachine`] (`Send`, `Started`, ...).
    pub search_actions: Vec<SearchAction>,
    /// Batch lifecycle, progress, and position-completion events.
    pub events: Vec<BatchEvent>,
}

/// Accumulates `info` and `VerboseMoveStats` for the currently active batch search so we can
/// extract a canonical White-POV [`PositionAnalysis`] when `bestmove` arrives.
#[derive(Debug, Default)]
struct BestLineTracker {
    kind: Option<EngineKind>,
    /// Alpha-beta lines keyed by `multipv` (1-based).
    ab_slots: BTreeMap<u32, AbSlot>,
    /// MCTS candidate lines keyed by first UCI move.
    mcts_lines: HashMap<String, MctsCandidate>,
    /// Fallback headline eval if an engine emits `score` without a `pv`.
    fallback_eval: Option<Eval>,
    depth: Option<u32>,
    nodes: Option<u64>,
    root_visits: Option<u64>,
}

#[derive(Debug, Default, Clone)]
struct AbSlot {
    eval: Option<Eval>,
    pv: Vec<String>,
}

#[derive(Debug, Default, Clone)]
struct MctsCandidate {
    first_move: String,
    multipv: Option<u32>,
    pv: Vec<String>,
    info_eval: Option<Eval>,
    visits: Option<u64>,
    stats_eval: Option<Eval>,
}

impl MctsCandidate {
    fn merged_eval(&self) -> Option<Eval> {
        merge_eval(self.info_eval, self.stats_eval)
    }
}

fn merge_eval(info: Option<Eval>, stats: Option<Eval>) -> Option<Eval> {
    match (info, stats) {
        (Some(mut i), Some(s)) => {
            if i.wdl.is_none() {
                i.wdl = s.wdl;
            }
            if i.q.is_none() {
                i.q = s.q;
            }
            Some(i)
        }
        (Some(i), None) => Some(i),
        (None, Some(s)) => Some(s),
        (None, None) => None,
    }
}

impl BestLineTracker {
    fn reset(&mut self, kind: EngineKind) {
        self.kind = Some(kind);
        self.ab_slots.clear();
        self.mcts_lines.clear();
        self.fallback_eval = None;
        self.depth = None;
        self.nodes = None;
        self.root_visits = None;
    }

    fn record_info(&mut self, info: &SearchInfo) {
        let Some(kind) = self.kind else {
            return;
        };
        let raw = &info.info;
        let multipv = raw.multipv.unwrap_or(1);
        let is_headline = kind == EngineKind::Mcts || multipv == 1;
        if is_headline {
            self.depth = raw.depth.or(self.depth);
        }
        self.nodes = raw.nodes.or(self.nodes);
        if multipv == 1 && info.eval.is_some() {
            self.fallback_eval = info.eval;
        }

        match kind {
            EngineKind::AlphaBeta => {
                if info.eval.is_none() && raw.pv.is_empty() {
                    return;
                }
                let slot = self.ab_slots.entry(multipv).or_default();
                if info.eval.is_some() {
                    slot.eval = info.eval;
                }
                if !raw.pv.is_empty() {
                    slot.pv.clone_from(&raw.pv);
                }
            }
            EngineKind::Mcts => {
                let Some(first) = raw.pv.first() else {
                    return;
                };
                let entry = self
                    .mcts_lines
                    .entry(first.clone())
                    .or_insert_with(|| MctsCandidate {
                        first_move: first.clone(),
                        ..MctsCandidate::default()
                    });
                entry.multipv = raw.multipv.or(entry.multipv).or(Some(1));
                entry.pv.clone_from(&raw.pv);
                if info.eval.is_some() {
                    entry.info_eval = info.eval;
                }
            }
        }
    }

    fn record_verbose(&mut self, verbose: &SearchVerboseStats) {
        let Some(EngineKind::Mcts) = self.kind else {
            return;
        };
        match &verbose.stats.target {
            VerboseTarget::Node => {
                self.root_visits = Some(verbose.stats.n);
            }
            VerboseTarget::Move(mv) => {
                let entry = self
                    .mcts_lines
                    .entry(mv.clone())
                    .or_insert_with(|| MctsCandidate {
                        first_move: mv.clone(),
                        ..MctsCandidate::default()
                    });
                entry.visits = Some(verbose.stats.n);
                if verbose.eval.is_some() {
                    entry.stats_eval = verbose.eval;
                }
            }
        }
    }

    fn finalize(
        &self,
        node: NodeId,
        search: SearchId,
        best_move: Option<String>,
    ) -> BatchPositionResult {
        let analysis = match self.kind {
            Some(EngineKind::AlphaBeta) => self.finalize_alpha_beta(best_move.as_deref()),
            Some(EngineKind::Mcts) => self.finalize_mcts(best_move.as_deref()),
            None => None,
        };
        let nodes = self.root_visits.or(self.nodes);
        BatchPositionResult {
            node,
            search,
            analysis,
            best_move,
            depth: self.depth,
            nodes,
        }
    }

    fn finalize_alpha_beta(&self, best_move: Option<&str>) -> Option<PositionAnalysis> {
        if let Some((_, slot)) = self.ab_slots.iter().find(|(_, slot)| slot.eval.is_some())
            && let Some(eval) = slot.eval
        {
            let best_pv = if !slot.pv.is_empty() {
                slot.pv.clone()
            } else {
                best_move.map(str::to_owned).into_iter().collect()
            };
            return Some(PositionAnalysis { eval, best_pv });
        }
        self.fallback_eval.map(|eval| PositionAnalysis {
            eval,
            best_pv: best_move.map(str::to_owned).into_iter().collect(),
        })
    }

    fn finalize_mcts(&self, best_move: Option<&str>) -> Option<PositionAnalysis> {
        let best = self
            .mcts_lines
            .values()
            .filter(|c| c.merged_eval().is_some())
            .max_by(|a, b| {
                a.visits.cmp(&b.visits).then_with(|| {
                    b.multipv
                        .unwrap_or(u32::MAX)
                        .cmp(&a.multipv.unwrap_or(u32::MAX))
                })
            });
        if let Some(candidate) = best
            && let Some(eval) = candidate.merged_eval()
        {
            let best_pv = if !candidate.pv.is_empty() {
                candidate.pv.clone()
            } else {
                vec![candidate.first_move.clone()]
            };
            return Some(PositionAnalysis { eval, best_pv });
        }
        self.fallback_eval.map(|eval| PositionAnalysis {
            eval,
            best_pv: best_move.map(str::to_owned).into_iter().collect(),
        })
    }
}

/// Pure, zero-I/O state machine driving a [`SearchMachine`] through a batch game-analysis plan.
#[derive(Debug)]
pub struct BatchCoordinator {
    snapshot: LineSnapshot,
    options: BatchOptions,
    plan: Option<BatchPlan>,
    state: BatchState,
    current_index: usize,
    completed: usize,
    active_search: Option<SearchId>,
    tracker: BestLineTracker,
    outcome: Option<BatchOutcome>,
}

impl BatchCoordinator {
    /// Creates a coordinator for the main line of `tree`.
    pub fn for_main_line(tree: &GameTree, options: BatchOptions) -> Result<Self, BatchError> {
        let line = tree.main_line();
        Self::for_line(tree, &line, options)
    }

    /// Creates a coordinator for an explicit contiguous line of `NodeId`s in `tree`.
    pub fn for_line(
        tree: &GameTree,
        line: &[NodeId],
        options: BatchOptions,
    ) -> Result<Self, BatchError> {
        options.validate_basic()?;
        let snapshot = LineSnapshot::capture(tree, line)?;
        Ok(Self {
            snapshot,
            options,
            plan: None,
            state: BatchState::WaitingForEngine,
            current_index: 0,
            completed: 0,
            active_search: None,
            tracker: BestLineTracker::default(),
            outcome: None,
        })
    }

    #[must_use]
    pub const fn state(&self) -> BatchState {
        self.state
    }

    #[must_use]
    pub const fn is_finished(&self) -> bool {
        matches!(self.state, BatchState::Finished)
    }

    #[must_use]
    pub fn plan(&self) -> Option<&BatchPlan> {
        self.plan.as_ref()
    }

    #[must_use]
    pub fn outcome(&self) -> Option<&BatchOutcome> {
        self.outcome.as_ref()
    }

    #[must_use]
    pub fn progress(&self) -> BatchProgress {
        let total = self.plan.as_ref().map_or(0, BatchPlan::total_steps);
        let (current_index, current_node) = if self.state == BatchState::Running {
            self.plan
                .as_ref()
                .and_then(|plan| plan.steps.get(self.current_index))
                .map_or((None, None), |step| {
                    (Some(self.current_index), Some(step.node))
                })
        } else {
            (None, None)
        };
        BatchProgress {
            completed: self.completed,
            total,
            current_node,
            current_index,
        }
    }

    /// Begins the batch on `machine`.
    ///
    /// If `machine` is already ready, resolves the [`BatchPlan`] immediately and starts step 0
    /// (stopping any active interactive search first). Otherwise stays in
    /// [`BatchState::WaitingForEngine`] until [`EngineEvent::Ready`] arrives in
    /// [`Self::on_engine_event`].
    pub fn start(&mut self, machine: &mut SearchMachine) -> BatchStepOutput {
        let mut out = BatchStepOutput::default();
        if self.state != BatchState::WaitingForEngine {
            return out;
        }
        if let Some(identity) = machine.identity().cloned() {
            self.initialize_with_identity(machine, &identity, &mut out);
        }
        out
    }

    /// Processes one [`EngineEvent`] and the [`SearchAction`]s that `machine.handle_event(event)`
    /// just produced for it.
    pub fn on_engine_event(
        &mut self,
        machine: &mut SearchMachine,
        event: &EngineEvent,
        actions: &[SearchAction],
    ) -> BatchStepOutput {
        let mut out = BatchStepOutput::default();
        if self.is_finished() {
            return out;
        }

        if let EngineEvent::Ready { identity, .. } = event
            && self.state == BatchState::WaitingForEngine
        {
            self.initialize_with_identity(machine, identity, &mut out);
            return out;
        }

        for action in actions {
            self.handle_search_action(machine, action, &mut out);
            if self.is_finished() {
                return out;
            }
        }

        match event {
            EngineEvent::Crashed {
                exit_code,
                restarting: false,
            } => {
                let code = exit_code.map_or_else(|| "signal".to_owned(), |c| c.to_string());
                self.finish_failed(
                    machine,
                    format!("engine crashed during batch analysis (exit {code})"),
                    &mut out,
                );
            }
            EngineEvent::Error(err) => {
                self.finish_failed(machine, format!("engine error: {err}"), &mut out);
            }
            EngineEvent::Exited(_) => {
                if self.state == BatchState::Cancelling {
                    self.finish_cancelled(&mut out);
                } else {
                    self.finish_failed(
                        machine,
                        "engine exited before batch analysis completed".to_owned(),
                        &mut out,
                    );
                }
            }
            EngineEvent::Ready { .. }
            | EngineEvent::Line(_)
            | EngineEvent::Stderr(_)
            | EngineEvent::IoLog(_)
            | EngineEvent::Crashed {
                restarting: true, ..
            } => {}
        }

        // If cancelling was waiting on an in-flight search (including an earlier interactive
        // search or a crashed search) and the engine is now idle, finalize cancellation now.
        if self.state == BatchState::Cancelling && machine.running().is_none() {
            self.finish_cancelled(&mut out);
        }

        out
    }

    /// Requests cancellation of the batch analysis.
    ///
    /// If a search is currently running, sends `stop` via `machine.halt()` and enters
    /// [`BatchState::Cancelling`] until `bestmove` completes. Otherwise finishes immediately with
    /// [`BatchOutcome::Cancelled`].
    pub fn cancel(&mut self, machine: &mut SearchMachine) -> BatchStepOutput {
        let mut out = BatchStepOutput::default();
        if self.is_finished() || self.state == BatchState::Cancelling {
            return out;
        }
        out.search_actions.extend(machine.halt());
        if machine.running().is_some() {
            self.state = BatchState::Cancelling;
        } else {
            self.finish_cancelled(&mut out);
        }
        out
    }

    /// Marks the batch as failed due to an external transport or worker failure.
    pub fn fail(
        &mut self,
        machine: &mut SearchMachine,
        error: impl Into<String>,
    ) -> BatchStepOutput {
        let mut out = BatchStepOutput::default();
        if !self.is_finished() {
            self.finish_failed(machine, error.into(), &mut out);
        }
        out
    }

    fn initialize_with_identity(
        &mut self,
        machine: &mut SearchMachine,
        identity: &EngineIdentity,
        out: &mut BatchStepOutput,
    ) {
        let plan = match self.snapshot.build_plan(&self.options, identity.kind) {
            Ok(plan) => plan,
            Err(err) => {
                self.finish_failed(machine, err.to_string(), out);
                return;
            }
        };

        let total = plan.total_steps();
        self.plan = Some(plan.clone());
        self.current_index = 0;
        self.completed = 0;

        if total == 0 {
            out.search_actions.extend(machine.halt());
            let progress = BatchProgress {
                completed: 0,
                total: 0,
                current_node: None,
                current_index: None,
            };
            out.events.push(BatchEvent::Started { plan, progress });
            self.finish_completed(out);
            return;
        }

        self.state = BatchState::Running;
        let progress = self.progress();
        out.events.push(BatchEvent::Started { plan, progress });

        if self.options.send_new_game {
            out.search_actions.extend(machine.new_game());
        }
        self.dispatch_current_step(machine, out);
    }

    fn dispatch_current_step(&mut self, machine: &mut SearchMachine, out: &mut BatchStepOutput) {
        let Some(plan) = &self.plan else {
            return;
        };
        let Some(step) = plan.steps.get(self.current_index) else {
            return;
        };
        let kind = plan.kind;
        let request = step.request.clone();

        // Ensure a fresh `SearchId` even if the engine happened to already be running the exact
        // same request (e.g. an interactive search on the first batch position with matching limit).
        if machine.desired().map(|(_, r)| r) == Some(&request) {
            out.search_actions.extend(machine.halt());
        }
        out.search_actions
            .extend(machine.set_desired(Some(request)));
        self.active_search = machine.desired().map(|(id, _)| id);
        self.tracker.reset(kind);
    }

    fn handle_search_action(
        &mut self,
        machine: &mut SearchMachine,
        action: &SearchAction,
        out: &mut BatchStepOutput,
    ) {
        match action {
            SearchAction::Started { search, node, .. } => {
                if self.state != BatchState::Running {
                    return;
                }
                let Some(plan) = &self.plan else {
                    return;
                };
                let Some(step) = plan.steps.get(self.current_index) else {
                    return;
                };
                // Adopt a freshly minted `SearchId` after a crash-and-restart retry, or confirm
                // the expected `active_search` starting.
                if self.active_search == Some(*search)
                    || (self.active_search.is_none() && step.node == *node)
                {
                    self.active_search = Some(*search);
                    self.tracker.reset(plan.kind);
                }
            }
            SearchAction::Info(info) => {
                if self.state == BatchState::Running && self.active_search == Some(info.search) {
                    self.tracker.record_info(info);
                }
            }
            SearchAction::VerboseStats(stats) => {
                if self.state == BatchState::Running && self.active_search == Some(stats.search) {
                    self.tracker.record_verbose(stats);
                }
            }
            SearchAction::Ended {
                search, node, end, ..
            } => {
                if self.state == BatchState::Cancelling {
                    if machine.running().is_none() {
                        self.finish_cancelled(out);
                    }
                    return;
                }
                if self.state != BatchState::Running || self.active_search != Some(*search) {
                    return;
                }
                match end {
                    SearchEnd::Completed { best, .. } => {
                        let result = self.tracker.finalize(*node, *search, best.clone());
                        self.completed += 1;
                        self.active_search = None;
                        out.events.push(BatchEvent::PositionCompleted(result));

                        let total = self.plan.as_ref().map_or(0, BatchPlan::total_steps);
                        if self.current_index + 1 < total {
                            self.current_index += 1;
                            out.events.push(BatchEvent::Progress(self.progress()));
                            self.dispatch_current_step(machine, out);
                        } else {
                            self.finish_completed(out);
                        }
                    }
                    SearchEnd::Lost => {
                        // Engine crashed; `SearchMachine` retains `desired` and will retry with a
                        // new `SearchId` if the process auto-restarts. Discard partial data.
                        self.active_search = None;
                        if let Some(plan) = &self.plan {
                            self.tracker.reset(plan.kind);
                        }
                    }
                    SearchEnd::Stopped => {
                        // Unexpected external stop while not cancelling: drop partial data.
                        self.active_search = None;
                    }
                }
            }
            SearchAction::Send(_) | SearchAction::EngineError(_) => {}
        }
    }

    fn finish_completed(&mut self, out: &mut BatchStepOutput) {
        let total = self.plan.as_ref().map_or(0, BatchPlan::total_steps);
        let outcome = BatchOutcome::Completed {
            completed: self.completed,
            total,
        };
        self.state = BatchState::Finished;
        self.active_search = None;
        self.outcome = Some(outcome.clone());
        out.events.push(BatchEvent::Progress(BatchProgress {
            completed: self.completed,
            total,
            current_node: None,
            current_index: None,
        }));
        out.events.push(BatchEvent::Finished(outcome));
    }

    fn finish_cancelled(&mut self, out: &mut BatchStepOutput) {
        let total = self.plan.as_ref().map_or(0, BatchPlan::total_steps);
        let outcome = BatchOutcome::Cancelled {
            completed: self.completed,
            total,
        };
        self.state = BatchState::Finished;
        self.active_search = None;
        self.outcome = Some(outcome.clone());
        out.events.push(BatchEvent::Progress(BatchProgress {
            completed: self.completed,
            total,
            current_node: None,
            current_index: None,
        }));
        out.events.push(BatchEvent::Finished(outcome));
    }

    fn finish_failed(
        &mut self,
        machine: &mut SearchMachine,
        error: String,
        out: &mut BatchStepOutput,
    ) {
        out.search_actions.extend(machine.halt());
        let total = self.plan.as_ref().map_or(0, BatchPlan::total_steps);
        let outcome = BatchOutcome::Failed {
            error,
            completed: self.completed,
            total,
        };
        self.state = BatchState::Finished;
        self.active_search = None;
        self.outcome = Some(outcome.clone());
        out.events.push(BatchEvent::Finished(outcome));
    }
}

enum RunnerControl {
    SetIoLogging(bool),
    Cancel,
    Shutdown,
}

/// Non-blocking worker-thread runner that spawns a dedicated [`EngineProcess`] and streams
/// [`BatchEvent`]s until completion, cancellation, or error.
///
/// Dropping a `BatchRunner` cancels any active search and shuts the engine down cleanly.
pub struct BatchRunner {
    control_tx: Sender<RunnerControl>,
    worker: Option<JoinHandle<()>>,
}

impl BatchRunner {
    /// Launches a batch analysis over the main line of `tree` on a background thread, poking
    /// `waker` (if any) whenever events are waiting on the receiver.
    pub fn spawn(
        spec: EngineSpec,
        search_config: SearchConfig,
        tree: &GameTree,
        options: BatchOptions,
        waker: Option<EngineWaker>,
    ) -> Result<(Self, Receiver<BatchEvent>), BatchError> {
        let line = tree.main_line();
        Self::spawn_for_line(spec, search_config, tree, &line, options, waker)
    }

    /// Launches a batch analysis over an explicit contiguous line in `tree` on a background thread.
    pub fn spawn_for_line(
        spec: EngineSpec,
        search_config: SearchConfig,
        tree: &GameTree,
        line: &[NodeId],
        options: BatchOptions,
        waker: Option<EngineWaker>,
    ) -> Result<(Self, Receiver<BatchEvent>), BatchError> {
        if let Some(kind) = spec.kind_override {
            options.validate_for_kind(kind)?;
        }
        let coordinator = BatchCoordinator::for_line(tree, line, options)?;
        let (control_tx, control_rx) = mpsc::channel();
        let (event_tx, event_rx) = mpsc::channel();
        let event_tx = EventSender::new(event_tx, waker);
        let quit_timeout = spec.quit_timeout;

        let worker = thread::Builder::new()
            .name("luft-batch".into())
            .spawn(move || {
                run_batch_worker(
                    spec,
                    search_config,
                    coordinator,
                    control_rx,
                    event_tx,
                    quit_timeout,
                );
            })
            .map_err(BatchError::WorkerThread)?;

        Ok((
            Self {
                control_tx,
                worker: Some(worker),
            },
            event_rx,
        ))
    }

    /// Enables or disables raw [`BatchEvent::IoLog`] capture on the dedicated engine process.
    pub fn set_io_logging(&self, enabled: bool) {
        let _ = self.control_tx.send(RunnerControl::SetIoLogging(enabled));
    }

    /// Requests graceful cancellation (non-blocking). The worker sends `stop`, waits for
    /// `bestmove`, emits [`BatchEvent::Finished`] with [`BatchOutcome::Cancelled`], and shuts
    /// the engine process down.
    pub fn cancel(&self) {
        let _ = self.control_tx.send(RunnerControl::Cancel);
    }

    /// Cancels if still running, shuts down the engine process, and joins the worker thread.
    pub fn shutdown(mut self) {
        self.shutdown_inner();
    }

    fn shutdown_inner(&mut self) {
        let _ = self.control_tx.send(RunnerControl::Shutdown);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Drop for BatchRunner {
    fn drop(&mut self) {
        if self.worker.is_some() {
            self.shutdown_inner();
        }
    }
}

fn run_batch_worker(
    spec: EngineSpec,
    search_config: SearchConfig,
    mut coordinator: BatchCoordinator,
    control_rx: Receiver<RunnerControl>,
    event_tx: EventSender<BatchEvent>,
    quit_timeout: Duration,
) {
    let mut machine = SearchMachine::new(search_config);
    let (process, engine_rx) = match EngineProcess::spawn(spec) {
        Ok(pair) => pair,
        Err(err) => {
            let out = coordinator.fail(&mut machine, err.to_string());
            emit_batch_events(&event_tx, out.events);
            return;
        }
    };

    let mut cancel_deadline: Option<Instant> = None;

    while !coordinator.is_finished() {
        // 1. Drain any pending control commands first so cancellation responds promptly.
        if handle_control(
            &control_rx,
            &process,
            &mut machine,
            &mut coordinator,
            &event_tx,
            quit_timeout,
            &mut cancel_deadline,
        ) {
            break;
        }
        if coordinator.is_finished() {
            break;
        }

        // 2. If we sent `stop` and the engine has not replied with `bestmove` within
        //    `quit_timeout`, finalize cancellation and let `process.shutdown()` kill it.
        if let Some(deadline) = cancel_deadline
            && Instant::now() >= deadline
        {
            log::warn!("batch cancel timed out waiting for bestmove; forcing shutdown");
            let total = coordinator.plan().map_or(0, BatchPlan::total_steps);
            let completed = coordinator.progress().completed;
            event_tx.send(BatchEvent::Finished(BatchOutcome::Cancelled {
                completed,
                total,
            }));
            break;
        }

        // 3. Wait briefly for the next engine event.
        match engine_rx.recv_timeout(RUNNER_POLL_INTERVAL) {
            Ok(EngineEvent::IoLog(entry)) => {
                event_tx.send(BatchEvent::IoLog(entry));
            }
            Ok(event) => {
                let actions = machine.handle_event(&event);
                if let Err(err) = dispatch_search_actions(&process, &event_tx, &actions) {
                    let out = coordinator.fail(&mut machine, err.to_string());
                    emit_batch_events(&event_tx, out.events);
                    break;
                }
                let out = coordinator.on_engine_event(&mut machine, &event, &actions);
                let send_err =
                    dispatch_search_actions(&process, &event_tx, &out.search_actions).err();
                emit_batch_events(&event_tx, out.events);
                if let Some(err) = send_err
                    && !coordinator.is_finished()
                {
                    let fail_out = coordinator.fail(&mut machine, err.to_string());
                    emit_batch_events(&event_tx, fail_out.events);
                    break;
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                if coordinator.state() == BatchState::Cancelling {
                    let total = coordinator.plan().map_or(0, BatchPlan::total_steps);
                    let completed = coordinator.progress().completed;
                    event_tx.send(BatchEvent::Finished(BatchOutcome::Cancelled {
                        completed,
                        total,
                    }));
                } else {
                    let out = coordinator.fail(
                        &mut machine,
                        "engine worker stopped unexpectedly".to_owned(),
                    );
                    emit_batch_events(&event_tx, out.events);
                }
                break;
            }
        }
    }

    let _ = process.shutdown();
}

/// Returns `true` if the worker should exit immediately (`Shutdown` requested).
fn handle_control(
    control_rx: &Receiver<RunnerControl>,
    process: &EngineProcess,
    machine: &mut SearchMachine,
    coordinator: &mut BatchCoordinator,
    event_tx: &EventSender<BatchEvent>,
    quit_timeout: Duration,
    cancel_deadline: &mut Option<Instant>,
) -> bool {
    loop {
        match control_rx.try_recv() {
            Ok(RunnerControl::SetIoLogging(enabled)) => {
                process.set_io_logging(enabled);
            }
            Ok(RunnerControl::Cancel) => {
                let out = coordinator.cancel(machine);
                let _ = dispatch_search_actions(process, event_tx, &out.search_actions);
                emit_batch_events(event_tx, out.events);
                if coordinator.state() == BatchState::Cancelling && cancel_deadline.is_none() {
                    *cancel_deadline = Some(Instant::now() + quit_timeout);
                }
            }
            Ok(RunnerControl::Shutdown) => {
                if !coordinator.is_finished() {
                    let out = coordinator.cancel(machine);
                    let _ = dispatch_search_actions(process, event_tx, &out.search_actions);
                    emit_batch_events(event_tx, out.events);
                    if !coordinator.is_finished() {
                        let total = coordinator.plan().map_or(0, BatchPlan::total_steps);
                        let completed = coordinator.progress().completed;
                        event_tx.send(BatchEvent::Finished(BatchOutcome::Cancelled {
                            completed,
                            total,
                        }));
                    }
                }
                return true;
            }
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => return true,
        }
    }
}

fn dispatch_search_actions(
    process: &EngineProcess,
    event_tx: &EventSender<BatchEvent>,
    actions: &[SearchAction],
) -> Result<(), EngineError> {
    for action in actions {
        match action {
            SearchAction::Send(line) => process.send_line(line.clone())?,
            other => {
                event_tx.send(BatchEvent::Search(other.clone()));
            }
        }
    }
    Ok(())
}

fn emit_batch_events(event_tx: &EventSender<BatchEvent>, events: Vec<BatchEvent>) {
    for event in events {
        event_tx.send(event);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::{EngineLine, parse_line};
    use luft_core::{
        AutoAnnotateOptions, CastlingMode, MoveClassification, Score, Wdl, annotate_nodes,
    };

    const SF_MULTIPV: &str = include_str!("../../../tests/fixtures/uci/stockfish19_multipv.txt");
    const LC0: &str = include_str!("../../../tests/fixtures/uci/lc0_v033_verbose.txt");

    fn identity(transcript: &str, kind: EngineKind) -> EngineIdentity {
        let mut id = EngineIdentity {
            pid: 1,
            name: None,
            author: None,
            kind,
            options: Vec::new(),
            show_hidden: kind == EngineKind::Mcts,
            skipped_options: Vec::new(),
        };
        for line in transcript.lines() {
            match parse_line(line) {
                EngineLine::IdName(name) => id.name = Some(name),
                EngineLine::IdAuthor(author) => id.author = Some(author),
                EngineLine::Option(opt) => id.options.push(opt),
                EngineLine::UciOk => break,
                _ => {}
            }
        }
        id
    }

    fn stockfish_identity() -> EngineIdentity {
        identity(SF_MULTIPV, EngineKind::AlphaBeta)
    }

    fn lc0_identity() -> EngineIdentity {
        identity(LC0, EngineKind::Mcts)
    }

    fn game_from_san(moves: &[&str]) -> GameTree {
        let mut tree = GameTree::new();
        let mut cur = tree.root();
        for &san in moves {
            cur = tree.add_san_move(cur, san).expect("legal move");
        }
        tree
    }

    fn sent_commands(actions: &[SearchAction]) -> Vec<String> {
        actions
            .iter()
            .filter_map(|a| match a {
                SearchAction::Send(cmd) => Some(cmd.clone()),
                _ => None,
            })
            .collect()
    }

    fn feed_event(
        machine: &mut SearchMachine,
        coordinator: &mut BatchCoordinator,
        event: EngineEvent,
    ) -> (Vec<SearchAction>, Vec<BatchEvent>) {
        let mut actions = machine.handle_event(&event);
        let out = coordinator.on_engine_event(machine, &event, &actions);
        actions.extend(out.search_actions);
        (actions, out.events)
    }

    fn feed_line(
        machine: &mut SearchMachine,
        coordinator: &mut BatchCoordinator,
        raw: &str,
    ) -> (Vec<SearchAction>, Vec<BatchEvent>) {
        feed_event(machine, coordinator, EngineEvent::Line(parse_line(raw)))
    }

    #[test]
    fn plan_defaults_backwards_for_alpha_beta_and_forwards_for_mcts() {
        let tree = game_from_san(&["e4", "e5", "Nf3", "Nc6"]);
        let line = tree.main_line();
        assert_eq!(line.len(), 5);

        let ab_plan =
            BatchPlan::for_main_line(&tree, &BatchOptions::default(), EngineKind::AlphaBeta)
                .expect("ab plan");
        assert_eq!(ab_plan.direction, ResolvedDirection::Backwards);
        assert_eq!(
            ab_plan.target_move_ids(),
            vec![line[1], line[2], line[3], line[4]]
        );
        let ab_nodes: Vec<NodeId> = ab_plan.steps.iter().map(|s| s.node).collect();
        assert_eq!(ab_nodes, vec![line[4], line[3], line[2], line[1], line[0]]);
        assert_eq!(
            ab_plan.steps[0].request.position,
            "position startpos moves e2e4 e7e5 g1f3 b8c6"
        );
        assert_eq!(ab_plan.steps[4].request.position, "position startpos");

        let mcts_plan = BatchPlan::for_main_line(&tree, &BatchOptions::default(), EngineKind::Mcts)
            .expect("mcts plan");
        assert_eq!(mcts_plan.direction, ResolvedDirection::Forwards);
        let mcts_nodes: Vec<NodeId> = mcts_plan.steps.iter().map(|s| s.node).collect();
        assert_eq!(
            mcts_nodes,
            vec![line[0], line[1], line[2], line[3], line[4]]
        );

        // Explicit direction overrides Auto.
        let forced_forward = BatchOptions {
            direction: BatchDirection::Forwards,
            ..BatchOptions::default()
        };
        let ab_forward =
            BatchPlan::for_main_line(&tree, &forced_forward, EngineKind::AlphaBeta).expect("plan");
        assert_eq!(ab_forward.direction, ResolvedDirection::Forwards);
        assert_eq!(
            ab_forward.steps.iter().map(|s| s.node).collect::<Vec<_>>(),
            vec![line[0], line[1], line[2], line[3], line[4]]
        );
    }

    #[test]
    fn plan_filters_move_range_and_sides_with_minimal_needed_positions() {
        // 1. e4 e5 2. Nf3 Nc6 3. Bb5 a6
        let tree = game_from_san(&["e4", "e5", "Nf3", "Nc6", "Bb5", "a6"]);
        let line = tree.main_line();
        // line: [0:root, 1:e4, 2:e5, 3:Nf3, 4:Nc6, 5:Bb5, 6:a6]

        // White only, move 2 only -> only Nf3; needs only e5 (before) and Nf3 (after).
        let white_m2 = BatchOptions {
            range: MoveRange::between(2, 2),
            sides: BatchSides::White,
            direction: BatchDirection::Forwards,
            limit: BatchLimit::Depth(12),
            send_new_game: false,
        };
        let plan = BatchPlan::for_main_line(&tree, &white_m2, EngineKind::AlphaBeta).expect("plan");
        assert_eq!(plan.target_move_ids(), vec![line[3]]);
        assert_eq!(plan.target_moves[0].move_number, 2);
        assert_eq!(plan.target_moves[0].mover, Color::White);
        assert_eq!(
            plan.steps.iter().map(|s| s.node).collect::<Vec<_>>(),
            vec![line[2], line[3]]
        );

        // Black only, moves 1..=2 -> e5 and Nc6; skips root (line[0]) and move 3 (line[5], line[6]).
        let black_1_2 = BatchOptions {
            range: MoveRange::through(2),
            sides: BatchSides::Black,
            direction: BatchDirection::Forwards,
            limit: BatchLimit::Nodes(2_000),
            send_new_game: false,
        };
        let plan = BatchPlan::for_main_line(&tree, &black_1_2, EngineKind::Mcts).expect("plan");
        assert_eq!(plan.target_move_ids(), vec![line[2], line[4]]);
        assert_eq!(
            plan.steps.iter().map(|s| s.node).collect::<Vec<_>>(),
            vec![line[1], line[2], line[3], line[4]]
        );

        // White only, full game -> e4, Nf3, Bb5; skips final a6 (line[6]) because no White move 4.
        let white_all = BatchOptions {
            sides: BatchSides::White,
            direction: BatchDirection::Forwards,
            ..BatchOptions::default()
        };
        let plan =
            BatchPlan::for_main_line(&tree, &white_all, EngineKind::AlphaBeta).expect("plan");
        assert_eq!(plan.target_move_ids(), vec![line[1], line[3], line[5]]);
        assert_eq!(
            plan.steps.iter().map(|s| s.node).collect::<Vec<_>>(),
            vec![line[0], line[1], line[2], line[3], line[4], line[5]]
        );
    }

    #[test]
    fn plan_handles_custom_fen_starting_with_black_to_move() {
        // Move 10, Black to move.
        let fen = "rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR b KQkq - 0 10";
        let mut tree = GameTree::from_fen(fen, CastlingMode::Standard).expect("fen");
        let n1 = tree.add_san_move(tree.root(), "e5").expect("10... e5");
        let n2 = tree.add_san_move(n1, "Nf3").expect("11. Nf3");
        let n3 = tree.add_san_move(n2, "Nc6").expect("11... Nc6");

        let opts = BatchOptions {
            range: MoveRange::between(10, 10),
            sides: BatchSides::Both,
            direction: BatchDirection::Forwards,
            ..BatchOptions::default()
        };
        let plan = BatchPlan::for_main_line(&tree, &opts, EngineKind::AlphaBeta).expect("plan");
        assert_eq!(plan.target_move_ids(), vec![n1]);
        assert_eq!(plan.target_moves[0].move_number, 10);
        assert_eq!(plan.target_moves[0].mover, Color::Black);
        assert_eq!(
            plan.steps.iter().map(|s| s.node).collect::<Vec<_>>(),
            vec![tree.root(), n1]
        );

        let from_11 = BatchOptions {
            range: MoveRange::from(11),
            sides: BatchSides::Both,
            direction: BatchDirection::Forwards,
            ..BatchOptions::default()
        };
        let plan = BatchPlan::for_main_line(&tree, &from_11, EngineKind::AlphaBeta).expect("plan");
        assert_eq!(plan.target_move_ids(), vec![n2, n3]);
        assert_eq!(
            plan.steps.iter().map(|s| s.node).collect::<Vec<_>>(),
            vec![n1, n2, n3]
        );
    }

    #[test]
    fn plan_skips_terminal_positions_while_keeping_terminal_target_moves() {
        // Scholar's mate: 1. e4 e5 2. Qh5 Nc6 3. Bc4 Nf6 4. Qxf7#
        let tree = game_from_san(&["e4", "e5", "Qh5", "Nc6", "Bc4", "Nf6", "Qxf7#"]);
        let line = tree.main_line();
        let mate_node = *line.last().expect("mate node");

        let plan = BatchPlan::for_main_line(&tree, &BatchOptions::default(), EngineKind::AlphaBeta)
            .expect("plan");
        assert_eq!(plan.target_moves.len(), 7);
        assert!(plan.target_moves.last().expect("last").child_is_terminal);
        assert_eq!(plan.skipped_terminal_nodes, vec![mate_node]);
        assert_eq!(plan.steps.len(), 7);
        assert!(!plan.steps.iter().any(|s| s.node == mate_node));
        // Backwards alpha-beta starts from 3... Nf6 (the parent of checkmate).
        assert_eq!(plan.steps[0].node, line[6]);
    }

    #[test]
    fn validation_rejects_bad_ranges_zero_limits_and_depth_for_mcts() {
        let tree = game_from_san(&["e4", "e5"]);
        let line = tree.main_line();

        assert!(matches!(
            MoveRange::between(5, 3).validate(),
            Err(BatchError::InvalidMoveRange { start: 5, end: 3 })
        ));
        assert!(matches!(
            MoveRange::from(0).validate(),
            Err(BatchError::InvalidMoveRange { .. })
        ));
        assert!(matches!(
            MoveRange::through(0).validate(),
            Err(BatchError::InvalidMoveRange { .. })
        ));

        assert!(matches!(
            BatchLimit::MoveTimeMs(0).validate_nonzero(),
            Err(BatchError::InvalidLimit(_))
        ));
        assert!(matches!(
            BatchLimit::Depth(0).validate_nonzero(),
            Err(BatchError::InvalidLimit(_))
        ));
        assert!(matches!(
            BatchLimit::Nodes(0).validate_nonzero(),
            Err(BatchError::InvalidLimit(_))
        ));

        let depth_opts = BatchOptions {
            limit: BatchLimit::Depth(16),
            ..BatchOptions::default()
        };
        assert!(BatchPlan::for_main_line(&tree, &depth_opts, EngineKind::AlphaBeta).is_ok());
        assert!(matches!(
            BatchPlan::for_main_line(&tree, &depth_opts, EngineKind::Mcts),
            Err(BatchError::DepthUnsupportedForMcts)
        ));

        // Non-contiguous or empty lines are rejected.
        assert!(matches!(
            BatchPlan::for_line(&tree, &[], &BatchOptions::default(), EngineKind::AlphaBeta),
            Err(BatchError::InvalidLine(_))
        ));
        assert!(matches!(
            BatchPlan::for_line(
                &tree,
                &[line[0], line[2]],
                &BatchOptions::default(),
                EngineKind::AlphaBeta
            ),
            Err(BatchError::InvalidLine(_))
        ));
    }

    #[test]
    fn coordinator_drives_alpha_beta_backwards_and_feeds_core_auto_annotation() {
        // 1. e4 e5 2. Qh5 (White plays Qh5, Black blunders with 2... Ke7? instead of 2... Nc6)
        let mut tree = game_from_san(&["e4", "e5", "Qh5", "Ke7"]);
        let line = tree.main_line();

        let opts = BatchOptions {
            range: MoveRange::between(2, 2),
            sides: BatchSides::Black,
            direction: BatchDirection::Auto,
            limit: BatchLimit::Depth(12),
            send_new_game: true,
        };
        let mut coordinator = BatchCoordinator::for_main_line(&tree, opts).expect("coordinator");
        let mut machine = SearchMachine::new(SearchConfig::default());

        // Ready triggers plan resolution (Backwards: [Ke7, Qh5]), ucinewgame, and first step.
        let (actions, events) = feed_event(
            &mut machine,
            &mut coordinator,
            EngineEvent::Ready {
                identity: stockfish_identity(),
                restarts: 0,
            },
        );
        let cmds = sent_commands(&actions);
        assert!(cmds.iter().any(|c| c == "ucinewgame"));
        assert!(cmds.contains(&"position startpos moves e2e4 e7e5 d1h5 e8e7".to_owned()));
        assert!(cmds.contains(&"go depth 12".to_owned()));
        assert!(matches!(
            events.first(),
            Some(BatchEvent::Started { plan, progress })
                if plan.direction == ResolvedDirection::Backwards
                && progress.total == 2
                && progress.current_node == Some(line[4])
        ));

        // Step 0 (after 2... Ke7, White to move): White is completely winning (+400 cp).
        // Include a lowerbound line that SearchMachine must drop so it cannot corrupt eval.
        feed_line(
            &mut machine,
            &mut coordinator,
            "info depth 12 multipv 1 score cp 400 wdl 960 35 5 nodes 12000 pv h5e5",
        );
        feed_line(
            &mut machine,
            &mut coordinator,
            "info depth 12 multipv 2 score cp 180 wdl 700 250 50 nodes 12000 pv f1c4",
        );
        feed_line(
            &mut machine,
            &mut coordinator,
            "info depth 13 multipv 1 score cp 999 lowerbound nodes 15000 pv h5e5",
        );
        let (actions, events) = feed_line(&mut machine, &mut coordinator, "bestmove h5e5");

        let mut analyses: HashMap<NodeId, PositionAnalysis> = HashMap::new();
        let completed_0 = events
            .iter()
            .find_map(|e| match e {
                BatchEvent::PositionCompleted(res) => Some(res),
                _ => None,
            })
            .expect("step 0 completed");
        assert_eq!(completed_0.node, line[4]);
        assert_eq!(completed_0.depth, Some(12));
        assert_eq!(completed_0.nodes, Some(12_000));
        let analysis_0 = completed_0.analysis.clone().expect("analysis 0");
        assert_eq!(analysis_0.eval.score, Some(Score::Cp(400)));
        assert_eq!(analysis_0.best_pv, vec!["h5e5"]);
        analyses.insert(completed_0.node, analysis_0);

        // Next step (before 2... Ke7, at Qh5, Black to move) was automatically dispatched!
        let cmds = sent_commands(&actions);
        assert!(cmds.contains(&"position startpos moves e2e4 e7e5 d1h5".to_owned()));
        assert!(cmds.contains(&"go depth 12".to_owned()));

        // Step 1 (after 2. Qh5, Black to move): position is equal (0 cp), best is b8c6.
        feed_line(
            &mut machine,
            &mut coordinator,
            "info depth 12 multipv 1 score cp 0 wdl 100 800 100 nodes 18000 pv b8c6 f1c4 g7g6",
        );
        let (_, events) = feed_line(&mut machine, &mut coordinator, "bestmove b8c6");
        let completed_1 = events
            .iter()
            .find_map(|e| match e {
                BatchEvent::PositionCompleted(res) => Some(res),
                _ => None,
            })
            .expect("step 1 completed");
        assert_eq!(completed_1.node, line[3]);
        let analysis_1 = completed_1.analysis.clone().expect("analysis 1");
        assert_eq!(analysis_1.best_pv, vec!["b8c6", "f1c4", "g7g6"]);
        analyses.insert(completed_1.node, analysis_1);

        assert_eq!(
            coordinator.outcome(),
            Some(&BatchOutcome::Completed {
                completed: 2,
                total: 2,
            })
        );
        assert!(events.iter().any(|e| matches!(
            e,
            BatchEvent::Finished(BatchOutcome::Completed {
                completed: 2,
                total: 2
            })
        )));

        // Feed collected analyses into M7.1's auto-annotator: 2... Ke7 must be flagged as Blunder.
        let target_ids = coordinator.plan().expect("plan").target_move_ids();
        let summary = annotate_nodes(
            &mut tree,
            &target_ids,
            &analyses,
            &AutoAnnotateOptions::default(),
        )
        .expect("annotate");
        assert_eq!(summary.blunders, 1);
        assert_eq!(summary.variations_added, 1);
        let ke7_ann = tree.annotations(line[4]).expect("ann");
        assert_eq!(ke7_ann.move_nag(), MoveClassification::Blunder.nag());
        assert_eq!(ke7_ann.eval.as_deref(), Some("4.00"));
    }

    #[test]
    fn coordinator_drives_mcts_forwards_and_picks_highest_visit_move() {
        let tree = game_from_san(&["e4"]);
        let line = tree.main_line();

        let opts = BatchOptions {
            range: MoveRange::all(),
            sides: BatchSides::Both,
            direction: BatchDirection::Auto,
            limit: BatchLimit::Nodes(5_000),
            send_new_game: false,
        };
        let mut coordinator = BatchCoordinator::for_main_line(&tree, opts).expect("coordinator");
        let mut machine = SearchMachine::new(SearchConfig::default());

        let (actions, events) = feed_event(
            &mut machine,
            &mut coordinator,
            EngineEvent::Ready {
                identity: lc0_identity(),
                restarts: 0,
            },
        );
        let cmds = sent_commands(&actions);
        assert!(cmds.contains(&"position startpos".to_owned()));
        assert!(cmds.contains(&"go nodes 5000".to_owned()));
        assert!(matches!(
            events.first(),
            Some(BatchEvent::Started { plan, .. }) if plan.direction == ResolvedDirection::Forwards
        ));

        // Step 0 (root, White to move): e2e4 has highest visits (N=3800) even though d2d4 appears
        // as multipv 1 with slightly higher Q. MCTS invariant: highest N wins!
        feed_line(
            &mut machine,
            &mut coordinator,
            "info depth 6 nodes 5000 score cp 25 wdl 220 620 160 multipv 1 pv d2d4 d7d5",
        );
        feed_line(
            &mut machine,
            &mut coordinator,
            "info depth 6 nodes 5000 score cp 18 wdl 210 630 160 multipv 2 pv e2e4 e7e5",
        );
        feed_line(
            &mut machine,
            &mut coordinator,
            "info string d2d4 (100) N: 1200 (+0) (P: 30.0%) (WL: 0.06000) (D: 0.620) (Q: 0.06000)",
        );
        feed_line(
            &mut machine,
            &mut coordinator,
            "info string e2e4 (200) N: 3800 (+0) (P: 45.0%) (WL: 0.05000) (D: 0.630) (Q: 0.05000)",
        );
        feed_line(
            &mut machine,
            &mut coordinator,
            "info string node (20) N: 5000 (+0) (P: 100.0%) (WL: 0.05200) (D: 0.628) (Q: 0.05200)",
        );
        let (_, events) = feed_line(&mut machine, &mut coordinator, "bestmove e2e4");
        let res0 = events
            .iter()
            .find_map(|e| match e {
                BatchEvent::PositionCompleted(res) => Some(res),
                _ => None,
            })
            .expect("step 0");
        assert_eq!(res0.node, line[0]);
        assert_eq!(res0.nodes, Some(5_000));
        let a0 = res0.analysis.as_ref().expect("analysis 0");
        assert_eq!(a0.best_pv, vec!["e2e4", "e7e5"]);
        // Merged eval preserves score, WDL, and Q (all White POV).
        assert_eq!(a0.eval.score, Some(Score::Cp(18)));
        assert_eq!(
            a0.eval.wdl,
            Some(Wdl {
                win: 210,
                draw: 630,
                loss: 160,
            })
        );
        assert!(a0.eval.q.is_some());

        // Step 1 (after 1. e4, Black to move): replay lines 99..=140 of the real Lc0 fixture!
        let mut finished = false;
        let mut res1 = None;
        for raw in LC0.lines().skip(98).take(42) {
            let (_, evs) = feed_line(&mut machine, &mut coordinator, raw);
            for ev in evs {
                match ev {
                    BatchEvent::PositionCompleted(r) => res1 = Some(r),
                    BatchEvent::Finished(BatchOutcome::Completed {
                        completed: 2,
                        total: 2,
                    }) => finished = true,
                    _ => {}
                }
            }
        }
        assert!(finished);
        let res1 = res1.expect("step 1");
        assert_eq!(res1.node, line[1]);
        assert_eq!(res1.best_move.as_deref(), Some("e7e5"));
        let a1 = res1.analysis.expect("analysis 1");
        assert_eq!(a1.best_pv.first().map(String::as_str), Some("e7e5"));
        // Black's cp -3 becomes White's cp +3.
        assert_eq!(a1.eval.score, Some(Score::Cp(3)));
    }

    #[test]
    fn coordinator_cancels_cleanly_while_running_waiting_or_idle() {
        let tree = game_from_san(&["e4", "e5"]);

        // 1. Cancel before Ready (`WaitingForEngine`) finishes immediately.
        let mut waiting =
            BatchCoordinator::for_main_line(&tree, BatchOptions::default()).expect("coord");
        let mut machine = SearchMachine::new(SearchConfig::default());
        let out = waiting.cancel(&mut machine);
        assert!(waiting.is_finished());
        assert_eq!(
            waiting.outcome(),
            Some(&BatchOutcome::Cancelled {
                completed: 0,
                total: 0,
            })
        );
        assert!(out.events.iter().any(|e| matches!(
            e,
            BatchEvent::Finished(BatchOutcome::Cancelled {
                completed: 0,
                total: 0
            })
        )));

        // 2. Cancel mid-search after completing 1 of 3 positions.
        let mut coord =
            BatchCoordinator::for_main_line(&tree, BatchOptions::default()).expect("coord");
        let mut machine = SearchMachine::new(SearchConfig::default());
        feed_event(
            &mut machine,
            &mut coord,
            EngineEvent::Ready {
                identity: stockfish_identity(),
                restarts: 0,
            },
        );
        // Complete position 0.
        feed_line(
            &mut machine,
            &mut coord,
            "info depth 10 multipv 1 score cp 15 pv g1f3",
        );
        let (_, evs) = feed_line(&mut machine, &mut coord, "bestmove g1f3");
        assert!(
            evs.iter()
                .any(|e| matches!(e, BatchEvent::PositionCompleted(_)))
        );
        assert_eq!(coord.progress().completed, 1);
        assert_eq!(coord.progress().total, 3);

        // Emit partial info on position 1, then cancel.
        feed_line(
            &mut machine,
            &mut coord,
            "info depth 4 multipv 1 score cp -10 pv e7e5",
        );
        let cancel_out = coord.cancel(&mut machine);
        assert_eq!(coord.state(), BatchState::Cancelling);
        assert_eq!(sent_commands(&cancel_out.search_actions), vec!["stop"]);
        assert!(cancel_out.events.is_empty());

        // Engine responds with `bestmove` for the stopped search -> finalized as Cancelled,
        // NOT emitting a PositionCompleted for the interrupted position 1.
        let (actions, evs) = feed_line(&mut machine, &mut coord, "bestmove e7e5");
        assert!(sent_commands(&actions).is_empty());
        assert!(
            !evs.iter()
                .any(|e| matches!(e, BatchEvent::PositionCompleted(_)))
        );
        assert_eq!(
            coord.outcome(),
            Some(&BatchOutcome::Cancelled {
                completed: 1,
                total: 3,
            })
        );
        assert_eq!(machine.state(), crate::SearchState::Idle);
    }

    #[test]
    fn coordinator_replaces_existing_interactive_search_including_identical_request() {
        let tree = game_from_san(&["e4"]);
        let line = tree.main_line();

        let mut machine = SearchMachine::new(SearchConfig::default());
        let _ = machine.handle_event(&EngineEvent::Ready {
            identity: stockfish_identity(),
            restarts: 0,
        });

        // Interactive search is ALREADY running on `line[1]` (which will be step 0 for AlphaBeta
        // backwards!) with the exact same `MoveTimeMs(1000)` limit.
        let same_req = SearchRequest::for_node(&tree, line[1], SearchLimit::MoveTimeMs(1_000))
            .expect("req")
            .expect("non-terminal");
        let _ = machine.set_desired(Some(same_req));
        let old_id = machine.running().expect("running").0;

        let mut coord =
            BatchCoordinator::for_main_line(&tree, BatchOptions::default()).expect("coord");
        let start_out = coord.start(&mut machine);
        // Must send exactly one `stop` to terminate the interactive search and mint a fresh id.
        assert_eq!(sent_commands(&start_out.search_actions), vec!["stop"]);
        assert_ne!(machine.desired().expect("desired").0, old_id);

        // Old interactive search's `bestmove` arrives -> SearchMachine emits Stopped for old_id and
        // immediately starts batch step 0; coordinator must NOT treat old_id's Stopped as cancel.
        let (actions, evs) = feed_line(&mut machine, &mut coord, "bestmove e7e5");
        assert!(!coord.is_finished());
        assert!(evs.is_empty());
        assert!(sent_commands(&actions).contains(&"position startpos moves e2e4".to_owned()));

        // Now complete step 0 and step 1.
        feed_line(
            &mut machine,
            &mut coord,
            "info depth 10 multipv 1 score cp -20 pv e7e5",
        );
        feed_line(&mut machine, &mut coord, "bestmove e7e5");
        feed_line(
            &mut machine,
            &mut coord,
            "info depth 10 multipv 1 score cp 25 pv e2e4",
        );
        feed_line(&mut machine, &mut coord, "bestmove e2e4");

        assert_eq!(
            coord.outcome(),
            Some(&BatchOutcome::Completed {
                completed: 2,
                total: 2,
            })
        );
    }

    #[test]
    fn coordinator_recovers_from_auto_restart_and_fails_on_fatal_crash() {
        let tree = game_from_san(&["e4"]);
        let mut coord =
            BatchCoordinator::for_main_line(&tree, BatchOptions::default()).expect("coord");
        let mut machine = SearchMachine::new(SearchConfig::default());

        feed_event(
            &mut machine,
            &mut coord,
            EngineEvent::Ready {
                identity: stockfish_identity(),
                restarts: 0,
            },
        );
        // Partial info before crash must be discarded.
        feed_line(
            &mut machine,
            &mut coord,
            "info depth 5 multipv 1 score cp 999 pv a7a6",
        );
        let (_, evs) = feed_event(
            &mut machine,
            &mut coord,
            EngineEvent::Crashed {
                exit_code: Some(139),
                restarting: true,
            },
        );
        assert!(!coord.is_finished());
        assert!(evs.is_empty());

        // Engine comes back up: SearchMachine re-issues step 0 with a new SearchId.
        let (actions, _) = feed_event(
            &mut machine,
            &mut coord,
            EngineEvent::Ready {
                identity: stockfish_identity(),
                restarts: 1,
            },
        );
        assert!(sent_commands(&actions).contains(&"position startpos moves e2e4".to_owned()));

        feed_line(
            &mut machine,
            &mut coord,
            "info depth 10 multipv 1 score cp -25 pv e7e5",
        );
        let (_, evs) = feed_line(&mut machine, &mut coord, "bestmove e7e5");
        let res = evs
            .iter()
            .find_map(|e| match e {
                BatchEvent::PositionCompleted(r) => Some(r),
                _ => None,
            })
            .expect("step 0 completed after restart");
        // Must contain the post-restart score (+25 White POV), NOT the pre-crash 999!
        assert_eq!(
            res.analysis.as_ref().expect("a").eval.score,
            Some(Score::Cp(25))
        );

        // Now simulate a fatal (non-restarting) crash on step 1.
        let (_, evs) = feed_event(
            &mut machine,
            &mut coord,
            EngineEvent::Crashed {
                exit_code: Some(1),
                restarting: false,
            },
        );
        assert!(coord.is_finished());
        assert!(evs.iter().any(|e| matches!(
            e,
            BatchEvent::Finished(BatchOutcome::Failed {
                completed: 1,
                total: 2,
                ..
            })
        )));
    }

    #[test]
    fn coordinator_rejects_depth_limit_when_auto_detected_engine_is_mcts() {
        let tree = game_from_san(&["e4"]);
        let opts = BatchOptions {
            limit: BatchLimit::Depth(10),
            ..BatchOptions::default()
        };
        let mut coord = BatchCoordinator::for_main_line(&tree, opts).expect("basic valid");
        let mut machine = SearchMachine::new(SearchConfig::default());

        let (actions, evs) = feed_event(
            &mut machine,
            &mut coord,
            EngineEvent::Ready {
                identity: lc0_identity(),
                restarts: 0,
            },
        );
        assert!(coord.is_finished());
        assert!(!sent_commands(&actions).iter().any(|c| c.starts_with("go ")));
        assert!(evs.iter().any(|e| matches!(
            e,
            BatchEvent::Finished(BatchOutcome::Failed { error, .. })
                if error.contains("depth limit")
        )));
    }

    #[test]
    fn coordinator_completes_immediately_for_empty_game() {
        let tree = GameTree::new();
        let mut coord =
            BatchCoordinator::for_main_line(&tree, BatchOptions::default()).expect("coord");
        let mut machine = SearchMachine::new(SearchConfig::default());
        let (actions, evs) = feed_event(
            &mut machine,
            &mut coord,
            EngineEvent::Ready {
                identity: stockfish_identity(),
                restarts: 0,
            },
        );
        assert!(!sent_commands(&actions).iter().any(|c| c.starts_with("go ")));
        assert_eq!(
            coord.outcome(),
            Some(&BatchOutcome::Completed {
                completed: 0,
                total: 0,
            })
        );
        assert!(evs.iter().any(|e| matches!(
            e,
            BatchEvent::Finished(BatchOutcome::Completed {
                completed: 0,
                total: 0
            })
        )));
    }

    #[cfg(unix)]
    fn mock_spec(script: &str) -> EngineSpec {
        EngineSpec::new("sh", vec!["-c".into(), script.into()])
    }

    #[cfg(unix)]
    #[test]
    fn runner_executes_batch_with_mock_engine_and_forwards_search_actions() {
        const MOCK: &str = r#"
            while IFS= read -r line; do
                case "$line" in
                    uci)
                        printf 'id name MockFish 2\n'
                        printf 'option name MultiPV type spin default 1 min 1 max 10\n'
                        printf 'uciok\n'
                        ;;
                    isready) printf 'readyok\n' ;;
                    go*)
                        printf 'info depth 8 multipv 1 score cp 20 nodes 500 pv e2e4\n'
                        printf 'bestmove e2e4\n'
                        ;;
                    quit) exit 0 ;;
                esac
            done
        "#;

        let tree = game_from_san(&["e4", "e5"]);
        let line = tree.main_line();
        let opts = BatchOptions {
            limit: BatchLimit::MoveTimeMs(50),
            ..BatchOptions::default()
        };

        let (runner, rx) =
            BatchRunner::spawn(mock_spec(MOCK), SearchConfig::default(), &tree, opts, None)
                .expect("spawn batch runner");

        let mut completed_nodes = Vec::new();
        let mut saw_search_info = false;
        let mut outcome = None;
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            match rx.recv_timeout(Duration::from_secs(2)) {
                Ok(BatchEvent::PositionCompleted(res)) => completed_nodes.push(res.node),
                Ok(BatchEvent::Search(SearchAction::Info(_))) => saw_search_info = true,
                Ok(BatchEvent::Finished(out)) => {
                    outcome = Some(out);
                    break;
                }
                Ok(_) => {}
                Err(err) => panic!("timed out waiting for batch event: {err}"),
            }
        }

        // Alpha-beta default direction is backwards: [e5, e4, root].
        assert_eq!(completed_nodes, vec![line[2], line[1], line[0]]);
        assert!(saw_search_info);
        assert_eq!(
            outcome,
            Some(BatchOutcome::Completed {
                completed: 3,
                total: 3,
            })
        );
        runner.shutdown();
    }

    #[cfg(unix)]
    #[test]
    fn runner_cancels_in_flight_mock_engine_cleanly() {
        // Completes the first `go` immediately, then holds the second `go` until `stop` arrives.
        const BLOCKING_SECOND: &str = r#"
            count=0
            while IFS= read -r line; do
                case "$line" in
                    uci)
                        printf 'id name MockFish Hold\n'
                        printf 'uciok\n'
                        ;;
                    isready) printf 'readyok\n' ;;
                    go*)
                        count=$((count + 1))
                        if [ "$count" -eq 1 ]; then
                            printf 'info depth 6 multipv 1 score cp 10 pv e2e4\n'
                            printf 'bestmove e2e4\n'
                        else
                            printf 'info depth 2 multipv 1 score cp 5 pv e7e5\n'
                        fi
                        ;;
                    stop)
                        printf 'bestmove e7e5\n'
                        ;;
                    quit) exit 0 ;;
                esac
            done
        "#;

        let tree = game_from_san(&["e4", "e5"]);
        let opts = BatchOptions {
            limit: BatchLimit::Depth(20),
            ..BatchOptions::default()
        };
        let (runner, rx) = BatchRunner::spawn(
            mock_spec(BLOCKING_SECOND),
            SearchConfig::default(),
            &tree,
            opts,
            None,
        )
        .expect("spawn batch runner");

        let mut completed = 0usize;
        let mut cancelled_sent = false;
        let mut outcome = None;
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            match rx.recv_timeout(Duration::from_secs(2)) {
                Ok(BatchEvent::PositionCompleted(_)) => {
                    completed += 1;
                }
                Ok(BatchEvent::Search(SearchAction::Info(_)))
                    if completed == 1 && !cancelled_sent =>
                {
                    // Second position is now in-flight; request clean cancellation.
                    runner.cancel();
                    cancelled_sent = true;
                }
                Ok(BatchEvent::Finished(out)) => {
                    outcome = Some(out);
                    break;
                }
                Ok(_) => {}
                Err(err) => panic!("timed out waiting for cancellation: {err}"),
            }
        }

        assert!(cancelled_sent);
        assert_eq!(completed, 1);
        assert_eq!(
            outcome,
            Some(BatchOutcome::Cancelled {
                completed: 1,
                total: 3,
            })
        );
        runner.shutdown();
    }

    #[test]
    fn coordinator_syncs_uci_chess960_for_chess960_batch_analysis() {
        let fen960 = "rk2r3/pppppppp/8/8/8/8/PPPPPPPP/RK2R3 w AEae - 0 1";
        let mut tree = GameTree::from_fen(fen960, CastlingMode::Chess960).expect("960 tree");
        let root = tree.root();
        let after_castle = tree.add_uci_move(root, "b1a1").expect("960 castle");
        let _ = after_castle;

        let opts = BatchOptions {
            limit: BatchLimit::Depth(10),
            direction: BatchDirection::Forwards,
            ..BatchOptions::default()
        };
        let mut machine = SearchMachine::new(SearchConfig {
            analysis_defaults: false,
            ..SearchConfig::default()
        });
        machine.handle_event(&EngineEvent::Ready {
            identity: stockfish_identity(),
            restarts: 0,
        });

        let mut coord = BatchCoordinator::for_main_line(&tree, opts).expect("batch coord");
        let start = coord.start(&mut machine);
        let cmds = sent_commands(&start.search_actions);
        assert_eq!(cmds[0], "setoption name UCI_Chess960 value true");
        assert!(cmds[1].starts_with("position fen rk2r3/"));
        assert_eq!(cmds[2], "go depth 10");
    }
}

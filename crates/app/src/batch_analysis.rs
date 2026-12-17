//! Headless Whole-Game Analysis form state, input parsing, plan preview, and streaming
//! auto-annotation tracking.
//!
//! Kept UI-free so validation, engine-kind limit gating (hiding `depth` for MCTS), range/sides/
//! direction resolution, and streaming [`luft_core::annotate_move`] updates are unit-testable
//! without opening a Slint window.

use std::collections::{HashMap, HashSet};

use luft_core::{
    AutoAnnotateOptions, AutoAnnotateSummary, EngineKind, GameTree, MoveClassification, NodeId,
    PositionAnalysis, StripAutoAnnotationsSummary, annotate_move, detect_engine_kind,
};
use luft_engine::{
    BatchDirection, BatchLimit, BatchOptions, BatchOutcome, BatchPlan, BatchPositionResult,
    BatchSides, EngineIdentity, MoveRange, ResolvedDirection,
};

use crate::config::{AppConfig, EngineProfile};
use crate::preferences::parse_node_limit;

/// Maximum single-position movetime allowed in the dialog (1 hour).
const MAX_MOVETIME_MS: u64 = 3_600_000;
/// Maximum single-position search depth allowed in the dialog.
const MAX_DEPTH: u32 = 200;

/// Quick movetime presets (`(label, milliseconds)`).
pub const MOVETIME_PRESETS: [(&str, u64); 5] = [
    ("0.2s", 200),
    ("0.5s", 500),
    ("1s", 1_000),
    ("2s", 2_000),
    ("5s", 5_000),
];

/// Quick depth presets (`(label, plies)`).
pub const DEPTH_PRESETS: [(&str, u32); 4] = [("12", 12), ("16", 16), ("20", 20), ("24", 24)];

/// Quick node-count presets (`(label, nodes)`).
pub const NODES_PRESETS: [(&str, u64); 5] = [
    ("1k", 1_000),
    ("10k", 10_000),
    ("50k", 50_000),
    ("200k", 200_000),
    ("1M", 1_000_000),
];

/// Selected per-move search limit mode in the Whole-Game Analysis dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BatchLimitKind {
    #[default]
    MoveTime,
    Depth,
    Nodes,
}

impl BatchLimitKind {
    /// Numeric index exposed to Slint (`0 = Time`, `1 = Depth`, `2 = Nodes`).
    #[must_use]
    pub const fn index(self) -> i32 {
        match self {
            Self::MoveTime => 0,
            Self::Depth => 1,
            Self::Nodes => 2,
        }
    }

    #[must_use]
    pub const fn from_index(idx: i32) -> Option<Self> {
        match idx {
            0 => Some(Self::MoveTime),
            1 => Some(Self::Depth),
            2 => Some(Self::Nodes),
            _ => None,
        }
    }
}

/// Numeric Slint index mapping for [`BatchSides`] (`0 = Both`, `1 = White`, `2 = Black`).
#[must_use]
pub const fn sides_to_index(sides: BatchSides) -> i32 {
    match sides {
        BatchSides::Both => 0,
        BatchSides::White => 1,
        BatchSides::Black => 2,
    }
}

#[must_use]
pub const fn sides_from_index(idx: i32) -> Option<BatchSides> {
    match idx {
        0 => Some(BatchSides::Both),
        1 => Some(BatchSides::White),
        2 => Some(BatchSides::Black),
        _ => None,
    }
}

/// Numeric Slint index mapping for [`BatchDirection`] (`0 = Auto`, `1 = Backwards`, `2 = Forwards`).
#[must_use]
pub const fn direction_to_index(direction: BatchDirection) -> i32 {
    match direction {
        BatchDirection::Auto => 0,
        BatchDirection::Backwards => 1,
        BatchDirection::Forwards => 2,
    }
}

#[must_use]
pub const fn direction_from_index(idx: i32) -> Option<BatchDirection> {
    match idx {
        0 => Some(BatchDirection::Auto),
        1 => Some(BatchDirection::Backwards),
        2 => Some(BatchDirection::Forwards),
        _ => None,
    }
}

/// Best-known [`EngineKind`] for `profile` before launching it.
///
/// Precedence:
/// 1. Explicit profile override (`alpha_beta` / `mcts`)
/// 2. Discovered UCI identity from a running session or background probe
/// 3. MCTS heuristic on profile display name / binary filename (`lc0`, `leela`, `ceres`), so
///    `depth` is hidden immediately for Lc0 profiles even before probing finishes.
#[must_use]
pub fn inferred_engine_kind(
    profile: &EngineProfile,
    discovered: Option<&EngineIdentity>,
) -> Option<EngineKind> {
    if let Some(forced) = profile.kind.forced_kind() {
        return Some(forced);
    }
    if let Some(identity) = discovered {
        return Some(identity.kind);
    }
    if detect_engine_kind(profile.display_name(), None) == EngineKind::Mcts {
        return Some(EngineKind::Mcts);
    }
    let stem = profile.path.file_stem().and_then(|s| s.to_str());
    if stem.is_some_and(|s| detect_engine_kind(s, None) == EngineKind::Mcts) {
        return Some(EngineKind::Mcts);
    }
    None
}

/// Parse a user-entered movetime string into positive milliseconds.
///
/// Accepts seconds (`"1"`, `"0.5"`, `"1.5s"`) or explicit milliseconds (`"500ms"`).
pub fn parse_movetime_input(input: &str) -> Result<u64, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("Enter time per move (e.g. 1, 0.5, or 500ms)".to_owned());
    }
    let lower = trimmed.to_ascii_lowercase();
    let ms = if let Some(raw_ms) = lower.strip_suffix("ms") {
        let val = raw_ms.trim().parse::<f64>().map_err(|_| {
            "Invalid time: enter seconds (e.g. 1, 0.5) or ms (e.g. 500ms)".to_owned()
        })?;
        if !val.is_finite() || val <= 0.0 {
            return Err("Time per move must be greater than 0".to_owned());
        }
        val.round()
    } else {
        let raw_secs = lower.strip_suffix('s').unwrap_or(&lower).trim();
        let val = raw_secs.parse::<f64>().map_err(|_| {
            "Invalid time: enter seconds (e.g. 1, 0.5) or ms (e.g. 500ms)".to_owned()
        })?;
        if !val.is_finite() || val <= 0.0 {
            return Err("Time per move must be greater than 0".to_owned());
        }
        (val * 1_000.0).round()
    };

    if !ms.is_finite() || ms < 1.0 {
        return Err("Time per move must be at least 1 ms".to_owned());
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let ms_u64 = ms as u64;
    if ms_u64 > MAX_MOVETIME_MS {
        return Err("Time per move must be at most 3600 s".to_owned());
    }
    Ok(ms_u64)
}

/// Format milliseconds for the movetime input box (`1000` -> `"1"`, `500` -> `"0.5"`, `250` -> `"250ms"`).
#[must_use]
pub fn format_movetime_input(ms: u64) -> String {
    if ms.is_multiple_of(1_000) {
        (ms / 1_000).to_string()
    } else if ms >= 100 && ms.is_multiple_of(100) {
        #[allow(clippy::cast_precision_loss)]
        let secs = ms as f64 / 1_000.0;
        format!("{secs:.1}")
    } else if ms < 1_000 {
        format!("{ms}ms")
    } else {
        #[allow(clippy::cast_precision_loss)]
        let secs = ms as f64 / 1_000.0;
        format!("{secs:.2}")
    }
}

/// Parse a user-entered positive search depth (`1..=200`).
pub fn parse_depth_input(input: &str) -> Result<u32, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("Enter a search depth (e.g. 16)".to_owned());
    }
    let depth = trimmed
        .parse::<u32>()
        .map_err(|_| "Depth must be a positive integer (e.g. 16)".to_owned())?;
    if depth == 0 || depth > MAX_DEPTH {
        return Err(format!("Depth must be between 1 and {MAX_DEPTH}"));
    }
    Ok(depth)
}

/// Parse a user-entered positive node count (supports `k`/`M`/`G` suffixes, e.g. `"10k"`, `"1M"`).
pub fn parse_nodes_input(input: &str) -> Result<u64, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("Enter a node count per position (e.g. 10k, 100k, 1M)".to_owned());
    }
    match parse_node_limit(trimmed)? {
        Some(n) if n > 0 => Ok(n),
        _ => Err("Nodes per position must be greater than 0".to_owned()),
    }
}

/// Format a node count for the nodes input box (`10_000` -> `"10k"`, `1_000_000` -> `"1M"`).
#[must_use]
pub fn format_nodes_input(nodes: u64) -> String {
    if nodes.is_multiple_of(1_000_000_000) {
        format!("{}G", nodes / 1_000_000_000)
    } else if nodes.is_multiple_of(1_000_000) {
        format!("{}M", nodes / 1_000_000)
    } else if nodes.is_multiple_of(1_000) {
        format!("{}k", nodes / 1_000)
    } else {
        nodes.to_string()
    }
}

/// Parse an optional 1-based fullmove bound (`""` -> `Ok(None)`, `"0"` -> error).
pub fn parse_optional_move_number(input: &str) -> Result<Option<u32>, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let num = trimmed
        .parse::<u32>()
        .map_err(|_| "Move numbers must be positive integers (e.g. 1, 20)".to_owned())?;
    if num == 0 {
        return Err("Move numbers start at 1".to_owned());
    }
    Ok(Some(num))
}

/// Format an approximate wall-clock duration (`"~40s"`, `"~1m 20s"`, `"~1h 5m"`).
#[must_use]
pub fn format_duration_estimate(total_ms: u64) -> String {
    let secs = total_ms.div_ceil(1_000);
    if secs < 60 {
        format!("~{secs}s")
    } else if secs < 3_600 {
        let mins = secs / 60;
        let rem = secs % 60;
        if rem == 0 {
            format!("~{mins}m")
        } else {
            format!("~{mins}m {rem}s")
        }
    } else {
        let hours = secs / 3_600;
        let mins = (secs % 3_600) / 60;
        if mins == 0 {
            format!("~{hours}h")
        } else {
            format!("~{hours}h {mins}m")
        }
    }
}

/// Persistent session form state for the Whole-Game Analysis dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameAnalysisForm {
    pub engine_id: String,
    pub limit_kind: BatchLimitKind,
    pub movetime_text: String,
    pub depth_text: String,
    pub nodes_text: String,
    pub sides: BatchSides,
    pub direction: BatchDirection,
    pub full_game: bool,
    pub start_move_text: String,
    pub end_move_text: String,
    pub follow_board: bool,
    pub emit_eval: bool,
    pub emit_nags: bool,
    pub emit_notes: bool,
    pub emit_variations: bool,
}

impl Default for GameAnalysisForm {
    fn default() -> Self {
        Self {
            engine_id: String::new(),
            limit_kind: BatchLimitKind::MoveTime,
            movetime_text: "1".to_owned(),
            depth_text: "18".to_owned(),
            nodes_text: "10k".to_owned(),
            sides: BatchSides::Both,
            direction: BatchDirection::Auto,
            full_game: true,
            start_move_text: String::new(),
            end_move_text: String::new(),
            follow_board: true,
            emit_eval: true,
            emit_nags: true,
            emit_notes: true,
            emit_variations: true,
        }
    }
}

impl GameAnalysisForm {
    /// Ensure `engine_id` references a configured profile (defaulting to `active_engine` or first).
    pub fn ensure_engine_selected(&mut self, config: &AppConfig) {
        if !self.engine_id.is_empty() && config.engine_by_id(&self.engine_id).is_some() {
            return;
        }
        self.engine_id = config
            .active_engine_profile()
            .or_else(|| config.engines.first())
            .map(|p| p.id.clone())
            .unwrap_or_default();
    }

    /// Select a profile and ensure `Depth` is switched away when the profile is MCTS.
    pub fn select_engine(&mut self, engine_id: String, known_kind: Option<EngineKind>) {
        self.engine_id = engine_id;
        self.clamp_limit_for_kind(known_kind);
    }

    /// Switch away from `Depth` when the selected engine is known to be MCTS.
    pub fn clamp_limit_for_kind(&mut self, known_kind: Option<EngineKind>) {
        if known_kind == Some(EngineKind::Mcts) && self.limit_kind == BatchLimitKind::Depth {
            self.limit_kind = BatchLimitKind::MoveTime;
        }
    }

    /// Active limit text for the currently selected [`BatchLimitKind`].
    #[must_use]
    pub fn active_limit_text(&self) -> &str {
        match self.limit_kind {
            BatchLimitKind::MoveTime => &self.movetime_text,
            BatchLimitKind::Depth => &self.depth_text,
            BatchLimitKind::Nodes => &self.nodes_text,
        }
    }

    /// Update the text field of the currently selected [`BatchLimitKind`].
    pub fn set_active_limit_text(&mut self, text: String) {
        match self.limit_kind {
            BatchLimitKind::MoveTime => self.movetime_text = text,
            BatchLimitKind::Depth => self.depth_text = text,
            BatchLimitKind::Nodes => self.nodes_text = text,
        }
    }

    /// Apply a quick preset index for the currently selected [`BatchLimitKind`].
    pub fn select_limit_preset(&mut self, preset_index: usize) {
        match self.limit_kind {
            BatchLimitKind::MoveTime => {
                if let Some(&(_, ms)) = MOVETIME_PRESETS.get(preset_index) {
                    self.movetime_text = format_movetime_input(ms);
                }
            }
            BatchLimitKind::Depth => {
                if let Some(&(_, depth)) = DEPTH_PRESETS.get(preset_index) {
                    self.depth_text = depth.to_string();
                }
            }
            BatchLimitKind::Nodes => {
                if let Some(&(_, nodes)) = NODES_PRESETS.get(preset_index) {
                    self.nodes_text = format_nodes_input(nodes);
                }
            }
        }
    }

    /// Index of the active preset chip for the current limit kind, or `-1` if custom.
    #[must_use]
    pub fn active_preset_index(&self) -> i32 {
        match self.limit_kind {
            BatchLimitKind::MoveTime => parse_movetime_input(&self.movetime_text)
                .ok()
                .and_then(|ms| MOVETIME_PRESETS.iter().position(|&(_, p)| p == ms))
                .and_then(|i| i32::try_from(i).ok())
                .unwrap_or(-1),
            BatchLimitKind::Depth => parse_depth_input(&self.depth_text)
                .ok()
                .and_then(|d| DEPTH_PRESETS.iter().position(|&(_, p)| p == d))
                .and_then(|i| i32::try_from(i).ok())
                .unwrap_or(-1),
            BatchLimitKind::Nodes => parse_nodes_input(&self.nodes_text)
                .ok()
                .and_then(|n| NODES_PRESETS.iter().position(|&(_, p)| p == n))
                .and_then(|i| i32::try_from(i).ok())
                .unwrap_or(-1),
        }
    }

    /// Validate and parse the per-move limit for `known_kind`.
    pub fn parse_limit(&self, known_kind: Option<EngineKind>) -> Result<BatchLimit, String> {
        let limit = match self.limit_kind {
            BatchLimitKind::MoveTime => {
                BatchLimit::MoveTimeMs(parse_movetime_input(&self.movetime_text)?)
            }
            BatchLimitKind::Depth => {
                if known_kind == Some(EngineKind::Mcts) {
                    return Err(
                        "Depth limit is not supported for MCTS engines; use Time or Nodes"
                            .to_owned(),
                    );
                }
                BatchLimit::Depth(parse_depth_input(&self.depth_text)?)
            }
            BatchLimitKind::Nodes => BatchLimit::Nodes(parse_nodes_input(&self.nodes_text)?),
        };
        if let Some(kind) = known_kind {
            limit.validate_for_kind(kind).map_err(|e| e.to_string())?;
        } else {
            limit.validate_nonzero().map_err(|e| e.to_string())?;
        }
        Ok(limit)
    }

    /// Validate and parse the selected move range.
    pub fn parse_range(&self) -> Result<MoveRange, String> {
        if self.full_game {
            return Ok(MoveRange::all());
        }
        let range = MoveRange {
            start_move: parse_optional_move_number(&self.start_move_text)?,
            end_move: parse_optional_move_number(&self.end_move_text)?,
        };
        range.validate().map_err(|e| e.to_string())?;
        Ok(range)
    }

    /// Build validated [`BatchOptions`] and [`AutoAnnotateOptions`] ready to launch.
    pub fn build_options(
        &self,
        known_kind: Option<EngineKind>,
    ) -> Result<(BatchOptions, AutoAnnotateOptions), String> {
        let range = self.parse_range()?;
        let limit = self.parse_limit(known_kind)?;
        let batch = BatchOptions {
            range,
            sides: self.sides,
            direction: self.direction,
            limit,
            send_new_game: true,
        };
        let annotate = AutoAnnotateOptions {
            emit_eval: self.emit_eval,
            emit_nags: self.emit_nags,
            emit_notes: self.emit_notes,
            emit_variations: self.emit_variations,
            ..AutoAnnotateOptions::default()
        };
        Ok((batch, annotate))
    }

    /// Compute a live preview and validation status for the dialog UI.
    #[must_use]
    pub fn preview(
        &self,
        tree: &GameTree,
        profile: Option<&EngineProfile>,
        known_kind: Option<EngineKind>,
        batch_already_running: bool,
    ) -> GameAnalysisPreview {
        let main_line = tree.main_line();
        let total_plies = main_line.len().saturating_sub(1);
        let first_move = main_line
            .first()
            .and_then(|&id| tree.node(id))
            .map(|n| n.position().fullmoves())
            .unwrap_or(1);
        let last_move = if total_plies == 0 {
            first_move
        } else {
            main_line
                .get(main_line.len().saturating_sub(2))
                .and_then(|&id| tree.node(id))
                .map(|n| n.position().fullmoves())
                .unwrap_or(first_move)
        };

        let subtitle = if total_plies == 0 {
            "Main line · No moves to analyse".to_owned()
        } else {
            let move_span = if first_move == last_move {
                format!("move {first_move}")
            } else {
                format!("moves {first_move}–{last_move}")
            };
            let ply_word = if total_plies == 1 { "ply" } else { "plies" };
            format!("Main line · {move_span} ({total_plies} {ply_word})")
        };

        let hide_depth = known_kind == Some(EngineKind::Mcts);
        let auto_direction_label = match known_kind {
            Some(EngineKind::AlphaBeta) => "Auto (Backwards)".to_owned(),
            Some(EngineKind::Mcts) => "Auto (Forwards)".to_owned(),
            None => "Auto".to_owned(),
        };

        if batch_already_running {
            return GameAnalysisPreview {
                subtitle,
                first_move,
                last_move,
                hide_depth,
                auto_direction_label,
                summary_text: String::new(),
                error_text: "A whole-game analysis is already running. Cancel it first.".to_owned(),
                can_start: false,
            };
        }

        let Some(profile) = profile else {
            return GameAnalysisPreview {
                subtitle,
                first_move,
                last_move,
                hide_depth,
                auto_direction_label,
                summary_text: String::new(),
                error_text: "No engine configured. Add an engine profile in Preferences (Ctrl+,)."
                    .to_owned(),
                can_start: false,
            };
        };

        if profile.path.as_os_str().is_empty() {
            return GameAnalysisPreview {
                subtitle,
                first_move,
                last_move,
                hide_depth,
                auto_direction_label,
                summary_text: String::new(),
                error_text: format!(
                    "Engine \"{}\" has no executable path configured.",
                    profile.display_name()
                ),
                can_start: false,
            };
        }

        let (batch_opts, _) = match self.build_options(known_kind) {
            Ok(opts) => opts,
            Err(err) => {
                return GameAnalysisPreview {
                    subtitle,
                    first_move,
                    last_move,
                    hide_depth,
                    auto_direction_label,
                    summary_text: String::new(),
                    error_text: err,
                    can_start: false,
                };
            }
        };

        let preview_kind = known_kind.unwrap_or(EngineKind::AlphaBeta);
        let plan = match BatchPlan::for_main_line(tree, &batch_opts, preview_kind) {
            Ok(plan) => plan,
            Err(err) => {
                return GameAnalysisPreview {
                    subtitle,
                    first_move,
                    last_move,
                    hide_depth,
                    auto_direction_label,
                    summary_text: String::new(),
                    error_text: err.to_string(),
                    can_start: false,
                };
            }
        };

        if plan.target_moves.is_empty() || plan.steps.is_empty() {
            let reason = if total_plies == 0 {
                "Play or load a game before running whole-game analysis.".to_owned()
            } else {
                "No moves match the selected range and side filter.".to_owned()
            };
            return GameAnalysisPreview {
                subtitle,
                first_move,
                last_move,
                hide_depth,
                auto_direction_label,
                summary_text: String::new(),
                error_text: reason,
                can_start: false,
            };
        }

        let dir_label = match (self.direction, known_kind) {
            (BatchDirection::Auto, None) => "Auto direction",
            (_, _) => match plan.direction {
                ResolvedDirection::Backwards => "Backwards",
                ResolvedDirection::Forwards => "Forwards",
            },
        };
        let pos_word = if plan.steps.len() == 1 {
            "position"
        } else {
            "positions"
        };
        let move_word = if plan.target_moves.len() == 1 {
            "move"
        } else {
            "moves"
        };

        let mut summary = format!(
            "Will analyse {} {pos_word} ({} {move_word} · {dir_label})",
            plan.steps.len(),
            plan.target_moves.len(),
        );
        if let BatchLimit::MoveTimeMs(ms) = batch_opts.limit {
            let est_ms = ms.saturating_mul(plan.steps.len() as u64);
            summary.push_str(&format!(" · {}", format_duration_estimate(est_ms)));
        }

        GameAnalysisPreview {
            subtitle,
            first_move,
            last_move,
            hide_depth,
            auto_direction_label,
            summary_text: summary,
            error_text: String::new(),
            can_start: true,
        }
    }
}

/// Computed UI preview for the Whole-Game Analysis dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameAnalysisPreview {
    pub subtitle: String,
    pub first_move: u32,
    pub last_move: u32,
    pub hide_depth: bool,
    pub auto_direction_label: String,
    pub summary_text: String,
    pub error_text: String,
    pub can_start: bool,
}

/// Result of applying one completed batch position to the game tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BatchAnnotationUpdate {
    pub tree_changed: bool,
    pub summary: AutoAnnotateSummary,
}

/// Tracks completed position analyses during a batch run and streams [`annotate_move`] onto the
/// [`GameTree`] as each move's parent and child positions become available.
#[derive(Debug, Clone)]
pub struct BatchAnnotationTracker {
    plan: BatchPlan,
    options: AutoAnnotateOptions,
    analyses: HashMap<NodeId, PositionAnalysis>,
    finalized_moves: HashSet<NodeId>,
    summary: AutoAnnotateSummary,
}

impl BatchAnnotationTracker {
    #[must_use]
    pub fn new(plan: BatchPlan, options: AutoAnnotateOptions) -> Self {
        Self {
            plan,
            options,
            analyses: HashMap::new(),
            finalized_moves: HashSet::new(),
            summary: AutoAnnotateSummary::default(),
        }
    }

    #[must_use]
    pub const fn plan(&self) -> &BatchPlan {
        &self.plan
    }

    #[must_use]
    pub const fn summary(&self) -> AutoAnnotateSummary {
        self.summary
    }

    /// Record one completed position result and annotate every affected target move whose required
    /// analyses are now available.
    pub fn on_position_completed(
        &mut self,
        tree: &mut GameTree,
        result: &BatchPositionResult,
    ) -> BatchAnnotationUpdate {
        if let Some(analysis) = &result.analysis {
            self.analyses.insert(result.node, analysis.clone());
        }

        let mut tree_changed = false;
        let completed_node = result.node;

        for target in &self.plan.target_moves {
            if target.node != completed_node && target.parent != completed_node {
                continue;
            }
            if !tree.contains(target.node) || !tree.contains(target.parent) {
                continue;
            }

            let parent_analysis = self.analyses.get(&target.parent);
            let child_analysis = self.analyses.get(&target.node);

            if parent_analysis.is_some() && (child_analysis.is_some() || target.child_is_terminal) {
                if let Ok(outcome) = annotate_move(
                    tree,
                    target.node,
                    parent_analysis,
                    child_analysis,
                    &self.options,
                ) {
                    tree_changed = true;
                    if self.finalized_moves.insert(target.node) {
                        record_outcome(&mut self.summary, outcome);
                    }
                }
            } else if target.node == completed_node
                && child_analysis.is_some()
                && parent_analysis.is_none()
                && self.options.emit_eval
                && annotate_move(tree, target.node, None, child_analysis, &self.options).is_ok()
            {
                // Backwards analysis finishes `child` before `parent`: stream `[%eval]` right away;
                // once `parent` finishes on the next step, `annotate_move` idempotently classifies
                // the move and attaches NAG/note/variation.
                tree_changed = true;
            }
        }

        BatchAnnotationUpdate {
            tree_changed,
            summary: self.summary,
        }
    }
}

fn record_outcome(summary: &mut AutoAnnotateSummary, outcome: luft_core::MoveAnnotationOutcome) {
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

/// Compact live tally of classified errors for the batch progress bar (`"?! 2  ? 1  ?? 1"`).
#[must_use]
pub fn format_error_tally(summary: &AutoAnnotateSummary) -> String {
    let mut parts = Vec::with_capacity(3);
    if summary.inaccuracies > 0 {
        parts.push(format!("?! {}", summary.inaccuracies));
    }
    if summary.mistakes > 0 {
        parts.push(format!("? {}", summary.mistakes));
    }
    if summary.blunders > 0 {
        parts.push(format!("?? {}", summary.blunders));
    }
    parts.join("  ")
}

fn format_findings_clause(summary: &AutoAnnotateSummary) -> String {
    let mut parts = Vec::with_capacity(3);
    if summary.inaccuracies > 0 {
        let w = if summary.inaccuracies == 1 {
            "inaccuracy"
        } else {
            "inaccuracies"
        };
        parts.push(format!("{} {w}", summary.inaccuracies));
    }
    if summary.mistakes > 0 {
        let w = if summary.mistakes == 1 {
            "mistake"
        } else {
            "mistakes"
        };
        parts.push(format!("{} {w}", summary.mistakes));
    }
    if summary.blunders > 0 {
        let w = if summary.blunders == 1 {
            "blunder"
        } else {
            "blunders"
        };
        parts.push(format!("{} {w}", summary.blunders));
    }
    if parts.is_empty() {
        "no inaccuracies, mistakes, or blunders".to_owned()
    } else {
        parts.join(", ")
    }
}

/// Format a user-facing status banner message and `is_error` flag for a finished batch run.
#[must_use]
pub fn format_batch_outcome_message(
    outcome: &BatchOutcome,
    summary: &AutoAnnotateSummary,
) -> (String, bool) {
    match outcome {
        BatchOutcome::Completed { completed, .. } => {
            let pos_word = if *completed == 1 {
                "position"
            } else {
                "positions"
            };
            (
                format!(
                    "Game analysis complete ({completed} {pos_word}): {}.",
                    format_findings_clause(summary)
                ),
                false,
            )
        }
        BatchOutcome::Cancelled { completed, total } => {
            if *completed == 0 {
                ("Game analysis cancelled.".to_owned(), false)
            } else {
                (
                    format!(
                        "Game analysis cancelled ({completed}/{total} positions): {}.",
                        format_findings_clause(summary)
                    ),
                    false,
                )
            }
        }
        BatchOutcome::Failed {
            error,
            completed,
            total,
        } => {
            if *completed > 0 {
                (
                    format!("Game analysis failed ({completed}/{total} positions): {error}"),
                    true,
                )
            } else {
                (format!("Game analysis failed: {error}"), true)
            }
        }
    }
}

/// Format a status message summarizing [`luft_core::strip_auto_annotations`].
#[must_use]
pub fn format_strip_summary(summary: &StripAutoAnnotationsSummary) -> String {
    if summary.is_empty() {
        return "No auto-annotations to remove.".to_owned();
    }
    let mut parts = Vec::new();
    if summary.evals_removed > 0 {
        let w = if summary.evals_removed == 1 {
            "eval"
        } else {
            "evals"
        };
        parts.push(format!("{} {w}", summary.evals_removed));
    }
    if summary.nags_removed > 0 {
        let w = if summary.nags_removed == 1 {
            "NAG"
        } else {
            "NAGs"
        };
        parts.push(format!("{} {w}", summary.nags_removed));
    }
    if summary.notes_removed > 0 {
        let w = if summary.notes_removed == 1 {
            "note"
        } else {
            "notes"
        };
        parts.push(format!("{} {w}", summary.notes_removed));
    }
    if summary.variations_removed > 0 {
        let w = if summary.variations_removed == 1 {
            "variation"
        } else {
            "variations"
        };
        parts.push(format!("{} {w}", summary.variations_removed));
    }
    if parts.is_empty() {
        "Removed auto-annotation tags.".to_owned()
    } else {
        format!("Removed auto-annotations ({}).", parts.join(", "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::EngineKindOverride;
    use luft_core::{Eval, Nag, Score, has_auto_annotations};
    use luft_engine::{EngineEvent, SearchAction, SearchConfig, SearchMachine, SearchRequest};

    fn sample_tree() -> GameTree {
        let mut tree = GameTree::new();
        let mut cur = tree.root();
        for uci in ["e2e4", "e7e5", "g1f3", "b8c6", "f1b5", "a7a6"] {
            cur = tree.add_uci_move(cur, uci).expect("legal move");
        }
        tree
    }

    fn sf_profile() -> EngineProfile {
        EngineProfile {
            id: "sf".to_owned(),
            name: "Stockfish".to_owned(),
            path: "/usr/bin/stockfish".into(),
            kind: EngineKindOverride::Auto,
            ..EngineProfile::default()
        }
    }

    fn lc0_profile() -> EngineProfile {
        EngineProfile {
            id: "lc0".to_owned(),
            name: "Lc0".to_owned(),
            path: "/usr/bin/lc0".into(),
            kind: EngineKindOverride::Auto,
            ..EngineProfile::default()
        }
    }

    fn first_search_id() -> luft_engine::SearchId {
        let tree = GameTree::new();
        let mut machine = SearchMachine::new(SearchConfig::default());
        machine.set_desired(
            SearchRequest::for_node(&tree, tree.root(), luft_engine::SearchLimit::Infinite)
                .expect("root"),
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
            .expect("started")
    }

    #[test]
    fn movetime_depth_nodes_and_range_parsers_validate_inputs() {
        assert_eq!(parse_movetime_input("1"), Ok(1_000));
        assert_eq!(parse_movetime_input("0.5s"), Ok(500));
        assert_eq!(parse_movetime_input("250ms"), Ok(250));
        assert_eq!(parse_movetime_input("1.5"), Ok(1_500));
        assert!(parse_movetime_input("").is_err());
        assert!(parse_movetime_input("0").is_err());
        assert!(parse_movetime_input("-2").is_err());
        assert!(parse_movetime_input("abc").is_err());

        assert_eq!(format_movetime_input(1_000), "1");
        assert_eq!(format_movetime_input(500), "0.5");
        assert_eq!(format_movetime_input(250), "250ms");

        assert_eq!(parse_depth_input("18"), Ok(18));
        assert!(parse_depth_input("0").is_err());
        assert!(parse_depth_input("201").is_err());

        assert_eq!(parse_nodes_input("10k"), Ok(10_000));
        assert_eq!(parse_nodes_input("1.5M"), Ok(1_500_000));
        assert!(parse_nodes_input("0").is_err());
        assert!(parse_nodes_input("unlimited").is_err());
        assert!(parse_nodes_input("").is_err());
        assert_eq!(format_nodes_input(10_000), "10k");
        assert_eq!(format_nodes_input(1_000_000), "1M");

        assert_eq!(parse_optional_move_number(""), Ok(None));
        assert_eq!(parse_optional_move_number("12"), Ok(Some(12)));
        assert!(parse_optional_move_number("0").is_err());
        assert!(parse_optional_move_number("-1").is_err());
    }

    #[test]
    fn inferred_kind_hides_depth_for_mcts_and_switches_limit_off_depth() {
        let sf = sf_profile();
        let lc0 = lc0_profile();
        assert_eq!(inferred_engine_kind(&sf, None), None);
        assert_eq!(inferred_engine_kind(&lc0, None), Some(EngineKind::Mcts));

        let mut form = GameAnalysisForm {
            limit_kind: BatchLimitKind::Depth,
            ..GameAnalysisForm::default()
        };
        form.select_engine("lc0".to_owned(), inferred_engine_kind(&lc0, None));
        assert_eq!(form.limit_kind, BatchLimitKind::MoveTime);

        let tree = sample_tree();
        let preview = form.preview(&tree, Some(&lc0), Some(EngineKind::Mcts), false);
        assert!(preview.hide_depth);
        assert_eq!(preview.auto_direction_label, "Auto (Forwards)");
        assert!(preview.can_start);
        assert!(preview.summary_text.contains("Forwards"));
        assert!(preview.summary_text.contains("7 positions (6 moves"));

        // Explicit Depth rejected for MCTS even if forced into form.
        form.limit_kind = BatchLimitKind::Depth;
        let bad = form.preview(&tree, Some(&lc0), Some(EngineKind::Mcts), false);
        assert!(!bad.can_start);
        assert!(bad.error_text.contains("MCTS"));
    }

    #[test]
    fn preview_reflects_range_sides_direction_and_empty_filters() {
        let tree = sample_tree();
        let sf = sf_profile();
        let mut form = GameAnalysisForm {
            full_game: false,
            start_move_text: "2".to_owned(),
            end_move_text: "3".to_owned(),
            sides: BatchSides::White,
            ..GameAnalysisForm::default()
        };
        let preview = form.preview(&tree, Some(&sf), Some(EngineKind::AlphaBeta), false);
        assert!(preview.can_start);
        assert!(!preview.hide_depth);
        assert_eq!(preview.auto_direction_label, "Auto (Backwards)");
        // Moves 2. Nf3 and 3. Bb5 -> 2 moves, 4 positions (parent+child for each).
        assert!(
            preview.summary_text.contains("4 positions (2 moves"),
            "{}",
            preview.summary_text
        );

        // Out-of-bounds range disables Start with a clear message.
        form.start_move_text = "50".to_owned();
        form.end_move_text = "60".to_owned();
        let empty = form.preview(&tree, Some(&sf), Some(EngineKind::AlphaBeta), false);
        assert!(!empty.can_start);
        assert!(empty.error_text.contains("No moves match"));

        // Inverted range reports validation error.
        form.start_move_text = "5".to_owned();
        form.end_move_text = "2".to_owned();
        let inverted = form.preview(&tree, Some(&sf), Some(EngineKind::AlphaBeta), false);
        assert!(!inverted.can_start);
        assert!(inverted.error_text.contains("invalid move range"));
    }

    #[test]
    fn streaming_tracker_annotates_backwards_and_terminal_checkmate_without_double_counting() {
        // Fool's mate: 1. f3 e5 2. g4 Qh4#
        let mut tree = GameTree::new();
        let f3 = tree.add_uci_move(tree.root(), "f2f3").expect("f3");
        let e5 = tree.add_uci_move(f3, "e7e5").expect("e5");
        let g4 = tree.add_uci_move(e5, "g2g4").expect("g4");
        let _qh4 = tree.add_uci_move(g4, "d8h4").expect("qh4#");

        let opts = BatchOptions::default();
        let plan = BatchPlan::for_main_line(&tree, &opts, EngineKind::AlphaBeta).expect("plan");
        // Backwards order: g4, e5, f3, root (qh4# is terminal and skipped).
        assert_eq!(plan.steps.len(), 4);
        assert_eq!(plan.steps[0].node, g4);
        let search = first_search_id();

        let mut tracker = BatchAnnotationTracker::new(plan, AutoAnnotateOptions::default());
        let make_res = |node: NodeId, score: Score, pv: &[&str]| BatchPositionResult {
            node,
            search,
            analysis: Some(PositionAnalysis {
                eval: Eval {
                    score: Some(score),
                    ..Eval::default()
                },
                best_pv: pv.iter().map(|s| (*s).to_owned()).collect(),
            }),
            best_move: pv.first().map(|s| (*s).to_owned()),
            depth: Some(12),
            nodes: Some(50_000),
        };

        // 1) g4 completes first: streams [%eval] onto g4 AND immediately finalizes terminal qh4#.
        let u1 = tracker.on_position_completed(
            &mut tree,
            &make_res(
                g4,
                Score::Mate {
                    winner: luft_core::Color::Black,
                    moves: 1,
                },
                &["d8h4"],
            ),
        );
        assert!(u1.tree_changed);
        assert_eq!(
            tree.node(g4).expect("g4").annotations().eval.as_deref(),
            Some("#-1")
        );
        assert_eq!(u1.summary.annotated_moves, 1); // qh4# finalized (played best mate)
        assert_eq!(u1.summary.blunders, 0);

        // 2) e5 completes: now g4 has both parent (e5) and child (g4) -> classified as Blunder (??)
        //    with best-line variation `2. d4` inserted as sibling of g4.
        let u2 = tracker.on_position_completed(&mut tree, &make_res(e5, Score::Cp(-20), &["d2d4"]));
        assert!(u2.tree_changed);
        assert_eq!(
            tree.node(g4).expect("g4").annotations().move_nag(),
            Some(Nag::BLUNDER)
        );
        assert!(
            tree.node(g4)
                .expect("g4")
                .annotations()
                .comment
                .contains("Blunder. d4 was best.")
        );
        assert_eq!(tree.node(e5).expect("e5").children().len(), 2);
        assert_eq!(u2.summary.blunders, 1);
        assert_eq!(u2.summary.variations_added, 1);
        assert!(has_auto_annotations(&tree));

        let (msg, is_err) = format_batch_outcome_message(
            &BatchOutcome::Completed {
                completed: 4,
                total: 4,
            },
            &u2.summary,
        );
        assert!(!is_err);
        assert!(msg.contains("4 positions"));
        assert!(msg.contains("1 blunder"));
        assert_eq!(format_error_tally(&u2.summary), "?? 1");
    }
}

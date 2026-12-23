//! Minimal TOML configuration loader and saver for Luft.
//!
//! Stores Luft's settings in one versioned TOML file at the standard OS config
//! location (`directories::ProjectDirs`, e.g. `~/.config/luft/config.toml` on
//! Linux), with an optional `LUFT_CONFIG` environment variable override.
//!
//! Broken or unreadable config files never crash Luft: startup falls back to
//! safe defaults with a clear warning without modifying the user's file, and
//! any later save backs up the broken file to `config.toml.bak` first before
//! replacing it safely (`atomic_write.rs`, which also follows symbolic links).
//!
//! Runtime changes (e.g. the Engine menu's profile switch) re-read the file and patch only
//! the changed key via `toml_edit` ([`patch_config_file`]), so comments and edits made while
//! Luft is running are never overwritten.

use std::collections::{BTreeMap, HashSet};
use std::ffi::OsString;
use std::fmt;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result};
use directories::ProjectDirs;
use luft_core::{Color, EngineKind, Move};
use serde::{Deserialize, Serialize};

use crate::animation::DEFAULT_MOVE_ANIMATION_DURATION;
use crate::arrows::{ArrowLabel, ArrowOptions, ArrowStyle, KnightArrowStyle};
use crate::atomic_write::write_atomically;
use crate::eval_bar::EvalBarSide;
use crate::keymap::Keymap;
use crate::themes::{DEFAULT_BOARD_THEME, DEFAULT_PIECE_SET};

/// Current persisted TOML configuration schema version.
pub const CONFIG_SCHEMA_VERSION: u32 = 1;
/// Environment variable overriding the default OS config file path.
pub const CONFIG_PATH_ENV: &str = "LUFT_CONFIG";

/// Default main window width in logical pixels (matches `MainWindow` in `main.slint`).
pub const DEFAULT_WINDOW_WIDTH: u32 = 1020;
/// Default main window height in logical pixels (matches `MainWindow` in `main.slint`).
pub const DEFAULT_WINDOW_HEIGHT: u32 = 700;
/// Minimum allowed main window width in logical pixels.
pub const MIN_WINDOW_WIDTH: u32 = 640;
/// Minimum allowed main window height in logical pixels.
pub const MIN_WINDOW_HEIGHT: u32 = 420;
/// Maximum allowed main window width in logical pixels.
pub const MAX_WINDOW_WIDTH: u32 = 16_384;
/// Maximum allowed main window height in logical pixels.
pub const MAX_WINDOW_HEIGHT: u32 = 16_384;
/// Minimum side panel width in logical pixels (matches `min-panel-width` in `main.slint`).
pub const MIN_PANEL_WIDTH: u32 = 260;

/// Manual engine kind override stored in an [`EngineProfile`].
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EngineKindOverride {
    /// Detect classical alpha-beta vs MCTS automatically from UCI `id name`.
    #[default]
    Auto,
    /// Force alpha-beta handling (Stockfish-style `multipv`).
    AlphaBeta,
    /// Force MCTS handling (Lc0/Leela/Ceres-style `VerboseMoveStats` / visit count `N`).
    Mcts,
}

impl EngineKindOverride {
    /// Every override choice in Preferences order.
    pub const ALL: [Self; 3] = [Self::Auto, Self::AlphaBeta, Self::Mcts];

    /// Human-readable Preferences label.
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::AlphaBeta => "Alpha-Beta",
            Self::Mcts => "MCTS (Lc0)",
        }
    }

    /// Serialized TOML value matching `#[serde(rename_all = "snake_case")]`.
    #[must_use]
    pub const fn as_toml_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::AlphaBeta => "alpha_beta",
            Self::Mcts => "mcts",
        }
    }

    /// Forced engine kind for [`luft_core::detect_engine_kind`], or `None` to auto-detect.
    #[must_use]
    pub fn forced_kind(self) -> Option<EngineKind> {
        match self {
            Self::Auto => None,
            Self::AlphaBeta => Some(EngineKind::AlphaBeta),
            Self::Mcts => Some(EngineKind::Mcts),
        }
    }
}

/// Native TOML value for a UCI `setoption` entry (`bool`, `i64`, or `String`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum UciOptionValue {
    Bool(bool),
    Int(i64),
    String(String),
}

impl UciOptionValue {
    /// Format this typed value as the literal string sent after `setoption name <k> value`.
    pub fn to_uci_value(&self) -> String {
        match self {
            Self::Bool(b) => if *b { "true" } else { "false" }.to_string(),
            Self::Int(n) => n.to_string(),
            Self::String(s) => s.clone(),
        }
    }
}

impl fmt::Display for UciOptionValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Bool(b) => f.write_str(if *b { "true" } else { "false" }),
            Self::Int(n) => write!(f, "{n}"),
            Self::String(s) => f.write_str(s),
        }
    }
}

impl From<bool> for UciOptionValue {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

impl From<i64> for UciOptionValue {
    fn from(value: i64) -> Self {
        Self::Int(value)
    }
}

impl From<String> for UciOptionValue {
    fn from(value: String) -> Self {
        Self::String(value)
    }
}

impl From<&str> for UciOptionValue {
    fn from(value: &str) -> Self {
        Self::String(value.to_string())
    }
}

/// Persisted configuration for one UCI engine binary (Stockfish, Lc0, etc.).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EngineProfile {
    /// Stable profile identifier referenced by [`AppConfig::active_engine`].
    pub id: String,
    /// Human-readable display label shown in the engine switcher and Preferences.
    pub name: String,
    /// Path to the UCI engine executable.
    pub path: PathBuf,
    /// Extra command-line arguments passed when launching the engine binary.
    pub args: Vec<String>,
    /// Automatic or forced engine kind (`auto`, `alpha_beta`, `mcts`).
    pub kind: EngineKindOverride,
    /// Whether Luft applies Nibbler-style analysis UCI defaults (`UCI_ShowWDL`, `Contempt=0`, etc.).
    pub nibbler_defaults: bool,
    /// Optional per-position node limit (`None` or `Some(0)` means unlimited).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_limit: Option<u64>,
    /// User-configured UCI option overrides (`setoption name <key> value <val>`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub uci_options: BTreeMap<String, UciOptionValue>,
}

impl Default for EngineProfile {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            path: PathBuf::new(),
            args: Vec::new(),
            kind: EngineKindOverride::Auto,
            nibbler_defaults: true,
            node_limit: None,
            uci_options: BTreeMap::new(),
        }
    }
}

impl EngineProfile {
    /// Effective positive node limit, treating `Some(0)` as unlimited (`None`).
    pub fn effective_node_limit(&self) -> Option<u64> {
        self.node_limit.filter(|&nodes| nodes > 0)
    }

    /// The profile's UCI options as (name, value) pairs for the engine.
    pub fn uci_option_values(&self) -> Vec<(String, String)> {
        self.uci_options
            .iter()
            .map(|(name, value)| (name.clone(), value.to_uci_value()))
            .collect()
    }

    /// Best non-empty display label for UI lists (`name` -> `id` -> executable filename -> `"Engine"`).
    pub fn display_name(&self) -> &str {
        if !self.name.trim().is_empty() {
            self.name.trim()
        } else if !self.id.trim().is_empty() {
            self.id.trim()
        } else {
            self.path
                .file_name()
                .and_then(|s| s.to_str())
                .filter(|s| !s.is_empty())
                .unwrap_or("Engine")
        }
    }
}

/// Perspective used when formatting engine scores in the analysis panel and arrow labels.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScorePov {
    /// Positive scores always mean White is better (eval bar always uses White vs Black).
    #[default]
    White,
    /// Positive scores mean the side to move in the displayed position is better.
    SideToMove,
}

impl ScorePov {
    /// Every POV option in Preferences order.
    pub const ALL: [Self; 2] = [Self::White, Self::SideToMove];

    /// Human-readable Preferences label.
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::White => "White",
            Self::SideToMove => "Side to move",
        }
    }

    /// Serialized TOML value matching `#[serde(rename_all = "snake_case")]`.
    #[must_use]
    pub const fn as_toml_str(self) -> &'static str {
        match self {
            Self::White => "white",
            Self::SideToMove => "side_to_move",
        }
    }

    /// Concrete display colour for a position where `side_to_move` is to play.
    #[must_use]
    pub const fn display_color(self, side_to_move: Color) -> Color {
        match self {
            Self::White => Color::White,
            Self::SideToMove => side_to_move,
        }
    }
}

/// Configured default placement of the evaluation bar (`[general].eval_bar`).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvalBarPlacement {
    #[default]
    Left,
    Right,
    Hidden,
}

impl EvalBarPlacement {
    /// Every placement option in Preferences order.
    pub const ALL: [Self; 3] = [Self::Left, Self::Right, Self::Hidden];

    /// Human-readable Preferences label.
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::Left => "Left",
            Self::Right => "Right",
            Self::Hidden => "Hidden",
        }
    }

    /// Serialized TOML value matching `#[serde(rename_all = "snake_case")]`.
    #[must_use]
    pub const fn as_toml_str(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Right => "right",
            Self::Hidden => "hidden",
        }
    }

    /// Initial `(visible, side)` pair for [`crate::AppState`].
    #[must_use]
    pub const fn to_view_state(self) -> (bool, EvalBarSide) {
        match self {
            Self::Left => (true, EvalBarSide::Left),
            Self::Right => (true, EvalBarSide::Right),
            Self::Hidden => (false, EvalBarSide::Left),
        }
    }
}

/// Placement of the passive ECO opening strip in the right panel (`[general].opening_name_position`).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OpeningNamePosition {
    /// Directly above the scrollable move list (below the analysis panel).
    #[default]
    AboveMoves,
    /// Directly below the scrollable move list (above the eval graph / comment editor).
    BelowMoves,
}

impl OpeningNamePosition {
    /// Every position choice in Preferences / View menu order.
    pub const ALL: [Self; 2] = [Self::AboveMoves, Self::BelowMoves];

    /// Human-readable Preferences and View menu label.
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::AboveMoves => "Above Moves",
            Self::BelowMoves => "Below Moves",
        }
    }

    /// Serialized TOML value matching `#[serde(rename_all = "snake_case")]`.
    #[must_use]
    pub const fn as_toml_str(self) -> &'static str {
        match self {
            Self::AboveMoves => "above_moves",
            Self::BelowMoves => "below_moves",
        }
    }
}

/// `[general]` section: score display perspective, default eval-bar placement,
/// player lines, passive ECO opening name display, mouse scroll-wheel move navigation, fast image paste mode, and
/// the unsaved changes prompt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GeneralConfig {
    pub score_pov: ScorePov,
    pub eval_bar: EvalBarPlacement,
    /// Show players, result, and clocks above and below the board (default: `true`).
    pub show_players: bool,
    /// Show the passive offline ECO opening name strip in the right panel (default: `true`).
    pub show_opening_name: bool,
    /// Placement of the opening name strip relative to the move list (default: `above_moves`).
    pub opening_name_position: OpeningNamePosition,
    /// Scroll down/up over the board to step to next/previous played move (default: `true`).
    pub scroll_wheel_navigation: bool,
    /// Load high-confidence recognized chessboard images straight onto the main board,
    /// falling back to the Board Editor when uncertain (default: `false`).
    pub fast_image_paste: bool,
    /// Ask about unsaved changes before closing the main window (default: `false`).
    pub confirm_unsaved: bool,
}

impl Default for GeneralConfig {
    fn default() -> Self {
        Self {
            score_pov: ScorePov::default(),
            eval_bar: EvalBarPlacement::default(),
            show_players: true,
            show_opening_name: true,
            opening_name_position: OpeningNamePosition::default(),
            scroll_wheel_navigation: true,
            fast_image_paste: false,
            confirm_unsaved: false,
        }
    }
}

/// `[analysis]` section: engine arrows, visual styles, arrowhead labels, colour/filter thresholds,
/// Lc0 stats visibility, and default per-position node limit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AnalysisConfig {
    pub show_arrows: bool,
    pub arrow_style: ArrowStyle,
    pub knight_arrows: KnightArrowStyle,
    pub arrow_label: ArrowLabel,
    pub show_next_move_arrow: bool,
    pub show_lc0_stats: bool,
    pub arrow_good_loss: f64,
    pub arrow_bad_loss: f64,
    pub arrow_min_visit_share: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_node_limit: Option<u64>,
}

impl Default for AnalysisConfig {
    fn default() -> Self {
        let arrows = ArrowOptions::default();
        Self {
            show_arrows: true,
            arrow_style: ArrowStyle::default(),
            knight_arrows: KnightArrowStyle::default(),
            arrow_label: ArrowLabel::default(),
            show_next_move_arrow: false,
            show_lc0_stats: false,
            arrow_good_loss: arrows.good_max_loss,
            arrow_bad_loss: arrows.bad_max_loss,
            arrow_min_visit_share: arrows.mcts_min_visit_share,
            default_node_limit: None,
        }
    }
}

impl AnalysisConfig {
    /// Effective positive default node limit, treating `Some(0)` as unlimited (`None`).
    #[must_use]
    pub fn effective_default_node_limit(&self) -> Option<u64> {
        self.default_node_limit.filter(|&nodes| nodes > 0)
    }

    /// Build [`ArrowOptions`] from the configured thresholds and optional played move.
    #[must_use]
    pub fn arrow_options(&self, next_move: Option<Move>) -> ArrowOptions {
        ArrowOptions {
            mcts_min_visit_share: self.arrow_min_visit_share,
            alpha_beta_max_arrows: None,
            good_max_loss: self.arrow_good_loss,
            bad_max_loss: self.arrow_bad_loss,
            next_move,
        }
    }
}

/// Coordinate display mode for the chess board (`[board].coordinates`).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BoardCoordinates {
    /// Draw rank/file labels inside the edge squares (lichess default).
    #[default]
    Inside,
    /// Draw rank/file labels in a slim rim outside the left and bottom board edges.
    Outside,
    /// Hide board coordinate labels.
    None,
}

impl BoardCoordinates {
    /// Every coordinate option in Preferences order.
    pub const ALL: [Self; 3] = [Self::Inside, Self::Outside, Self::None];

    /// Human-readable Preferences label.
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::Inside => "Inside",
            Self::Outside => "Outside",
            Self::None => "Hidden",
        }
    }

    /// Serialized TOML value matching `#[serde(rename_all = "snake_case")]`.
    #[must_use]
    pub const fn as_toml_str(self) -> &'static str {
        match self {
            Self::Inside => "inside",
            Self::Outside => "outside",
            Self::None => "none",
        }
    }
}

/// Piece move glide animation speed (`[board].move_animation`).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MoveAnimation {
    /// Disable piece glide animations (instant snap on every move).
    Off,
    /// Fast snappy glide (70 ms).
    Fast,
    /// Balanced crisp glide (100 ms, default).
    #[default]
    Normal,
    /// Slightly softer glide (150 ms).
    Smooth,
}

impl MoveAnimation {
    /// Every animation speed preset in Preferences order.
    pub const ALL: [Self; 4] = [Self::Off, Self::Fast, Self::Normal, Self::Smooth];

    /// Human-readable Preferences label.
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Fast => "Fast",
            Self::Normal => "Normal",
            Self::Smooth => "Smooth",
        }
    }

    /// Serialized TOML value matching `#[serde(rename_all = "snake_case")]`.
    #[must_use]
    pub const fn as_toml_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Fast => "fast",
            Self::Normal => "normal",
            Self::Smooth => "smooth",
        }
    }

    /// Glide duration for single-ply board transitions (`Duration::ZERO` disables animations).
    #[must_use]
    pub const fn duration(self) -> Duration {
        match self {
            Self::Off => Duration::ZERO,
            Self::Fast => Duration::from_millis(70),
            Self::Normal => DEFAULT_MOVE_ANIMATION_DURATION,
            Self::Smooth => Duration::from_millis(150),
        }
    }
}

/// `[board]` section: piece set (`pieces/<id>/`), board theme (`boards/<id>.toml`),
/// coordinate placement, square highlight toggles, and piece move animation speed.
/// Unknown asset ids fall back at startup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BoardConfig {
    pub pieces: String,
    pub theme: String,
    pub coordinates: BoardCoordinates,
    pub highlight_last_move: bool,
    pub highlight_check: bool,
    pub show_legal_moves: bool,
    pub move_animation: MoveAnimation,
}

impl Default for BoardConfig {
    fn default() -> Self {
        Self {
            pieces: DEFAULT_PIECE_SET.to_owned(),
            theme: DEFAULT_BOARD_THEME.to_owned(),
            coordinates: BoardCoordinates::default(),
            highlight_last_move: true,
            highlight_check: true,
            show_legal_moves: true,
            move_animation: MoveAnimation::default(),
        }
    }
}

/// `[window]` section: persisted main window size (in logical pixels), maximized state, and side
/// panel width.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowConfig {
    /// Window width in logical pixels (`None` uses [`DEFAULT_WINDOW_WIDTH`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    /// Window height in logical pixels (`None` uses [`DEFAULT_WINDOW_HEIGHT`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    /// Whether the main window was maximized.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub maximized: bool,
    /// Side panel width chosen by dragging the divider, in logical pixels (`None` = automatic).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub panel_width: Option<u32>,
}

impl WindowConfig {
    /// True when no custom window geometry, maximized state, or panel width is recorded.
    #[must_use]
    pub const fn is_default(&self) -> bool {
        self.width.is_none()
            && self.height.is_none()
            && !self.maximized
            && self.panel_width.is_none()
    }

    /// Effective `(width, height)` in logical pixels, falling back to defaults for missing sides.
    #[must_use]
    pub const fn effective_size(&self) -> (u32, u32) {
        let width = match self.width {
            Some(w) => w,
            None => DEFAULT_WINDOW_WIDTH,
        };
        let height = match self.height {
            Some(h) => h,
            None => DEFAULT_WINDOW_HEIGHT,
        };
        (width, height)
    }

    /// True if both configs restore the exact same window size, maximized state, and panel width.
    #[must_use]
    pub fn effective_matches(&self, other: &Self) -> bool {
        self.effective_size() == other.effective_size()
            && self.maximized == other.maximized
            && self.panel_width == other.panel_width
    }

    fn normalize(&mut self, warnings: &mut Vec<String>) {
        if let Some(w) = self.width {
            let clamped = w.clamp(MIN_WINDOW_WIDTH, MAX_WINDOW_WIDTH);
            if clamped != w {
                warnings.push(format!(
                    "`window.width` ({w}) was out of range {MIN_WINDOW_WIDTH}..={MAX_WINDOW_WIDTH}; clamped to {clamped}"
                ));
                self.width = Some(clamped);
            }
        }
        if let Some(h) = self.height {
            let clamped = h.clamp(MIN_WINDOW_HEIGHT, MAX_WINDOW_HEIGHT);
            if clamped != h {
                warnings.push(format!(
                    "`window.height` ({h}) was out of range {MIN_WINDOW_HEIGHT}..={MAX_WINDOW_HEIGHT}; clamped to {clamped}"
                ));
                self.height = Some(clamped);
            }
        }
        if let Some(w) = self.panel_width {
            let clamped = w.clamp(MIN_PANEL_WIDTH, MAX_WINDOW_WIDTH);
            if clamped != w {
                warnings.push(format!(
                    "`window.panel_width` ({w}) was out of range {MIN_PANEL_WIDTH}..={MAX_WINDOW_WIDTH}; clamped to {clamped}"
                ));
                self.panel_width = Some(clamped);
            }
        }
    }
}

/// Top-level persisted Luft configuration (`config.toml`).
///
/// Uses `#[serde(default)]` so partial hand-edited files load cleanly and future
/// sections (`[keymap]`, etc.) can be added without breaking existing user configs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    /// Config schema version (`CONFIG_SCHEMA_VERSION`).
    pub version: u32,
    /// Optional `id` of the currently selected [`EngineProfile`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_engine: Option<String>,
    /// Main window geometry (`[window]`).
    #[serde(default, skip_serializing_if = "WindowConfig::is_default")]
    pub window: WindowConfig,
    /// General preferences (`[general]`).
    pub general: GeneralConfig,
    /// Board look (`[board]`).
    pub board: BoardConfig,
    /// Analysis & arrow preferences (`[analysis]`).
    pub analysis: AnalysisConfig,
    /// User shortcut overrides (`[shortcuts]`), storing only differences from defaults.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub shortcuts: BTreeMap<String, String>,
    /// Configured UCI engine profiles.
    #[serde(default)]
    pub engines: Vec<EngineProfile>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            version: CONFIG_SCHEMA_VERSION,
            active_engine: None,
            window: WindowConfig::default(),
            general: GeneralConfig::default(),
            board: BoardConfig::default(),
            analysis: AnalysisConfig::default(),
            shortcuts: BTreeMap::new(),
            engines: Vec::new(),
        }
    }
}

impl AppConfig {
    /// Look up an engine profile by its stable `id`.
    pub fn engine_by_id(&self, id: &str) -> Option<&EngineProfile> {
        self.engines.iter().find(|engine| engine.id == id)
    }

    /// Mint a unique profile `id` derived from `base` (e.g. `"engine"`, `"engine-2"`).
    #[must_use]
    pub fn next_engine_id(&self, base: &str) -> String {
        let slug = slugify_id(base);
        let root = if slug.is_empty() {
            "engine".to_owned()
        } else {
            slug
        };
        if self.engine_by_id(&root).is_none() {
            return root;
        }
        let mut suffix = 2usize;
        loop {
            let candidate = format!("{root}-{suffix}");
            if self.engine_by_id(&candidate).is_none() {
                return candidate;
            }
            suffix += 1;
        }
    }

    /// Return the active engine profile, falling back to the first profile if none is pinned.
    pub fn active_engine_profile(&self) -> Option<&EngineProfile> {
        if let Some(id) = self.active_engine.as_deref()
            && let Some(profile) = self.engine_by_id(id)
        {
            return Some(profile);
        }
        self.engines.first()
    }

    /// Effective per-position node limit for `profile`: the profile's own `node_limit` if set
    /// (`Some(0)` = explicitly unlimited), else `[analysis].default_node_limit`.
    #[must_use]
    pub fn effective_node_limit_for(&self, profile: &EngineProfile) -> Option<u64> {
        match profile.node_limit {
            Some(0) => None,
            Some(nodes) => Some(nodes),
            None => self.analysis.effective_default_node_limit(),
        }
    }

    /// Repair minor metadata inconsistencies in-memory and return any non-fatal warnings.
    pub fn normalize(&mut self) -> Vec<String> {
        let mut warnings = Vec::new();

        if self.version == 0 {
            self.version = CONFIG_SCHEMA_VERSION;
        } else if self.version > CONFIG_SCHEMA_VERSION {
            warnings.push(format!(
                "config version {} is newer than supported version {}; loading best-effort",
                self.version, CONFIG_SCHEMA_VERSION
            ));
        }

        let board_defaults = BoardConfig::default();
        self.window.normalize(&mut warnings);
        if self.board.pieces.trim().is_empty() {
            self.board.pieces = board_defaults.pieces;
        }
        if self.board.theme.trim().is_empty() {
            self.board.theme = board_defaults.theme;
        }

        let analysis_defaults = AnalysisConfig::default();
        normalize_unit_float(
            &mut self.analysis.arrow_good_loss,
            analysis_defaults.arrow_good_loss,
            "analysis.arrow_good_loss",
            &mut warnings,
        );
        normalize_unit_float(
            &mut self.analysis.arrow_bad_loss,
            analysis_defaults.arrow_bad_loss,
            "analysis.arrow_bad_loss",
            &mut warnings,
        );
        if self.analysis.arrow_bad_loss < self.analysis.arrow_good_loss {
            warnings.push(format!(
                "`analysis.arrow_bad_loss` ({:.4}) was below `arrow_good_loss` ({:.4}); raised to match",
                self.analysis.arrow_bad_loss, self.analysis.arrow_good_loss
            ));
            self.analysis.arrow_bad_loss = self.analysis.arrow_good_loss;
        }
        normalize_unit_float(
            &mut self.analysis.arrow_min_visit_share,
            analysis_defaults.arrow_min_visit_share,
            "analysis.arrow_min_visit_share",
            &mut warnings,
        );

        let mut used_ids = HashSet::new();
        for (idx, engine) in self.engines.iter_mut().enumerate() {
            let trimmed_id = engine.id.trim().to_string();
            let base_id = if !trimmed_id.is_empty() {
                trimmed_id
            } else {
                let candidate = slugify_id(engine.display_name());
                let fallback = if candidate.is_empty() {
                    format!("engine-{}", idx + 1)
                } else {
                    candidate
                };
                warnings.push(format!(
                    "engine #{} was missing `id`; assigned `{fallback}`",
                    idx + 1
                ));
                fallback
            };

            let mut final_id = base_id.clone();
            let mut suffix = 2usize;
            while !used_ids.insert(final_id.clone()) {
                final_id = format!("{base_id}-{suffix}");
                suffix += 1;
            }
            if final_id != engine.id {
                if !engine.id.trim().is_empty() && final_id != base_id {
                    warnings.push(format!(
                        "duplicate engine id `{base_id}`; disambiguated to `{final_id}`"
                    ));
                }
                engine.id = final_id;
            }

            if engine.name.trim().is_empty() {
                engine.name = engine.display_name().to_string();
            }
        }

        if let Some(active) = self.active_engine.as_deref()
            && self.engine_by_id(active).is_none()
        {
            warnings.push(format!(
                "`active_engine = \"{active}\"` does not match any configured engine"
            ));
            self.active_engine = self.engines.first().map(|e| e.id.clone());
        }

        if !self.shortcuts.is_empty() {
            let (_, shortcut_warnings) = Keymap::from_overrides(&self.shortcuts);
            warnings.extend(shortcut_warnings);
        }

        warnings
    }
}

/// Outcome of loading Luft's TOML config from disk.
#[derive(Debug, Clone, PartialEq)]
pub struct ConfigLoadResult {
    pub config: AppConfig,
    pub path: PathBuf,
    /// Non-fatal warning message to surface in the UI/logs if the file was broken or repaired.
    pub warning: Option<String>,
    /// True if the existing config file on disk failed to parse and must be backed up to
    /// `config.toml.bak` before any later save overwrites it.
    pub broken_file_on_disk: bool,
}

/// UI-thread handle holding the loaded [`AppConfig`], its resolved disk path, and backup state.
#[derive(Debug, Clone, PartialEq)]
pub struct ConfigStore {
    config: AppConfig,
    path: PathBuf,
    broken_file_on_disk: bool,
    startup_warning: Option<String>,
}

impl ConfigStore {
    /// Load Luft's config from the resolved OS config path (or `LUFT_CONFIG` override),
    /// always succeeding by falling back to defaults with a warning on any error.
    pub fn load() -> Self {
        Self::from_load_result(load_config())
    }

    /// Load Luft's config from an explicit file `path`, falling back to defaults on any error.
    pub fn load_from_path(path: PathBuf) -> Self {
        Self::from_load_result(load_config_from_path(&path))
    }

    /// Create an in-memory default store targeting `path` without touching the filesystem.
    pub fn in_memory(path: PathBuf) -> Self {
        Self {
            config: AppConfig::default(),
            path,
            broken_file_on_disk: false,
            startup_warning: None,
        }
    }

    fn from_load_result(result: ConfigLoadResult) -> Self {
        Self {
            config: result.config,
            path: result.path,
            broken_file_on_disk: result.broken_file_on_disk,
            startup_warning: result.warning,
        }
    }

    pub const fn config(&self) -> &AppConfig {
        &self.config
    }

    pub fn config_mut(&mut self) -> &mut AppConfig {
        &mut self.config
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub const fn broken_file_on_disk(&self) -> bool {
        self.broken_file_on_disk
    }

    pub fn startup_warning(&self) -> Option<&str> {
        self.startup_warning.as_deref()
    }

    /// Persist `self.config` to `self.path`, backing up any previously unparseable file to `.bak` first.
    ///
    /// Returns `Ok(Some(backup_path))` when a broken file was backed up before saving.
    pub fn save(&mut self) -> Result<Option<PathBuf>> {
        let backup = save_config_to_path(&self.path, &self.config, self.broken_file_on_disk)?;
        self.broken_file_on_disk = false;
        Ok(backup)
    }

    /// Patch the file on disk via [`patch_config_file`] and update `broken_file_on_disk`.
    fn patch(&mut self, edit: impl FnOnce(&mut toml_edit::DocumentMut)) -> Result<Option<PathBuf>> {
        let (backup, still_broken) =
            patch_config_file(&self.path, &self.config, self.broken_file_on_disk, edit)?;
        self.broken_file_on_disk = still_broken;
        Ok(backup)
    }

    /// Select `id` as the active engine in memory and persist only `active_engine` to disk.
    ///
    /// The file is re-read and patched in place, so comments, formatting, unknown keys, and
    /// edits made while Luft is running survive. See [`patch_config_file`] for edge cases.
    pub fn set_active_engine(&mut self, id: &str) -> Result<Option<PathBuf>> {
        self.config.active_engine = Some(id.to_owned());
        self.patch(|doc| {
            set_value_keeping_decor(doc, "active_engine", id);
        })
    }

    /// Set `[window]` geometry (clamped to valid logical pixel bounds) and persist it in place.
    pub fn set_window_geometry(&mut self, mut geometry: WindowConfig) -> Result<Option<PathBuf>> {
        let mut ignored_warnings = Vec::new();
        geometry.normalize(&mut ignored_warnings);
        self.config.window = geometry;
        self.patch(|doc| {
            if let Some(width) = geometry.width {
                set_table_value_keeping_decor(doc, "window", "width", i64::from(width));
            } else {
                remove_table_key(doc, "window", "width");
            }
            if let Some(height) = geometry.height {
                set_table_value_keeping_decor(doc, "window", "height", i64::from(height));
            } else {
                remove_table_key(doc, "window", "height");
            }
            if geometry.maximized {
                set_table_value_keeping_decor(doc, "window", "maximized", true);
            } else {
                remove_table_key(doc, "window", "maximized");
            }
            if let Some(panel_width) = geometry.panel_width {
                set_table_value_keeping_decor(doc, "window", "panel_width", i64::from(panel_width));
            } else {
                remove_table_key(doc, "window", "panel_width");
            }
        })
    }

    /// Set `[general].score_pov` and persist it in place.
    pub fn set_score_pov(&mut self, pov: ScorePov) -> Result<Option<PathBuf>> {
        self.config.general.score_pov = pov;
        self.patch(|doc| {
            set_table_value_keeping_decor(doc, "general", "score_pov", pov.as_toml_str());
        })
    }

    /// Set `[general].eval_bar` and persist it in place.
    pub fn set_eval_bar(&mut self, placement: EvalBarPlacement) -> Result<Option<PathBuf>> {
        self.config.general.eval_bar = placement;
        self.patch(|doc| {
            set_table_value_keeping_decor(doc, "general", "eval_bar", placement.as_toml_str());
        })
    }

    /// Set `[general].show_players` and persist it in place.
    pub fn set_show_players(&mut self, show: bool) -> Result<Option<PathBuf>> {
        self.config.general.show_players = show;
        self.patch(|doc| {
            set_table_value_keeping_decor(doc, "general", "show_players", show);
        })
    }

    /// Set `[general].show_opening_name` (and optionally `[general].opening_name_position`)
    /// and persist both in place.
    pub fn set_opening_name_display(
        &mut self,
        show: bool,
        position: Option<OpeningNamePosition>,
    ) -> Result<Option<PathBuf>> {
        self.config.general.show_opening_name = show;
        if let Some(pos) = position {
            self.config.general.opening_name_position = pos;
        }
        self.patch(|doc| {
            set_table_value_keeping_decor(doc, "general", "show_opening_name", show);
            if let Some(pos) = position {
                set_table_value_keeping_decor(
                    doc,
                    "general",
                    "opening_name_position",
                    pos.as_toml_str(),
                );
            }
        })
    }

    /// Set `[general].scroll_wheel_navigation` and persist it in place.
    pub fn set_scroll_wheel_navigation(&mut self, enabled: bool) -> Result<Option<PathBuf>> {
        self.config.general.scroll_wheel_navigation = enabled;
        self.patch(|doc| {
            set_table_value_keeping_decor(doc, "general", "scroll_wheel_navigation", enabled);
        })
    }

    /// Set `[general].confirm_unsaved` and persist it in place.
    pub fn set_confirm_unsaved(&mut self, enabled: bool) -> Result<Option<PathBuf>> {
        self.config.general.confirm_unsaved = enabled;
        self.patch(|doc| {
            set_table_value_keeping_decor(doc, "general", "confirm_unsaved", enabled);
        })
    }

    /// Set `[general].fast_image_paste` and persist it in place.
    pub fn set_fast_image_paste(&mut self, enabled: bool) -> Result<Option<PathBuf>> {
        self.config.general.fast_image_paste = enabled;
        self.patch(|doc| {
            set_table_value_keeping_decor(doc, "general", "fast_image_paste", enabled);
        })
    }

    /// Set `[board].pieces` and persist it in place.
    pub fn set_board_pieces(&mut self, pieces_id: &str) -> Result<Option<PathBuf>> {
        self.config.board.pieces = pieces_id.to_owned();
        self.patch(|doc| {
            set_table_value_keeping_decor(doc, "board", "pieces", pieces_id);
        })
    }

    /// Set `[board].theme` and persist it in place.
    pub fn set_board_theme(&mut self, theme_id: &str) -> Result<Option<PathBuf>> {
        self.config.board.theme = theme_id.to_owned();
        self.patch(|doc| {
            set_table_value_keeping_decor(doc, "board", "theme", theme_id);
        })
    }

    /// Set `[board].coordinates` and persist it in place.
    pub fn set_board_coordinates(&mut self, coords: BoardCoordinates) -> Result<Option<PathBuf>> {
        self.config.board.coordinates = coords;
        self.patch(|doc| {
            set_table_value_keeping_decor(doc, "board", "coordinates", coords.as_toml_str());
        })
    }

    /// Set `[board].highlight_last_move` and persist it in place.
    pub fn set_highlight_last_move(&mut self, show: bool) -> Result<Option<PathBuf>> {
        self.config.board.highlight_last_move = show;
        self.patch(|doc| {
            set_table_value_keeping_decor(doc, "board", "highlight_last_move", show);
        })
    }

    /// Set `[board].highlight_check` and persist it in place.
    pub fn set_highlight_check(&mut self, show: bool) -> Result<Option<PathBuf>> {
        self.config.board.highlight_check = show;
        self.patch(|doc| {
            set_table_value_keeping_decor(doc, "board", "highlight_check", show);
        })
    }

    /// Set `[board].show_legal_moves` and persist it in place.
    pub fn set_show_legal_moves(&mut self, show: bool) -> Result<Option<PathBuf>> {
        self.config.board.show_legal_moves = show;
        self.patch(|doc| {
            set_table_value_keeping_decor(doc, "board", "show_legal_moves", show);
        })
    }

    /// Set `[board].move_animation` and persist it in place.
    pub fn set_move_animation(&mut self, anim: MoveAnimation) -> Result<Option<PathBuf>> {
        self.config.board.move_animation = anim;
        self.patch(|doc| {
            set_table_value_keeping_decor(doc, "board", "move_animation", anim.as_toml_str());
        })
    }

    /// Set `[analysis].show_arrows` and persist it in place.
    pub fn set_show_arrows(&mut self, show: bool) -> Result<Option<PathBuf>> {
        self.config.analysis.show_arrows = show;
        self.patch(|doc| {
            set_table_value_keeping_decor(doc, "analysis", "show_arrows", show);
        })
    }

    /// Set `[analysis].arrow_style` and persist it in place.
    pub fn set_arrow_style(&mut self, style: ArrowStyle) -> Result<Option<PathBuf>> {
        self.config.analysis.arrow_style = style;
        self.patch(|doc| {
            set_table_value_keeping_decor(doc, "analysis", "arrow_style", style.as_toml_str());
        })
    }

    /// Set `[analysis].knight_arrows` and persist it in place.
    pub fn set_knight_arrows(&mut self, knight: KnightArrowStyle) -> Result<Option<PathBuf>> {
        self.config.analysis.knight_arrows = knight;
        self.patch(|doc| {
            set_table_value_keeping_decor(doc, "analysis", "knight_arrows", knight.as_toml_str());
        })
    }

    /// Set `[analysis].arrow_label` and persist it in place.
    pub fn set_arrow_label(&mut self, label: ArrowLabel) -> Result<Option<PathBuf>> {
        self.config.analysis.arrow_label = label;
        self.patch(|doc| {
            set_table_value_keeping_decor(doc, "analysis", "arrow_label", label.as_toml_str());
        })
    }

    /// Set `[analysis].show_next_move_arrow` and persist it in place.
    pub fn set_show_next_move_arrow(&mut self, show: bool) -> Result<Option<PathBuf>> {
        self.config.analysis.show_next_move_arrow = show;
        self.patch(|doc| {
            set_table_value_keeping_decor(doc, "analysis", "show_next_move_arrow", show);
        })
    }

    /// Set `[analysis].show_lc0_stats` and persist it in place.
    pub fn set_show_lc0_stats(&mut self, show: bool) -> Result<Option<PathBuf>> {
        self.config.analysis.show_lc0_stats = show;
        self.patch(|doc| {
            set_table_value_keeping_decor(doc, "analysis", "show_lc0_stats", show);
        })
    }

    /// Set `[analysis].arrow_good_loss` (clamped to `0..=1`, raising `arrow_bad_loss` if needed)
    /// and persist in place.
    pub fn set_arrow_good_loss(&mut self, loss: f64) -> Result<Option<PathBuf>> {
        let loss = clean_unit_float(loss);
        self.config.analysis.arrow_good_loss = loss;
        let raise_bad = self.config.analysis.arrow_bad_loss < loss;
        if raise_bad {
            self.config.analysis.arrow_bad_loss = loss;
        }
        self.patch(|doc| {
            set_table_value_keeping_decor(doc, "analysis", "arrow_good_loss", loss);
            if raise_bad {
                set_table_value_keeping_decor(doc, "analysis", "arrow_bad_loss", loss);
            }
        })
    }

    /// Set `[analysis].arrow_bad_loss` (clamped to `0..=1`, lowering `arrow_good_loss` if needed)
    /// and persist in place.
    pub fn set_arrow_bad_loss(&mut self, loss: f64) -> Result<Option<PathBuf>> {
        let loss = clean_unit_float(loss);
        self.config.analysis.arrow_bad_loss = loss;
        let lower_good = self.config.analysis.arrow_good_loss > loss;
        if lower_good {
            self.config.analysis.arrow_good_loss = loss;
        }
        self.patch(|doc| {
            set_table_value_keeping_decor(doc, "analysis", "arrow_bad_loss", loss);
            if lower_good {
                set_table_value_keeping_decor(doc, "analysis", "arrow_good_loss", loss);
            }
        })
    }

    /// Set `[analysis].arrow_min_visit_share` (MCTS minimum visit share in `0..=1`) and persist.
    pub fn set_arrow_min_visit_share(&mut self, share: f64) -> Result<Option<PathBuf>> {
        let share = clean_unit_float(share);
        self.config.analysis.arrow_min_visit_share = share;
        self.patch(|doc| {
            set_table_value_keeping_decor(doc, "analysis", "arrow_min_visit_share", share);
        })
    }

    /// Reset all arrow threshold keys to [`AnalysisConfig::default`] and persist in place.
    pub fn reset_arrow_thresholds(&mut self) -> Result<Option<PathBuf>> {
        let defaults = AnalysisConfig::default();
        self.config.analysis.arrow_good_loss = defaults.arrow_good_loss;
        self.config.analysis.arrow_bad_loss = defaults.arrow_bad_loss;
        self.config.analysis.arrow_min_visit_share = defaults.arrow_min_visit_share;
        self.patch(|doc| {
            set_table_value_keeping_decor(
                doc,
                "analysis",
                "arrow_good_loss",
                defaults.arrow_good_loss,
            );
            set_table_value_keeping_decor(
                doc,
                "analysis",
                "arrow_bad_loss",
                defaults.arrow_bad_loss,
            );
            set_table_value_keeping_decor(
                doc,
                "analysis",
                "arrow_min_visit_share",
                defaults.arrow_min_visit_share,
            );
        })
    }

    /// Set `[analysis].default_node_limit` (`None` or `Some(0)` removes the key = unlimited).
    pub fn set_default_node_limit(&mut self, limit: Option<u64>) -> Result<Option<PathBuf>> {
        let limit = limit
            .filter(|&n| n > 0)
            .map(|n| n.min(i64::MAX.cast_unsigned()));
        self.config.analysis.default_node_limit = limit;
        self.patch(|doc| match limit {
            Some(n) => {
                let value = i64::try_from(n).unwrap_or(i64::MAX);
                set_table_value_keeping_decor(doc, "analysis", "default_node_limit", value);
            }
            None => remove_table_key(doc, "analysis", "default_node_limit"),
        })
    }

    /// Add or update an engine profile (`[[engines]]`) in place, preserving unrelated comments.
    ///
    /// If no `active_engine` is set yet, pins the newly added profile as active.
    pub fn upsert_engine_profile(&mut self, mut profile: EngineProfile) -> Result<Option<PathBuf>> {
        if profile.id.trim().is_empty() {
            profile.id = self.config.next_engine_id(profile.display_name());
        }
        if let Some(limit) = profile.node_limit {
            profile.node_limit = Some(limit.min(i64::MAX.cast_unsigned()));
        }
        let existing_idx = self
            .config
            .engines
            .iter()
            .position(|existing| existing.id == profile.id);
        if let Some(idx) = existing_idx {
            self.config.engines[idx] = profile.clone();
        } else {
            self.config.engines.push(profile.clone());
        }
        let set_active = if self.config.active_engine.is_none() {
            self.config.active_engine = Some(profile.id.clone());
            Some(profile.id.clone())
        } else {
            None
        };

        self.patch(|doc| {
            if let Some(active_id) = set_active.as_deref() {
                set_value_keeping_decor(doc, "active_engine", active_id);
            }
            upsert_engine_table(doc, &profile);
        })
    }

    /// Remove the engine profile with `id` from `[[engines]]`, updating `active_engine` if needed.
    pub fn remove_engine_profile(&mut self, id: &str) -> Result<Option<PathBuf>> {
        let Some(idx) = self.config.engines.iter().position(|e| e.id == id) else {
            return Ok(None);
        };
        self.config.engines.remove(idx);
        let active_changed = self.config.active_engine.as_deref() == Some(id);
        if active_changed {
            self.config.active_engine = self.config.engines.first().map(|e| e.id.clone());
        }
        let new_active = self.config.active_engine.clone();

        self.patch(|doc| {
            remove_engine_table(doc, id);
            if active_changed {
                match new_active.as_deref() {
                    Some(next_id) => set_value_keeping_decor(doc, "active_engine", next_id),
                    None => {
                        doc.remove("active_engine");
                    }
                }
            }
        })
    }

    /// Replace `[shortcuts]` overrides in memory and patch `config.toml` in place.
    ///
    /// Keeps existing comments/formatting on unchanged keys, removes keys that returned to their
    /// default binding, and removes the `[shortcuts]` table altogether when no overrides remain.
    pub fn set_shortcut_overrides(
        &mut self,
        overrides: BTreeMap<String, String>,
    ) -> Result<Option<PathBuf>> {
        self.config.shortcuts = overrides.clone();
        self.patch(|doc| {
            if overrides.is_empty() {
                doc.remove("shortcuts");
                return;
            }
            if !doc.get("shortcuts").is_some_and(toml_edit::Item::is_table) {
                doc["shortcuts"] = toml_edit::Item::Table(toml_edit::Table::new());
            }
            if let Some(tbl) = doc
                .get_mut("shortcuts")
                .and_then(toml_edit::Item::as_table_mut)
            {
                let stale_keys: Vec<String> = tbl
                    .iter()
                    .map(|(k, _)| k.to_owned())
                    .filter(|k| !overrides.contains_key(k))
                    .collect();
                for key in stale_keys {
                    tbl.remove(&key);
                }
                for (key, value) in &overrides {
                    set_entry_keeping_decor(tbl, key, value.as_str());
                }
            }
        })
    }
}

/// Resolve Luft's configuration file path (`LUFT_CONFIG` override or OS config dir `config.toml`).
pub fn resolve_config_path() -> Result<PathBuf> {
    let env_override = std::env::var_os(CONFIG_PATH_ENV);
    let project_config_dir =
        ProjectDirs::from("", "", "luft").map(|d| d.config_dir().to_path_buf());
    resolve_config_path_with(env_override, project_config_dir)
}

fn resolve_config_path_with(
    env_override: Option<OsString>,
    project_config_dir: Option<PathBuf>,
) -> Result<PathBuf> {
    if let Some(raw) = env_override
        && !raw.is_empty()
    {
        return Ok(PathBuf::from(raw));
    }

    let dir =
        project_config_dir.context("could not determine OS configuration directory for Luft")?;
    Ok(dir.join("config.toml"))
}

/// Compute the backup path (`<file>.bak`, e.g. `config.toml.bak`) for a broken config file.
pub fn backup_path_for(path: &Path) -> PathBuf {
    let mut os = path.as_os_str().to_os_string();
    os.push(".bak");
    PathBuf::from(os)
}

/// Load Luft's config from the default resolved path without ever panicking or modifying disk.
pub fn load_config() -> ConfigLoadResult {
    match resolve_config_path() {
        Ok(path) => load_config_from_path(&path),
        Err(err) => ConfigLoadResult {
            config: AppConfig::default(),
            path: PathBuf::from("config.toml"),
            warning: Some(format!("Using default config ({err:#})")),
            broken_file_on_disk: false,
        },
    }
}

/// Load Luft's config from `path`, falling back to [`AppConfig::default`] with a warning if
/// the file cannot be read or parsed. Never writes to or deletes `path`.
pub fn load_config_from_path(path: &Path) -> ConfigLoadResult {
    let raw = match fs::read_to_string(path) {
        Ok(content) => content,
        Err(err) if err.kind() == ErrorKind::NotFound => {
            return ConfigLoadResult {
                config: AppConfig::default(),
                path: path.to_path_buf(),
                warning: None,
                broken_file_on_disk: false,
            };
        }
        Err(err) => {
            return ConfigLoadResult {
                config: AppConfig::default(),
                path: path.to_path_buf(),
                warning: Some(format!(
                    "Could not read config `{}` ({err}); using defaults.",
                    path.display()
                )),
                broken_file_on_disk: false,
            };
        }
    };

    match toml::from_str::<AppConfig>(&raw) {
        Ok(mut config) => {
            let warnings = config.normalize();
            let warning = if warnings.is_empty() {
                None
            } else {
                Some(format!(
                    "Config `{}` warning: {}",
                    path.display(),
                    warnings.join("; ")
                ))
            };
            ConfigLoadResult {
                config,
                path: path.to_path_buf(),
                warning,
                broken_file_on_disk: false,
            }
        }
        Err(err) => ConfigLoadResult {
            config: AppConfig::default(),
            path: path.to_path_buf(),
            warning: Some(format!(
                "Invalid config `{}` ({err}); using defaults (file left untouched).",
                path.display()
            )),
            broken_file_on_disk: true,
        },
    }
}

/// Serialize `config` to pretty TOML and write it atomically to `path`.
///
/// When `backup_existing_broken` is `true` and `path` exists on disk, copies the broken file
/// to `<path>.bak` (e.g. `config.toml.bak`) before replacing `path`.
pub fn save_config_to_path(
    path: &Path,
    config: &AppConfig,
    backup_existing_broken: bool,
) -> Result<Option<PathBuf>> {
    let serialized =
        toml::to_string_pretty(config).context("failed to serialize Luft config to TOML")?;

    let backup_created = if backup_existing_broken && path.exists() {
        let backup_path = backup_path_for(path);
        fs::copy(path, &backup_path).with_context(|| {
            format!(
                "failed to back up broken config `{}` to `{}`",
                path.display(),
                backup_path.display()
            )
        })?;
        Some(backup_path)
    } else {
        None
    };

    write_config_file(path, &serialized)?;
    Ok(backup_created)
}

/// Apply `edit` to the config file at `path` in place, preserving everything it does not touch
/// (comments, formatting, key order, unknown keys, and edits made after Luft loaded it).
///
/// - Missing file: writes the full `config` (nothing on disk to preserve).
/// - File unparseable since startup (`broken_at_startup`): keeps the M3.1 rule and backs it up
///   to `<path>.bak` before writing the full `config`.
/// - File valid at startup but now not TOML (e.g. half-saved hand edit): returns an error and
///   leaves the file untouched.
///
/// Returns the backup path (if one was made) and whether the file on disk still fails to load
/// as an [`AppConfig`] after the write.
pub fn patch_config_file(
    path: &Path,
    config: &AppConfig,
    broken_at_startup: bool,
    edit: impl FnOnce(&mut toml_edit::DocumentMut),
) -> Result<(Option<PathBuf>, bool)> {
    let raw = match fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(err) if err.kind() == ErrorKind::NotFound => {
            save_config_to_path(path, config, false)?;
            return Ok((None, false));
        }
        Err(err) => {
            return Err(err).with_context(|| format!("failed to read config `{}`", path.display()));
        }
    };

    let mut doc = match raw.parse::<toml_edit::DocumentMut>() {
        Ok(doc) => doc,
        Err(_) if broken_at_startup => {
            let backup = save_config_to_path(path, config, true)?;
            return Ok((backup, false));
        }
        Err(err) => {
            return Err(err).with_context(|| {
                format!(
                    "config `{}` is not valid TOML; left it untouched",
                    path.display()
                )
            });
        }
    };

    edit(&mut doc);
    let patched = doc.to_string();
    write_config_file(path, &patched)?;
    Ok((None, toml::from_str::<AppConfig>(&patched).is_err()))
}

/// Set top-level `key` to `value`, keeping an existing value's surrounding whitespace and
/// trailing comment; a missing key is inserted with default formatting.
fn set_value_keeping_decor(
    doc: &mut toml_edit::DocumentMut,
    key: &str,
    value: impl Into<toml_edit::Value>,
) {
    let value = value.into();
    if let Some(existing) = doc.get_mut(key).and_then(toml_edit::Item::as_value_mut) {
        let decor = existing.decor().clone();
        *existing = value;
        *existing.decor_mut() = decor;
    } else {
        doc[key] = toml_edit::value(value);
    }
}

/// Set `[table].key` to `value`, creating `[table]` if absent and preserving existing decor.
fn set_table_value_keeping_decor(
    doc: &mut toml_edit::DocumentMut,
    table: &str,
    key: &str,
    value: impl Into<toml_edit::Value>,
) {
    let value = value.into();
    if !doc.get(table).is_some_and(toml_edit::Item::is_table) {
        doc[table] = toml_edit::Item::Table(toml_edit::Table::new());
    }
    if let Some(tbl) = doc.get_mut(table).and_then(toml_edit::Item::as_table_mut) {
        if let Some(existing) = tbl.get_mut(key).and_then(toml_edit::Item::as_value_mut) {
            let decor = existing.decor().clone();
            *existing = value;
            *existing.decor_mut() = decor;
        } else {
            tbl[key] = toml_edit::value(value);
        }
    }
}

/// Remove `key` from `[table]` if present.
fn remove_table_key(doc: &mut toml_edit::DocumentMut, table: &str, key: &str) {
    if let Some(tbl) = doc.get_mut(table).and_then(toml_edit::Item::as_table_mut) {
        tbl.remove(key);
    }
}

fn set_entry_keeping_decor(
    tbl: &mut toml_edit::Table,
    key: &str,
    value: impl Into<toml_edit::Value>,
) {
    let value = value.into();
    if let Some(existing) = tbl.get_mut(key).and_then(toml_edit::Item::as_value_mut) {
        let decor = existing.decor().clone();
        *existing = value;
        *existing.decor_mut() = decor;
    } else {
        tbl[key] = toml_edit::value(value);
    }
}

fn write_engine_profile_to_table(tbl: &mut toml_edit::Table, profile: &EngineProfile) {
    set_entry_keeping_decor(tbl, "id", profile.id.as_str());
    set_entry_keeping_decor(tbl, "name", profile.name.as_str());
    set_entry_keeping_decor(tbl, "path", profile.path.to_string_lossy().as_ref());

    if profile.args.is_empty() {
        tbl.remove("args");
    } else {
        let mut arr = toml_edit::Array::new();
        for arg in &profile.args {
            arr.push(arg.as_str());
        }
        set_entry_keeping_decor(tbl, "args", arr);
    }

    set_entry_keeping_decor(tbl, "kind", profile.kind.as_toml_str());
    set_entry_keeping_decor(tbl, "nibbler_defaults", profile.nibbler_defaults);

    match profile.node_limit {
        Some(n) => {
            let value = i64::try_from(n).unwrap_or(i64::MAX);
            set_entry_keeping_decor(tbl, "node_limit", value);
        }
        None => {
            tbl.remove("node_limit");
        }
    }

    if profile.uci_options.is_empty() {
        tbl.remove("uci_options");
    } else {
        let mut opts = toml_edit::Table::new();
        for (name, val) in &profile.uci_options {
            match val {
                UciOptionValue::Bool(b) => {
                    opts[name.as_str()] = toml_edit::value(*b);
                }
                UciOptionValue::Int(i) => {
                    opts[name.as_str()] = toml_edit::value(*i);
                }
                UciOptionValue::String(s) => {
                    opts[name.as_str()] = toml_edit::value(s.as_str());
                }
            }
        }
        tbl["uci_options"] = toml_edit::Item::Table(opts);
    }
}

fn upsert_engine_table(doc: &mut toml_edit::DocumentMut, profile: &EngineProfile) {
    if !doc
        .get("engines")
        .is_some_and(toml_edit::Item::is_array_of_tables)
    {
        doc["engines"] = toml_edit::Item::ArrayOfTables(toml_edit::ArrayOfTables::new());
    }
    if let Some(arr) = doc
        .get_mut("engines")
        .and_then(toml_edit::Item::as_array_of_tables_mut)
    {
        for tbl in arr.iter_mut() {
            if tbl.get("id").and_then(toml_edit::Item::as_str) == Some(profile.id.as_str()) {
                write_engine_profile_to_table(tbl, profile);
                return;
            }
        }
        let mut tbl = toml_edit::Table::new();
        write_engine_profile_to_table(&mut tbl, profile);
        arr.push(tbl);
    }
}

fn remove_engine_table(doc: &mut toml_edit::DocumentMut, id: &str) {
    let mut empty = false;
    if let Some(arr) = doc
        .get_mut("engines")
        .and_then(toml_edit::Item::as_array_of_tables_mut)
    {
        let idx = arr
            .iter()
            .position(|tbl| tbl.get("id").and_then(toml_edit::Item::as_str) == Some(id));
        if let Some(idx) = idx {
            arr.remove(idx);
        }
        empty = arr.is_empty();
    }
    if empty {
        doc.remove("engines");
    }
}

/// Clamp a unit-interval threshold (`0..=1`) and round to 4 decimal places so TOML stays clean.
fn clean_unit_float(value: f64) -> f64 {
    if !value.is_finite() {
        return 0.0;
    }
    (value.clamp(0.0, 1.0) * 10_000.0).round() / 10_000.0
}

fn normalize_unit_float(value: &mut f64, default: f64, name: &str, warnings: &mut Vec<String>) {
    if !value.is_finite() {
        warnings.push(format!("`{name}` was not finite; reset to {default}"));
        *value = default;
    } else if *value < 0.0 || *value > 1.0 {
        let clamped = value.clamp(0.0, 1.0);
        warnings.push(format!(
            "`{name}` ({value}) must be between 0 and 1; clamped to {clamped}"
        ));
        *value = clamped;
    }
}

/// Write the config file safely (see [`write_atomically`]) and create its folder if needed.
fn write_config_file(path: &Path, contents: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("failed to create config directory `{}`", parent.display()))?;
    }
    write_atomically(path, contents)
        .with_context(|| format!("failed to write config `{}`", path.display()))
}

fn slugify_id(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    fn unique_temp_dir(label: &str) -> PathBuf {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "luft_m31_test_{}_{seq}_{label}",
            std::process::id()
        ))
    }

    #[test]
    fn kind_override_maps_to_forced_engine_kind() {
        assert_eq!(EngineKindOverride::Auto.forced_kind(), None);
        assert_eq!(
            EngineKindOverride::AlphaBeta.forced_kind(),
            Some(EngineKind::AlphaBeta)
        );
        assert_eq!(
            EngineKindOverride::Mcts.forced_kind(),
            Some(EngineKind::Mcts)
        );
        assert_eq!(
            luft_core::detect_engine_kind("Stockfish 19", EngineKindOverride::Mcts.forced_kind()),
            EngineKind::Mcts
        );
    }

    #[test]
    fn resolves_env_override_and_default_project_dir() {
        let overridden = resolve_config_path_with(
            Some(OsString::from("/custom/path/my-luft.toml")),
            Some(PathBuf::from("/home/user/.config/luft")),
        )
        .expect("env override must resolve");
        assert_eq!(overridden, PathBuf::from("/custom/path/my-luft.toml"));

        let empty_env_falls_back = resolve_config_path_with(
            Some(OsString::new()),
            Some(PathBuf::from("/home/user/.config/luft")),
        )
        .expect("empty env must fall back to project dir");
        assert_eq!(
            empty_env_falls_back,
            PathBuf::from("/home/user/.config/luft/config.toml")
        );

        assert!(resolve_config_path_with(None, None).is_err());
    }

    #[test]
    fn missing_config_returns_clean_defaults_without_creating_file() {
        let dir = unique_temp_dir("missing");
        let path = dir.join("config.toml");

        let loaded = load_config_from_path(&path);
        assert_eq!(loaded.config, AppConfig::default());
        assert_eq!(loaded.warning, None);
        assert!(!loaded.broken_file_on_disk);
        assert!(!path.exists());
    }

    #[test]
    fn full_config_with_stockfish_and_lc0_profiles_round_trips_losslessly() {
        let dir = unique_temp_dir("roundtrip");
        let path = dir.join("nested").join("config.toml");

        let mut sf_opts = BTreeMap::new();
        sf_opts.insert("Threads".to_string(), UciOptionValue::Int(8));
        sf_opts.insert("Hash".to_string(), UciOptionValue::Int(512));
        sf_opts.insert("UCI_ShowWDL".to_string(), UciOptionValue::Bool(true));

        let mut lc0_opts = BTreeMap::new();
        lc0_opts.insert(
            "WeightsFile".to_string(),
            UciOptionValue::String("/opt/lc0/BT4-1024x15x32h.pb.gz".to_string()),
        );
        lc0_opts.insert(
            "Backend".to_string(),
            UciOptionValue::String("cuda-auto".to_string()),
        );
        lc0_opts.insert("MinibatchSize".to_string(), UciOptionValue::Int(256));

        let config = AppConfig {
            version: CONFIG_SCHEMA_VERSION,
            active_engine: Some("lc0-bt4".to_string()),
            window: WindowConfig::default(),
            general: GeneralConfig {
                score_pov: ScorePov::SideToMove,
                eval_bar: EvalBarPlacement::Right,
                show_players: false,
                show_opening_name: false,
                opening_name_position: OpeningNamePosition::BelowMoves,
                scroll_wheel_navigation: false,
                fast_image_paste: true,
                confirm_unsaved: true,
            },
            board: BoardConfig {
                pieces: "merida".to_string(),
                theme: "wood4".to_string(),
                coordinates: BoardCoordinates::Outside,
                highlight_last_move: false,
                highlight_check: true,
                show_legal_moves: false,
                move_animation: MoveAnimation::Fast,
            },
            analysis: AnalysisConfig {
                show_arrows: false,
                arrow_style: ArrowStyle::Nibbler,
                knight_arrows: KnightArrowStyle::Elbow,
                arrow_label: ArrowLabel::Visits,
                show_next_move_arrow: true,
                show_lc0_stats: true,
                arrow_good_loss: 0.015,
                arrow_bad_loss: 0.05,
                arrow_min_visit_share: 0.02,
                default_node_limit: Some(5_000_000),
            },
            shortcuts: BTreeMap::new(),
            engines: vec![
                EngineProfile {
                    id: "stockfish".to_string(),
                    name: "Stockfish 19".to_string(),
                    path: PathBuf::from("/usr/bin/stockfish"),
                    args: vec![],
                    kind: EngineKindOverride::AlphaBeta,
                    nibbler_defaults: true,
                    node_limit: None,
                    uci_options: sf_opts,
                },
                EngineProfile {
                    id: "lc0-bt4".to_string(),
                    name: "Lc0 BT4".to_string(),
                    path: PathBuf::from("/usr/bin/lc0"),
                    args: vec!["--show-hidden".to_string()],
                    kind: EngineKindOverride::Mcts,
                    nibbler_defaults: true,
                    node_limit: Some(10_000_000),
                    uci_options: lc0_opts,
                },
            ],
        };

        let backup = save_config_to_path(&path, &config, false).expect("save must succeed");
        assert_eq!(backup, None);

        let raw = fs::read_to_string(&path).expect("saved file must be readable");
        assert!(raw.contains("Threads = 8"));
        assert!(raw.contains("UCI_ShowWDL = true"));
        assert!(raw.contains("WeightsFile = \"/opt/lc0/BT4-1024x15x32h.pb.gz\""));
        assert!(raw.contains("node_limit = 10000000"));
        assert!(raw.contains("[board]\npieces = \"merida\"\ntheme = \"wood4\""));

        let loaded = load_config_from_path(&path);
        assert_eq!(loaded.warning, None);
        assert!(!loaded.broken_file_on_disk);
        assert_eq!(loaded.config, config);

        let active = loaded
            .config
            .active_engine_profile()
            .expect("active engine must exist");
        assert_eq!(active.id, "lc0-bt4");
        assert_eq!(active.effective_node_limit(), Some(10_000_000));
        assert_eq!(active.uci_options["MinibatchSize"].to_uci_value(), "256");
        assert_eq!(
            loaded.config.engines[0].uci_options["UCI_ShowWDL"].to_uci_value(),
            "true"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn partial_hand_edited_config_uses_safe_defaults_and_normalizes_ids() {
        let dir = unique_temp_dir("partial");
        fs::create_dir_all(&dir).expect("create temp dir");
        let path = dir.join("config.toml");

        let partial_toml = r#"
active_engine = "missing-id"

[[engines]]
name = "Stockfish Dev"
path = "/usr/local/bin/stockfish"
node_limit = 0

[[engines]]
id = "stockfish-dev"
path = "/usr/bin/stockfish"

[future_section]
some_setting = true
"#;
        fs::write(&path, partial_toml).expect("write partial config");

        let loaded = load_config_from_path(&path);
        assert!(!loaded.broken_file_on_disk);
        let warning = loaded
            .warning
            .as_deref()
            .expect("missing id / duplicate / bad active_engine should warn");
        assert!(warning.contains("missing `id`"), "warning: {warning}");
        assert!(
            warning.contains("duplicate engine id"),
            "warning: {warning}"
        );
        assert!(warning.contains("missing-id"), "warning: {warning}");

        assert_eq!(loaded.config.version, CONFIG_SCHEMA_VERSION);
        assert_eq!(loaded.config.board, BoardConfig::default());
        assert_eq!(loaded.config.engines.len(), 2);
        assert_eq!(loaded.config.engines[0].id, "stockfish-dev");
        assert_eq!(loaded.config.engines[1].id, "stockfish-dev-2");
        assert_eq!(loaded.config.engines[0].kind, EngineKindOverride::Auto);
        assert!(loaded.config.engines[0].nibbler_defaults);
        assert_eq!(loaded.config.engines[0].effective_node_limit(), None);
        assert_eq!(
            loaded.config.active_engine.as_deref(),
            Some("stockfish-dev")
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn broken_config_falls_back_without_modifying_file_and_backs_up_on_later_save() {
        let dir = unique_temp_dir("broken");
        fs::create_dir_all(&dir).expect("create temp dir");
        let path = dir.join("config.toml");
        let broken_contents = "version = 1\n[[engines]\npath = \"/usr/bin/stockfish\"\n";
        fs::write(&path, broken_contents).expect("write broken config");

        let mut store = ConfigStore::load_from_path(path.clone());
        assert_eq!(store.config(), &AppConfig::default());
        assert!(store.broken_file_on_disk());
        let warning = store
            .startup_warning()
            .expect("broken config must emit startup warning");
        assert!(warning.contains("Invalid config"), "warning: {warning}");
        assert!(warning.contains("using defaults"), "warning: {warning}");

        // Startup must NEVER overwrite or delete the broken config file.
        assert_eq!(
            fs::read_to_string(&path).expect("broken file still exists"),
            broken_contents
        );
        assert!(!backup_path_for(&path).exists());

        // Later explicit save moves/copies broken file to `config.toml.bak` first, then writes valid TOML.
        store.config_mut().engines.push(EngineProfile {
            id: "stockfish".to_string(),
            name: "Stockfish".to_string(),
            path: PathBuf::from("/usr/bin/stockfish"),
            ..EngineProfile::default()
        });
        let backup = store.save().expect("save must succeed");
        let expected_bak = backup_path_for(&path);
        assert_eq!(backup, Some(expected_bak.clone()));
        assert!(!store.broken_file_on_disk());
        assert_eq!(
            fs::read_to_string(&expected_bak).expect("backup must contain broken original"),
            broken_contents
        );

        let reloaded = load_config_from_path(&path);
        assert_eq!(reloaded.warning, None);
        assert!(!reloaded.broken_file_on_disk);
        assert_eq!(reloaded.config.engines.len(), 1);
        assert_eq!(reloaded.config.engines[0].id, "stockfish");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn engine_switch_patches_only_active_engine_and_keeps_external_edits_and_comments() {
        let dir = unique_temp_dir("patch");
        fs::create_dir_all(&dir).expect("create temp dir");
        let path = dir.join("config.toml");
        let original = "# my Luft config\nversion = 1\nactive_engine = \"sf\" # pinned\n\n[[engines]]\nid = \"sf\"\npath = \"/usr/bin/stockfish\"\n\n[engines.uci_options]\nThreads = 4\n";
        fs::write(&path, original).expect("write config");

        let mut store = ConfigStore::load_from_path(path.clone());
        assert_eq!(store.config().engines.len(), 1);

        // The user adds a profile (with a comment) while Luft is running.
        let added = "\n# GPU net\n[[engines]]\nid = \"lc0\"\npath = \"/opt/lc0\"\nargs = [\"--weights=/nets/bt4.pb.gz\"]\n";
        let mut edited = original.to_owned();
        edited.push_str(added);
        fs::write(&path, &edited).expect("external edit");

        let backup = store.set_active_engine("sf").expect("patch must succeed");
        assert_eq!(backup, None);
        assert_eq!(store.config().active_engine.as_deref(), Some("sf"));
        let on_disk = fs::read_to_string(&path).expect("read patched config");
        assert_eq!(
            on_disk, edited,
            "re-selecting the same engine must be byte-identical"
        );

        store.set_active_engine("lc0").expect("patch must succeed");
        let on_disk = fs::read_to_string(&path).expect("read patched config");
        assert_eq!(
            on_disk,
            edited.replace("active_engine = \"sf\"", "active_engine = \"lc0\""),
            "only the active_engine value may change"
        );
        let reloaded = load_config_from_path(&path);
        assert_eq!(reloaded.warning, None);
        assert_eq!(reloaded.config.engines.len(), 2);
        assert_eq!(reloaded.config.active_engine.as_deref(), Some("lc0"));

        let _ = fs::remove_dir_all(&dir);
    }

    /// A `config.toml` that lives in another folder, as in a dotfiles repository.
    #[cfg(unix)]
    #[test]
    fn a_linked_config_file_is_changed_where_it_really_is() {
        use std::os::unix::fs::{PermissionsExt, symlink};

        let dir = unique_temp_dir("linked");
        fs::create_dir_all(dir.join("dotfiles")).expect("create dotfiles dir");
        fs::create_dir_all(dir.join("config")).expect("create config dir");
        let original = dir.join("dotfiles/luft.toml");
        let path = dir.join("config/config.toml");
        fs::write(&original, "# mine\nversion = 1\n").expect("write config");
        fs::set_permissions(&original, fs::Permissions::from_mode(0o600)).expect("set mode");
        symlink("../dotfiles/luft.toml", &path).expect("link config");

        let mut store = ConfigStore::load_from_path(path.clone());
        store.set_board_theme("wood4").expect("change a setting");
        let text = fs::read_to_string(&original).expect("read original");
        assert!(
            text.starts_with("# mine\n") && text.contains("theme = \"wood4\""),
            "original: {text}"
        );
        let mode = fs::metadata(&original).expect("metadata").permissions();
        assert_eq!(mode.mode() & 0o777, 0o600);
        assert!(path.is_symlink());

        // A broken file is backed up next to the link, then replaced behind it.
        fs::write(&original, "theme = [").expect("break config");
        let mut store = ConfigStore::load_from_path(path.clone());
        let backup = store.set_board_theme("wood4").expect("replace broken file");
        assert_eq!(backup, Some(backup_path_for(&path)));
        assert_eq!(load_config_from_path(&original).warning, None);
        assert!(path.is_symlink());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn engine_switch_inserts_missing_key_and_writes_full_config_when_file_is_missing() {
        let dir = unique_temp_dir("patch_insert");
        fs::create_dir_all(&dir).expect("create temp dir");
        let path = dir.join("config.toml");
        let original = "# comment\n[[engines]]\nid = \"sf\"\npath = \"/usr/bin/stockfish\"\n";
        fs::write(&path, original).expect("write config");

        let mut store = ConfigStore::load_from_path(path.clone());
        store.set_active_engine("sf").expect("patch must succeed");
        let on_disk = fs::read_to_string(&path).expect("read patched config");
        // The comment is the `[[engines]]` header's prefix, so it stays attached to it.
        assert_eq!(
            on_disk,
            format!("active_engine = \"sf\"\n{original}"),
            "on disk: {on_disk}"
        );
        let reloaded = load_config_from_path(&path);
        assert_eq!(reloaded.config.active_engine.as_deref(), Some("sf"));
        assert_eq!(reloaded.config.engines.len(), 1);

        let missing = dir.join("new").join("config.toml");
        let mut store = ConfigStore::load_from_path(missing.clone());
        store.config_mut().engines.push(EngineProfile {
            id: "sf".to_string(),
            path: PathBuf::from("/usr/bin/stockfish"),
            ..EngineProfile::default()
        });
        store
            .set_active_engine("sf")
            .expect("full write must succeed");
        let reloaded = load_config_from_path(&missing);
        assert_eq!(reloaded.config.active_engine.as_deref(), Some("sf"));
        assert_eq!(reloaded.config.engines.len(), 1);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn engine_switch_leaves_file_broken_after_startup_untouched_but_backs_up_startup_broken_file() {
        let dir = unique_temp_dir("patch_broken");
        fs::create_dir_all(&dir).expect("create temp dir");
        let path = dir.join("config.toml");
        fs::write(
            &path,
            "[[engines]]\nid = \"sf\"\npath = \"/usr/bin/stockfish\"\n",
        )
        .expect("write config");

        // Valid at startup, half-edited (not TOML) now: refuse and keep the user's text.
        let mut store = ConfigStore::load_from_path(path.clone());
        let half_edited = "[[engines]]\nid = \"sf\"\npath = \"/usr/bin/stock\n";
        fs::write(&path, half_edited).expect("half edit");
        let err = store
            .set_active_engine("sf")
            .expect_err("unparseable file must not be overwritten");
        assert!(format!("{err:#}").contains("left it untouched"), "{err:#}");
        assert_eq!(fs::read_to_string(&path).expect("read"), half_edited);
        assert!(!backup_path_for(&path).exists());

        // Broken since startup: the M3.1 rule (back up to `.bak`, then write) still applies.
        let mut store = ConfigStore::load_from_path(path.clone());
        assert!(store.broken_file_on_disk());
        store.config_mut().engines.push(EngineProfile {
            id: "sf".to_string(),
            path: PathBuf::from("/usr/bin/stockfish"),
            ..EngineProfile::default()
        });
        let backup = store.set_active_engine("sf").expect("save must succeed");
        assert_eq!(backup, Some(backup_path_for(&path)));
        assert!(!store.broken_file_on_disk());
        assert_eq!(
            fs::read_to_string(backup_path_for(&path)).expect("read backup"),
            half_edited
        );
        assert_eq!(load_config_from_path(&path).warning, None);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn general_and_analysis_patchers_preserve_comments_and_clamp_invariants() {
        let dir = unique_temp_dir("patch_prefs");
        fs::create_dir_all(&dir).expect("create temp dir");
        let path = dir.join("config.toml");
        let original = "# top comment\nversion = 1\n\n[board]\npieces = \"fantasy\" # favourite\ntheme = \"wood4\"\n";
        fs::write(&path, original).expect("write config");

        let mut store = ConfigStore::load_from_path(path.clone());
        store
            .set_score_pov(ScorePov::SideToMove)
            .expect("set score_pov");
        store
            .set_eval_bar(EvalBarPlacement::Hidden)
            .expect("set eval_bar");
        assert!(store.config().general.show_opening_name);
        assert_eq!(
            store.config().general.opening_name_position,
            OpeningNamePosition::AboveMoves
        );
        store
            .set_opening_name_display(true, Some(OpeningNamePosition::BelowMoves))
            .expect("set opening_name below_moves");
        store
            .set_opening_name_display(false, None)
            .expect("hide opening_name");
        assert!(store.config().general.show_players);
        store.set_show_players(false).expect("set show_players");
        assert!(!store.config().general.fast_image_paste);
        store
            .set_fast_image_paste(true)
            .expect("set fast_image_paste");
        assert!(!store.config().general.confirm_unsaved);
        store
            .set_confirm_unsaved(true)
            .expect("set confirm_unsaved");
        store.set_show_arrows(false).expect("set show_arrows");
        store
            .set_arrow_style(ArrowStyle::Nibbler)
            .expect("set arrow_style");
        store
            .set_knight_arrows(KnightArrowStyle::Straight)
            .expect("set knight_arrows");
        store
            .set_arrow_label(ArrowLabel::Policy)
            .expect("set arrow_label");
        store
            .set_show_next_move_arrow(true)
            .expect("set show_next_move_arrow");
        store.set_show_lc0_stats(true).expect("set show_lc0_stats");
        // Raising good_loss above bad_loss (0.04) raises bad_loss to match.
        store
            .set_arrow_good_loss(0.06)
            .expect("set arrow_good_loss");
        assert_eq!(store.config().analysis.arrow_good_loss, 0.06);
        assert_eq!(store.config().analysis.arrow_bad_loss, 0.06);
        // Lowering bad_loss below good_loss lowers good_loss to match.
        store.set_arrow_bad_loss(0.03).expect("set arrow_bad_loss");
        assert_eq!(store.config().analysis.arrow_good_loss, 0.03);
        assert_eq!(store.config().analysis.arrow_bad_loss, 0.03);
        store
            .set_arrow_min_visit_share(0.025)
            .expect("set arrow_min_visit_share");
        store
            .set_default_node_limit(Some(5_000_000))
            .expect("set default_node_limit");

        let on_disk = fs::read_to_string(&path).expect("read config");
        assert!(on_disk.contains("# top comment"), "{on_disk}");
        assert!(
            on_disk.contains("pieces = \"fantasy\" # favourite"),
            "{on_disk}"
        );
        assert!(
            on_disk.contains("score_pov = \"side_to_move\""),
            "{on_disk}"
        );
        assert!(on_disk.contains("eval_bar = \"hidden\""), "{on_disk}");
        assert!(on_disk.contains("show_players = false"), "{on_disk}");
        assert!(on_disk.contains("show_opening_name = false"), "{on_disk}");
        assert!(
            on_disk.contains("opening_name_position = \"below_moves\""),
            "{on_disk}"
        );
        assert!(on_disk.contains("fast_image_paste = true"), "{on_disk}");
        assert!(on_disk.contains("confirm_unsaved = true"), "{on_disk}");
        assert!(
            on_disk.contains("default_node_limit = 5000000"),
            "{on_disk}"
        );

        let reloaded = load_config_from_path(&path);
        assert_eq!(reloaded.warning, None);
        assert!(!reloaded.config.general.show_players);
        assert!(!reloaded.config.general.show_opening_name);
        assert_eq!(
            reloaded.config.general.opening_name_position,
            OpeningNamePosition::BelowMoves
        );
        assert!(reloaded.config.general.fast_image_paste);
        assert!(reloaded.config.general.confirm_unsaved);
        assert_eq!(reloaded.config.analysis.arrow_style, ArrowStyle::Nibbler);
        assert_eq!(
            reloaded.config.analysis.knight_arrows,
            KnightArrowStyle::Straight
        );
        assert_eq!(reloaded.config, *store.config());

        // Legacy arrow style/knight values and deprecated `arrow_max_loss` deserialize cleanly.
        let legacy_path = dir.join("legacy.toml");
        fs::write(
            &legacy_path,
            "version = 1\n[analysis]\narrow_style = \"sleek\"\nknight_arrows = \"curved\"\narrow_max_loss = 0.10\n",
        )
        .expect("write legacy config");
        let legacy = load_config_from_path(&legacy_path);
        assert_eq!(legacy.warning, None);
        // Omitting opening-name keys stays backward-compatible with defaults.
        assert!(legacy.config.general.show_players);
        assert!(legacy.config.general.show_opening_name);
        assert_eq!(
            legacy.config.general.opening_name_position,
            OpeningNamePosition::AboveMoves
        );
        assert_eq!(legacy.config.analysis.arrow_style, ArrowStyle::Minimal);
        assert_eq!(
            legacy.config.analysis.knight_arrows,
            KnightArrowStyle::Elbow
        );

        // Clearing default_node_limit removes the key; reset_arrow_thresholds restores defaults.
        store
            .set_default_node_limit(None)
            .expect("clear default_node_limit");
        store
            .reset_arrow_thresholds()
            .expect("reset arrow thresholds");
        let on_disk = fs::read_to_string(&path).expect("read config");
        assert!(!on_disk.contains("default_node_limit"), "{on_disk}");
        let reloaded = load_config_from_path(&path);
        assert_eq!(reloaded.warning, None);
        assert_eq!(reloaded.config.analysis.default_node_limit, None);
        assert_eq!(reloaded.config.analysis.arrow_good_loss, 0.02);
        assert_eq!(reloaded.config.analysis.arrow_bad_loss, 0.04);
        assert_eq!(reloaded.config.analysis.arrow_min_visit_share, 0.01);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn normalize_clamps_thresholds_and_effective_node_limit_respects_profile_override() {
        let dir = unique_temp_dir("norm_prefs");
        fs::create_dir_all(&dir).expect("create temp dir");
        let path = dir.join("config.toml");
        fs::write(
            &path,
            "[analysis]\narrow_good_loss = 0.08\narrow_bad_loss = 0.03\narrow_min_visit_share = -0.2\ndefault_node_limit = 10000000\n",
        )
        .expect("write config");

        let loaded = load_config_from_path(&path);
        assert!(loaded.warning.is_some());
        assert_eq!(loaded.config.analysis.arrow_good_loss, 0.08);
        assert_eq!(loaded.config.analysis.arrow_bad_loss, 0.08);
        assert_eq!(loaded.config.analysis.arrow_min_visit_share, 0.0);

        let inherits = EngineProfile {
            id: "a".to_owned(),
            node_limit: None,
            ..EngineProfile::default()
        };
        let overrides = EngineProfile {
            id: "b".to_owned(),
            node_limit: Some(250_000),
            ..EngineProfile::default()
        };
        let explicit_unlimited = EngineProfile {
            id: "c".to_owned(),
            node_limit: Some(0),
            ..EngineProfile::default()
        };
        assert_eq!(
            loaded.config.effective_node_limit_for(&inherits),
            Some(10_000_000)
        );
        assert_eq!(
            loaded.config.effective_node_limit_for(&overrides),
            Some(250_000)
        );
        assert_eq!(
            loaded.config.effective_node_limit_for(&explicit_unlimited),
            None
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn board_patchers_preserve_comments_and_round_trip() {
        let dir = unique_temp_dir("patch_board");
        fs::create_dir_all(&dir).expect("create temp dir");
        let path = dir.join("config.toml");
        let original = "# keep me\nversion = 1\n\n[board]\npieces = \"cburnett\" # inline\n";
        fs::write(&path, original).expect("write config");

        let mut store = ConfigStore::load_from_path(path.clone());
        // Existing configs without `move_animation` default seamlessly to `Normal` (100 ms).
        assert_eq!(store.config().board.move_animation, MoveAnimation::Normal);
        assert_eq!(MoveAnimation::Off.duration(), Duration::ZERO);
        assert_eq!(MoveAnimation::Fast.duration(), Duration::from_millis(70));
        assert_eq!(MoveAnimation::Normal.duration(), Duration::from_millis(100));
        assert_eq!(MoveAnimation::Smooth.duration(), Duration::from_millis(150));

        store.set_board_pieces("merida").expect("set pieces");
        store.set_board_theme("wood4").expect("set theme");
        store
            .set_board_coordinates(BoardCoordinates::Outside)
            .expect("set coordinates");
        store
            .set_highlight_last_move(false)
            .expect("set highlight_last_move");
        store
            .set_highlight_check(false)
            .expect("set highlight_check");
        store
            .set_show_legal_moves(false)
            .expect("set show_legal_moves");
        store
            .set_move_animation(MoveAnimation::Smooth)
            .expect("set move_animation");

        let on_disk = fs::read_to_string(&path).expect("read config");
        assert!(on_disk.contains("# keep me"), "{on_disk}");
        assert!(
            on_disk.contains("pieces = \"merida\" # inline"),
            "{on_disk}"
        );
        assert!(on_disk.contains("theme = \"wood4\""), "{on_disk}");
        assert!(on_disk.contains("coordinates = \"outside\""), "{on_disk}");
        assert!(on_disk.contains("highlight_last_move = false"), "{on_disk}");
        assert!(on_disk.contains("highlight_check = false"), "{on_disk}");
        assert!(on_disk.contains("show_legal_moves = false"), "{on_disk}");
        assert!(on_disk.contains("move_animation = \"smooth\""), "{on_disk}");

        let reloaded = load_config_from_path(&path);
        assert_eq!(reloaded.warning, None);
        assert_eq!(reloaded.config.board, store.config().board);
        assert_eq!(reloaded.config.board.coordinates, BoardCoordinates::Outside);
        assert!(!reloaded.config.board.highlight_last_move);
        assert!(!reloaded.config.board.highlight_check);
        assert!(!reloaded.config.board.show_legal_moves);
        assert_eq!(reloaded.config.board.move_animation, MoveAnimation::Smooth);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn engine_profile_upsert_and_remove_preserve_comments_and_update_active() {
        let dir = unique_temp_dir("patch_engines");
        fs::create_dir_all(&dir).expect("create temp dir");
        let path = dir.join("config.toml");
        fs::write(
            &path,
            "# header comment\nversion = 1\n\n[board]\ntheme = \"wood4\"\n",
        )
        .expect("write config");

        let mut store = ConfigStore::load_from_path(path.clone());
        let mut sf = EngineProfile {
            id: store.config().next_engine_id("stockfish"),
            name: "Stockfish".to_owned(),
            path: PathBuf::from("/usr/bin/stockfish"),
            args: vec![],
            kind: EngineKindOverride::AlphaBeta,
            nibbler_defaults: true,
            node_limit: Some(0), // explicit unlimited
            uci_options: BTreeMap::new(),
        };
        sf.uci_options
            .insert("Threads".to_owned(), UciOptionValue::Int(4));
        sf.uci_options
            .insert("Hash".to_owned(), UciOptionValue::Int(256));
        store.upsert_engine_profile(sf.clone()).expect("add sf");
        assert_eq!(store.config().active_engine.as_deref(), Some("stockfish"));

        let mut lc0 = EngineProfile {
            id: store.config().next_engine_id("lc0"),
            name: "Lc0".to_owned(),
            path: PathBuf::from("/usr/bin/lc0"),
            args: vec!["--minibatch-size=256".to_owned()],
            kind: EngineKindOverride::Mcts,
            nibbler_defaults: true,
            node_limit: Some(10_000_000),
            uci_options: BTreeMap::new(),
        };
        lc0.uci_options.insert(
            "WeightsFile".to_owned(),
            UciOptionValue::String("/weights/bt4.pb.gz".to_owned()),
        );
        lc0.uci_options.insert(
            "Backend".to_owned(),
            UciOptionValue::String("cuda-auto".to_owned()),
        );
        store.upsert_engine_profile(lc0.clone()).expect("add lc0");
        assert_eq!(store.config().engines.len(), 2);

        // Update Stockfish in place: clear Hash, change MultiPV.
        sf.uci_options.remove("Hash");
        sf.uci_options
            .insert("MultiPV".to_owned(), UciOptionValue::Int(5));
        store.upsert_engine_profile(sf.clone()).expect("update sf");

        let on_disk = fs::read_to_string(&path).expect("read config");
        assert!(on_disk.contains("# header comment"), "{on_disk}");
        assert!(on_disk.contains("theme = \"wood4\""), "{on_disk}");
        let reloaded = load_config_from_path(&path);
        assert_eq!(reloaded.warning, None);
        assert_eq!(reloaded.config.engines, vec![sf.clone(), lc0.clone()]);
        assert_eq!(reloaded.config.engines[0].node_limit, Some(0));

        // Removing the active engine (`stockfish`) promotes `lc0` as active.
        store.remove_engine_profile("stockfish").expect("remove sf");
        assert_eq!(store.config().active_engine.as_deref(), Some("lc0"));
        assert_eq!(store.config().engines.len(), 1);

        // Removing the last engine clears both `engines` and `active_engine`.
        store.remove_engine_profile("lc0").expect("remove lc0");
        assert_eq!(store.config().active_engine, None);
        assert!(store.config().engines.is_empty());
        let reloaded = load_config_from_path(&path);
        assert_eq!(reloaded.warning, None);
        assert!(reloaded.config.engines.is_empty());
        assert_eq!(reloaded.config.active_engine, None);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn shortcuts_overrides_patch_in_place_and_clean_up_when_reset() {
        let dir = unique_temp_dir("shortcuts-patch");
        fs::create_dir_all(&dir).expect("create temp dir");
        let path = dir.join("config.toml");
        fs::write(
            &path,
            "# keep user comment\nversion = 1\n\n[board]\ntheme = \"brown\"\n",
        )
        .expect("seed config");

        let mut store = ConfigStore::load_from_path(path.clone());
        let mut overrides = BTreeMap::new();
        overrides.insert("first_move".to_owned(), "Home".to_owned());
        overrides.insert("toggle_arrows".to_owned(), String::new());
        overrides.insert("import_link".to_owned(), "Primary+U".to_owned());

        store
            .set_shortcut_overrides(overrides.clone())
            .expect("write shortcuts");

        let on_disk = fs::read_to_string(&path).expect("read config");
        assert!(on_disk.contains("# keep user comment"), "{on_disk}");
        assert!(on_disk.contains("[shortcuts]"), "{on_disk}");
        assert!(on_disk.contains("first_move = \"Home\""), "{on_disk}");
        assert!(on_disk.contains("toggle_arrows = \"\""), "{on_disk}");
        assert!(on_disk.contains("import_link = \"Primary+U\""), "{on_disk}");

        let reloaded = load_config_from_path(&path);
        assert_eq!(reloaded.warning, None);
        assert_eq!(reloaded.config.shortcuts, overrides);

        // Clearing overrides removes the `[shortcuts]` table while preserving user comments.
        store
            .set_shortcut_overrides(BTreeMap::new())
            .expect("clear shortcuts");
        let cleared = fs::read_to_string(&path).expect("read cleared config");
        assert!(cleared.contains("# keep user comment"), "{cleared}");
        assert!(!cleared.contains("[shortcuts]"), "{cleared}");

        let reloaded = load_config_from_path(&path);
        assert_eq!(reloaded.warning, None);
        assert!(reloaded.config.shortcuts.is_empty());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn window_geometry_normalizes_and_patches_in_place() {
        let dir = unique_temp_dir("window-geometry");
        fs::create_dir_all(&dir).expect("create temp dir");
        let path = dir.join("config.toml");
        fs::write(
            &path,
            "# preserve comment\nversion = 1\n\n[board]\ntheme = \"brown\"\n",
        )
        .expect("seed config");

        let mut store = ConfigStore::load_from_path(path.clone());
        assert!(store.config().window.is_default());
        assert_eq!(
            store.config().window.effective_size(),
            (DEFAULT_WINDOW_WIDTH, DEFAULT_WINDOW_HEIGHT)
        );

        store
            .set_window_geometry(WindowConfig {
                width: Some(1440),
                height: Some(900),
                maximized: false,
                panel_width: None,
            })
            .expect("save normal window geometry");
        let on_disk = fs::read_to_string(&path).expect("read config");
        assert!(on_disk.contains("# preserve comment"), "{on_disk}");
        assert!(on_disk.contains("[window]"), "{on_disk}");
        assert!(on_disk.contains("width = 1440"), "{on_disk}");
        assert!(on_disk.contains("height = 900"), "{on_disk}");
        assert!(!on_disk.contains("maximized"), "{on_disk}");

        let reloaded = load_config_from_path(&path);
        assert_eq!(reloaded.warning, None);
        assert_eq!(
            reloaded.config.window,
            WindowConfig {
                width: Some(1440),
                height: Some(900),
                maximized: false,
                panel_width: None,
            }
        );

        store
            .set_window_geometry(WindowConfig {
                width: Some(1440),
                height: Some(900),
                maximized: true,
                panel_width: None,
            })
            .expect("save maximized geometry");
        let on_disk = fs::read_to_string(&path).expect("read maximized config");
        assert!(on_disk.contains("maximized = true"), "{on_disk}");

        // The panel width is written only while it is customised.
        assert!(!on_disk.contains("panel_width"), "{on_disk}");
        let geometry = store.config().window;
        store
            .set_window_geometry(WindowConfig {
                panel_width: Some(480),
                ..geometry
            })
            .expect("save panel width");
        let on_disk = fs::read_to_string(&path).expect("read panel config");
        assert!(on_disk.contains("panel_width = 480"), "{on_disk}");
        assert_eq!(
            load_config_from_path(&path).config.window.panel_width,
            Some(480)
        );
        store
            .set_window_geometry(geometry)
            .expect("reset panel width");
        let on_disk = fs::read_to_string(&path).expect("read reset config");
        assert!(!on_disk.contains("panel_width"), "{on_disk}");

        // Out-of-range manual edits are clamped with a non-fatal warning.
        fs::write(
            &path,
            "version = 1\n\n[window]\nwidth = 100\nheight = 99999\npanel_width = 10\n",
        )
        .expect("write out-of-range window");
        let clamped = load_config_from_path(&path);
        assert!(clamped.warning.is_some());
        assert_eq!(
            clamped.config.window,
            WindowConfig {
                width: Some(MIN_WINDOW_WIDTH),
                height: Some(MAX_WINDOW_HEIGHT),
                maximized: false,
                panel_width: Some(MIN_PANEL_WIDTH),
            }
        );

        let _ = fs::remove_dir_all(&dir);
    }
}

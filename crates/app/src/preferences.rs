//! Preferences state updates, input parsers/formatters, and read-only Shortcuts projection.
//!
//! Kept headless (no Slint types) so every preference edit, threshold parser, node-limit parser,
//! and shortcut overview row is unit-testable without opening a window.

use std::path::Path;

use luft_core::{Nag, detect_engine_kind};
use luft_engine::{EngineIdentity, UciOption, UciOptionKind, analysis_default_options};

use crate::action::Action;
use crate::arrows::ArrowLabel;
use crate::config::{BoardCoordinates, EngineProfile, EvalBarPlacement, ScorePov, UciOptionValue};
use crate::keymap::Keymap;

/// One preference edit triggered from the Preferences window.
///
/// Dispatched through [`Action::UpdatePreference`] so `AppState` updates live view state and
/// emits [`crate::Effect::PersistPreference`] to patch `config.toml` in place.
#[derive(Debug, Clone, PartialEq)]
pub enum PreferenceUpdate {
    ScorePov(ScorePov),
    EvalBar(EvalBarPlacement),
    BoardPieces(String),
    BoardTheme(String),
    BoardCoordinates(BoardCoordinates),
    HighlightLastMove(bool),
    HighlightCheck(bool),
    ShowLegalMoves(bool),
    ShowArrows(bool),
    ArrowLabel(ArrowLabel),
    ShowNextMoveArrow(bool),
    ShowLc0Stats(bool),
    ArrowGoodLoss(f64),
    ArrowBadLoss(f64),
    ArrowMaxLoss(f64),
    ArrowMinVisitShare(f64),
    DefaultNodeLimit(Option<u64>),
    ResetAnalysisThresholds,
    AddEngineProfile,
    RemoveEngineProfile(String),
    UpdateEngineProfile(EngineProfile),
    SetEngineUciOption {
        profile_id: String,
        name: String,
        value: Option<UciOptionValue>,
    },
    ResetEngineUciOptions(String),
}

/// Format a piece-set directory id (e.g. `"kiwen-suwi"`, `"cburnett"`) into a clean display label.
#[must_use]
pub fn piece_set_display_name(id: &str) -> String {
    match id {
        "cburnett" => "Cburnett".to_owned(),
        "mpchess" => "MPChess".to_owned(),
        "rhosgfx" => "RhosGFX".to_owned(),
        _ => id
            .split(['-', '_'])
            .filter(|part| !part.is_empty())
            .map(|part| {
                let mut chars = part.chars();
                match chars.next() {
                    Some(first) => {
                        let mut out = first.to_uppercase().to_string();
                        out.push_str(chars.as_str());
                        out
                    }
                    None => String::new(),
                }
            })
            .collect::<Vec<_>>()
            .join(" "),
    }
}

/// One row of the read-only Shortcuts tab in Preferences.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShortcutOverviewRow {
    pub is_header: bool,
    pub label: String,
    pub shortcut: String,
}

/// Section order in the read-only Shortcuts overview.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum ShortcutCategory {
    Navigation,
    Variations,
    Engine,
    BoardAndView,
    FileAndEdit,
    Annotations,
}

impl ShortcutCategory {
    const ALL: [Self; 6] = [
        Self::Navigation,
        Self::Variations,
        Self::Engine,
        Self::BoardAndView,
        Self::FileAndEdit,
        Self::Annotations,
    ];

    const fn title(self) -> &'static str {
        match self {
            Self::Navigation => "Navigation",
            Self::Variations => "Variations",
            Self::Engine => "Engine & Analysis",
            Self::BoardAndView => "Board & View",
            Self::FileAndEdit => "File, Clipboard & App",
            Self::Annotations => "Annotations",
        }
    }
}

fn describe_action(action: &Action) -> Option<(ShortcutCategory, &'static str)> {
    use ShortcutCategory::*;
    Some(match action {
        Action::PrevMove => (Navigation, "Previous move"),
        Action::NextMove => (Navigation, "Next move"),
        Action::FirstMove => (Navigation, "First move"),
        Action::LastMove => (Navigation, "Last move"),
        Action::PrevVariation => (Navigation, "Previous variation"),
        Action::NextVariation => (Navigation, "Next variation"),
        Action::VariationBranchPoint => (Navigation, "Variation branch point"),
        Action::ReturnToMainLine => (Navigation, "Return to main line"),

        Action::PromoteVariation => (Variations, "Promote variation"),
        Action::PromoteToMainLine => (Variations, "Promote to main line"),
        Action::DeleteFromHere => (Variations, "Delete from here"),

        Action::ToggleAnalysis => (Engine, "Start / stop analysis"),
        Action::OpenGameAnalysis => (Engine, "Whole-game analysis"),
        Action::PlayEngineLine(0) => (Engine, "Play best engine move"),
        Action::PlayEngineLine(1) => (Engine, "Play 2nd engine line"),
        Action::PlayEngineLine(2) => (Engine, "Play 3rd engine line"),
        Action::PlayEngineLine(3) => (Engine, "Play 4th engine line"),

        Action::FlipBoard => (BoardAndView, "Flip board"),
        Action::ToggleArrows => (BoardAndView, "Toggle engine arrows"),
        Action::ToggleEvalBar => (BoardAndView, "Toggle evaluation bar"),
        Action::ClearDrawings => (BoardAndView, "Clear board drawings"),
        Action::CancelInteraction => (BoardAndView, "Cancel selection / close dialog"),

        Action::NewGame => (FileAndEdit, "New game"),
        Action::OpenPgn => (FileAndEdit, "Open PGN"),
        Action::SavePgn => (FileAndEdit, "Save PGN"),
        Action::CopyFen => (FileAndEdit, "Copy FEN"),
        Action::CopyPgn => (FileAndEdit, "Copy PGN"),
        Action::SmartPaste => (FileAndEdit, "Smart paste (FEN / PGN)"),
        Action::OpenPreferences => (FileAndEdit, "Preferences"),

        Action::SetMoveNag(Some(Nag::GOOD)) => (Annotations, "Mark good move (!)"),
        Action::SetMoveNag(Some(Nag::MISTAKE)) => (Annotations, "Mark mistake (?)"),
        Action::SetMoveNag(Some(Nag::BRILLIANT)) => (Annotations, "Mark brilliant move (!!)"),
        Action::SetMoveNag(Some(Nag::BLUNDER)) => (Annotations, "Mark blunder (??)"),
        Action::SetMoveNag(Some(Nag::INTERESTING)) => (Annotations, "Mark interesting move (!?)"),
        Action::SetMoveNag(Some(Nag::DUBIOUS)) => (Annotations, "Mark dubious move (?!)"),
        _ => return None,
    })
}

/// Project every binding in `keymap` into section headers and action rows for Preferences.
#[must_use]
pub fn project_shortcuts_overview(keymap: &Keymap, is_macos: bool) -> Vec<ShortcutOverviewRow> {
    let mut rows = Vec::new();
    for category in ShortcutCategory::ALL {
        let mut entries: Vec<ShortcutOverviewRow> = keymap
            .bindings()
            .iter()
            .filter_map(|binding| {
                let (cat, title) = describe_action(&binding.action)?;
                if cat != category {
                    return None;
                }
                Some(ShortcutOverviewRow {
                    is_header: false,
                    label: title.to_owned(),
                    shortcut: binding.chord.display_label(is_macos),
                })
            })
            .collect();
        if !entries.is_empty() {
            rows.push(ShortcutOverviewRow {
                is_header: true,
                label: category.title().to_owned(),
                shortcut: String::new(),
            });
            rows.append(&mut entries);
        }
    }
    rows
}

/// Format an optional node limit for the Preferences input box (e.g. `""`, `"500k"`, `"10M"`).
#[must_use]
pub fn format_node_limit_input(limit: Option<u64>) -> String {
    let Some(n) = limit.filter(|&n| n > 0) else {
        return String::new();
    };
    if n.is_multiple_of(1_000_000_000) {
        format!("{}G", n / 1_000_000_000)
    } else if n.is_multiple_of(1_000_000) {
        format!("{}M", n / 1_000_000)
    } else if n.is_multiple_of(1_000) {
        format!("{}k", n / 1_000)
    } else {
        n.to_string()
    }
}

/// Parse a user-entered node limit (`""` / `"0"` / `"unlimited"` -> `Ok(None)`; supports
/// `,`/`_` separators and optional `k`/`M`/`G` suffixes, e.g. `"10M"`, `"2.5M"`, `"500k"`).
pub fn parse_node_limit(input: &str) -> Result<Option<u64>, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("unlimited") {
        return Ok(None);
    }
    let cleaned: String = trimmed
        .chars()
        .filter(|&ch| ch != ',' && ch != '_' && !ch.is_whitespace())
        .collect();
    if cleaned.is_empty() {
        return Ok(None);
    }

    let (num_part, multiplier) = match cleaned.chars().last() {
        Some('k' | 'K') => (&cleaned[..cleaned.len() - 1], 1_000.0_f64),
        Some('m' | 'M') => (&cleaned[..cleaned.len() - 1], 1_000_000.0_f64),
        Some('g' | 'G') => (&cleaned[..cleaned.len() - 1], 1_000_000_000.0_f64),
        _ => (cleaned.as_str(), 1.0_f64),
    };

    if num_part.is_empty() {
        return Err("Enter a node count (e.g. 10M, 500k) or leave blank for unlimited".to_owned());
    }

    let parsed = if multiplier == 1.0 {
        num_part.parse::<u64>().map_err(|_| {
            "Invalid node limit: use a non-negative integer or suffix like 500k / 10M".to_owned()
        })?
    } else {
        let val = num_part.parse::<f64>().map_err(|_| {
            "Invalid node limit: use a non-negative number with optional k/M/G suffix".to_owned()
        })?;
        if !val.is_finite() || val < 0.0 {
            return Err("Node limit must be a non-negative number".to_owned());
        }
        let scaled = (val * multiplier).round();
        #[allow(clippy::cast_precision_loss)] // range guard only
        if !scaled.is_finite() || scaled > i64::MAX as f64 {
            return Err("Node limit is too large".to_owned());
        }
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        {
            scaled as u64
        }
    };

    if parsed == 0 {
        return Ok(None);
    }
    let max_toml = i64::MAX.cast_unsigned();
    if parsed > max_toml {
        return Err("Node limit is too large".to_owned());
    }
    Ok(Some(parsed))
}

/// Format an expected-score loss threshold cleanly (`0.02`, `0.025`, `0.10`).
#[must_use]
pub fn format_loss(value: f64) -> String {
    let clamped = value.clamp(0.0, 1.0);
    let rounded_3 = (clamped * 1000.0).round() / 1000.0;
    let rounded_2 = (clamped * 100.0).round() / 100.0;
    if (rounded_3 - rounded_2).abs() < 1e-6 {
        format!("{rounded_2:.2}")
    } else {
        format!("{rounded_3:.3}")
    }
}

/// Format a visit-share fraction (`0.01`) as a percentage string (`1.0%`).
#[must_use]
pub fn format_visit_share_percent(share: f64) -> String {
    let pct = (share.clamp(0.0, 1.0) * 1000.0).round() / 10.0;
    format!("{pct:.1}%")
}

/// Standard Hash (MB) sizes stepped through in Preferences -> Engines.
pub const HASH_MB_STEPS: [i64; 10] = [16, 32, 64, 128, 256, 512, 1024, 2048, 4096, 8192];

/// Step a Hash (MB) option (`None` = engine default) up (`delta > 0`) or down (`delta < 0`).
#[must_use]
pub fn step_hash_mb(current: Option<i64>, delta: i32) -> Option<i64> {
    if delta == 0 {
        return current;
    }
    match current {
        None => {
            if delta > 0 {
                Some(HASH_MB_STEPS[0])
            } else {
                None
            }
        }
        Some(mb) if delta > 0 => HASH_MB_STEPS
            .iter()
            .copied()
            .find(|&step| step > mb)
            .or_else(|| HASH_MB_STEPS.last().copied()),
        Some(mb) => HASH_MB_STEPS.iter().rev().copied().find(|&step| step < mb),
    }
}

/// Step a Hash (MB) option (`None` = engine default) up (`delta > 0`) or down (`delta < 0`),
/// respecting optional advertised `[min, max]` bounds.
#[must_use]
pub fn step_hash_mb_bounded(
    current: Option<i64>,
    delta: i32,
    min: Option<i64>,
    max: Option<i64>,
) -> Option<i64> {
    if delta == 0 {
        return current;
    }
    let lo = min.unwrap_or(1).max(1);
    let hi = max.unwrap_or(i64::MAX).max(lo);
    let steps: Vec<i64> = [
        16_i64, 32, 64, 128, 256, 512, 1024, 2048, 4096, 8192, 16384, 32768, 65536,
    ]
    .into_iter()
    .filter(|&s| s >= lo && s <= hi)
    .collect();

    match current {
        None => {
            if delta > 0 {
                Some(steps.first().copied().unwrap_or(lo))
            } else {
                None
            }
        }
        Some(mb) if delta > 0 => steps.iter().copied().find(|&step| step > mb).or_else(|| {
            if mb < hi {
                Some(mb.saturating_mul(2).min(hi))
            } else {
                Some(hi)
            }
        }),
        Some(mb) => steps.iter().rev().copied().find(|&step| step < mb),
    }
}

/// Parse a user-typed integer for a `StepperRow` or UCI `spin` option.
///
/// - Empty text or `"default"` (case-insensitive) -> `Ok(None)` (clear override).
/// - Accepts `,` / `_` separators and (when `allow_mb_suffix` is true) optional `MB`/`M`/`GB`/`G`
///   suffixes (e.g. `"512 MB"`, `"2GB"` -> `2048`).
/// - Clamps valid integers to `[min, max]`.
/// - Returns `Err` for unparseable text.
pub fn parse_spin_input(
    input: &str,
    min: Option<i64>,
    max: Option<i64>,
    allow_mb_suffix: bool,
) -> Result<Option<i64>, &'static str> {
    let trimmed = input.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("default") {
        return Ok(None);
    }
    let cleaned: String = trimmed
        .chars()
        .filter(|&ch| ch != ',' && ch != '_' && !ch.is_whitespace())
        .collect();
    if cleaned.is_empty() {
        return Ok(None);
    }

    let (num_part, multiplier) = if allow_mb_suffix {
        let lower = cleaned.to_ascii_lowercase();
        if lower.ends_with("gb") {
            (&cleaned[..cleaned.len() - 2], 1024_i64)
        } else if lower.ends_with("mb") {
            (&cleaned[..cleaned.len() - 2], 1_i64)
        } else if lower.ends_with('g') {
            (&cleaned[..cleaned.len() - 1], 1024_i64)
        } else if lower.ends_with('m') {
            (&cleaned[..cleaned.len() - 1], 1_i64)
        } else {
            (cleaned.as_str(), 1_i64)
        }
    } else {
        (cleaned.as_str(), 1_i64)
    };

    let raw = num_part.parse::<i64>().map_err(|_| "invalid integer")?;
    let scaled = raw.saturating_mul(multiplier);
    let clamped = clamp_i64(scaled, min, max);
    Ok(Some(clamped))
}

fn clamp_i64(value: i64, min: Option<i64>, max: Option<i64>) -> i64 {
    let value = min.map_or(value, |lo| value.max(lo));
    max.map_or(value, |hi| value.min(hi))
}

/// Parse a user-typed expected-score loss threshold (`0.0..=1.0`, rounded to 3 decimals).
#[must_use]
pub fn parse_loss_input(input: &str) -> Option<f64> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }
    let value = trimmed.parse::<f64>().ok()?;
    if !value.is_finite() {
        return None;
    }
    let clamped = value.clamp(0.0, 1.0);
    Some((clamped * 1000.0).round() / 1000.0)
}

/// Parse a user-typed MCTS visit-share percentage (e.g. `"1.5%"` or `"1.5"` -> `0.015`),
/// clamped to `0%..=100%` (`0.0..=1.0`).
#[must_use]
pub fn parse_visit_share_percent_input(input: &str) -> Option<f64> {
    let trimmed = input.trim().trim_end_matches('%').trim();
    if trimmed.is_empty() {
        return None;
    }
    let pct = trimmed.parse::<f64>().ok()?;
    if !pct.is_finite() {
        return None;
    }
    let clamped = pct.clamp(0.0, 100.0);
    Some(((clamped / 100.0) * 10_000.0).round() / 10_000.0)
}

/// Whether UCI option `name` is a GUI-managed `UCI_*` option hidden from Preferences.
#[must_use]
pub fn is_hidden_uci_option(name: &str) -> bool {
    let trimmed = name.trim();
    trimmed.len() >= 4 && trimmed[..4].eq_ignore_ascii_case("uci_")
}

/// Clone `identity` with its [`luft_core::EngineKind`] adjusted for `profile.kind`.
#[must_use]
pub fn effective_identity_for_profile(
    identity: &EngineIdentity,
    profile: &EngineProfile,
) -> EngineIdentity {
    let mut effective = identity.clone();
    effective.kind = detect_engine_kind(
        effective.name.as_deref().unwrap_or_default(),
        profile.kind.forced_kind(),
    );
    effective
}

/// Nibbler analysis default value applied to `name` when `profile.nibbler_defaults` is enabled.
#[must_use]
pub fn nibbler_default_for_option(
    identity: &EngineIdentity,
    profile: &EngineProfile,
    name: &str,
) -> Option<String> {
    if !profile.nibbler_defaults {
        return None;
    }
    let effective = effective_identity_for_profile(identity, profile);
    analysis_default_options(&effective)
        .into_iter()
        .find(|(opt_name, _)| opt_name.eq_ignore_ascii_case(name))
        .map(|(_, val)| val)
}

/// Normalize a candidate UCI option override against the engine's advertised schema and any
/// active Nibbler default. Clears redundant overrides that already equal the unmodified engine default.
#[must_use]
pub fn normalize_uci_option_override(
    option: &UciOption,
    nibbler_default: Option<&str>,
    candidate: Option<UciOptionValue>,
) -> Option<UciOptionValue> {
    let value = candidate?;
    match &option.kind {
        UciOptionKind::Check { default } => {
            let b = match value {
                UciOptionValue::Bool(b) => b,
                UciOptionValue::String(ref s) if s.eq_ignore_ascii_case("true") => true,
                UciOptionValue::String(ref s) if s.eq_ignore_ascii_case("false") => false,
                _ => return Some(value),
            };
            if nibbler_default.is_none() && *default == Some(b) {
                None
            } else {
                Some(UciOptionValue::Bool(b))
            }
        }
        UciOptionKind::Spin { default, min, max } => {
            let n = match value {
                UciOptionValue::Int(n) => clamp_i64(n, *min, *max),
                UciOptionValue::String(ref s) => {
                    let parsed = s.trim().parse::<i64>().ok()?;
                    clamp_i64(parsed, *min, *max)
                }
                UciOptionValue::Bool(_) => return None,
            };
            if nibbler_default.is_none() && *default == Some(n) {
                None
            } else {
                Some(UciOptionValue::Int(n))
            }
        }
        UciOptionKind::Combo { default, vars } => {
            let text = value.to_uci_value();
            let canonical = vars
                .iter()
                .find(|v| v.eq_ignore_ascii_case(&text))
                .cloned()
                .unwrap_or(text);
            if nibbler_default.is_none()
                && default
                    .as_deref()
                    .is_some_and(|d| d.eq_ignore_ascii_case(&canonical))
            {
                None
            } else {
                Some(UciOptionValue::String(canonical))
            }
        }
        UciOptionKind::String { default } => {
            let text = value.to_uci_value();
            if nibbler_default.is_none() && text == *default {
                None
            } else {
                Some(UciOptionValue::String(text))
            }
        }
        UciOptionKind::Button | UciOptionKind::Unknown { .. } => None,
    }
}

/// Widget type rendered for one dynamic UCI option row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UciOptionWidgetKind {
    Check = 0,
    Spin = 1,
    Combo = 2,
    String = 3,
    Button = 4,
}

/// Headless view model for one dynamic UCI option row in Preferences -> Engines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UciOptionRowView {
    pub name: String,
    pub kind: UciOptionWidgetKind,
    pub meta: String,
    pub modified: bool,
    pub bool_value: bool,
    pub text_value: String,
    pub placeholder: String,
    pub combo_vars: Vec<String>,
    pub combo_index: usize,
    pub button_enabled: bool,
}

/// Full dynamic UCI options projection for one engine profile.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct UciOptionsProjection {
    pub rows: Vec<UciOptionRowView>,
    pub total_visible: usize,
    pub modified_count: usize,
}

/// Project an engine's advertised [`UciOption`]s into typed Preferences rows, hiding
/// GUI-managed `UCI_*` options and applying search + modified-only filters.
#[must_use]
pub fn project_uci_option_rows(
    identity: &EngineIdentity,
    profile: &EngineProfile,
    filter: &str,
    modified_only: bool,
    button_enabled: bool,
) -> UciOptionsProjection {
    let effective = effective_identity_for_profile(identity, profile);
    let nibbler_defaults: Vec<(String, String)> = if profile.nibbler_defaults {
        analysis_default_options(&effective)
    } else {
        Vec::new()
    };
    let needle = filter.trim().to_ascii_lowercase();

    let mut rows = Vec::new();
    let mut total_visible = 0usize;
    let mut modified_count = 0usize;

    for option in &effective.options {
        if is_hidden_uci_option(&option.name) {
            continue;
        }
        if matches!(option.kind, UciOptionKind::Unknown { .. }) {
            continue;
        }

        let user_override = profile
            .uci_options
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(&option.name))
            .map(|(_, v)| v);
        let nibbler_val = nibbler_defaults
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(&option.name))
            .map(|(_, v)| v.as_str());
        let modified = !matches!(option.kind, UciOptionKind::Button) && user_override.is_some();

        total_visible += 1;
        if modified {
            modified_count += 1;
        }

        if modified_only && !modified {
            continue;
        }
        if !needle.is_empty() && !option.name.to_ascii_lowercase().contains(&needle) {
            continue;
        }

        let row = match &option.kind {
            UciOptionKind::Check { default } => {
                let effective_bool = user_override
                    .and_then(|v| match v {
                        UciOptionValue::Bool(b) => Some(*b),
                        UciOptionValue::String(s) if s.eq_ignore_ascii_case("true") => Some(true),
                        UciOptionValue::String(s) if s.eq_ignore_ascii_case("false") => Some(false),
                        _ => None,
                    })
                    .or_else(|| nibbler_val.map(|v| v.eq_ignore_ascii_case("true")))
                    .or(*default)
                    .unwrap_or(false);
                let mut meta = match default {
                    Some(true) => "Default: true".to_owned(),
                    Some(false) => "Default: false".to_owned(),
                    None => "Boolean option".to_owned(),
                };
                if let Some(nib) = nibbler_val {
                    meta.push_str(&format!(" · Nibbler: {nib}"));
                }
                UciOptionRowView {
                    name: option.name.clone(),
                    kind: UciOptionWidgetKind::Check,
                    meta,
                    modified,
                    bool_value: effective_bool,
                    text_value: String::new(),
                    placeholder: String::new(),
                    combo_vars: Vec::new(),
                    combo_index: 0,
                    button_enabled: false,
                }
            }
            UciOptionKind::Spin { default, min, max } => {
                let text_value = user_override
                    .and_then(|v| match v {
                        UciOptionValue::Int(n) => Some(n.to_string()),
                        UciOptionValue::String(s) => {
                            s.trim().parse::<i64>().ok().map(|n| n.to_string())
                        }
                        UciOptionValue::Bool(_) => None,
                    })
                    .unwrap_or_default();
                let placeholder = nibbler_val
                    .map(str::to_owned)
                    .or_else(|| default.map(|d| d.to_string()))
                    .unwrap_or_else(|| "Default".to_owned());
                let mut parts = Vec::new();
                if let Some(d) = default {
                    parts.push(format!("Default: {d}"));
                }
                match (min, max) {
                    (Some(lo), Some(hi)) => parts.push(format!("Range: {lo}–{hi}")),
                    (Some(lo), None) => parts.push(format!("Min: {lo}")),
                    (None, Some(hi)) => parts.push(format!("Max: {hi}")),
                    (None, None) => {}
                }
                if let Some(nib) = nibbler_val {
                    parts.push(format!("Nibbler: {nib}"));
                }
                UciOptionRowView {
                    name: option.name.clone(),
                    kind: UciOptionWidgetKind::Spin,
                    meta: parts.join(" · "),
                    modified,
                    bool_value: false,
                    text_value,
                    placeholder,
                    combo_vars: Vec::new(),
                    combo_index: 0,
                    button_enabled: false,
                }
            }
            UciOptionKind::Combo { default, vars } => {
                let effective_choice = user_override
                    .map(UciOptionValue::to_uci_value)
                    .or_else(|| nibbler_val.map(str::to_owned))
                    .or_else(|| default.clone())
                    .unwrap_or_default();
                let mut combo_vars = vars.clone();
                if !effective_choice.is_empty()
                    && !combo_vars
                        .iter()
                        .any(|v| v.eq_ignore_ascii_case(&effective_choice))
                {
                    combo_vars.push(effective_choice.clone());
                }
                let combo_index = combo_vars
                    .iter()
                    .position(|v| v.eq_ignore_ascii_case(&effective_choice))
                    .unwrap_or(0);
                let mut meta = match default {
                    Some(d) if !d.is_empty() => format!("Default: {d}"),
                    _ => "Choice".to_owned(),
                };
                if let Some(nib) = nibbler_val {
                    meta.push_str(&format!(" · Nibbler: {nib}"));
                }
                UciOptionRowView {
                    name: option.name.clone(),
                    kind: UciOptionWidgetKind::Combo,
                    meta,
                    modified,
                    bool_value: false,
                    text_value: effective_choice,
                    placeholder: String::new(),
                    combo_vars,
                    combo_index,
                    button_enabled: false,
                }
            }
            UciOptionKind::String { default } => {
                let text_value = user_override
                    .map(UciOptionValue::to_uci_value)
                    .unwrap_or_default();
                let placeholder = nibbler_val
                    .map(str::to_owned)
                    .filter(|s| !s.is_empty())
                    .or_else(|| (!default.is_empty()).then(|| default.clone()))
                    .unwrap_or_else(|| "<empty>".to_owned());
                let mut meta = if default.is_empty() {
                    "Default: <empty>".to_owned()
                } else {
                    format!("Default: {default}")
                };
                if let Some(nib) = nibbler_val {
                    meta.push_str(&format!(" · Nibbler: {nib}"));
                }
                UciOptionRowView {
                    name: option.name.clone(),
                    kind: UciOptionWidgetKind::String,
                    meta,
                    modified,
                    bool_value: false,
                    text_value,
                    placeholder,
                    combo_vars: Vec::new(),
                    combo_index: 0,
                    button_enabled: false,
                }
            }
            UciOptionKind::Button => {
                let meta = if button_enabled {
                    "Action on active engine".to_owned()
                } else {
                    "Start this engine to trigger".to_owned()
                };
                UciOptionRowView {
                    name: option.name.clone(),
                    kind: UciOptionWidgetKind::Button,
                    meta,
                    modified: false,
                    bool_value: false,
                    text_value: String::new(),
                    placeholder: String::new(),
                    combo_vars: Vec::new(),
                    combo_index: 0,
                    button_enabled,
                }
            }
            UciOptionKind::Unknown { .. } => continue,
        };
        rows.push(row);
    }

    UciOptionsProjection {
        rows,
        total_visible,
        modified_count,
    }
}

/// Format an engine profile's `node_limit` for the Preferences text field:
/// - `None` (inherit `[analysis].default_node_limit`) -> `""`
/// - `Some(0)` (explicit unlimited) -> `"unlimited"`
/// - `Some(n)` -> `"500k"`, `"10M"`, etc.
#[must_use]
pub fn format_engine_node_limit(limit: Option<u64>) -> String {
    match limit {
        None => String::new(),
        Some(0) => "unlimited".to_owned(),
        Some(n) => format_node_limit_input(Some(n)),
    }
}

/// Parse an engine profile's `node_limit` input:
/// - `""` or `"default"` -> `Ok(None)` (inherit global default)
/// - `"0"` or `"unlimited"` -> `Ok(Some(0))` (explicit unlimited override)
/// - positive count (`"500k"`, `"10M"`) -> `Ok(Some(n))`
pub fn parse_engine_node_limit(input: &str) -> Result<Option<u64>, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("default") {
        return Ok(None);
    }
    if trimmed == "0" || trimmed.eq_ignore_ascii_case("unlimited") {
        return Ok(Some(0));
    }
    parse_node_limit(trimmed)
}

/// Split a shell-like argument string into `Vec<String>` (supporting single/double quotes and
/// backslash escapes inside double quotes or unquoted text).
pub fn parse_cli_args(input: &str) -> Result<Vec<String>, String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut in_token = false;
    let mut quote: Option<char> = None;
    let mut chars = input.chars().peekable();

    while let Some(ch) = chars.next() {
        match quote {
            Some('\'') => {
                if ch == '\'' {
                    quote = None;
                } else {
                    current.push(ch);
                }
            }
            Some('"') => {
                if ch == '"' {
                    quote = None;
                } else if ch == '\\'
                    && let Some(&next) = chars.peek()
                    && (next == '"' || next == '\\')
                {
                    chars.next();
                    current.push(next);
                } else {
                    current.push(ch);
                }
            }
            None => match ch {
                c if c.is_whitespace() => {
                    if in_token {
                        args.push(std::mem::take(&mut current));
                        in_token = false;
                    }
                }
                '\'' | '"' => {
                    quote = Some(ch);
                    in_token = true;
                }
                '\\' => {
                    in_token = true;
                    if let Some(next) = chars.next() {
                        current.push(next);
                    } else {
                        current.push('\\');
                    }
                }
                _ => {
                    in_token = true;
                    current.push(ch);
                }
            },
            Some(_) => {}
        }
    }

    if let Some(q) = quote {
        return Err(format!("Unclosed {q} quote in arguments"));
    }
    if in_token {
        args.push(current);
    }
    Ok(args)
}

/// Format CLI arguments back into a single editable line, quoting args containing whitespace or quotes.
#[must_use]
pub fn format_cli_args(args: &[String]) -> String {
    args.iter()
        .map(|arg| {
            let needs_quotes = arg.is_empty()
                || arg
                    .chars()
                    .any(|c| c.is_whitespace() || c == '"' || c == '\'');
            if !needs_quotes {
                arg.clone()
            } else {
                let escaped = arg.replace('\\', "\\\\").replace('"', "\\\"");
                format!("\"{escaped}\"")
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Suggest a friendly profile display name from an engine binary path (e.g. `stockfish` -> `"Stockfish"`).
#[must_use]
pub fn infer_engine_name_from_path(path: &Path) -> Option<String> {
    let stem = path.file_stem()?.to_str()?.trim();
    if stem.is_empty() {
        return None;
    }
    let lower = stem.to_ascii_lowercase();
    if lower == "lc0" || lower.starts_with("lc0-") || lower.starts_with("lc0_") {
        return Some("Lc0".to_owned());
    }
    if lower == "stockfish" || lower.starts_with("stockfish-") || lower.starts_with("stockfish_") {
        return Some("Stockfish".to_owned());
    }
    let mut chars = stem.chars();
    let first = chars.next()?;
    let mut out = first.to_uppercase().to_string();
    out.push_str(chars.as_str());
    Some(out)
}

/// Whether changing UCI option `name` can alter cached evaluations or PV counts and therefore
/// must clear the per-node [`crate::AnalysisCache`].
///
/// Performance-only options (`Threads`, `Hash`, `Backend`, `Move Overhead`, `Ponder`, etc.)
/// return `false` so cached analysis survives while the active search restarts with the new value.
#[must_use]
pub fn option_invalidates_analysis_cache(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "weightsfile"
            | "evalfile"
            | "evalfilesmall"
            | "syzygypath"
            | "syzygyprobedepth"
            | "syzygyprobelimit"
            | "syzygy50moverule"
            | "multipv"
            | "contempt"
            | "contemptmode"
            | "analysis contempt"
            | "scoretype"
            | "wdlcalibrationelo"
            | "wdlevalobjectivity"
            | "uci_showwdl"
            | "uci_limitstrength"
            | "uci_elo"
            | "skill level"
            | "smartpruningfactor"
            | "policytemperature"
            | "temperature"
    ) || lower.starts_with("cpuct")
        || lower.starts_with("fpu")
        || lower.starts_with("drawscore")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts_overview_covers_every_default_binding_with_headers() {
        let keymap = Keymap::default();
        let rows = project_shortcuts_overview(&keymap, false);
        let headers = rows.iter().filter(|r| r.is_header).count();
        let entries = rows.iter().filter(|r| !r.is_header).count();
        assert_eq!(headers, 6);
        assert_eq!(entries, keymap.bindings().len());
        assert!(
            rows.iter()
                .any(|r| r.label == "Preferences" && r.shortcut == "Ctrl+,")
        );

        let mac_rows = project_shortcuts_overview(&keymap, true);
        assert!(
            mac_rows
                .iter()
                .any(|r| r.label == "Preferences" && r.shortcut == "Cmd+,")
        );
    }

    #[test]
    fn node_limit_parses_and_formats_cleanly() {
        assert_eq!(parse_node_limit(""), Ok(None));
        assert_eq!(parse_node_limit("   "), Ok(None));
        assert_eq!(parse_node_limit("0"), Ok(None));
        assert_eq!(parse_node_limit("unlimited"), Ok(None));
        assert_eq!(parse_node_limit("50000"), Ok(Some(50_000)));
        assert_eq!(parse_node_limit("1,000,000"), Ok(Some(1_000_000)));
        assert_eq!(parse_node_limit("500k"), Ok(Some(500_000)));
        assert_eq!(parse_node_limit("10M"), Ok(Some(10_000_000)));
        assert_eq!(parse_node_limit("2.5m"), Ok(Some(2_500_000)));
        assert_eq!(parse_node_limit("1G"), Ok(Some(1_000_000_000)));
        assert!(parse_node_limit("-5").is_err());
        assert!(parse_node_limit("abc").is_err());
        assert!(parse_node_limit("M").is_err());

        assert_eq!(format_node_limit_input(None), "");
        assert_eq!(format_node_limit_input(Some(0)), "");
        assert_eq!(format_node_limit_input(Some(500_000)), "500k");
        assert_eq!(format_node_limit_input(Some(10_000_000)), "10M");
        assert_eq!(format_node_limit_input(Some(1_000_000_000)), "1G");
        assert_eq!(format_node_limit_input(Some(123_456)), "123456");
    }

    #[test]
    fn threshold_formatters_are_compact() {
        assert_eq!(format_loss(0.02), "0.02");
        assert_eq!(format_loss(0.025), "0.025");
        assert_eq!(format_loss(0.10), "0.10");
        assert_eq!(format_visit_share_percent(0.01), "1.0%");
        assert_eq!(format_visit_share_percent(0.025), "2.5%");
    }

    #[test]
    fn piece_set_display_names_are_formatted_cleanly() {
        assert_eq!(piece_set_display_name("cburnett"), "Cburnett");
        assert_eq!(piece_set_display_name("kiwen-suwi"), "Kiwen Suwi");
        assert_eq!(piece_set_display_name("mpchess"), "MPChess");
        assert_eq!(piece_set_display_name("rhosgfx"), "RhosGFX");
        assert_eq!(piece_set_display_name("my_custom_set"), "My Custom Set");
    }

    #[test]
    fn cli_args_and_engine_node_limit_round_trip_cleanly() {
        assert_eq!(parse_cli_args(""), Ok(Vec::new()));
        assert_eq!(
            parse_cli_args("--threads=4 --weights=\"/my nets/bt4.pb.gz\" 'a b'"),
            Ok(vec![
                "--threads=4".to_owned(),
                "--weights=/my nets/bt4.pb.gz".to_owned(),
                "a b".to_owned(),
            ])
        );
        assert!(parse_cli_args("--weights=\"unclosed").is_err());

        let formatted = format_cli_args(&[
            "--backend=cuda".to_owned(),
            "/path with spaces/net.pb.gz".to_owned(),
        ]);
        assert_eq!(formatted, "--backend=cuda \"/path with spaces/net.pb.gz\"");
        assert_eq!(
            parse_cli_args(&formatted),
            Ok(vec![
                "--backend=cuda".to_owned(),
                "/path with spaces/net.pb.gz".to_owned(),
            ])
        );

        assert_eq!(parse_engine_node_limit(""), Ok(None));
        assert_eq!(parse_engine_node_limit("default"), Ok(None));
        assert_eq!(parse_engine_node_limit("0"), Ok(Some(0)));
        assert_eq!(parse_engine_node_limit("unlimited"), Ok(Some(0)));
        assert_eq!(parse_engine_node_limit("5M"), Ok(Some(5_000_000)));
        assert_eq!(format_engine_node_limit(None), "");
        assert_eq!(format_engine_node_limit(Some(0)), "unlimited");
        assert_eq!(format_engine_node_limit(Some(5_000_000)), "5M");
    }

    #[test]
    fn hash_stepper_name_inference_and_cache_invalidation_work() {
        assert_eq!(step_hash_mb(None, -1), None);
        assert_eq!(step_hash_mb(None, 1), Some(16));
        assert_eq!(step_hash_mb(Some(16), 1), Some(32));
        assert_eq!(step_hash_mb(Some(16), -1), None);
        assert_eq!(step_hash_mb(Some(100), 1), Some(128));
        assert_eq!(step_hash_mb(Some(100), -1), Some(64));

        assert_eq!(
            infer_engine_name_from_path(Path::new("/usr/bin/stockfish")),
            Some("Stockfish".to_owned())
        );
        assert_eq!(
            infer_engine_name_from_path(Path::new("/opt/lc0-v0.31/lc0")),
            Some("Lc0".to_owned())
        );
        assert_eq!(
            infer_engine_name_from_path(Path::new("/opt/berserk")),
            Some("Berserk".to_owned())
        );

        for eval_opt in [
            "WeightsFile",
            "syzygypath",
            "MultiPV",
            "Contempt",
            "ContemptMode",
            "EvalFile",
            "WDLCalibrationElo",
            "ScoreType",
            "CPuct",
        ] {
            assert!(
                option_invalidates_analysis_cache(eval_opt),
                "{eval_opt} should invalidate cache"
            );
        }
        for perf_opt in [
            "Threads",
            "Hash",
            "Backend",
            "Move Overhead",
            "Ponder",
            "MinibatchSize",
        ] {
            assert!(
                !option_invalidates_analysis_cache(perf_opt),
                "{perf_opt} should not invalidate cache"
            );
        }
    }

    #[test]
    fn direct_keyboard_parsers_clamp_and_handle_suffixes() {
        assert_eq!(parse_spin_input("", Some(1), Some(1024), false), Ok(None));
        assert_eq!(
            parse_spin_input("default", Some(1), Some(1024), false),
            Ok(None)
        );
        assert_eq!(
            parse_spin_input("16", Some(1), Some(1024), false),
            Ok(Some(16))
        );
        assert_eq!(
            parse_spin_input("9999", Some(1), Some(1024), false),
            Ok(Some(1024))
        );
        assert_eq!(
            parse_spin_input("-5", Some(1), Some(1024), false),
            Ok(Some(1))
        );
        assert_eq!(
            parse_spin_input("1,000", Some(0), Some(5000), false),
            Ok(Some(1000))
        );
        assert_eq!(
            parse_spin_input("512 MB", Some(1), Some(65536), true),
            Ok(Some(512))
        );
        assert_eq!(
            parse_spin_input("2GB", Some(1), Some(65536), true),
            Ok(Some(2048))
        );
        assert!(parse_spin_input("not-a-number", Some(1), Some(10), false).is_err());

        assert_eq!(step_hash_mb_bounded(None, 1, Some(1), Some(1024)), Some(16));
        assert_eq!(
            step_hash_mb_bounded(Some(1024), 1, Some(1), Some(1024)),
            Some(1024)
        );
        assert_eq!(
            step_hash_mb_bounded(Some(16), -1, Some(1), Some(1024)),
            None
        );

        assert_eq!(parse_loss_input("0.025"), Some(0.025));
        assert_eq!(parse_loss_input("1.5"), Some(1.0));
        assert_eq!(parse_loss_input("-0.1"), Some(0.0));
        assert_eq!(parse_loss_input("abc"), None);

        assert_eq!(parse_visit_share_percent_input("2.5%"), Some(0.025));
        assert_eq!(parse_visit_share_percent_input("2.5"), Some(0.025));
        assert_eq!(parse_visit_share_percent_input("150%"), Some(1.0));
        assert_eq!(parse_visit_share_percent_input("-2"), Some(0.0));
        assert_eq!(parse_visit_share_percent_input(""), None);
    }

    #[test]
    fn uci_option_projection_hides_gui_managed_options_and_projects_all_kinds() {
        use luft_core::EngineKind;
        use luft_engine::{EngineLine, parse_line};

        let parse_identity = |fixture: &str, kind: EngineKind| {
            let mut identity = EngineIdentity {
                pid: 1,
                name: None,
                author: None,
                kind,
                options: Vec::new(),
                show_hidden: kind == EngineKind::Mcts,
                skipped_options: Vec::new(),
            };
            for line in fixture.lines() {
                match parse_line(line) {
                    EngineLine::IdName(name) => identity.name = Some(name),
                    EngineLine::Option(opt) => identity.options.push(opt),
                    EngineLine::UciOk => break,
                    _ => {}
                }
            }
            identity
        };

        let sf_fixture = include_str!("../../../tests/fixtures/uci/stockfish19_multipv.txt");
        let sf_id = parse_identity(sf_fixture, EngineKind::AlphaBeta);
        let mut sf_profile = EngineProfile {
            id: "sf".to_owned(),
            name: "Stockfish".to_owned(),
            nibbler_defaults: true,
            ..EngineProfile::default()
        };
        sf_profile
            .uci_options
            .insert("Threads".to_owned(), UciOptionValue::Int(8));

        let proj = project_uci_option_rows(&sf_id, &sf_profile, "", false, true);
        assert!(proj.rows.iter().all(|r| !is_hidden_uci_option(&r.name)));
        assert!(!proj.rows.iter().any(|r| r.name == "UCI_ShowWDL"));
        assert!(!proj.rows.iter().any(|r| r.name == "UCI_Chess960"));
        assert_eq!(proj.modified_count, 1);

        let threads = proj
            .rows
            .iter()
            .find(|r| r.name == "Threads")
            .expect("Threads row");
        assert_eq!(threads.kind, UciOptionWidgetKind::Spin);
        assert!(threads.modified);
        assert_eq!(threads.text_value, "8");
        assert!(threads.meta.contains("Range: 1–1024"));

        let multipv = proj
            .rows
            .iter()
            .find(|r| r.name == "MultiPV")
            .expect("MultiPV row");
        assert!(!multipv.modified);
        assert_eq!(multipv.placeholder, "3");
        assert!(multipv.meta.contains("Nibbler: 3"));

        let clear_hash = proj
            .rows
            .iter()
            .find(|r| r.name == "Clear Hash")
            .expect("Clear Hash button");
        assert_eq!(clear_hash.kind, UciOptionWidgetKind::Button);
        assert!(clear_hash.button_enabled);

        let modified_only = project_uci_option_rows(&sf_id, &sf_profile, "", true, true);
        assert_eq!(modified_only.rows.len(), 1);
        assert_eq!(modified_only.rows[0].name, "Threads");

        let lc0_fixture = include_str!("../../../tests/fixtures/uci/lc0_v033_verbose.txt");
        let lc0_id = parse_identity(lc0_fixture, EngineKind::Mcts);
        let lc0_profile = EngineProfile {
            id: "lc0".to_owned(),
            name: "Lc0".to_owned(),
            nibbler_defaults: true,
            ..EngineProfile::default()
        };
        let lc0_filtered = project_uci_option_rows(&lc0_id, &lc0_profile, "contempt", false, false);
        assert!(lc0_filtered.rows.len() >= 3);
        let mode = lc0_filtered
            .rows
            .iter()
            .find(|r| r.name == "ContemptMode")
            .expect("ContemptMode combo");
        assert_eq!(mode.kind, UciOptionWidgetKind::Combo);
        assert_eq!(mode.text_value, "white_side_analysis");
        assert_eq!(
            mode.combo_vars.get(mode.combo_index).map(String::as_str),
            Some("white_side_analysis")
        );
        assert!(
            !project_uci_option_rows(&lc0_id, &lc0_profile, "uci_", false, false)
                .rows
                .iter()
                .any(|_| true)
        );
    }
}

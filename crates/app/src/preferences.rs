//! Preferences state updates, input parsers/formatters, and read-only Shortcuts projection.
//!
//! Kept headless (no Slint types) so every preference edit, threshold parser, node-limit parser,
//! and shortcut overview row is unit-testable without opening a window.

use std::path::Path;

use luft_core::Nag;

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
}

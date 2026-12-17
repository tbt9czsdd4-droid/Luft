//! Preferences state updates, input parsers/formatters, and read-only Shortcuts projection.
//!
//! Kept headless (no Slint types) so every preference edit, threshold parser, node-limit parser,
//! and shortcut overview row is unit-testable without opening a window.

use luft_core::Nag;

use crate::action::Action;
use crate::arrows::ArrowLabel;
use crate::config::{BoardCoordinates, EvalBarPlacement, ScorePov};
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
}

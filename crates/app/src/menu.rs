//! The menu bar as one table, and the commands of the right-click menus.
//!
//! [`menu_bar`] lists every entry of the menu bar with its title, [`Action`], state, and shortcut.
//! Slint only shows these rows and passes the `id` of a chosen entry back.

use luft_core::{GameTree, Nag, NodeId};

use crate::action::Action;
use crate::arrows::{ArrowLabel, ArrowStyle};
use crate::config::{AppConfig, OpeningNamePosition};
use crate::eval_bar::EvalBarSide;
use crate::keymap::{KeyBinding, Keymap};
use crate::state::AppState;

/// Groups per menu that `MenuBar` in `main.slint` can show.
const MAX_MENU_GROUPS: usize = 6;

/// One entry of the menu bar.
#[derive(Debug, Clone, PartialEq)]
pub struct MenuEntry {
    /// Name that Slint passes back when the entry is chosen.
    pub id: String,
    pub title: String,
    /// `None` for a note that cannot be chosen.
    pub action: Option<Action>,
    pub enabled: bool,
    /// `None` for an entry without a check mark.
    pub checked: Option<bool>,
    pub shortcut: Option<KeyBinding>,
}

impl MenuEntry {
    fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    fn checked(mut self, checked: bool) -> Self {
        self.checked = Some(checked);
        self
    }

    /// Off while `paused`, and then without its shortcut.
    fn paused(mut self, paused: bool) -> Self {
        if paused {
            self.enabled = false;
            self.shortcut = None;
        }
        self
    }
}

/// Entries between two separators, followed by submenus.
#[derive(Debug, Clone, PartialEq)]
pub struct MenuGroup {
    pub entries: Vec<MenuEntry>,
    pub submenus: Vec<Submenu>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Submenu {
    pub title: &'static str,
    pub entries: Vec<MenuEntry>,
}

/// One menu of the menu bar.
#[derive(Debug, Clone, PartialEq)]
pub struct Menu {
    pub title: &'static str,
    pub groups: Vec<MenuGroup>,
}

impl Menu {
    /// Every entry, including those in submenus.
    pub fn into_entries(self) -> impl Iterator<Item = MenuEntry> {
        self.groups.into_iter().flat_map(|group| {
            let submenus = group.submenus.into_iter().flat_map(|menu| menu.entries);
            group.entries.into_iter().chain(submenus)
        })
    }
}

/// The menu bar for the current state. `can_exclude_top_move`: the engine panel shows a line to
/// exclude.
#[must_use]
pub fn menu_bar(
    state: &AppState,
    keymap: &Keymap,
    config: &AppConfig,
    can_exclude_top_move: bool,
) -> Vec<Menu> {
    let tree = state.tree();
    let current = state.current_node_id();
    let at_root = current == tree.root();
    let in_variation = matches!(tree.variation_entry(current), Ok(Some(_)));
    let many_games = state.game_count() > 1;
    // A retry session turns off engine lines, threats, and navigation.
    let retrying = state.retry().is_some();
    let can_go_back = !retrying && !at_root;
    let can_go_forward = !retrying && matches!(tree.main_child(current), Ok(Some(_)));
    let has_prev_variation = !retrying && matches!(tree.prev_variation(current), Ok(Some(_)));
    let has_next_variation = !retrying && matches!(tree.next_variation(current), Ok(Some(_)));
    let has_drawings = !retrying && !state.current_annotations().drawings.is_empty();

    let item = |id: &str, title: &str, action: Action| MenuEntry {
        id: id.to_owned(),
        title: title.to_owned(),
        enabled: true,
        checked: None,
        shortcut: keymap.binding_for(&action).cloned(),
        action: Some(action),
    };

    let styles = ArrowStyle::ALL.map(|style| {
        let id = format!("arrow-style-{}", style.as_toml_str());
        item(&id, style.title(), Action::SetArrowStyle(style))
            .checked(style == state.analysis_config().arrow_style)
    });
    let labels = ArrowLabel::ALL.map(|label| {
        let id = format!("arrow-label-{}", label.as_toml_str());
        item(&id, label.title(), Action::SetArrowLabel(label))
            .checked(label == state.analysis_config().arrow_label)
    });
    let bar_sides = [
        ("eval-bar-left", EvalBarSide::Left),
        ("eval-bar-right", EvalBarSide::Right),
    ]
    .map(|(id, side)| {
        item(id, side.title(), Action::SetEvalBarSide(side)).checked(side == state.eval_bar_side())
    });
    let opening_positions = [
        ("opening-name-above", OpeningNamePosition::AboveMoves),
        ("opening-name-below", OpeningNamePosition::BelowMoves),
    ]
    .map(|(id, position)| {
        item(
            id,
            position.title(),
            Action::SetOpeningNamePosition(position),
        )
        .checked(position == state.general_config().opening_name_position)
    });

    let active_engine = config.active_engine_profile().map(|engine| &engine.id);
    let mut engines: Vec<MenuEntry> = config
        .engines
        .iter()
        .map(|engine| {
            let id = format!("engine:{}", engine.id);
            let action = Action::SelectEngine(engine.id.clone());
            item(&id, engine.display_name(), action).checked(Some(&engine.id) == active_engine)
        })
        .collect();
    if engines.is_empty() {
        engines.push(MenuEntry {
            id: String::new(),
            title: "No engines configured".to_owned(),
            action: None,
            enabled: false,
            checked: None,
            shortcut: None,
        });
    }

    vec![
        menu(
            "File",
            [
                group([
                    item("new-game", "New Game", Action::NewGame),
                    item(
                        "setup-position",
                        "Setup Position...",
                        Action::OpenBoardEditor,
                    ),
                    item("open-pgn", "Open PGN...", Action::OpenPgn),
                    item("import-link", "Import from Link...", Action::OpenLinkImport),
                    item(
                        "import-image",
                        "Import Position from Image...",
                        Action::ImportImage,
                    ),
                    item("save-pgn", "Save PGN", Action::SavePgn),
                    item("save-pgn-as", "Save PGN As...", Action::SavePgnAs),
                ]),
                group([
                    item("choose-game", "Choose Game...", Action::OpenGamePicker)
                        .enabled(many_games),
                ]),
            ],
        ),
        menu(
            "Edit",
            [
                group([
                    item("undo", "Undo", Action::Undo).enabled(state.can_undo()),
                    item("redo", "Redo", Action::Redo).enabled(state.can_redo()),
                ]),
                group([
                    item("copy-fen", "Copy FEN", Action::CopyFen),
                    item("copy-pgn", "Copy PGN", Action::CopyPgn),
                ]),
                group([item("smart-paste", "Smart Paste", Action::SmartPaste)]),
                group([item(
                    "preferences",
                    "Preferences...",
                    Action::OpenPreferences,
                )]),
            ],
        ),
        menu(
            "View",
            [
                group([
                    item("flip-board", "Flip Board", Action::FlipBoard)
                        .checked(state.board_flipped()),
                    item("clear-drawings", "Clear Drawings", Action::ClearDrawings)
                        .enabled(has_drawings),
                ]),
                group([
                    item("show-engine-arrows", "Engine Arrows", Action::ToggleArrows)
                        .checked(state.analysis_config().show_arrows),
                    item(
                        "show-next-move-arrow",
                        "Played-Move Arrow",
                        Action::ToggleNextMoveArrow,
                    )
                    .checked(state.analysis_config().show_next_move_arrow),
                ])
                .submenu("Arrow Style", styles)
                .submenu("Arrow Labels", labels),
                group([
                    item("show-eval-bar", "Evaluation Bar", Action::ToggleEvalBar)
                        .checked(state.show_eval_bar()),
                ])
                .submenu("Evaluation Bar Side", bar_sides),
                group([item(
                    "show-players",
                    "Show Players & Clocks",
                    Action::TogglePlayers,
                )
                .checked(state.general_config().show_players)]),
                group([item(
                    "show-opening-name",
                    "Opening Name",
                    Action::ToggleOpeningName,
                )
                .checked(state.general_config().show_opening_name)])
                .submenu("Opening Name Position", opening_positions),
                group([item(
                    "show-engine-stats",
                    "Lc0 Statistics",
                    Action::ToggleEngineStats,
                )
                .checked(state.analysis_config().show_lc0_stats)]),
            ],
        ),
        menu(
            "Engine",
            [
                group([
                    item("toggle-analysis", "Analyse", Action::ToggleAnalysis)
                        .checked(state.analysis_enabled())
                        .paused(retrying),
                    item(
                        "whole-game-analysis",
                        "Whole-Game Analysis...",
                        Action::OpenGameAnalysis,
                    ),
                    item(
                        "remove-auto-annotations",
                        "Remove Auto-Annotations",
                        Action::RemoveAutoAnnotations,
                    )
                    .enabled(state.has_auto_annotations()),
                ]),
                group([
                    item(
                        "play-engine-line-1",
                        "Play Best Move",
                        Action::PlayEngineLine(0),
                    )
                    .paused(retrying),
                    item(
                        "play-engine-line-2",
                        "Play 2nd Line",
                        Action::PlayEngineLine(1),
                    )
                    .paused(retrying),
                    item(
                        "play-engine-line-3",
                        "Play 3rd Line",
                        Action::PlayEngineLine(2),
                    )
                    .paused(retrying),
                    item(
                        "play-engine-line-4",
                        "Play 4th Line",
                        Action::PlayEngineLine(3),
                    )
                    .paused(retrying),
                ]),
                group([
                    item(
                        "exclude-top-search-move",
                        "Exclude Top Move",
                        Action::ExcludeTopSearchMove,
                    )
                    .enabled(can_exclude_top_move),
                    item(
                        "clear-search-focus",
                        "Clear Move Filter",
                        Action::ClearSearchFocus,
                    )
                    .enabled(state.search_focus().is_active()),
                    item("show-threat", "Show Threat", Action::ToggleThreat)
                        .checked(state.show_threat())
                        .paused(retrying),
                ]),
                group(engines),
                group([
                    item(
                        "toggle-engine-io-log",
                        "Log Engine I/O",
                        Action::ToggleEngineIoLog,
                    )
                    .checked(state.engine_io_logging()),
                    item(
                        "open-engine-io-log",
                        "Engine I/O Log...",
                        Action::OpenEngineIoLog,
                    ),
                ]),
            ],
        ),
        menu(
            "Navigate",
            [
                group([
                    item("first-move", "First Move", Action::FirstMove).enabled(can_go_back),
                    item("prev-move", "Previous Move", Action::PrevMove).enabled(can_go_back),
                    item("next-move", "Next Move", Action::NextMove).enabled(can_go_forward),
                    item("last-move", "Last Move", Action::LastMove).enabled(can_go_forward),
                ]),
                group([
                    item(
                        "prev-variation",
                        "Previous Variation",
                        Action::PrevVariation,
                    )
                    .enabled(has_prev_variation),
                    item("next-variation", "Next Variation", Action::NextVariation)
                        .enabled(has_next_variation),
                ]),
                group([
                    item(
                        "variation-branch-point",
                        "Variation Branch Point",
                        Action::VariationBranchPoint,
                    )
                    .enabled(in_variation),
                    item(
                        "return-to-main-line",
                        "Return to Main Line",
                        Action::ReturnToMainLine,
                    )
                    .enabled(in_variation),
                ]),
                group([
                    item("prev-mistake", "Previous Mistake", Action::PrevMistake).paused(retrying),
                    item("next-mistake", "Next Mistake", Action::NextMistake).paused(retrying),
                ]),
                group([
                    item("prev-game", "Previous Game", Action::PrevGame).enabled(many_games),
                    item("next-game", "Next Game", Action::NextGame).enabled(many_games),
                ]),
            ],
        ),
        menu(
            "Variations",
            [
                group([
                    item(
                        "promote-variation",
                        "Promote Variation",
                        Action::PromoteVariation,
                    )
                    .enabled(in_variation),
                    item(
                        "promote-to-main-line",
                        "Promote to Main Line",
                        Action::PromoteToMainLine,
                    )
                    .enabled(in_variation),
                ]),
                group([item(
                    "delete-from-here",
                    "Delete From Here",
                    Action::DeleteFromHere,
                )
                .enabled(!at_root)]),
            ],
        ),
        menu(
            "Help",
            [
                group([item(
                    "shortcut-help",
                    "Keyboard Shortcuts",
                    Action::ToggleShortcutHelp,
                )]),
                group([item("about", "About Luft", Action::OpenAbout)]),
            ],
        ),
    ]
}

fn menu(title: &'static str, groups: impl Into<Vec<MenuGroup>>) -> Menu {
    let groups = groups.into();
    debug_assert!(
        groups.len() <= MAX_MENU_GROUPS,
        "too many groups in {title}"
    );
    Menu { title, groups }
}

fn group(entries: impl Into<Vec<MenuEntry>>) -> MenuGroup {
    MenuGroup {
        entries: entries.into(),
        submenus: Vec::new(),
    }
}

impl MenuGroup {
    fn submenu(mut self, title: &'static str, entries: impl Into<Vec<MenuEntry>>) -> Self {
        self.submenus.push(Submenu {
            title,
            entries: entries.into(),
        });
        self
    }
}

/// Commands exposed in the move-list right-click `ContextMenu`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MoveContextCommand {
    PromoteVariation,
    PromoteToMainLine,
    DeleteFromHere,
    EditComment,
    SetMoveNag(Option<Nag>),
}

impl MoveContextCommand {
    /// Every move-list context-menu command in menu order.
    pub const ALL: [Self; 11] = [
        Self::PromoteVariation,
        Self::PromoteToMainLine,
        Self::EditComment,
        Self::SetMoveNag(Some(Nag::GOOD)),
        Self::SetMoveNag(Some(Nag::MISTAKE)),
        Self::SetMoveNag(Some(Nag::BRILLIANT)),
        Self::SetMoveNag(Some(Nag::BLUNDER)),
        Self::SetMoveNag(Some(Nag::INTERESTING)),
        Self::SetMoveNag(Some(Nag::DUBIOUS)),
        Self::SetMoveNag(None),
        Self::DeleteFromHere,
    ];

    /// Stable string identifier passed from Slint `ContextMenuArea` `MenuItem.activated` callbacks.
    pub const fn as_id(self) -> &'static str {
        match self {
            Self::PromoteVariation => "promote-variation",
            Self::PromoteToMainLine => "promote-to-main-line",
            Self::DeleteFromHere => "delete-from-here",
            Self::EditComment => "edit-comment",
            Self::SetMoveNag(Some(Nag::GOOD)) => "nag-1",
            Self::SetMoveNag(Some(Nag::MISTAKE)) => "nag-2",
            Self::SetMoveNag(Some(Nag::BRILLIANT)) => "nag-3",
            Self::SetMoveNag(Some(Nag::BLUNDER)) => "nag-4",
            Self::SetMoveNag(Some(Nag::INTERESTING)) => "nag-5",
            Self::SetMoveNag(Some(Nag::DUBIOUS)) => "nag-6",
            Self::SetMoveNag(_) => "nag-clear",
        }
    }

    /// Resolve a Slint context-menu command identifier back into a [`MoveContextCommand`].
    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "promote-variation" => Some(Self::PromoteVariation),
            "promote-to-main-line" => Some(Self::PromoteToMainLine),
            "delete-from-here" => Some(Self::DeleteFromHere),
            "edit-comment" => Some(Self::EditComment),
            "nag-1" => Some(Self::SetMoveNag(Some(Nag::GOOD))),
            "nag-2" => Some(Self::SetMoveNag(Some(Nag::MISTAKE))),
            "nag-3" => Some(Self::SetMoveNag(Some(Nag::BRILLIANT))),
            "nag-4" => Some(Self::SetMoveNag(Some(Nag::BLUNDER))),
            "nag-5" => Some(Self::SetMoveNag(Some(Nag::INTERESTING))),
            "nag-6" => Some(Self::SetMoveNag(Some(Nag::DUBIOUS))),
            "nag-clear" => Some(Self::SetMoveNag(None)),
            _ => None,
        }
    }

    /// Map this command to an [`Action`] after selecting the target node, or `None` for
    /// UI-only focus commands (`EditComment`).
    pub const fn to_action(self) -> Option<Action> {
        match self {
            Self::PromoteVariation => Some(Action::PromoteVariation),
            Self::PromoteToMainLine => Some(Action::PromoteToMainLine),
            Self::DeleteFromHere => Some(Action::DeleteFromHere),
            Self::EditComment => None,
            Self::SetMoveNag(nag) => Some(Action::SetMoveNag(nag)),
        }
    }

    /// Whether this command is enabled for `state`.
    pub const fn is_enabled(self, state: &MoveContextMenuState) -> bool {
        match self {
            Self::PromoteVariation | Self::PromoteToMainLine => state.can_promote,
            Self::DeleteFromHere => state.can_delete,
            Self::EditComment => true,
            Self::SetMoveNag(Some(_)) => state.can_set_nag,
            Self::SetMoveNag(None) => state.can_set_nag && state.move_nag.is_some(),
        }
    }
}

/// Presentational state projected for the move-list right-click `ContextMenu` targeting one node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MoveContextMenuState {
    pub node_id: NodeId,
    pub can_promote: bool,
    pub can_delete: bool,
    pub can_set_nag: bool,
    pub move_nag: Option<Nag>,
}

/// Project context-menu enabled and checked states for `target` inside `tree`.
pub fn project_move_context_menu(tree: &GameTree, target: NodeId) -> Option<MoveContextMenuState> {
    let node = tree.node(target)?;
    let is_root = target == tree.root();
    Some(MoveContextMenuState {
        node_id: target,
        can_promote: !is_root && tree.variation_entry(target).ok().flatten().is_some(),
        can_delete: !is_root,
        can_set_nag: !is_root,
        move_nag: if is_root {
            None
        } else {
            node.annotations().move_nag()
        },
    })
}

/// Commands exposed in the analysis-row right-click `ContextMenu`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AnalysisContextCommand {
    FocusMove,
    ExcludeMove,
    PlayMove,
    ClearFilter,
}

impl AnalysisContextCommand {
    /// Every analysis-row context-menu command in menu order.
    pub const ALL: [Self; 4] = [
        Self::FocusMove,
        Self::ExcludeMove,
        Self::PlayMove,
        Self::ClearFilter,
    ];

    /// Stable string identifier passed from Slint `ContextMenuArea` `MenuItem.activated` callbacks.
    pub const fn as_id(self) -> &'static str {
        match self {
            Self::FocusMove => "focus",
            Self::ExcludeMove => "exclude",
            Self::PlayMove => "play",
            Self::ClearFilter => "clear-filter",
        }
    }

    /// Resolve a Slint context-menu command identifier back into an [`AnalysisContextCommand`].
    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "focus" => Some(Self::FocusMove),
            "exclude" => Some(Self::ExcludeMove),
            "play" => Some(Self::PlayMove),
            "clear-filter" => Some(Self::ClearFilter),
            _ => None,
        }
    }

    /// Convert this command targeting `uci` into an [`Action`].
    #[must_use]
    pub fn to_action(self, uci: String) -> Action {
        match self {
            Self::FocusMove => Action::FocusSearchMove(uci),
            Self::ExcludeMove => Action::ExcludeSearchMove(uci),
            Self::PlayMove => Action::PlayUciLine(vec![uci]),
            Self::ClearFilter => Action::ClearSearchFocus,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    fn entries(state: &AppState) -> Vec<MenuEntry> {
        menu_bar(state, &Keymap::default(), &AppConfig::default(), false)
            .into_iter()
            .flat_map(Menu::into_entries)
            .collect()
    }

    fn entry(state: &AppState, id: &str) -> MenuEntry {
        let entry = entries(state).into_iter().find(|entry| entry.id == id);
        entry.unwrap_or_else(|| panic!("no menu entry {id}"))
    }

    /// Those of `ids` that can be chosen.
    fn enabled<'a>(state: &AppState, ids: &[&'a str]) -> Vec<&'a str> {
        let all = ids.iter().copied();
        all.filter(|id| entry(state, id).enabled).collect()
    }

    const TREE_ENTRIES: [&str; 11] = [
        "first-move",
        "prev-move",
        "next-move",
        "last-move",
        "prev-variation",
        "next-variation",
        "variation-branch-point",
        "return-to-main-line",
        "promote-variation",
        "promote-to-main-line",
        "delete-from-here",
    ];

    #[test]
    fn no_id_or_action_appears_twice() {
        let state = AppState::new();
        let (mut ids, mut actions) = (HashSet::new(), HashSet::new());
        for entry in entries(&state) {
            assert!(ids.insert(entry.id.clone()), "two entries {}", entry.id);
            assert!(
                actions.insert(format!("{:?}", entry.action)),
                "two entries for {:?}",
                entry.action
            );
        }
    }

    #[test]
    fn engines_follow_the_config() {
        let engine = |id: &str| crate::config::EngineProfile {
            id: id.to_owned(),
            name: format!("Engine {id}"),
            ..Default::default()
        };
        let mut config = AppConfig::default();
        let engines = |config: &AppConfig| -> Vec<(String, bool, Option<bool>)> {
            let menus = menu_bar(&AppState::new(), &Keymap::default(), config, false);
            let entries = menus[3].groups[3].entries.iter();
            entries
                .map(|e| (e.title.clone(), e.enabled, e.checked))
                .collect()
        };
        assert_eq!(
            engines(&config),
            [("No engines configured".to_owned(), false, None)]
        );
        config.engines = vec![engine("a"), engine("b")];
        config.active_engine = Some("b".to_owned());
        assert_eq!(
            engines(&config),
            [
                ("Engine a".to_owned(), true, Some(false)),
                ("Engine b".to_owned(), true, Some(true))
            ]
        );
    }

    #[test]
    fn entries_follow_the_position_in_the_game() {
        let mut state = AppState::new();
        assert_eq!(enabled(&state, &TREE_ENTRIES), [""; 0]);
        assert_eq!(
            enabled(&state, &["undo", "redo", "choose-game", "clear-drawings"]),
            [""; 0]
        );
        assert_eq!(enabled(&state, &["new-game", "copy-fen"]).len(), 2);

        // Build 1. e4 e5 (1... c5 2. Nf3) (1... e6).
        let mut play = |from: Option<NodeId>, san: &str| {
            if let Some(node) = from {
                state.apply(Action::SelectNode(node));
            }
            state.apply(Action::PlaySanMove(san.to_owned()));
            state.current_node_id()
        };
        let e4 = play(None, "e4");
        let e5 = play(None, "e5");
        let c5 = play(Some(e4), "c5");
        let nf3 = play(None, "Nf3");
        let e6 = play(Some(e4), "e6");

        let back = ["first-move", "prev-move"];
        let forward = ["next-move", "last-move"];
        let in_variation = [
            "variation-branch-point",
            "return-to-main-line",
            "promote-variation",
            "promote-to-main-line",
        ];
        let delete = ["delete-from-here"];
        for (node, expected) in [
            (e5, [&back[..], &["next-variation"], &delete].concat()),
            (
                c5,
                [
                    &back[..],
                    &forward,
                    &["prev-variation", "next-variation"],
                    &in_variation,
                    &delete,
                ]
                .concat(),
            ),
            (nf3, [&back[..], &in_variation, &delete].concat()),
            (
                e6,
                [&back[..], &["prev-variation"], &in_variation, &delete].concat(),
            ),
        ] {
            state.apply(Action::SelectNode(node));
            assert_eq!(enabled(&state, &TREE_ENTRIES), expected);
        }
        assert_eq!(enabled(&state, &["undo", "redo"]), ["undo"]);

        assert_eq!(entry(&state, "flip-board").checked, Some(false));
        state.apply(Action::FlipBoard);
        assert_eq!(entry(&state, "flip-board").checked, Some(true));

        assert!(!entry(&state, "clear-search-focus").enabled);
        state.apply(Action::FocusSearchMove("d2d4".to_owned()));
        assert!(entry(&state, "clear-search-focus").enabled);
    }

    #[test]
    fn a_retry_session_pauses_the_engine_and_navigation() {
        let mut state = AppState::new();
        state.apply(Action::ApplySmartPaste(
            "1. e4 f6? { Mistake. e5 was best. } 2. d4 *".to_owned(),
        ));
        let paused = [
            "toggle-analysis",
            "play-engine-line-1",
            "show-threat",
            "next-mistake",
        ];
        let start = Action::StartRetry {
            side: luft_core::Color::Black,
            analysed: crate::AnalysedLines::new(),
            has_engine: false,
        };
        for id in paused {
            let entry = entry(&state, id);
            assert!(entry.enabled && entry.shortcut.is_some(), "{id}");
        }
        state.apply(start);
        for id in paused {
            let entry = entry(&state, id);
            assert!(!entry.enabled && entry.shortcut.is_none(), "{id}");
        }
        assert_eq!(enabled(&state, &["prev-move", "next-move"]), [""; 0]);
        assert!(entry(&state, "flip-board").enabled);
    }

    #[test]
    fn choosing_an_entry_and_pressing_its_shortcut_do_the_same() {
        let keymap = Keymap::default();
        let mut via_menu = AppState::new();
        let mut via_keys = AppState::new();
        for state in [&mut via_menu, &mut via_keys] {
            state.apply(Action::ApplySmartPaste(
                "1. e4 e5 (1... c5 2. Nf3 (2. Nc3)) (1... e6) 2. Nf3 *".to_owned(),
            ));
            state.apply(Action::LastMove);
            state.apply(Action::PrevMove);
        }
        for id in [
            "next-variation",
            "next-move",
            "next-variation",
            "promote-variation",
            "variation-branch-point",
            "next-move",
            "next-variation",
            "promote-to-main-line",
            "return-to-main-line",
            "prev-mistake",
            "next-mistake",
            "prev-game",
            "next-game",
            "flip-board",
            "copy-fen",
            "copy-pgn",
            "smart-paste",
            "open-pgn",
            "save-pgn",
            "first-move",
            "last-move",
            "prev-move",
            "delete-from-here",
            "new-game",
        ] {
            let entry = entry(&via_menu, id);
            let chord = entry.shortcut.expect("a default shortcut").chord;
            let action = entry.action.expect("an action");
            let key_action = keymap.lookup(chord, false).expect("bound").clone();
            assert_eq!(via_menu.apply(action), via_keys.apply(key_action), "{id}");
            assert_eq!(via_menu, via_keys, "{id}");
        }
    }

    #[test]
    fn move_context_commands_round_trip_and_project_target_node_state() {
        let mut seen_ids = HashSet::new();
        for cmd in MoveContextCommand::ALL {
            let id = cmd.as_id();
            assert!(seen_ids.insert(id), "duplicate context command id: {id}");
            assert_eq!(MoveContextCommand::from_id(id), Some(cmd));
        }
        assert_eq!(MoveContextCommand::from_id("unknown-context-cmd"), None);
        assert_eq!(MoveContextCommand::EditComment.to_action(), None);
        assert_eq!(
            MoveContextCommand::SetMoveNag(Some(Nag::DUBIOUS)).to_action(),
            Some(Action::SetMoveNag(Some(Nag::DUBIOUS)))
        );

        let mut state = AppState::new();
        let root = state.tree().root();
        state.apply(Action::PlaySanMove("e4".to_string()));
        let e4 = state.current_node_id();
        state.apply(Action::SetMoveNag(Some(Nag::GOOD)));
        state.apply(Action::PlaySanMove("e5".to_string()));
        state.apply(Action::SelectNode(e4));
        state.apply(Action::PlaySanMove("c5".to_string()));
        let c5 = state.current_node_id();
        state.apply(Action::PlaySanMove("Nf3".to_string()));
        let nf3 = state.current_node_id();

        let root_ctx = project_move_context_menu(state.tree(), root).expect("root ctx");
        assert!(!root_ctx.can_promote);
        assert!(!root_ctx.can_delete);
        assert!(!root_ctx.can_set_nag);
        assert_eq!(root_ctx.move_nag, None);
        assert!(MoveContextCommand::EditComment.is_enabled(&root_ctx));
        assert!(!MoveContextCommand::DeleteFromHere.is_enabled(&root_ctx));
        assert!(!MoveContextCommand::SetMoveNag(Some(Nag::GOOD)).is_enabled(&root_ctx));

        let main_ctx = project_move_context_menu(state.tree(), e4).expect("main-line ctx");
        assert!(!main_ctx.can_promote);
        assert!(main_ctx.can_delete);
        assert!(main_ctx.can_set_nag);
        assert_eq!(main_ctx.move_nag, Some(Nag::GOOD));
        assert!(!MoveContextCommand::PromoteVariation.is_enabled(&main_ctx));
        assert!(!MoveContextCommand::PromoteToMainLine.is_enabled(&main_ctx));
        assert!(MoveContextCommand::DeleteFromHere.is_enabled(&main_ctx));
        assert!(MoveContextCommand::SetMoveNag(None).is_enabled(&main_ctx));

        let var_ctx = project_move_context_menu(state.tree(), nf3).expect("variation ctx");
        assert!(var_ctx.can_promote);
        assert!(var_ctx.can_delete);
        assert!(var_ctx.can_set_nag);
        assert_eq!(var_ctx.move_nag, None);
        assert!(MoveContextCommand::PromoteVariation.is_enabled(&var_ctx));
        assert!(MoveContextCommand::PromoteToMainLine.is_enabled(&var_ctx));
        assert!(!MoveContextCommand::SetMoveNag(None).is_enabled(&var_ctx));
        assert!(MoveContextCommand::SetMoveNag(Some(Nag::BLUNDER)).is_enabled(&var_ctx));

        let _ = c5;
    }

    #[test]
    fn analysis_context_commands_round_trip() {
        let mut seen = HashSet::new();
        for cmd in AnalysisContextCommand::ALL {
            let id = cmd.as_id();
            assert!(seen.insert(id), "duplicate analysis context id: {id}");
            assert_eq!(AnalysisContextCommand::from_id(id), Some(cmd));
        }
        assert_eq!(AnalysisContextCommand::from_id("unknown"), None);
        assert_eq!(
            AnalysisContextCommand::FocusMove.to_action("e2e4".to_owned()),
            Action::FocusSearchMove("e2e4".to_owned())
        );
        assert_eq!(
            AnalysisContextCommand::ExcludeMove.to_action("e2e4".to_owned()),
            Action::ExcludeSearchMove("e2e4".to_owned())
        );
        assert_eq!(
            AnalysisContextCommand::PlayMove.to_action("e2e4".to_owned()),
            Action::PlayUciLine(vec!["e2e4".to_owned()])
        );
        assert_eq!(
            AnalysisContextCommand::ClearFilter.to_action(String::new()),
            Action::ClearSearchFocus
        );
    }
}

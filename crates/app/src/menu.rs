//! Top-level menu command identifiers and enabled-state projection.
//!
//! Keeps Slint's `MenuBar` purely presentational: every menu item emits a stable
//! command identifier resolved here into the same [`Action`] enum used by keyboard
//! shortcuts and board/move-list interactions.

use luft_core::{GameTree, Nag, NodeId};

use crate::action::Action;
use crate::arrows::{ArrowLabel, ArrowStyle};
use crate::config::OpeningNamePosition;
use crate::eval_bar::EvalBarSide;
use crate::keymap::Keymap;
use crate::state::AppState;

/// Commands exposed in Luft's top-level `MenuBar`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MenuCommand {
    // File
    NewGame,
    SetupPosition,
    OpenPgn,
    ImportLink,
    ImportImage,
    SavePgn,
    SavePgnAs,
    ChooseGame,
    // Edit
    Undo,
    Redo,
    CopyFen,
    CopyPgn,
    SmartPaste,
    Preferences,
    // View
    FlipBoard,
    ClearDrawings,
    ShowEngineArrows,
    ShowNextMoveArrow,
    ArrowStyle(ArrowStyle),
    ArrowLabel(ArrowLabel),
    ShowEvalBar,
    EvalBarSide(EvalBarSide),
    ShowPlayers,
    ShowOpeningName,
    OpeningNamePosition(OpeningNamePosition),
    ShowEngineStats,
    // Engine
    ToggleAnalysis,
    WholeGameAnalysis,
    RemoveAutoAnnotations,
    ToggleEngineIoLog,
    OpenEngineIoLog,
    /// Play the first move of the analysis line with this 0-based rank (`0..=3`).
    PlayEngineLine(u8),
    /// Quick-exclude the engine's current top move from analysis (`searchmoves`).
    ExcludeTopSearchMove,
    /// Clear any active per-position `searchmoves` Focus/Exclude filter.
    ClearSearchFocus,
    /// Toggle the transient null-move opponent threat search ("Show Threat").
    ShowThreat,
    // Navigate
    FirstMove,
    PrevMove,
    NextMove,
    LastMove,
    PrevVariation,
    NextVariation,
    VariationBranchPoint,
    ReturnToMainLine,
    PrevMistake,
    NextMistake,
    PrevGame,
    NextGame,
    // Variations
    PromoteVariation,
    PromoteToMainLine,
    DeleteFromHere,
    // Help
    ShortcutHelp,
    About,
}

impl MenuCommand {
    /// Every top-level menu command in menu order.
    pub const ALL: [Self; 64] = [
        Self::NewGame,
        Self::SetupPosition,
        Self::OpenPgn,
        Self::ImportLink,
        Self::ImportImage,
        Self::SavePgn,
        Self::SavePgnAs,
        Self::ChooseGame,
        Self::Undo,
        Self::Redo,
        Self::CopyFen,
        Self::CopyPgn,
        Self::SmartPaste,
        Self::Preferences,
        Self::FlipBoard,
        Self::ClearDrawings,
        Self::ShowEngineArrows,
        Self::ShowNextMoveArrow,
        Self::ArrowStyle(ArrowStyle::Minimal),
        Self::ArrowStyle(ArrowStyle::Nibbler),
        Self::ArrowStyle(ArrowStyle::Classic),
        Self::ArrowLabel(ArrowLabel::Score),
        Self::ArrowLabel(ArrowLabel::Winrate),
        Self::ArrowLabel(ArrowLabel::Visits),
        Self::ArrowLabel(ArrowLabel::Policy),
        Self::ArrowLabel(ArrowLabel::Rank),
        Self::ArrowLabel(ArrowLabel::None),
        Self::ShowEvalBar,
        Self::EvalBarSide(EvalBarSide::Left),
        Self::EvalBarSide(EvalBarSide::Right),
        Self::ShowPlayers,
        Self::ShowOpeningName,
        Self::OpeningNamePosition(OpeningNamePosition::AboveMoves),
        Self::OpeningNamePosition(OpeningNamePosition::BelowMoves),
        Self::ShowEngineStats,
        Self::ToggleAnalysis,
        Self::WholeGameAnalysis,
        Self::RemoveAutoAnnotations,
        Self::ToggleEngineIoLog,
        Self::OpenEngineIoLog,
        Self::PlayEngineLine(0),
        Self::PlayEngineLine(1),
        Self::PlayEngineLine(2),
        Self::PlayEngineLine(3),
        Self::ExcludeTopSearchMove,
        Self::ClearSearchFocus,
        Self::ShowThreat,
        Self::FirstMove,
        Self::PrevMove,
        Self::NextMove,
        Self::LastMove,
        Self::PrevVariation,
        Self::NextVariation,
        Self::VariationBranchPoint,
        Self::ReturnToMainLine,
        Self::PrevMistake,
        Self::NextMistake,
        Self::PrevGame,
        Self::NextGame,
        Self::PromoteVariation,
        Self::PromoteToMainLine,
        Self::DeleteFromHere,
        Self::ShortcutHelp,
        Self::About,
    ];

    /// Stable string identifier passed from Slint `MenuItem.activated` callbacks.
    pub const fn as_id(self) -> &'static str {
        match self {
            Self::NewGame => "new-game",
            Self::SetupPosition => "setup-position",
            Self::OpenPgn => "open-pgn",
            Self::ImportLink => "import-link",
            Self::ImportImage => "import-image",
            Self::SavePgn => "save-pgn",
            Self::SavePgnAs => "save-pgn-as",
            Self::ChooseGame => "choose-game",
            Self::Undo => "undo",
            Self::Redo => "redo",
            Self::CopyFen => "copy-fen",
            Self::CopyPgn => "copy-pgn",
            Self::SmartPaste => "smart-paste",
            Self::Preferences => "preferences",
            Self::FlipBoard => "flip-board",
            Self::ClearDrawings => "clear-drawings",
            Self::ShowEngineArrows => "show-engine-arrows",
            Self::ShowNextMoveArrow => "show-next-move-arrow",
            Self::ArrowStyle(style) => match style {
                ArrowStyle::Minimal => "arrow-style-minimal",
                ArrowStyle::Nibbler => "arrow-style-nibbler",
                ArrowStyle::Classic => "arrow-style-classic",
            },
            Self::ArrowLabel(label) => match label {
                ArrowLabel::Score => "arrow-label-score",
                ArrowLabel::Winrate => "arrow-label-winrate",
                ArrowLabel::Visits => "arrow-label-visits",
                ArrowLabel::Policy => "arrow-label-policy",
                ArrowLabel::Rank => "arrow-label-rank",
                ArrowLabel::None => "arrow-label-none",
            },
            Self::ShowEvalBar => "show-eval-bar",
            Self::EvalBarSide(side) => match side {
                EvalBarSide::Left => "eval-bar-left",
                EvalBarSide::Right => "eval-bar-right",
            },
            Self::ShowPlayers => "show-players",
            Self::ShowOpeningName => "show-opening-name",
            Self::OpeningNamePosition(pos) => match pos {
                OpeningNamePosition::AboveMoves => "opening-name-above",
                OpeningNamePosition::BelowMoves => "opening-name-below",
            },
            Self::ShowEngineStats => "show-engine-stats",
            Self::ToggleAnalysis => "toggle-analysis",
            Self::WholeGameAnalysis => "whole-game-analysis",
            Self::RemoveAutoAnnotations => "remove-auto-annotations",
            Self::ToggleEngineIoLog => "toggle-engine-io-log",
            Self::OpenEngineIoLog => "open-engine-io-log",
            Self::PlayEngineLine(rank) => match rank {
                0 => "play-engine-line-1",
                1 => "play-engine-line-2",
                2 => "play-engine-line-3",
                _ => "play-engine-line-4",
            },
            Self::ExcludeTopSearchMove => "exclude-top-search-move",
            Self::ClearSearchFocus => "clear-search-focus",
            Self::ShowThreat => "show-threat",
            Self::FirstMove => "first-move",
            Self::PrevMove => "prev-move",
            Self::NextMove => "next-move",
            Self::LastMove => "last-move",
            Self::PrevVariation => "prev-variation",
            Self::NextVariation => "next-variation",
            Self::VariationBranchPoint => "variation-branch-point",
            Self::ReturnToMainLine => "return-to-main-line",
            Self::PrevMistake => "prev-mistake",
            Self::NextMistake => "next-mistake",
            Self::PrevGame => "prev-game",
            Self::NextGame => "next-game",
            Self::PromoteVariation => "promote-variation",
            Self::PromoteToMainLine => "promote-to-main-line",
            Self::DeleteFromHere => "delete-from-here",
            Self::ShortcutHelp => "shortcut-help",
            Self::About => "about",
        }
    }

    /// Resolve a Slint menu command identifier back into a [`MenuCommand`].
    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "new-game" => Some(Self::NewGame),
            "setup-position" => Some(Self::SetupPosition),
            "open-pgn" => Some(Self::OpenPgn),
            "import-link" => Some(Self::ImportLink),
            "import-image" => Some(Self::ImportImage),
            "save-pgn" => Some(Self::SavePgn),
            "save-pgn-as" => Some(Self::SavePgnAs),
            "choose-game" => Some(Self::ChooseGame),
            "undo" => Some(Self::Undo),
            "redo" => Some(Self::Redo),
            "copy-fen" => Some(Self::CopyFen),
            "copy-pgn" => Some(Self::CopyPgn),
            "smart-paste" => Some(Self::SmartPaste),
            "preferences" => Some(Self::Preferences),
            "flip-board" => Some(Self::FlipBoard),
            "clear-drawings" => Some(Self::ClearDrawings),
            "show-engine-arrows" => Some(Self::ShowEngineArrows),
            "show-next-move-arrow" => Some(Self::ShowNextMoveArrow),
            "arrow-style-minimal" => Some(Self::ArrowStyle(ArrowStyle::Minimal)),
            "arrow-style-nibbler" => Some(Self::ArrowStyle(ArrowStyle::Nibbler)),
            "arrow-style-classic" => Some(Self::ArrowStyle(ArrowStyle::Classic)),
            "arrow-label-score" => Some(Self::ArrowLabel(ArrowLabel::Score)),
            "arrow-label-winrate" => Some(Self::ArrowLabel(ArrowLabel::Winrate)),
            "arrow-label-visits" => Some(Self::ArrowLabel(ArrowLabel::Visits)),
            "arrow-label-policy" => Some(Self::ArrowLabel(ArrowLabel::Policy)),
            "arrow-label-rank" => Some(Self::ArrowLabel(ArrowLabel::Rank)),
            "arrow-label-none" => Some(Self::ArrowLabel(ArrowLabel::None)),
            "show-eval-bar" => Some(Self::ShowEvalBar),
            "eval-bar-left" => Some(Self::EvalBarSide(EvalBarSide::Left)),
            "eval-bar-right" => Some(Self::EvalBarSide(EvalBarSide::Right)),
            "show-players" => Some(Self::ShowPlayers),
            "show-opening-name" => Some(Self::ShowOpeningName),
            "opening-name-above" => {
                Some(Self::OpeningNamePosition(OpeningNamePosition::AboveMoves))
            }
            "opening-name-below" => {
                Some(Self::OpeningNamePosition(OpeningNamePosition::BelowMoves))
            }
            "show-engine-stats" => Some(Self::ShowEngineStats),
            "toggle-analysis" => Some(Self::ToggleAnalysis),
            "whole-game-analysis" => Some(Self::WholeGameAnalysis),
            "remove-auto-annotations" => Some(Self::RemoveAutoAnnotations),
            "toggle-engine-io-log" => Some(Self::ToggleEngineIoLog),
            "open-engine-io-log" => Some(Self::OpenEngineIoLog),
            "play-engine-line-1" => Some(Self::PlayEngineLine(0)),
            "play-engine-line-2" => Some(Self::PlayEngineLine(1)),
            "play-engine-line-3" => Some(Self::PlayEngineLine(2)),
            "play-engine-line-4" => Some(Self::PlayEngineLine(3)),
            "exclude-top-search-move" => Some(Self::ExcludeTopSearchMove),
            "clear-search-focus" => Some(Self::ClearSearchFocus),
            "show-threat" => Some(Self::ShowThreat),
            "first-move" => Some(Self::FirstMove),
            "prev-move" => Some(Self::PrevMove),
            "next-move" => Some(Self::NextMove),
            "last-move" => Some(Self::LastMove),
            "prev-variation" => Some(Self::PrevVariation),
            "next-variation" => Some(Self::NextVariation),
            "variation-branch-point" => Some(Self::VariationBranchPoint),
            "return-to-main-line" => Some(Self::ReturnToMainLine),
            "prev-mistake" => Some(Self::PrevMistake),
            "next-mistake" => Some(Self::NextMistake),
            "prev-game" => Some(Self::PrevGame),
            "next-game" => Some(Self::NextGame),
            "promote-variation" => Some(Self::PromoteVariation),
            "promote-to-main-line" => Some(Self::PromoteToMainLine),
            "delete-from-here" => Some(Self::DeleteFromHere),
            "shortcut-help" => Some(Self::ShortcutHelp),
            "about" => Some(Self::About),
            _ => None,
        }
    }

    /// Convert this menu command into the unified [`Action`] handled by [`AppState::apply`].
    pub const fn to_action(self) -> Action {
        match self {
            Self::NewGame => Action::NewGame,
            Self::SetupPosition => Action::OpenBoardEditor,
            Self::OpenPgn => Action::OpenPgn,
            Self::ImportLink => Action::OpenLinkImport,
            Self::ImportImage => Action::ImportImage,
            Self::SavePgn => Action::SavePgn,
            Self::SavePgnAs => Action::SavePgnAs,
            Self::ChooseGame => Action::OpenGamePicker,
            Self::Undo => Action::Undo,
            Self::Redo => Action::Redo,
            Self::CopyFen => Action::CopyFen,
            Self::CopyPgn => Action::CopyPgn,
            Self::SmartPaste => Action::SmartPaste,
            Self::Preferences => Action::OpenPreferences,
            Self::FlipBoard => Action::FlipBoard,
            Self::ClearDrawings => Action::ClearDrawings,
            Self::ShowEngineArrows => Action::ToggleArrows,
            Self::ShowNextMoveArrow => Action::ToggleNextMoveArrow,
            Self::ArrowStyle(style) => Action::SetArrowStyle(style),
            Self::ArrowLabel(label) => Action::SetArrowLabel(label),
            Self::ShowEvalBar => Action::ToggleEvalBar,
            Self::EvalBarSide(side) => Action::SetEvalBarSide(side),
            Self::ShowPlayers => Action::TogglePlayers,
            Self::ShowOpeningName => Action::ToggleOpeningName,
            Self::OpeningNamePosition(pos) => Action::SetOpeningNamePosition(pos),
            Self::ShowEngineStats => Action::ToggleEngineStats,
            Self::ToggleAnalysis => Action::ToggleAnalysis,
            Self::WholeGameAnalysis => Action::OpenGameAnalysis,
            Self::RemoveAutoAnnotations => Action::RemoveAutoAnnotations,
            Self::ToggleEngineIoLog => Action::ToggleEngineIoLog,
            Self::OpenEngineIoLog => Action::OpenEngineIoLog,
            Self::PlayEngineLine(rank) => Action::PlayEngineLine(rank as usize),
            Self::ExcludeTopSearchMove => Action::ExcludeTopSearchMove,
            Self::ClearSearchFocus => Action::ClearSearchFocus,
            Self::ShowThreat => Action::ToggleThreat,
            Self::FirstMove => Action::FirstMove,
            Self::PrevMove => Action::PrevMove,
            Self::NextMove => Action::NextMove,
            Self::LastMove => Action::LastMove,
            Self::PrevVariation => Action::PrevVariation,
            Self::NextVariation => Action::NextVariation,
            Self::VariationBranchPoint => Action::VariationBranchPoint,
            Self::ReturnToMainLine => Action::ReturnToMainLine,
            Self::PrevMistake => Action::PrevMistake,
            Self::NextMistake => Action::NextMistake,
            Self::PrevGame => Action::PrevGame,
            Self::NextGame => Action::NextGame,
            Self::PromoteVariation => Action::PromoteVariation,
            Self::PromoteToMainLine => Action::PromoteToMainLine,
            Self::DeleteFromHere => Action::DeleteFromHere,
            Self::ShortcutHelp => Action::ToggleShortcutHelp,
            Self::About => Action::OpenAbout,
        }
    }

    /// Human-readable menu item title (without shortcut suffix).
    pub const fn title(self) -> &'static str {
        match self {
            Self::NewGame => "New Game",
            Self::SetupPosition => "Setup Position...",
            Self::OpenPgn => "Open PGN...",
            Self::ImportLink => "Import from Link...",
            Self::ImportImage => "Import Position from Image...",
            Self::SavePgn => "Save PGN",
            Self::SavePgnAs => "Save PGN As...",
            Self::ChooseGame => "Choose Game...",
            Self::Undo => "Undo",
            Self::Redo => "Redo",
            Self::CopyFen => "Copy FEN",
            Self::CopyPgn => "Copy PGN",
            Self::SmartPaste => "Smart Paste",
            Self::Preferences => "Preferences...",
            Self::FlipBoard => "Flip Board",
            Self::ClearDrawings => "Clear Drawings",
            Self::ShowEngineArrows => "Engine Arrows",
            Self::ShowNextMoveArrow => "Played-Move Arrow",
            Self::ArrowStyle(style) => style.title(),
            Self::ArrowLabel(label) => label.title(),
            Self::ShowEvalBar => "Evaluation Bar",
            Self::EvalBarSide(side) => side.title(),
            Self::ShowPlayers => "Show Players & Clocks",
            Self::ShowOpeningName => "Opening Name",
            Self::OpeningNamePosition(pos) => pos.title(),
            Self::ShowEngineStats => "Lc0 Statistics",
            Self::ToggleAnalysis => "Analyse",
            Self::WholeGameAnalysis => "Whole-Game Analysis...",
            Self::RemoveAutoAnnotations => "Remove Auto-Annotations",
            Self::ToggleEngineIoLog => "Log Engine I/O",
            Self::OpenEngineIoLog => "Engine I/O Log...",
            Self::PlayEngineLine(rank) => match rank {
                0 => "Play Best Move",
                1 => "Play 2nd Line",
                2 => "Play 3rd Line",
                _ => "Play 4th Line",
            },
            Self::ExcludeTopSearchMove => "Exclude Top Move",
            Self::ClearSearchFocus => "Clear Move Filter",
            Self::ShowThreat => "Show Threat",
            Self::FirstMove => "First Move",
            Self::PrevMove => "Previous Move",
            Self::NextMove => "Next Move",
            Self::LastMove => "Last Move",
            Self::PrevVariation => "Previous Variation",
            Self::NextVariation => "Next Variation",
            Self::VariationBranchPoint => "Variation Branch Point",
            Self::ReturnToMainLine => "Return to Main Line",
            Self::PrevMistake => "Previous Mistake",
            Self::NextMistake => "Next Mistake",
            Self::PrevGame => "Previous Game",
            Self::NextGame => "Next Game",
            Self::PromoteVariation => "Promote Variation",
            Self::PromoteToMainLine => "Promote to Main Line",
            Self::DeleteFromHere => "Delete From Here",
            Self::ShortcutHelp => "Keyboard Shortcuts",
            Self::About => "About Luft",
        }
    }

    /// Format the menu title with its active shortcut label from `keymap` (e.g. `"New Game\tCtrl+N"`
    /// or `"Flip Board (F)"`), falling back to [`Self::title`] if unbound.
    pub fn shortcut_label(self, keymap: &Keymap, is_macos: bool) -> Option<String> {
        keymap
            .chord_for(&self.to_action())
            .map(|chord| chord.display_label(is_macos))
    }

    /// Whether this command is currently actionable given `menu_state`.
    pub const fn is_enabled(self, menu_state: &MenuState) -> bool {
        match self {
            Self::NewGame
            | Self::SetupPosition
            | Self::OpenPgn
            | Self::ImportLink
            | Self::ImportImage
            | Self::SavePgn
            | Self::SavePgnAs
            | Self::CopyFen
            | Self::CopyPgn
            | Self::SmartPaste
            | Self::Preferences
            | Self::FlipBoard
            | Self::ShowEngineArrows
            | Self::ShowNextMoveArrow
            | Self::ArrowStyle(_)
            | Self::ArrowLabel(_)
            | Self::ShowEvalBar
            | Self::EvalBarSide(_)
            | Self::ShowPlayers
            | Self::ShowOpeningName
            | Self::OpeningNamePosition(_)
            | Self::ShowEngineStats
            | Self::WholeGameAnalysis
            | Self::ToggleEngineIoLog
            | Self::OpenEngineIoLog
            | Self::ShortcutHelp
            | Self::About => true,
            Self::ToggleAnalysis
            | Self::PlayEngineLine(_)
            | Self::ExcludeTopSearchMove
            | Self::ShowThreat
            | Self::PrevMistake
            | Self::NextMistake => !menu_state.retrying,
            Self::Undo => menu_state.can_undo,
            Self::Redo => menu_state.can_redo,
            Self::ClearSearchFocus => menu_state.has_search_focus,
            Self::RemoveAutoAnnotations => menu_state.has_auto_annotations,
            Self::ChooseGame | Self::PrevGame | Self::NextGame => menu_state.has_multiple_games,
            Self::ClearDrawings => menu_state.has_drawings,
            Self::FirstMove | Self::PrevMove => menu_state.can_go_back,
            Self::NextMove | Self::LastMove => menu_state.can_go_forward,
            Self::PrevVariation => menu_state.can_prev_variation,
            Self::NextVariation => menu_state.can_next_variation,
            Self::VariationBranchPoint
            | Self::ReturnToMainLine
            | Self::PromoteVariation
            | Self::PromoteToMainLine => menu_state.is_in_variation,
            Self::DeleteFromHere => menu_state.can_delete_from_here,
        }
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

/// Presentational menu state projected from [`AppState`] for Slint's `MenuBar`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MenuState {
    pub has_multiple_games: bool,
    pub board_flipped: bool,
    pub can_undo: bool,
    pub can_redo: bool,
    pub has_drawings: bool,
    pub has_auto_annotations: bool,
    pub analysis_enabled: bool,
    pub has_search_focus: bool,
    pub show_threat: bool,
    pub engine_io_logging: bool,
    pub show_engine_arrows: bool,
    pub show_next_move_arrow: bool,
    pub arrow_style: ArrowStyle,
    pub arrow_label: ArrowLabel,
    pub show_eval_bar: bool,
    pub eval_bar_side: EvalBarSide,
    pub show_players: bool,
    pub show_opening_name: bool,
    pub opening_name_position: OpeningNamePosition,
    pub show_engine_stats: bool,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    pub can_prev_variation: bool,
    pub can_next_variation: bool,
    pub is_in_variation: bool,
    pub can_delete_from_here: bool,
    /// A retry session is running: engine lines, threats, and navigation are off.
    pub retrying: bool,
}

/// Project enabled and checked states for the top-level `MenuBar` from `state`.
pub fn project_menu_state(state: &AppState) -> MenuState {
    let tree = state.tree();
    let current = state.current_node_id();
    let is_at_root = current == tree.root();
    let retrying = state.retry().is_some();

    MenuState {
        has_multiple_games: state.game_count() > 1,
        board_flipped: state.board_flipped(),
        can_undo: state.can_undo(),
        can_redo: state.can_redo(),
        has_drawings: !retrying && !state.current_annotations().drawings.is_empty(),
        has_auto_annotations: state.has_auto_annotations(),
        analysis_enabled: state.analysis_enabled(),
        has_search_focus: state.search_focus().is_active(),
        show_threat: state.show_threat(),
        engine_io_logging: state.engine_io_logging(),
        show_engine_arrows: state.show_engine_arrows(),
        show_next_move_arrow: state.show_next_move_arrow(),
        arrow_style: state.arrow_style(),
        arrow_label: state.arrow_label(),
        show_eval_bar: state.show_eval_bar(),
        eval_bar_side: state.eval_bar_side(),
        show_players: state.show_players(),
        show_opening_name: state.show_opening_name(),
        opening_name_position: state.opening_name_position(),
        show_engine_stats: state.show_engine_stats(),
        can_go_back: !retrying && !is_at_root,
        can_go_forward: !retrying && tree.main_child(current).ok().flatten().is_some(),
        can_prev_variation: !retrying && tree.prev_variation(current).ok().flatten().is_some(),
        can_next_variation: !retrying && tree.next_variation(current).ok().flatten().is_some(),
        is_in_variation: tree.variation_entry(current).ok().flatten().is_some(),
        can_delete_from_here: !is_at_root,
        retrying,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn menu_command_ids_round_trip_and_match_keymap_actions() {
        let keymap = Keymap::default();
        let mut seen_ids = HashSet::new();
        let mut seen_actions = HashSet::new();

        for cmd in MenuCommand::ALL {
            let id = cmd.as_id();
            assert!(seen_ids.insert(id), "duplicate menu command id: {id}");
            assert_eq!(MenuCommand::from_id(id), Some(cmd));

            let action = cmd.to_action();
            assert!(
                seen_actions.insert(format!("{action:?}")),
                "duplicate action mapped by menu: {action:?}"
            );

            // Menu-only commands have no default shortcut; all others do.
            if matches!(
                cmd,
                MenuCommand::ImportLink
                    | MenuCommand::ImportImage
                    | MenuCommand::ChooseGame
                    | MenuCommand::ShowEngineStats
                    | MenuCommand::ShowNextMoveArrow
                    | MenuCommand::ArrowStyle(_)
                    | MenuCommand::ArrowLabel(_)
                    | MenuCommand::EvalBarSide(_)
                    | MenuCommand::ShowPlayers
                    | MenuCommand::ShowOpeningName
                    | MenuCommand::OpeningNamePosition(_)
                    | MenuCommand::RemoveAutoAnnotations
                    | MenuCommand::ToggleEngineIoLog
                    | MenuCommand::OpenEngineIoLog
                    | MenuCommand::About
            ) {
                assert_eq!(cmd.shortcut_label(&keymap, false), None);
            } else {
                let chord = keymap.chord_for(&action).unwrap_or_else(|| {
                    panic!("expected default shortcut for menu command {cmd:?}")
                });
                assert_eq!(keymap.lookup(chord, false), Some(&action));
                assert_eq!(
                    cmd.shortcut_label(&keymap, false),
                    Some(chord.display_label(false))
                );
            }
        }

        assert_eq!(MenuCommand::from_id("nonexistent-command"), None);
    }

    #[test]
    fn menu_state_tracks_navigation_variations_and_flip_across_tree() {
        let mut state = AppState::new();

        // At empty root: only file/edit/flip commands are enabled; ChooseGame & nav/edit are disabled.
        let root_menu = project_menu_state(&state);
        assert!(!root_menu.has_multiple_games);
        assert!(!root_menu.board_flipped);
        assert!(MenuCommand::NewGame.is_enabled(&root_menu));
        assert!(MenuCommand::OpenPgn.is_enabled(&root_menu));
        assert!(MenuCommand::ImportLink.is_enabled(&root_menu));
        assert!(MenuCommand::ImportImage.is_enabled(&root_menu));
        assert!(MenuCommand::SavePgn.is_enabled(&root_menu));
        assert!(MenuCommand::SavePgnAs.is_enabled(&root_menu));
        assert!(!MenuCommand::ChooseGame.is_enabled(&root_menu));
        assert!(MenuCommand::CopyFen.is_enabled(&root_menu));
        assert!(MenuCommand::CopyPgn.is_enabled(&root_menu));
        assert!(MenuCommand::SmartPaste.is_enabled(&root_menu));
        assert!(MenuCommand::FlipBoard.is_enabled(&root_menu));
        assert!(!MenuCommand::ClearDrawings.is_enabled(&root_menu));
        for cmd in [
            MenuCommand::FirstMove,
            MenuCommand::PrevMove,
            MenuCommand::NextMove,
            MenuCommand::LastMove,
            MenuCommand::PrevVariation,
            MenuCommand::NextVariation,
            MenuCommand::VariationBranchPoint,
            MenuCommand::ReturnToMainLine,
            MenuCommand::PromoteVariation,
            MenuCommand::PromoteToMainLine,
            MenuCommand::DeleteFromHere,
        ] {
            assert!(
                !cmd.is_enabled(&root_menu),
                "{cmd:?} must be disabled at empty root"
            );
        }

        // Build 1. e4 e5 (1... c5 2. Nf3) (1... e6).
        state.apply(Action::PlaySanMove("e4".to_string()));
        let e4 = state.current_node_id();
        state.apply(Action::PlaySanMove("e5".to_string()));
        let e5 = state.current_node_id();

        state.apply(Action::SelectNode(e4));
        state.apply(Action::PlaySanMove("c5".to_string()));
        let c5 = state.current_node_id();
        state.apply(Action::PlaySanMove("Nf3".to_string()));
        let nf3 = state.current_node_id();

        state.apply(Action::SelectNode(e4));
        state.apply(Action::PlaySanMove("e6".to_string()));
        let e6 = state.current_node_id();

        // On main-line leaf `1... e5` with sibling variations below it:
        state.apply(Action::SelectNode(e5));
        let e5_menu = project_menu_state(&state);
        assert!(e5_menu.can_go_back);
        assert!(!e5_menu.can_go_forward);
        assert!(!e5_menu.can_prev_variation);
        assert!(e5_menu.can_next_variation);
        assert!(!e5_menu.is_in_variation);
        assert!(e5_menu.can_delete_from_here);

        // On middle sibling variation `1... c5` (has both prev and next variation, plus child Nf3):
        state.apply(Action::SelectNode(c5));
        let c5_menu = project_menu_state(&state);
        assert!(c5_menu.can_go_back);
        assert!(c5_menu.can_go_forward);
        assert!(c5_menu.can_prev_variation);
        assert!(c5_menu.can_next_variation);
        assert!(c5_menu.is_in_variation);
        assert!(c5_menu.can_delete_from_here);

        // Deeper inside variation (`2. Nf3`): still in variation, no sibling at ply 3.
        state.apply(Action::SelectNode(nf3));
        let nf3_menu = project_menu_state(&state);
        assert!(nf3_menu.can_go_back);
        assert!(!nf3_menu.can_go_forward);
        assert!(!nf3_menu.can_prev_variation);
        assert!(!nf3_menu.can_next_variation);
        assert!(nf3_menu.is_in_variation);
        assert!(MenuCommand::PromoteVariation.is_enabled(&nf3_menu));
        assert!(MenuCommand::PromoteToMainLine.is_enabled(&nf3_menu));
        assert!(MenuCommand::VariationBranchPoint.is_enabled(&nf3_menu));
        assert!(MenuCommand::ReturnToMainLine.is_enabled(&nf3_menu));

        // On last sibling variation `1... e6`: can go prev variation, not next.
        state.apply(Action::SelectNode(e6));
        let e6_menu = project_menu_state(&state);
        assert!(e6_menu.can_prev_variation);
        assert!(!e6_menu.can_next_variation);
        assert!(e6_menu.is_in_variation);

        // A retry session turns off engine commands and navigation.
        let mut retrying = AppState::new();
        retrying.apply(Action::ApplySmartPaste(
            "1. e4 f6? { Mistake. e5 was best. } 2. d4 *".to_owned(),
        ));
        retrying.apply(Action::StartRetry {
            side: luft_core::Color::Black,
            analysed: crate::AnalysedLines::new(),
            has_engine: false,
        });
        let retry_menu = project_menu_state(&retrying);
        for cmd in [
            MenuCommand::ToggleAnalysis,
            MenuCommand::PlayEngineLine(0),
            MenuCommand::ShowThreat,
            MenuCommand::NextMistake,
            MenuCommand::PrevMove,
            MenuCommand::NextMove,
        ] {
            assert!(!cmd.is_enabled(&retry_menu), "{cmd:?}");
        }
        assert!(MenuCommand::FlipBoard.is_enabled(&retry_menu));

        // Flipping board reflects in MenuState.
        state.apply(MenuCommand::FlipBoard.to_action());
        assert!(project_menu_state(&state).board_flipped);
    }

    #[test]
    fn menu_commands_and_keyboard_shortcuts_produce_identical_state_transitions() {
        let keymap = Keymap::default();
        let mut via_menu = AppState::new();
        let mut via_keys = AppState::new();

        // Populate identical games with nested variations.
        for state in [&mut via_menu, &mut via_keys] {
            state.apply(Action::PlaySanMove("e4".to_string()));
            let e4 = state.current_node_id();
            state.apply(Action::PlaySanMove("e5".to_string()));
            state.apply(Action::PlaySanMove("Nf3".to_string()));
            state.apply(Action::SelectNode(e4));
            state.apply(Action::PlaySanMove("c5".to_string()));
            let c5 = state.current_node_id();
            state.apply(Action::PlaySanMove("Nf3".to_string()));
            state.apply(Action::SelectNode(c5));
            state.apply(Action::PlaySanMove("Nc3".to_string()));
            state.apply(Action::SelectNode(e4));
            state.apply(Action::PlaySanMove("e6".to_string()));
        }

        let sequence = [
            MenuCommand::PrevVariation,
            MenuCommand::NextMove,
            MenuCommand::NextVariation,
            MenuCommand::PromoteVariation,
            MenuCommand::VariationBranchPoint,
            MenuCommand::NextMove,
            MenuCommand::NextVariation,
            MenuCommand::PromoteToMainLine,
            MenuCommand::ReturnToMainLine,
            MenuCommand::PrevMistake,
            MenuCommand::NextMistake,
            MenuCommand::PrevGame,
            MenuCommand::NextGame,
            MenuCommand::FlipBoard,
            MenuCommand::CopyFen,
            MenuCommand::CopyPgn,
            MenuCommand::SmartPaste,
            MenuCommand::OpenPgn,
            MenuCommand::SavePgn,
            MenuCommand::FirstMove,
            MenuCommand::LastMove,
            MenuCommand::PrevMove,
            MenuCommand::DeleteFromHere,
            MenuCommand::NewGame,
        ];

        for cmd in sequence {
            let menu_action = cmd.to_action();
            let chord = keymap
                .chord_for(&menu_action)
                .expect("menu command must exist in default keymap");
            let key_action = keymap
                .lookup(chord, false)
                .expect("chord must resolve to action")
                .clone();
            assert_eq!(menu_action, key_action);

            let menu_effects = via_menu.apply(menu_action);
            let key_effects = via_keys.apply(key_action);
            assert_eq!(menu_effects, key_effects, "diverged on {cmd:?}");
            assert_eq!(via_menu, via_keys, "state diverged after {cmd:?}");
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
    fn analysis_context_commands_and_search_focus_menu_enabled_state() {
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

        let mut state = AppState::new();
        let initial = project_menu_state(&state);
        assert!(!initial.has_search_focus);
        assert!(!MenuCommand::ClearSearchFocus.is_enabled(&initial));
        assert!(MenuCommand::ExcludeTopSearchMove.is_enabled(&initial));

        state.apply(Action::FocusSearchMove("e2e4".to_owned()));
        let filtered = project_menu_state(&state);
        assert!(filtered.has_search_focus);
        assert!(MenuCommand::ClearSearchFocus.is_enabled(&filtered));
    }
}

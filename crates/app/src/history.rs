//! Bounded, linear undo/redo history of game edits.
//!
//! Every entry holds the edited game as it was on the other side of the edit. `GameTree` shares its
//! nodes copy-on-write, so an entry costs one pointer per node plus the nodes the edit touched.
//! Replacing the loaded games (New Game, Open, paste, ...) is a step too: its entry holds the whole
//! replaced store. [`crate::state::AppState`] performs the actual swap between the loaded game and
//! an entry.

use std::collections::VecDeque;

use luft_core::{GameTree, NodeId};

use crate::pgn_store::PgnStore;
use crate::picture_list::PictureEntry;

/// Most edits that can be undone; older ones are dropped first.
pub const MAX_UNDO_STEPS: usize = 200;

/// Most replaced games kept for undo. Beyond it the oldest one without unsaved edits is dropped;
/// games with unsaved edits are always kept.
pub const MAX_REPLACED_GAMES: usize = 10;

/// What an undoable step changed, used to group consecutive edits and to describe the step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditKind {
    AddMoves,
    DeleteLine,
    PromoteVariation,
    /// Typing in the comment of one node; consecutive edits form a single step.
    Comment(NodeId),
    MoveNag,
    Drawings,
    /// Annotations written by the whole-game analysis run with this id, forming a single step.
    GameAnalysis(u64),
    RemoveAutoAnnotations,
    /// A position from a picture was replaced by the one from the Board Editor.
    CheckPosition,
    /// The other side to move in a position whose picture does not tell it.
    SideToMove,
}

impl EditKind {
    /// Short noun for status messages (e.g. `"Undid <label>"`).
    pub const fn label(self) -> &'static str {
        match self {
            Self::AddMoves => "move",
            Self::DeleteLine => "deletion",
            Self::PromoteVariation => "variation promotion",
            Self::Comment(_) => "comment edit",
            Self::MoveNag => "move mark",
            Self::Drawings => "drawing change",
            Self::GameAnalysis(_) => "whole-game analysis",
            Self::RemoveAutoAnnotations => "removal of auto-annotations",
            Self::CheckPosition => "position check",
            Self::SideToMove => "side to move",
        }
    }
}

/// One game of the loaded store together with the displayed node and content revision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditSnapshot {
    /// 0-based index of the edited game in the loaded store.
    pub game_index: usize,
    pub tree: GameTree,
    /// Node to display when this snapshot is restored; always live in `tree`.
    pub node: NodeId,
    /// State of the game's position, if it was read from a picture with several boards.
    pub picture_entry: Option<PictureEntry>,
    /// Content revision of the whole store, compared with the last saved one.
    pub revision: u64,
}

/// A loaded [`PgnStore`] with everything needed to continue working on it after a replacement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedGame {
    pub store: PgnStore,
    /// Displayed node of the store's active game.
    pub node: NodeId,
    /// Identity matched against background save completions.
    pub store_id: u64,
    pub edit_revision: u64,
    pub saved_revision: u64,
}

impl LoadedGame {
    pub const fn is_dirty(&self) -> bool {
        self.edit_revision != self.saved_revision
    }
}

/// One undoable (or redoable) step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HistoryEntry {
    Edit {
        kind: EditKind,
        /// State to restore when this step is taken.
        target: EditSnapshot,
        /// Node to display when the step is reversed again.
        origin_node: NodeId,
    },
    /// The loaded games were replaced; taking the step loads these again.
    Replacement(Box<LoadedGame>),
}

/// Undo and redo stacks of the session, spanning game replacements.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EditHistory {
    undo: VecDeque<HistoryEntry>,
    redo: Vec<HistoryEntry>,
    comment_open: bool,
}

impl EditHistory {
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub const fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Record a finished edit that turned `before` into the current state displaying `node`.
    ///
    /// Drops all redo steps. Extends the latest step instead of adding one while the same comment
    /// is being typed or the same whole-game analysis is running.
    pub fn record(&mut self, kind: EditKind, before: EditSnapshot, node: NodeId) {
        self.redo.clear();
        let groupable = match kind {
            EditKind::Comment(_) => self.comment_open,
            EditKind::GameAnalysis(_) => true,
            _ => false,
        };
        self.comment_open = matches!(kind, EditKind::Comment(_));

        if groupable
            && let Some(HistoryEntry::Edit {
                kind: last_kind,
                origin_node,
                ..
            }) = self.undo.back_mut()
            && *last_kind == kind
        {
            *origin_node = node;
            return;
        }
        self.push_undo(HistoryEntry::Edit {
            kind,
            target: before,
            origin_node: node,
        });
    }

    /// Record that `previous` was replaced by newly loaded games. Drops all redo steps.
    pub fn record_replacement(&mut self, previous: LoadedGame) {
        self.redo.clear();
        self.comment_open = false;
        self.push_undo(HistoryEntry::Replacement(Box::new(previous)));
    }

    /// The retained game with identity `store_id`, on either side of the history.
    pub fn replaced_game_mut(&mut self, store_id: u64) -> Option<&mut LoadedGame> {
        self.undo
            .iter_mut()
            .chain(self.redo.iter_mut())
            .find_map(|entry| match entry {
                HistoryEntry::Replacement(game) if game.store_id == store_id => Some(game.as_mut()),
                _ => None,
            })
    }

    /// Replaced games with unsaved edits, latest first.
    ///
    /// Redo steps do not count: the edits in them were undone deliberately.
    pub fn unsaved_replaced_games(&self) -> impl Iterator<Item = &LoadedGame> {
        self.undo.iter().rev().filter_map(|entry| match entry {
            HistoryEntry::Replacement(game) if game.is_dirty() => Some(game.as_ref()),
            _ => None,
        })
    }

    /// End the current run of comment typing, so further typing starts a new step.
    pub const fn end_comment_group(&mut self) {
        self.comment_open = false;
    }

    pub fn pop_undo(&mut self) -> Option<HistoryEntry> {
        self.undo.pop_back()
    }

    pub fn pop_redo(&mut self) -> Option<HistoryEntry> {
        self.redo.pop()
    }

    pub fn push_undo(&mut self, entry: HistoryEntry) {
        self.undo.push_back(entry);
        self.enforce_limits();
    }

    /// Every entry holds absolute state, so any of them can be dropped without breaking the others.
    fn enforce_limits(&mut self) {
        let is_edit = |entry: &HistoryEntry| matches!(entry, HistoryEntry::Edit { .. });
        let edits = self.undo.iter().filter(|entry| is_edit(entry)).count();
        if edits > MAX_UNDO_STEPS
            && let Some(oldest) = self.undo.iter().position(is_edit)
        {
            self.undo.remove(oldest);
        }

        if self.undo.len() - edits.min(MAX_UNDO_STEPS) > MAX_REPLACED_GAMES
            && let Some(end) = self.undo.iter().take(self.undo.len() - 1).position(
                |entry| matches!(entry, HistoryEntry::Replacement(game) if !game.is_dirty()),
            )
        {
            // The edits right before a replacement belong to the replaced game: drop them with it.
            let start = self
                .undo
                .iter()
                .take(end)
                .rposition(|entry| !is_edit(entry))
                .map_or(0, |previous| previous + 1);
            self.undo.drain(start..=end);
        }
    }

    pub fn push_redo(&mut self, entry: HistoryEntry) {
        self.redo.push(entry);
    }
}

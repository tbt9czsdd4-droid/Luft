//! Bounded, linear undo/redo history of game edits.
//!
//! Every entry holds the edited game as it was on the other side of the edit. `GameTree` shares its
//! nodes copy-on-write, so an entry costs one pointer per node plus the nodes the edit touched.
//! [`crate::state::AppState`] performs the actual swap between the loaded game and an entry.

use std::collections::VecDeque;

use luft_core::{GameTree, NodeId};

/// Most edits that can be undone; older ones are dropped first.
pub const MAX_UNDO_STEPS: usize = 200;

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
    /// Content revision of the whole store, compared with the last saved one.
    pub revision: u64,
}

/// One undoable (or redoable) step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryEntry {
    pub kind: EditKind,
    /// State to restore when this step is taken.
    pub target: EditSnapshot,
    /// Node to display when the step is reversed again.
    pub origin_node: NodeId,
}

/// Undo and redo stacks for the currently loaded store.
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
            && let Some(last) = self.undo.back_mut()
            && last.kind == kind
        {
            last.origin_node = node;
            return;
        }
        self.push_undo(HistoryEntry {
            kind,
            target: before,
            origin_node: node,
        });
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
        if self.undo.len() == MAX_UNDO_STEPS {
            self.undo.pop_front();
        }
        self.undo.push_back(entry);
    }

    pub fn push_redo(&mut self, entry: HistoryEntry) {
        self.redo.push(entry);
    }
}

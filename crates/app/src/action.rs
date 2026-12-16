//! Unified user/UI action bus for Luft.
//!
//! Every user command (keyboard shortcuts, board clicks/drags, move-list clicks,
//! and menu items) dispatches an [`Action`] through [`crate::state::AppState::apply`].

use luft_core::{BoardDrawing, CastlingMode, Nag, NodeId, Role, Square};

/// A single command handled by [`crate::state::AppState::apply`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    // --- Game lifecycle & clipboard ---
    /// Start a new empty game from the standard starting position (`Ctrl+N`).
    NewGame,
    /// Start a new game from a custom FEN (Standard or Chess960).
    LoadFen {
        fen: String,
        castling_mode: CastlingMode,
    },
    /// Copy the current position's FEN to the system clipboard (`Ctrl+C` when no text field is focused).
    CopyFen,
    /// Copy the current game's PGN to the system clipboard (`Ctrl+Shift+C`).
    CopyPgn,

    // --- Board move input ---
    /// Left-click on a board square (drives click-click piece selection, castling, and moves).
    ClickSquare(Square),
    /// Play a move specified by origin/destination squares and optional promotion role.
    ///
    /// If the move is a legal pawn promotion and `promotion` is `None`, `AppState` enters
    /// pending-promotion state so the UI can display a promotion picker.
    PlayMove {
        from: Square,
        to: Square,
        promotion: Option<Role>,
    },
    /// Complete a pending pawn promotion with the chosen piece role.
    ChoosePromotion(Role),
    /// Play a move given in UCI notation (e.g. `"e2e4"`, `"e7e8q"`, `"b1a1"`).
    PlayUciMove(String),
    /// Play a move given in SAN notation (e.g. `"Nf3"`, `"O-O"`, `"e8=Q"`).
    PlaySanMove(String),
    /// Cancel any in-progress board selection or pending promotion picker (`Esc`).
    CancelInteraction,

    // --- Tree navigation ---
    /// Step back to the parent position (`Left`).
    PrevMove,
    /// Step forward along the main continuation `children[0]` (`Right`).
    NextMove,
    /// Jump to the game's root position (`Home`).
    FirstMove,
    /// Jump to the end of the current line following `children[0]` (`End`).
    LastMove,
    /// Switch to the previous sibling variation at the current ply (`Up`).
    PrevVariation,
    /// Switch to the next sibling variation at the current ply (`Down`).
    NextVariation,
    /// Jump back to the branching parent position where the current variation diverged (`Backspace`).
    VariationBranchPoint,
    /// Jump up to the nearest ancestor on the game's main line (`Ctrl+R`).
    ReturnToMainLine,
    /// Jump directly to a specific node in the game tree (e.g. clicking a move in the move list).
    SelectNode(NodeId),

    // --- Variation & tree edits ---
    /// Promote the current variation up by one sibling slot (`Ctrl+Up`).
    PromoteVariation,
    /// Promote the current line all the way to the game's main line (`Ctrl+L`).
    PromoteToMainLine,
    /// Delete the current node and its entire descendant subtree, moving to its parent (`Ctrl+Backspace`).
    DeleteFromHere,

    // --- Per-node annotations & user drawings ---
    /// Toggle or recolour a user-drawn arrow or circle on the current node.
    ToggleDrawing(BoardDrawing),
    /// Clear all user-drawn arrows and circles on the current node (`C`).
    ClearDrawings,
    /// Set or toggle a move-assessment NAG (`$1`–`$6`, `Alt+1`–`Alt+6`) on the current node,
    /// or clear move-assessment NAGs when `None`.
    SetMoveNag(Option<Nag>),
    /// Replace the post-move prose comment on the current node.
    SetComment(String),

    // --- Board & view toggles ---
    /// Flip the board orientation between White and Black at the bottom (`F`).
    FlipBoard,
    /// Show or hide engine analysis arrows (`A`).
    ToggleArrows,
    /// Show or hide the evaluation bar (`B`).
    ToggleEvalBar,
}

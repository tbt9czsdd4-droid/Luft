//! Unified user/UI action bus for Luft.
//!
//! Every user command (keyboard shortcuts, board clicks/drags, move-list clicks,
//! and menu items) dispatches an [`Action`] through [`crate::state::AppState::apply`].

use std::path::PathBuf;
use std::sync::Arc;

use crate::arrows::{ArrowLabel, ArrowStyle};
use crate::config::OpeningNamePosition;
use crate::eval_bar::EvalBarSide;
use crate::file_io::PathPickTarget;
use crate::link_fetch::FetchedLink;
use crate::link_list::LinkList;
use crate::pgn_store::SaveToken;
use crate::picture_list::PictureEntryId;
use crate::preferences::PreferenceUpdate;
use crate::retry::AnalysedLines;
use crate::vision_worker::VisionImageSource;
use luft_core::{
    BoardDrawing, Color, GameTree, Nag, NodeId, PositionState, Role, SkippedGames, Square,
};
use luft_vision::{BoardRect, RecognitionResult, RgbaImage};

/// A single command handled by [`crate::state::AppState::apply`].
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    // --- Game lifecycle, file I/O, multi-game store & clipboard ---
    /// Start a new empty game from the standard starting position (`Ctrl+N`).
    NewGame,
    /// Open or focus the standalone Board Editor window (`Ctrl+E`).
    OpenBoardEditor,
    /// Prompt to open a single- or multi-game PGN file from disk (`Ctrl+O`).
    OpenPgn,
    /// Open the PGN file at a known path, such as a recent one or one given on the command line.
    OpenPgnFile(PathBuf),
    /// Empty the list under File -> Open Recent.
    ClearRecentFiles,
    /// Save the in-memory PGN store to the current file, or prompt for a path if unsaved (`Ctrl+S`).
    SavePgn,
    /// Prompt for a destination path and save the in-memory PGN store there.
    SavePgnAs,
    /// Apply a parsed single- or multi-game PGN loaded off the UI thread.
    PgnFileLoaded {
        path: PathBuf,
        games: Vec<GameTree>,
        /// Games of the file that could not be read, if any.
        skipped: Option<SkippedGames>,
    },
    /// Record completion of a background PGN save of the store and revision in `token`.
    PgnFileSaved { path: PathBuf, token: SaveToken },
    /// Report a non-fatal file dialog or disk I/O failure from the background worker.
    FileIoFailed(String),
    /// The user dismissed a native file dialog without choosing a path.
    FileDialogCancelled,
    /// Close the main window, first asking about unsaved changes.
    RequestClose,
    /// Close prompt: save the displayed game and close once it is written.
    SaveAndClose,
    /// Close prompt: close without saving anything.
    DiscardAndClose,
    /// Close prompt: go back to the latest replaced game with unsaved changes and stay open.
    ReturnToUnsavedGame,
    /// Close prompt: stay open.
    CancelClose,
    /// Open the multi-game picker dialog when the store holds more than one game.
    OpenGamePicker,
    /// Switch to the previous game of the file (`Ctrl+Left`).
    PrevGame,
    /// Switch to the next game of the file (`Ctrl+Right`).
    NextGame,
    /// Close the multi-game picker dialog without switching games.
    CloseGamePicker,
    /// Switch the active game to the 0-based `index` in the in-memory PGN store and close the picker.
    SelectGame(usize),
    /// Load a validated position from the Board Editor into a new game, explicitly setting
    /// continuous engine analysis on (`analyze: true`) or off (`analyze: false`) and syncing
    /// the main board's orientation to match the editor (`flipped`).
    ///
    /// With `replaces`, only this position of a picture list is replaced, if it is still loaded.
    LoadSetupPosition {
        position: PositionState,
        analyze: bool,
        flipped: bool,
        replaces: Option<PictureEntryId>,
    },
    /// Copy the current position's FEN to the system clipboard (`Ctrl+C` when no text field is focused).
    CopyFen,
    /// Copy the current game's PGN to the system clipboard (`Ctrl+Shift+C`).
    CopyPgn,
    /// Read the system clipboard and auto-detect copied files, FEN, PGN, game URL, local paths, or RGBA bitmap (`Ctrl+V`).
    SmartPaste,
    /// Apply clipboard text captured for Smart Paste (FEN, single-/multi-game PGN, Lichess/Chess.com URL,
    /// paths of local files, or any text with positions or links in it).
    ApplySmartPaste(String),
    /// Open the first PGN file or picture among files that were copied in the file manager.
    OpenPastedFiles(Vec<PathBuf>),
    /// Prompt to open a local PNG/JPEG/WebP image for offline board recognition (`File -> Import Position from Image...`).
    ImportImage,
    /// Run offline board recognition on a local PNG/JPEG/WebP image file off the UI thread.
    RecognizeImageFile(PathBuf),
    /// Run offline board recognition on a clipboard RGBA bitmap off the UI thread.
    RecognizeClipboardImage(Arc<RgbaImage>),
    /// Re-run Stages 2–3 offline board recognition on an explicit manual crop rectangle.
    RecognizeImageCrop {
        source: VisionImageSource,
        image: Arc<RgbaImage>,
        rect: BoardRect,
    },
    /// Cancel/ignore any in-flight background board recognition.
    CancelImageRecognition,
    /// Apply a completed off-thread board recognition result.
    ///
    /// When `allow_fast_paste` is true, `[general].fast_image_paste` is enabled, and the result
    /// passes [`RecognitionResult::is_high_confidence`], the position is loaded directly onto the
    /// main board; otherwise it opens in the Board Editor for manual review.
    ImageRecognitionCompleted {
        source: VisionImageSource,
        image: Arc<RgbaImage>,
        result: Box<RecognitionResult>,
        allow_fast_paste: bool,
    },
    /// Open the position just loaded from a picture in the Board Editor, beside the picture.
    ReviewReadPicture,
    /// Give the move to the other side in that position, if its side to move is only assumed.
    SwitchAssumedSide,
    /// Load all boards of one picture as a list, in reading order, and open the game picker.
    PictureBoardsRecognized {
        source: VisionImageSource,
        image: Arc<RgbaImage>,
        results: Vec<RecognitionResult>,
    },
    /// Stage 1 auto-localization failed on a decoded image; open Board Editor in Adjust Crop mode.
    ImageBoardNotFound {
        source: VisionImageSource,
        image: Arc<RgbaImage>,
        error: String,
    },
    /// Report a non-fatal image decode, model load, or board localization failure.
    ImageRecognitionFailed(String),
    /// Open the `Import from Link...` URL input dialog (`File -> Import from Link...`).
    OpenLinkImport,
    /// Close the `Import from Link...` dialog without starting an import.
    CloseLinkImport,
    /// Parse a submitted URL and start a non-blocking HTTP import.
    ImportLink(String),
    /// Cancel/ignore any in-flight background link import.
    CancelLinkImport,
    /// Apply one or more games fetched from a Lichess or Chess.com link off the UI thread.
    LinkImported(FetchedLink),
    /// Load the games of several links from one pasted text, with the positions between them.
    LinkListImported(LinkList),
    /// Report a non-fatal network or parsing failure from the background link-import worker.
    LinkImportFailed(String),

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
    /// Play a line of UCI moves from the current position and go to its end, reusing moves that
    /// already exist in the tree (clicking a move of an analysis line plays the line up to it).
    /// Stops at the first illegal move.
    PlayUciLine(Vec<String>),
    /// Play a move given in SAN notation (e.g. `"Nf3"`, `"O-O"`, `"e8=Q"`).
    PlaySanMove(String),
    /// Close the open dialog or promotion picker, leave a retry session, or drop the selection,
    /// threat, or move filter (`Esc`).
    CancelInteraction,
    /// Drop the selected piece or close the promotion picker, e.g. after an illegal drop.
    Deselect,

    // --- Tree navigation ---
    /// Step back to the parent position (`Left`).
    PrevMove,
    /// Step forward along the main continuation `children[0]` (`Right`).
    NextMove,
    /// Jump to the game's root position (`Shift+Left`).
    FirstMove,
    /// Jump to the end of the current line following `children[0]` (`Shift+Right`).
    LastMove,
    /// Switch to the previous sibling variation at the current ply (`Up`).
    PrevVariation,
    /// Switch to the next sibling variation at the current ply (`Down`).
    NextVariation,
    /// Jump back to the branching parent position where the current variation diverged (`Backspace`).
    VariationBranchPoint,
    /// Jump up to the nearest ancestor on the game's main line (`Ctrl+R`).
    ReturnToMainLine,
    /// Jump to the previous main-line move marked `?!`, `?`, or `??` (`Shift+M`).
    PrevMistake,
    /// Jump to the next main-line move marked `?!`, `?`, or `??` (`M`).
    NextMistake,
    /// Jump directly to a specific node in the game tree (e.g. clicking a move in the move list).
    SelectNode(NodeId),

    // --- Retrying mistakes ---
    /// Retry this side's main-line moves marked `?` or `??`.
    RetryMistakes(Color),
    /// Retry the mistakes of the side at the bottom of the board (`R`).
    RetryBottomSide,
    /// Start the retry session of `side`; `analysed` holds the lines of the engine analysis, and
    /// `has_engine` says whether an engine can judge other answers.
    StartRetry {
        side: Color,
        analysed: AnalysedLines,
        has_engine: bool,
    },
    /// Answer the open mistake with a move in UCI notation, without playing it in the game.
    AnswerRetry(String),
    /// Show the solution of the open mistake, which then no longer counts as found.
    ShowRetrySolution,
    /// Go to the next mistake, or finish the round after the last one.
    NextRetry,
    /// End the retry session and return to the position displayed before it.
    StopRetry,

    // --- Variation & tree edits ---
    /// Undo the latest edit, or bring back the game that New Game, Open, etc. replaced (`Ctrl+Z`).
    Undo,
    /// Redo the latest undone step (`Ctrl+Y`).
    Redo,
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
    /// Switch between the Classic and the Nibbler window layout (`L`, persisted).
    ToggleWindowLayout,
    /// Show or hide engine analysis arrows (`A`).
    ToggleArrows,
    /// Choose the visual style of engine arrows (View menu, session only).
    SetArrowStyle(ArrowStyle),
    /// Choose what engine arrowheads show (View menu, session only).
    SetArrowLabel(ArrowLabel),
    /// Show or hide the arrow of the move played next in the game (View menu, session only).
    ToggleNextMoveArrow,
    /// Show or hide the evaluation bar (`B`).
    ToggleEvalBar,
    /// Put the evaluation bar left or right of the board (View menu, session only).
    SetEvalBarSide(EvalBarSide),
    /// Show or hide the player lines above and below the board (View menu, persisted).
    TogglePlayers,
    /// Show or hide the passive ECO opening name strip (View menu, session only).
    ToggleOpeningName,
    /// Place the passive ECO opening name strip above or below the move list (View menu, session only).
    SetOpeningNamePosition(OpeningNamePosition),

    // --- Engine analysis ---
    /// Start or stop continuous analysis of the displayed position (`Space`).
    ToggleAnalysis,
    /// Start (`true`) or stop (`false`) continuous analysis.
    SetAnalysis(bool),
    /// Switch to the engine profile with this `id` (persisted as `active_engine`).
    SelectEngine(String),
    /// Play the first move of the analysis line with this 0-based rank (`F1`–`F4`).
    /// Does nothing when the current position has no such line.
    PlayEngineLine(usize),
    /// Restrict analysis of the current position to only this legal UCI move (`searchmoves`).
    FocusSearchMove(String),
    /// Exclude a legal UCI move from analysis of the current position (`searchmoves`).
    ExcludeSearchMove(String),
    /// Quick-exclude the current best candidate move reported by the engine.
    ExcludeTopSearchMove,
    /// Clear any active `searchmoves` Focus/Exclude filter on the current position.
    ClearSearchFocus,
    /// Show or hide the opponent's top threat (transient null-move search) on the displayed
    /// position; a non-fatal status note explains in-check or game-over positions.
    ToggleThreat,
    /// Hide the "Show Threat" readout and arrow (analysis-header pill button).
    ClearThreat,
    /// Increase `MultiPV` on the active alpha-beta engine by 1 (`+`).
    IncreaseMultiPv,
    /// Decrease `MultiPV` on the active alpha-beta engine by 1 (`-`).
    DecreaseMultiPv,
    /// Show or hide the Lc0 statistics row under each analysis line (View menu, session only).
    ToggleEngineStats,
    /// Open the Whole-Game Analysis dialog (`Ctrl+Shift+A`).
    OpenGameAnalysis,
    /// Close the Whole-Game Analysis dialog without starting a run.
    CloseGameAnalysis,
    /// Cancel an in-progress whole-game batch analysis.
    CancelGameAnalysis,
    /// Strip all Luft-generated auto-annotations from the current game without touching user edits.
    RemoveAutoAnnotations,
    /// Toggle raw UCI engine I/O capture on or off (session only, off by default).
    ToggleEngineIoLog,
    /// Explicitly enable (`true`) or disable (`false`) raw UCI engine I/O capture.
    SetEngineIoLog(bool),
    /// Open or focus the non-modal Engine I/O Log debug viewer window.
    OpenEngineIoLog,

    // --- Preferences & help ---
    /// Open or focus the Preferences window (`Ctrl+,`).
    OpenPreferences,
    /// Toggle the keyboard shortcut cheat-sheet overlay (`?`).
    ToggleShortcutHelp,
    /// Open the About Luft modal dialog (`Help -> About Luft`).
    OpenAbout,
    /// Close the About Luft modal dialog.
    CloseAbout,
    /// Apply and persist a setting changed in the Preferences window.
    UpdatePreference(PreferenceUpdate),
    /// Open a non-blocking OS file or folder chooser for an engine profile field.
    PickEnginePath {
        target: PathPickTarget,
        initial_dir: Option<PathBuf>,
    },
    /// Press a UCI `button` option (e.g. `Clear Hash`, `ClearTree`) on the active running engine.
    PressEngineButton { profile_id: String, name: String },
}

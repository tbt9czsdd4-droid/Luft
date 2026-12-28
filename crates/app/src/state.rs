//! Headless application state, single-dispatch reducer (`AppState::apply`), and UI/worker [`Effect`]s.
//!
//! `AppState` owns the game tree, active node cursor, board interaction state, and view toggles,
//! with zero dependency on Slint windows or background threads so all state transitions can be
//! verified deterministically in headless unit tests.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use luft_core::{
    CastlingMode, Color, CoreError, FoundPosition, GameNode, GameTree, Move, NodeAnnotations,
    NodeId, PastedGame, PastedGames, PositionState, Role, SkippedGames, Square, StopReason,
    has_auto_annotations, strip_auto_annotations,
};
use luft_engine::BatchPositionResult;
use luft_vision::{BoardOrientation, BoardRect, RecognitionResult, RgbaImage};

use crate::action::Action;
use crate::analysis::{SearchFocus, threat_unavailable_reason};
use crate::batch_analysis::{BatchAnnotationTracker, BatchAnnotationUpdate, format_strip_summary};
use crate::config::{AnalysisConfig, AppConfig, BoardConfig, EvalBarPlacement, GeneralConfig};
use crate::eval_bar::EvalBarSide;
use crate::file_io::PathPickTarget;
use crate::history::{EditHistory, EditKind, EditSnapshot, HistoryEntry, LoadedGame};
use crate::link_fetch::FetchedLink;
use crate::link_import::{ChessLink, LinkParseError, ParsedLink, PictureLink, parse_link};
use crate::link_list::LinkList;
use crate::paste::{
    ParsedPaste, is_openable_file, is_pgn_file, no_usable_file_message, parse_smart_paste,
};
use crate::pgn_store::{PgnStore, SaveToken};
use crate::picture_list::{PictureEntry, PictureEntryId, PictureList, Reading};
use crate::preferences::PreferenceUpdate;
use crate::read_picture::ReadPicture;
use crate::retry::{AnalysedLine, AnalysedLines, RetrySession, RetryUnavailable};
use crate::text_search::PastedItem;
use crate::vision_worker::{VisionImageSource, format_recognition_summary};

/// Active pawn promotion prompt awaiting the user's piece choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PendingPromotion {
    pub from: Square,
    pub to: Square,
    pub color: Color,
}

/// What the close prompt currently asks or waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClosePrompt {
    /// The displayed game has unsaved changes: Save / Discard / Cancel.
    UnsavedGame,
    /// Only games replaced earlier have unsaved changes: Go Back / Discard / Cancel.
    UnsavedReplacedGames,
    /// A game is being saved; the window closes when that succeeds.
    Saving,
}

/// Direction of a step through the edit history.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HistoryStep {
    Undo,
    Redo,
}

/// Direction of a jump between games or between moves marked as mistakes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StepDirection {
    Previous,
    Next,
}

const NO_MISTAKES_NOTE: &str = "No moves marked ?!, ?, or ?? on the main line.";
const NO_LATER_MISTAKES_NOTE: &str = "No later mistakes on the main line.";
const NO_EARLIER_MISTAKES_NOTE: &str = "No earlier mistakes on the main line.";
const SINGLE_GAME_NOTE: &str = "Only one game is open.";
const ONLY_UNCHECKED_NOTE: &str = "The other positions are not checked yet. Open them in the list.";
const LAST_GAME_NOTE: &str = "This is the last game.";
const FIRST_GAME_NOTE: &str = "This is the first game.";

/// Whether `text` is a note from a mistake jump, game jump, or retry that found nothing. It
/// describes the position it was shown for, so the UI removes it once the position changes.
#[must_use]
pub fn is_navigation_note(text: &str) -> bool {
    [
        NO_MISTAKES_NOTE,
        NO_LATER_MISTAKES_NOTE,
        NO_EARLIER_MISTAKES_NOTE,
        SINGLE_GAME_NOTE,
        ONLY_UNCHECKED_NOTE,
        LAST_GAME_NOTE,
        FIRST_GAME_NOTE,
        RetryUnavailable::NoMistakes.note(Color::White),
        RetryUnavailable::NoMistakes.note(Color::Black),
        RetryUnavailable::NoBestMoves.note(Color::White),
    ]
    .contains(&text)
}

/// What stopping a retry session brings back.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ViewBeforeRetry {
    node: NodeId,
    search_focus: SearchFocus,
    show_threat: bool,
}

/// The retry session together with what it needs from the displayed game.
#[derive(Debug, Clone, PartialEq)]
struct ActiveRetry {
    session: RetrySession,
    before: ViewBeforeRetry,
    /// Content revision and game index the session was started for; it ends when they change.
    revision: u64,
    game_index: usize,
}

/// Side effects emitted by [`AppState::apply`] for the UI shell and background workers to perform.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    /// Board visuals changed (position, orientation, selection, legal targets, pending promotion,
    /// user drawings, or overlay toggles).
    SyncBoard,
    /// Game tree structure, annotations, or active node changed; refresh the move list panel.
    SyncMoveList,
    /// Multi-game picker dialog visibility or active game list changed.
    SyncGamePicker,
    /// Whole-Game Analysis dialog visibility changed.
    SyncGameAnalysisDialog,
    /// `Import from Link...` dialog visibility changed.
    SyncLinkImportDialog,
    /// Validation error to show inside the open `Import from Link...` dialog.
    ShowLinkImportError(String),
    /// Fetch a validated Lichess or Chess.com link off the UI thread.
    FetchLink(ChessLink),
    /// Fetch several links from one pasted text, one after the other, off the UI thread.
    FetchLinkList(LinkList),
    /// Download the picture behind a pasted link off the UI thread and recognize its board.
    FetchPicture(PictureLink),
    /// Cancel/ignore any in-flight background link import and hide progress feedback.
    CancelLinkImport,
    /// Request cancellation of any active whole-game batch analysis.
    CancelGameAnalysis,
    /// Window title / file metadata (filename, game index, dirty indicator) changed.
    SyncWindowTitle,
    /// Active position changed to `NodeId`; downstream observers (e.g. engine search in M3+) should follow.
    PositionChanged(NodeId),
    /// The entire game tree was replaced (e.g. `NewGame`, `ApplySmartPaste`, `PgnFileLoaded`, or `SelectGame`);
    /// external per-node caches must clear.
    GameReplaced,
    /// Copy plain text (e.g. FEN or PGN) to the system clipboard.
    CopyToClipboard(String),
    /// Read copied files, text (FEN/PGN/URL/local paths), or an RGBA bitmap for Smart Paste.
    ReadClipboardForSmartPaste,
    /// Open an OS file picker dialog off the UI thread to load a PGN file.
    OpenPgnDialog { initial_dir: Option<PathBuf> },
    /// Load the PGN file at this path off the UI thread, without a dialog.
    ReadPgnFile(PathBuf),
    /// Put a file that was opened or saved first under File -> Open Recent.
    RememberRecentFile(PathBuf),
    /// Empty the list under File -> Open Recent.
    ClearRecentFiles,
    /// Open an OS file picker dialog off the UI thread to pick a PNG/JPEG/WebP image.
    OpenImageDialog { initial_dir: Option<PathBuf> },
    /// Run offline board recognition on a local PNG/JPEG/WebP image file off the UI thread.
    RecognizeImageFile(PathBuf),
    /// Run offline board recognition on a clipboard RGBA bitmap off the UI thread.
    RecognizeClipboardImage(Arc<RgbaImage>),
    /// Decode a picture from a copied text and run offline board recognition off the UI thread.
    RecognizeEncodedImage(Arc<[u8]>),
    /// Say, once `opened` is loaded, that `count` other files were pasted with it.
    NoteFilesLeftOut { opened: PathBuf, count: usize },
    /// Re-run Stages 2–3 offline board recognition on an explicit manual crop rectangle.
    RecognizeImageCrop {
        source: VisionImageSource,
        image: Arc<RgbaImage>,
        rect: BoardRect,
    },
    /// Cancel/ignore any in-flight background board recognition and clear progress feedback.
    CancelImageRecognition,
    /// Open the Board Editor pre-populated with a recognized position for user review.
    OpenRecognizedPosition {
        source: VisionImageSource,
        image: Arc<RgbaImage>,
        result: Box<RecognitionResult>,
        /// The position of a picture list that the editor has to replace.
        entry: Option<PictureEntryId>,
        /// The side to move that the user chose already.
        chosen_side: Option<Color>,
    },
    /// Open the Board Editor directly in interactive **Adjust Crop** mode after `BoardNotFound`.
    OpenBoardEditorForCrop {
        source: VisionImageSource,
        image: Arc<RgbaImage>,
        error: String,
    },
    /// Open an OS Save As dialog off the UI thread and write `contents`, reporting back `token`.
    SavePgnDialog {
        initial_dir: Option<PathBuf>,
        suggested_name: String,
        /// File that must not be chosen, as it holds games that are missing in `contents`.
        partly_read_file: Option<PathBuf>,
        contents: String,
        token: SaveToken,
    },
    /// Write serialized PGN `contents` directly to `path` off the UI thread, reporting back `token`.
    WritePgnFile {
        path: PathBuf,
        contents: String,
        token: SaveToken,
    },
    /// Analysis was started or stopped; the engine search must follow [`AppState::analysis_enabled`].
    SyncAnalysis,
    /// Switch the engine to the profile with this `id` (restarting the engine process).
    SwitchEngine(String),
    /// Play the first move of the current position's analysis line of this 0-based rank; the UI
    /// shell resolves the rank against its analysis cache and applies [`Action::PlayUciLine`].
    PlayEngineLine(usize),
    /// Collect the best lines of the analysed main-line positions; the UI shell reads them from its
    /// analysis cache and applies [`Action::StartRetry`] for this side.
    RetryMistakes(Color),
    /// The retry session started, changed, or ended. While there is one, the engine only runs the
    /// searches it asks for.
    SyncRetry,
    /// Active per-position `searchmoves` Focus/Exclude filter changed; clear transient restricted
    /// analysis, re-sync engine search, board arrows, eval bar, and analysis header pill.
    SyncSearchFocus,
    /// Exclude the top ranked move of the currently displayed analysis; the UI shell resolves the
    /// top move against its analysis cache and applies [`Action::ExcludeSearchMove`].
    ExcludeTopSearchMove,
    /// "Show Threat" was toggled; drop the transient threat analysis, re-sync the engine search
    /// (null-move threat vs normal), the crimson threat arrow, and the analysis-header readout.
    SyncThreat,
    /// Step `MultiPV` by `delta` (`+1` or `-1`) on the active alpha-beta engine and persist it.
    StepMultiPv(i64),
    /// Analysis display options changed; re-render the analysis panel only.
    SyncAnalysisView,
    /// Raw UCI engine I/O capture flag changed; sync running engines and log viewer toggle.
    SyncEngineIoLog,
    /// Open or focus the non-modal Engine I/O Log debug viewer window.
    OpenEngineIoLog,
    /// Open or focus the standalone Board Editor window (`Ctrl+E`).
    OpenBoardEditor,
    /// Open or focus the Preferences window.
    OpenPreferences,
    /// Refresh the keyboard shortcut cheat-sheet overlay visibility.
    SyncShortcutHelp,
    /// Refresh the About Luft modal overlay visibility.
    SyncAbout,
    /// The close prompt opened, changed, or closed.
    SyncClosePrompt,
    /// Nothing unsaved is left, or the user discarded it: close the main window and exit.
    CloseWindow,
    /// Switch to the window layout that is not on display and persist it.
    ToggleWindowLayout,
    /// Persist a preference change to `config.toml` via `ConfigStore` and sync Preferences UI.
    PersistPreference(PreferenceUpdate),
    /// Open an OS file or folder picker off the UI thread for an engine setting.
    PickEnginePath {
        target: PathPickTarget,
        initial_dir: Option<PathBuf>,
    },
    /// Send a one-shot UCI `button` press (`setoption name <name>`) to the active running engine.
    PressEngineButton { profile_id: String, name: String },
    /// Non-fatal informational status message (e.g. `"Saved game.pgn"`).
    ShowStatus(String),
    /// Message about [`AppState::read_picture`], with buttons to check it.
    OfferPictureReview(String),
    /// Non-fatal user-facing error or warning message (e.g. invalid FEN, corrupt PGN, or illegal move).
    ShowError(String),
}

/// Single source of truth for Luft's UI-thread application state.
#[derive(Debug, Clone, PartialEq)]
pub struct AppState {
    store: PgnStore,
    current: NodeId,
    board_flipped: bool,
    /// The settings on display, also changed by the View menu, mostly for this session only. The
    /// saved ones are in `ConfigStore`; only those know the pieces and theme that really loaded.
    general: GeneralConfig,
    board: BoardConfig,
    analysis: AnalysisConfig,
    /// Side of the evaluation bar, kept while the bar is hidden.
    eval_bar_side: EvalBarSide,
    selected_square: Option<Square>,
    pending_promotion: Option<PendingPromotion>,
    analysis_enabled: bool,
    search_focus: SearchFocus,
    show_threat: bool,
    engine_io_logging: bool,
    game_picker_open: bool,
    game_analysis_open: bool,
    link_import_open: bool,
    shortcut_help_open: bool,
    about_open: bool,
    close_prompt: Option<ClosePrompt>,
    /// A PGN save has not finished yet, so exiting now would lose it.
    save_in_flight: bool,
    /// Identifies the store's current content; undo and redo restore the matching earlier value.
    edit_revision: u64,
    /// Content revision last loaded or saved; the game has unsaved edits when they differ.
    saved_revision: u64,
    /// Highest revision handed out so far. Revisions never repeat within a session.
    last_revision: u64,
    history: EditHistory,
    /// Id of the whole-game analysis run currently writing annotations, if any.
    batch_run: Option<u64>,
    /// Identity of `store` for matching background save completions (see [`Self::install_store`]).
    store_id: u64,
    retry: Option<ActiveRetry>,
    /// The position on the board as it was read from a picture, until anything changes.
    read_picture: Option<ReadPicture>,
}

impl Default for AppState {
    fn default() -> Self {
        Self::new()
    }
}

impl AppState {
    /// Create a fresh `AppState` starting at the standard initial position.
    pub fn new() -> Self {
        Self::from_tree(GameTree::new())
    }

    /// Create an `AppState` backed by an existing [`GameTree`], positioned at its root.
    pub fn from_tree(tree: GameTree) -> Self {
        let store = PgnStore::from_tree(tree);
        let current = store.active_game().root();
        Self {
            store,
            current,
            board_flipped: false,
            general: GeneralConfig::default(),
            board: BoardConfig::default(),
            analysis: AnalysisConfig::default(),
            eval_bar_side: EvalBarSide::default(),
            selected_square: None,
            pending_promotion: None,
            analysis_enabled: false,
            search_focus: SearchFocus::All,
            show_threat: false,
            engine_io_logging: false,
            game_picker_open: false,
            game_analysis_open: false,
            link_import_open: false,
            shortcut_help_open: false,
            about_open: false,
            close_prompt: None,
            save_in_flight: false,
            edit_revision: 0,
            saved_revision: 0,
            last_revision: 0,
            history: EditHistory::default(),
            batch_run: None,
            store_id: 0,
            retry: None,
            read_picture: None,
        }
    }

    /// Take over the saved settings at startup.
    pub fn apply_config(&mut self, config: &AppConfig) {
        self.general = config.general.clone();
        self.board = config.board.clone();
        self.analysis = config.analysis.clone();
        self.eval_bar_side = self.general.eval_bar.side().unwrap_or_default();
    }

    /// General settings on display (see also [`Self::eval_bar_side`]).
    pub const fn general_config(&self) -> &GeneralConfig {
        &self.general
    }

    /// Board settings on display. The pieces and the theme may still be loading or have failed to.
    pub const fn board_config(&self) -> &BoardConfig {
        &self.board
    }

    /// Arrow and analysis settings on display.
    pub const fn analysis_config(&self) -> &AnalysisConfig {
        &self.analysis
    }

    /// Borrow the underlying in-memory multi-game [`PgnStore`].
    pub const fn store(&self) -> &PgnStore {
        &self.store
    }

    /// Borrow the currently active [`GameTree`].
    pub fn tree(&self) -> &GameTree {
        self.store.active_game()
    }

    /// Number of games currently loaded in the in-memory PGN store.
    pub const fn game_count(&self) -> usize {
        self.store.len()
    }

    /// True if the multi-game picker dialog is currently open.
    pub const fn game_picker_open(&self) -> bool {
        self.game_picker_open
    }

    /// True if the Whole-Game Analysis dialog is currently open.
    pub const fn game_analysis_open(&self) -> bool {
        self.game_analysis_open
    }

    /// True if the `Import from Link...` dialog is currently open.
    pub const fn link_import_open(&self) -> bool {
        self.link_import_open
    }

    /// True if raw UCI engine I/O debug logging is currently enabled.
    pub const fn engine_io_logging(&self) -> bool {
        self.engine_io_logging
    }

    /// True if the `?` keyboard shortcut cheat-sheet overlay is currently open.
    pub const fn shortcut_help_open(&self) -> bool {
        self.shortcut_help_open
    }

    /// True if the About Luft modal overlay is currently open.
    pub const fn about_open(&self) -> bool {
        self.about_open
    }

    /// What the close prompt asks or waits for, if it is open.
    pub const fn close_prompt(&self) -> Option<ClosePrompt> {
        self.close_prompt
    }

    /// Report whether a PGN save is still running, before a close request or save completion.
    pub const fn set_save_in_flight(&mut self, in_flight: bool) {
        self.save_in_flight = in_flight;
    }

    /// Number of replaced games with unsaved edits that undo can still bring back.
    pub fn unsaved_replaced_count(&self) -> usize {
        self.history.unsaved_replaced_games().count()
    }

    /// The replaced game [`Action::ReturnToUnsavedGame`] goes back to.
    pub fn latest_unsaved_replaced(&self) -> Option<&PgnStore> {
        self.history
            .unsaved_replaced_games()
            .next()
            .map(|game| &game.store)
    }

    /// True if any modal overlay dialog is currently open in the main window.
    pub const fn modal_open(&self) -> bool {
        self.game_picker_open
            || self.game_analysis_open
            || self.link_import_open
            || self.shortcut_help_open
            || self.about_open
            || self.close_prompt.is_some()
    }

    /// True if the active game tree contains any Luft-generated auto-annotations (`[%luft ...]`).
    pub fn has_auto_annotations(&self) -> bool {
        has_auto_annotations(self.tree())
    }

    /// Apply one completed batch-analysis position to the active game tree via `tracker`.
    ///
    /// Preserves `AppState::current`'s live-node invariant if a previously auto-generated
    /// variation containing `current` was pruned during re-annotation.
    pub fn apply_batch_position(
        &mut self,
        tracker: &mut BatchAnnotationTracker,
        result: &BatchPositionResult,
    ) -> BatchAnnotationUpdate {
        let before = self.edit_snapshot();
        let fallback = self
            .tree()
            .main_line_ancestor(self.current)
            .unwrap_or_else(|_| self.tree().root());
        let update = tracker.on_position_completed(self.store.active_game_mut(), result);
        if !self.tree().contains(self.current) {
            self.current = if self.tree().contains(fallback) {
                fallback
            } else {
                self.tree().root()
            };
            self.reset_transient_search();
            self.clear_interaction_state();
        }
        if update.tree_changed {
            let run = self.batch_run.unwrap_or_default();
            self.record_edit(EditKind::GameAnalysis(run), before);
        }
        update
    }

    /// Note that a whole-game analysis starts writing annotations: they form one undo step, and
    /// undo/redo stay unavailable until [`Self::end_batch_run`].
    ///
    /// Ends a retry session, as the engine is taken and the marks are about to change.
    pub fn begin_batch_run(&mut self) {
        self.retry = None;
        self.batch_run = Some(self.next_revision());
    }

    /// Note that the whole-game analysis finished, failed, or was cancelled.
    pub const fn end_batch_run(&mut self) {
        self.batch_run = None;
    }

    /// Whether [`Action::Undo`] would currently change the game.
    pub fn can_undo(&self) -> bool {
        self.batch_run.is_none() && self.history.can_undo()
    }

    /// Whether [`Action::Redo`] would currently change the game.
    pub const fn can_redo(&self) -> bool {
        self.batch_run.is_none() && self.history.can_redo()
    }

    /// Move the displayed board cursor to `target` while following an active batch analysis.
    ///
    /// Returns `true` if the displayed node or selection changed.
    pub fn follow_batch_node(&mut self, target: NodeId) -> bool {
        if !self.tree().contains(target) {
            return false;
        }
        let cleared = self.clear_interaction_state();
        if self.current == target {
            return cleared;
        }
        self.current = target;
        self.reset_transient_search();
        true
    }

    /// Formatted window title reflecting the current file, game index, and dirty marker.
    pub fn window_title(&self) -> String {
        self.store.window_title(self.is_dirty())
    }

    /// Stable `NodeId` of the currently displayed node.
    pub const fn current_node_id(&self) -> NodeId {
        self.current
    }

    /// Currently displayed [`GameNode`].
    pub fn current_node(&self) -> &GameNode {
        // INVARIANT: `self.current` is initialised to `tree.root()` and only ever updated to
        // validated live `NodeId`s in the active `GameTree` (or the new `root` on game replacement).
        #[allow(clippy::expect_used)]
        self.tree()
            .node(self.current)
            .expect("AppState::current must always reference a live node in AppState::tree")
    }

    /// Chess position at the current node.
    pub fn current_position(&self) -> &PositionState {
        self.current_node().position()
    }

    /// Per-node annotations (comments, NAGs, user drawings) at the current node.
    pub fn current_annotations(&self) -> &NodeAnnotations {
        self.current_node().annotations()
    }

    /// True if Black is oriented at the bottom of the board.
    pub const fn board_flipped(&self) -> bool {
        self.board_flipped
    }

    /// Currently selected origin square for click-click move input, if any.
    pub const fn selected_square(&self) -> Option<Square> {
        self.selected_square
    }

    /// Active promotion picker request, if any.
    pub const fn pending_promotion(&self) -> Option<PendingPromotion> {
        self.pending_promotion
    }

    /// The move played next from the current node (its main continuation), if the
    /// played-move arrow is enabled.
    pub fn next_move_for_arrows(&self) -> Option<Move> {
        if !self.analysis.show_next_move_arrow {
            return None;
        }
        let child = self.tree().main_child(self.current).ok().flatten()?;
        self.tree()
            .node(child)
            .and_then(GameNode::incoming)
            .map(|record| record.mv)
    }

    /// Which side of the board the evaluation bar sits on, also while it is hidden.
    pub const fn eval_bar_side(&self) -> EvalBarSide {
        self.eval_bar_side
    }

    /// Whether the evaluation bar is enabled.
    pub fn show_eval_bar(&self) -> bool {
        self.general.eval_bar != EvalBarPlacement::Hidden
    }

    /// Concrete display colour for engine scores in the currently displayed position.
    pub fn display_score_color(&self) -> Color {
        self.general
            .score_pov
            .display_color(self.current_position().turn())
    }

    /// Whether continuous engine analysis of the displayed position is on (`Space`).
    pub const fn analysis_enabled(&self) -> bool {
        self.analysis_enabled
    }

    /// Transient per-position `searchmoves` Focus/Exclude filter for the displayed position.
    pub const fn search_focus(&self) -> &SearchFocus {
        &self.search_focus
    }

    /// Whether the transient null-move "Show Threat" search is shown for the displayed position.
    pub const fn show_threat(&self) -> bool {
        self.show_threat
    }

    /// Drops every per-position transient search control (`searchmoves` filter and "Show
    /// Threat") after the displayed position changed; returns `true` if anything was active.
    fn reset_transient_search(&mut self) -> bool {
        let focus_cleared = self.search_focus.clear();
        let threat_cleared = std::mem::take(&mut self.show_threat);
        focus_cleared || threat_cleared
    }

    /// True when the current position has legal moves and the active filter excludes all of them.
    pub fn search_focus_all_excluded(&self) -> bool {
        self.search_focus
            .all_legal_moves_excluded(self.current_position())
    }

    /// True if the current game has unsaved edits since creation/load.
    pub const fn is_dirty(&self) -> bool {
        self.edit_revision != self.saved_revision
    }

    /// The running retry session, if any.
    pub fn retry(&self) -> Option<&RetrySession> {
        self.retry.as_ref().map(|retry| &retry.session)
    }

    /// Whether moves can be entered on the board; not while an answer to a retried mistake is
    /// being checked, or once the mistake is solved.
    pub fn board_accepts_moves(&self) -> bool {
        self.retry().is_none_or(RetrySession::accepts_answer)
    }

    /// Legal destination squares for the currently selected square (for UI legal-move dots).
    pub fn legal_targets_for_selection(&self) -> Vec<Square> {
        match self.selected_square {
            Some(from) => self.current_position().legal_targets_from(from),
            None => Vec::new(),
        }
    }

    /// Origin and destination squares of the last played move for board highlights, if not at root.
    pub fn last_move_squares(&self) -> Option<(Square, Square)> {
        let mode = self.tree().castling_mode();
        self.current_node()
            .incoming()
            .map(|rec| (rec.from_square(), rec.highlight_to_square(mode)))
    }

    /// Apply a single [`Action`] to `self` and return the resulting ordered [`Effect`]s.
    pub fn apply(&mut self, action: Action) -> Vec<Effect> {
        let action = match self.retry() {
            Some(session) => match session.redirect(action) {
                Some(action) => action,
                None => return Vec::new(),
            },
            None => action,
        };
        let mut effects = self.apply_action(action);
        if self.end_outdated_retry() {
            effects.push(Effect::SyncRetry);
        }
        effects
    }

    fn apply_action(&mut self, action: Action) -> Vec<Effect> {
        if !matches!(action, Action::SetComment(_)) {
            self.history.end_comment_group();
        }
        match action {
            Action::NewGame => self.replace_game(GameTree::new()),
            Action::OpenPgn => vec![Effect::OpenPgnDialog {
                initial_dir: self.current_file_dir(),
            }],
            Action::OpenPgnFile(path) => vec![Effect::ReadPgnFile(path)],
            Action::ClearRecentFiles => vec![Effect::ClearRecentFiles],
            Action::SavePgn => match self.store.save_target() {
                Some(path) => vec![Effect::WritePgnFile {
                    path: path.to_path_buf(),
                    contents: self.store.serialize_all(),
                    token: self.save_token(),
                }],
                None => vec![self.save_dialog()],
            },
            Action::SavePgnAs => vec![self.save_dialog()],
            Action::PgnFileLoaded {
                path,
                games,
                skipped,
            } => self.load_pgn_games(path, games, skipped),
            Action::PgnFileSaved { path, token } => self.handle_pgn_saved(path, token),
            Action::FileIoFailed(msg) => {
                let mut effects = self.abort_pending_close();
                effects.push(Effect::ShowError(msg));
                effects
            }
            Action::FileDialogCancelled => self.abort_pending_close(),
            Action::RequestClose => {
                if self.close_prompt.is_some() {
                    Vec::new()
                } else {
                    self.clear_interaction_state();
                    self.advance_close()
                }
            }
            Action::SaveAndClose => {
                if self.close_prompt != Some(ClosePrompt::UnsavedGame) {
                    return Vec::new();
                }
                self.close_prompt = Some(ClosePrompt::Saving);
                let mut effects = self.apply(Action::SavePgn);
                effects.push(Effect::SyncClosePrompt);
                effects
            }
            Action::DiscardAndClose => match self.close_prompt {
                // A running analysis annotated the game after the prompt opened: ask about it too.
                Some(ClosePrompt::UnsavedReplacedGames) if self.is_dirty() => self.advance_close(),
                Some(ClosePrompt::UnsavedGame | ClosePrompt::UnsavedReplacedGames) => {
                    self.close_prompt = None;
                    vec![Effect::SyncClosePrompt, Effect::CloseWindow]
                }
                Some(ClosePrompt::Saving) | None => Vec::new(),
            },
            Action::ReturnToUnsavedGame => self.return_to_unsaved_game(),
            Action::CancelClose => {
                if self.close_prompt.take().is_some() {
                    vec![Effect::SyncClosePrompt]
                } else {
                    Vec::new()
                }
            }
            Action::OpenGamePicker => {
                if self.store.is_multi_game() && !self.game_picker_open {
                    let mut effects = Vec::new();
                    if self.game_analysis_open {
                        self.game_analysis_open = false;
                        effects.push(Effect::SyncGameAnalysisDialog);
                    }
                    if self.link_import_open {
                        self.link_import_open = false;
                        effects.push(Effect::SyncLinkImportDialog);
                    }
                    self.game_picker_open = true;
                    effects.push(Effect::SyncGamePicker);
                    effects
                } else {
                    Vec::new()
                }
            }
            Action::CloseGamePicker => {
                if self.game_picker_open {
                    self.game_picker_open = false;
                    vec![Effect::SyncGamePicker]
                } else {
                    Vec::new()
                }
            }
            Action::SelectGame(index) => self.select_game(index),
            Action::PrevGame => self.step_to_game(StepDirection::Previous),
            Action::NextGame => self.step_to_game(StepDirection::Next),
            Action::LoadSetupPosition {
                position,
                analyze,
                flipped,
                replaces,
            } => match replaces.filter(|entry| self.has_picture_entry(*entry)) {
                Some(entry) => self.load_checked_position(entry.index, position, analyze, flipped),
                None => self.load_setup_position(position, analyze, flipped),
            },
            Action::CopyFen => vec![Effect::CopyToClipboard(self.current_position().to_fen())],
            Action::CopyPgn => vec![Effect::CopyToClipboard(self.tree().to_pgn())],
            Action::SmartPaste => vec![Effect::ReadClipboardForSmartPaste],
            Action::ApplySmartPaste(text) => self.apply_smart_paste(&text),
            Action::OpenPastedFiles(files) => open_pasted_files(&files),
            Action::ImportImage => vec![Effect::OpenImageDialog {
                initial_dir: self.current_file_dir(),
            }],
            Action::RecognizeImageFile(path) => vec![Effect::RecognizeImageFile(path)],
            Action::RecognizeClipboardImage(image) => vec![Effect::RecognizeClipboardImage(image)],
            Action::RecognizeImageCrop {
                source,
                image,
                rect,
            } => vec![Effect::RecognizeImageCrop {
                source,
                image,
                rect,
            }],
            Action::CancelImageRecognition => vec![Effect::CancelImageRecognition],
            Action::ImageRecognitionCompleted {
                source,
                image,
                result,
                allow_fast_paste,
            } => {
                if allow_fast_paste
                    && self.general.fast_image_paste
                    && result.is_high_confidence()
                    && let Ok(position) = result.draft.validate()
                {
                    let flipped = result.orientation.orientation == BoardOrientation::BlackBottom;
                    self.board_flipped = flipped;
                    let mut effects = self.replace_game(GameTree::from_position_state(position));
                    effects.push(Effect::SyncGamePicker);
                    effects.push(Effect::SyncWindowTitle);
                    effects.push(self.offer_picture_review(ReadPicture {
                        source,
                        image,
                        result,
                        chosen_side: None,
                    }));
                    effects
                } else {
                    let status = format_recognition_summary(&source, &result);
                    vec![
                        Effect::OpenRecognizedPosition {
                            source,
                            image,
                            result,
                            entry: None,
                            chosen_side: None,
                        },
                        Effect::ShowStatus(status),
                    ]
                }
            }
            Action::ReviewReadPicture => match &self.read_picture {
                Some(read) => vec![Effect::OpenRecognizedPosition {
                    source: read.source.clone(),
                    image: Arc::clone(&read.image),
                    result: read.result.clone(),
                    entry: None,
                    chosen_side: read.chosen_side,
                }],
                None => Vec::new(),
            },
            Action::SwitchAssumedSide => self.switch_assumed_side(),
            Action::PictureBoardsRecognized {
                source,
                image,
                results,
            } => self.load_picture_boards(source, image, results),
            Action::ImageBoardNotFound {
                source,
                image,
                error,
            } => {
                let status = format!(
                    "No chessboard auto-detected in {} — drag a crop box in Board Editor",
                    source.display_label()
                );
                vec![
                    Effect::OpenBoardEditorForCrop {
                        source,
                        image,
                        error,
                    },
                    Effect::ShowStatus(status),
                ]
            }
            Action::ImageRecognitionFailed(msg) => vec![Effect::ShowError(msg)],
            Action::OpenLinkImport => {
                let mut effects = Vec::new();
                if self.game_picker_open {
                    self.game_picker_open = false;
                    effects.push(Effect::SyncGamePicker);
                }
                if self.game_analysis_open {
                    self.game_analysis_open = false;
                    effects.push(Effect::SyncGameAnalysisDialog);
                }
                if !self.link_import_open {
                    self.link_import_open = true;
                    effects.push(Effect::SyncLinkImportDialog);
                }
                effects
            }
            Action::CloseLinkImport => {
                if self.link_import_open {
                    self.link_import_open = false;
                    vec![Effect::SyncLinkImportDialog]
                } else {
                    Vec::new()
                }
            }
            Action::ImportLink(raw) => self.import_link(&raw),
            Action::CancelLinkImport => vec![Effect::CancelLinkImport],
            Action::LinkImported(fetched) => self.load_imported_link(fetched),
            Action::LinkListImported(list) => self.load_link_list(list),
            Action::LinkImportFailed(msg) => vec![Effect::ShowError(msg)],

            Action::ClickSquare(square) => self.click_square(square),
            Action::PlayMove {
                from,
                to,
                promotion,
            } => self.play_ui_move(from, to, promotion),
            Action::ChoosePromotion(role) => self.choose_promotion(role),
            Action::PlayUciMove(uci) => self.play_uci_move(&uci),
            Action::PlayUciLine(moves) => self.play_uci_line(&moves),
            Action::PlaySanMove(san) => self.play_san_move(&san),
            Action::CancelInteraction => self.cancel_interaction(),
            Action::Deselect => {
                if self.clear_interaction_state() {
                    vec![Effect::SyncBoard]
                } else {
                    Vec::new()
                }
            }

            Action::PrevMove => {
                let target = self
                    .tree()
                    .parent(self.current)
                    .ok()
                    .flatten()
                    .unwrap_or(self.current);
                self.navigate_to(target)
            }
            Action::NextMove => {
                let target = self
                    .tree()
                    .main_child(self.current)
                    .ok()
                    .flatten()
                    .unwrap_or(self.current);
                self.navigate_to(target)
            }
            Action::FirstMove => self.navigate_to(self.tree().root()),
            Action::LastMove => {
                let target = self
                    .tree()
                    .end_of_line(self.current)
                    .unwrap_or(self.current);
                self.navigate_to(target)
            }
            Action::PrevVariation => {
                let target = self
                    .tree()
                    .prev_variation(self.current)
                    .ok()
                    .flatten()
                    .unwrap_or(self.current);
                self.navigate_to(target)
            }
            Action::NextVariation => {
                let target = self
                    .tree()
                    .next_variation(self.current)
                    .ok()
                    .flatten()
                    .unwrap_or(self.current);
                self.navigate_to(target)
            }
            Action::VariationBranchPoint => {
                let target = self
                    .tree()
                    .variation_branch_point(self.current)
                    .ok()
                    .flatten()
                    .unwrap_or(self.current);
                self.navigate_to(target)
            }
            Action::ReturnToMainLine => {
                let target = self
                    .tree()
                    .main_line_ancestor(self.current)
                    .unwrap_or(self.current);
                self.navigate_to(target)
            }
            Action::PrevMistake => self.step_to_mistake(StepDirection::Previous),
            Action::NextMistake => self.step_to_mistake(StepDirection::Next),
            Action::SelectNode(id) => {
                if self.tree().contains(id) {
                    self.navigate_to(id)
                } else {
                    vec![Effect::ShowError(CoreError::InvalidNodeId(id).to_string())]
                }
            }

            Action::RetryMistakes(side) => vec![Effect::RetryMistakes(side)],
            Action::RetryBottomSide => vec![Effect::RetryMistakes(if self.board_flipped {
                Color::Black
            } else {
                Color::White
            })],
            Action::StartRetry {
                side,
                analysed,
                has_engine,
            } => self.start_retry(side, &analysed, has_engine),
            Action::AnswerRetry(uci) => {
                self.change_retry(|session, tree| session.answer(tree, &uci))
            }
            Action::ShowRetrySolution => {
                self.change_retry(|session, _| Ok(session.show_solution()))
            }
            Action::NextRetry => self.change_retry(|session, _| Ok(session.advance())),
            Action::StopRetry => self.stop_retry(),

            Action::Undo => self.step_history(HistoryStep::Undo),
            Action::Redo => self.step_history(HistoryStep::Redo),
            Action::PromoteVariation => {
                let before = self.edit_snapshot();
                match self.store.active_game_mut().promote_variation(self.current) {
                    Ok(true) => {
                        self.record_edit(EditKind::PromoteVariation, before);
                        vec![Effect::SyncMoveList]
                    }
                    Ok(false) => Vec::new(),
                    Err(err) => vec![Effect::ShowError(err.to_string())],
                }
            }
            Action::PromoteToMainLine => {
                let before = self.edit_snapshot();
                match self
                    .store
                    .active_game_mut()
                    .promote_to_main_line(self.current)
                {
                    Ok(true) => {
                        self.record_edit(EditKind::PromoteVariation, before);
                        vec![Effect::SyncMoveList]
                    }
                    Ok(false) => Vec::new(),
                    Err(err) => vec![Effect::ShowError(err.to_string())],
                }
            }
            Action::DeleteFromHere => self.delete_from_here(),

            Action::ToggleDrawing(drawing) => {
                let before = self.edit_snapshot();
                if let Ok(annotations) = self.store.active_game_mut().annotations_mut(self.current)
                {
                    annotations.toggle_drawing(drawing);
                    self.record_edit(EditKind::Drawings, before);
                    vec![Effect::SyncBoard]
                } else {
                    Vec::new()
                }
            }
            Action::ClearDrawings => {
                let before = self.edit_snapshot();
                if let Ok(annotations) = self.store.active_game_mut().annotations_mut(self.current)
                    && !annotations.drawings.is_empty()
                {
                    annotations.clear_drawings();
                    self.record_edit(EditKind::Drawings, before);
                    vec![Effect::SyncBoard]
                } else {
                    Vec::new()
                }
            }
            Action::SetMoveNag(nag) => {
                if self.current == self.tree().root() {
                    return Vec::new();
                }
                let before = self.edit_snapshot();
                if let Ok(annotations) = self.store.active_game_mut().annotations_mut(self.current)
                {
                    let previous = annotations.nags.clone();
                    annotations.set_move_nag(nag, true);
                    if annotations.nags != previous {
                        self.record_edit(EditKind::MoveNag, before);
                        return vec![Effect::SyncMoveList];
                    }
                }
                Vec::new()
            }
            Action::SetComment(comment) => {
                let before = self.edit_snapshot();
                if let Ok(annotations) = self.store.active_game_mut().annotations_mut(self.current)
                    && annotations.comment != comment
                {
                    annotations.set_comment(comment);
                    self.record_edit(EditKind::Comment(self.current), before);
                    return vec![Effect::SyncMoveList];
                }
                Vec::new()
            }

            Action::FlipBoard => {
                self.board_flipped = !self.board_flipped;
                vec![Effect::SyncBoard]
            }
            Action::ToggleWindowLayout => vec![Effect::ToggleWindowLayout],
            Action::ToggleArrows => {
                self.analysis.show_arrows = !self.analysis.show_arrows;
                vec![Effect::SyncBoard]
            }
            Action::SetArrowStyle(style) => {
                // Always re-sync: the menu radio items must reflect the choice even if unchanged.
                self.analysis.arrow_style = style;
                vec![Effect::SyncBoard]
            }
            Action::SetArrowLabel(label) => {
                // Always re-sync: the menu radio items must reflect the choice even if unchanged.
                self.analysis.arrow_label = label;
                vec![Effect::SyncBoard]
            }
            Action::ToggleNextMoveArrow => {
                self.analysis.show_next_move_arrow = !self.analysis.show_next_move_arrow;
                vec![Effect::SyncBoard]
            }
            Action::ToggleEvalBar => {
                self.general.eval_bar = if self.show_eval_bar() {
                    EvalBarPlacement::Hidden
                } else {
                    self.eval_bar_side.into()
                };
                vec![Effect::SyncBoard]
            }
            Action::SetEvalBarSide(side) => {
                // Always re-sync, like `SetArrowLabel`, so the menu radio items stay correct.
                self.eval_bar_side = side;
                if self.show_eval_bar() {
                    self.general.eval_bar = side.into();
                }
                vec![Effect::SyncBoard]
            }
            Action::TogglePlayers => {
                self.apply_preference(PreferenceUpdate::ShowPlayers(!self.general.show_players))
            }
            Action::ToggleOpeningName => {
                self.general.show_opening_name = !self.general.show_opening_name;
                vec![Effect::SyncMoveList]
            }
            Action::SetOpeningNamePosition(position) => {
                // Always re-sync so the menu radio items stay correct.
                self.general.opening_name_position = position;
                vec![Effect::SyncMoveList]
            }
            Action::ToggleAnalysis => self.apply(Action::SetAnalysis(!self.analysis_enabled)),
            Action::SetAnalysis(enabled) => {
                // Explicitly starting or stopping analysis always ends a running threat search.
                let threat_cleared = std::mem::take(&mut self.show_threat);
                let mut effects = Vec::new();
                if self.analysis_enabled != enabled {
                    self.analysis_enabled = enabled;
                    effects.push(Effect::SyncAnalysis);
                }
                if threat_cleared {
                    effects.push(Effect::SyncThreat);
                }
                effects
            }
            Action::SelectEngine(id) => vec![Effect::SwitchEngine(id)],
            Action::PlayEngineLine(rank) => vec![Effect::PlayEngineLine(rank)],
            Action::FocusSearchMove(uci) => {
                let pos = self.current_position().clone();
                if self.search_focus.focus_only(&pos, &uci) == Some(true) {
                    vec![Effect::SyncSearchFocus]
                } else {
                    Vec::new()
                }
            }
            Action::ExcludeSearchMove(uci) => {
                let pos = self.current_position().clone();
                if self.search_focus.exclude_move(&pos, &uci) == Some(true) {
                    vec![Effect::SyncSearchFocus]
                } else {
                    Vec::new()
                }
            }
            Action::ExcludeTopSearchMove => vec![Effect::ExcludeTopSearchMove],
            Action::ToggleThreat => {
                if std::mem::take(&mut self.show_threat) {
                    return vec![Effect::SyncThreat];
                }
                if let Some(reason) = threat_unavailable_reason(self.current_position()) {
                    return vec![Effect::ShowStatus(reason.to_owned())];
                }
                self.show_threat = true;
                vec![Effect::SyncThreat]
            }
            Action::ClearThreat => {
                if std::mem::take(&mut self.show_threat) {
                    vec![Effect::SyncThreat]
                } else {
                    Vec::new()
                }
            }
            Action::ClearSearchFocus => {
                if self.search_focus.clear() {
                    vec![Effect::SyncSearchFocus]
                } else {
                    Vec::new()
                }
            }
            Action::IncreaseMultiPv => vec![Effect::StepMultiPv(1)],
            Action::DecreaseMultiPv => vec![Effect::StepMultiPv(-1)],
            Action::ToggleEngineStats => {
                self.analysis.show_lc0_stats = !self.analysis.show_lc0_stats;
                vec![Effect::SyncAnalysisView]
            }
            Action::OpenGameAnalysis => {
                let mut effects = Vec::new();
                if self.game_picker_open {
                    self.game_picker_open = false;
                    effects.push(Effect::SyncGamePicker);
                }
                if self.link_import_open {
                    self.link_import_open = false;
                    effects.push(Effect::SyncLinkImportDialog);
                }
                if !self.game_analysis_open {
                    self.game_analysis_open = true;
                    effects.push(Effect::SyncGameAnalysisDialog);
                }
                effects
            }
            Action::CloseGameAnalysis => {
                if self.game_analysis_open {
                    self.game_analysis_open = false;
                    vec![Effect::SyncGameAnalysisDialog]
                } else {
                    Vec::new()
                }
            }
            Action::CancelGameAnalysis => vec![Effect::CancelGameAnalysis],
            Action::RemoveAutoAnnotations => self.remove_auto_annotations(),
            Action::ToggleEngineIoLog => {
                self.engine_io_logging = !self.engine_io_logging;
                vec![Effect::SyncEngineIoLog]
            }
            Action::SetEngineIoLog(enabled) => {
                if self.engine_io_logging == enabled {
                    Vec::new()
                } else {
                    self.engine_io_logging = enabled;
                    vec![Effect::SyncEngineIoLog]
                }
            }
            Action::OpenEngineIoLog => vec![Effect::OpenEngineIoLog],
            Action::OpenBoardEditor => vec![Effect::OpenBoardEditor],
            Action::OpenPreferences => vec![Effect::OpenPreferences],
            Action::ToggleShortcutHelp => self.toggle_shortcut_help(),
            Action::OpenAbout => self.open_about(),
            Action::CloseAbout => {
                if self.about_open {
                    self.about_open = false;
                    vec![Effect::SyncAbout]
                } else {
                    Vec::new()
                }
            }
            Action::UpdatePreference(update) => self.apply_preference(update),
            Action::PickEnginePath {
                target,
                initial_dir,
            } => vec![Effect::PickEnginePath {
                target,
                initial_dir,
            }],
            Action::PressEngineButton { profile_id, name } => {
                vec![Effect::PressEngineButton { profile_id, name }]
            }
        }
    }

    fn apply_preference(&mut self, update: PreferenceUpdate) -> Vec<Effect> {
        update.apply_to(&mut self.general, &mut self.board, &mut self.analysis);
        if let PreferenceUpdate::EvalBar(placement) = &update
            && let Some(side) = placement.side()
        {
            self.eval_bar_side = side;
        }
        let redraw: &[Effect] = match &update {
            PreferenceUpdate::ScorePov(_) => &[Effect::SyncBoard, Effect::SyncAnalysisView],
            PreferenceUpdate::OpeningName { .. } => &[Effect::SyncMoveList],
            PreferenceUpdate::ShowLc0Stats(_) | PreferenceUpdate::MctsLines(_) => {
                &[Effect::SyncAnalysisView]
            }
            PreferenceUpdate::DefaultNodeLimit(_) => &[Effect::SyncAnalysis],
            // Nothing to redraw, or `UiController` does it after saving.
            PreferenceUpdate::WindowLayout(_)
            | PreferenceUpdate::ScrollWheelNavigation(_)
            | PreferenceUpdate::FastImagePaste(_)
            | PreferenceUpdate::ConfirmUnsaved(_)
            | PreferenceUpdate::AddEngineProfile
            | PreferenceUpdate::AddFoundEngine(_)
            | PreferenceUpdate::RemoveEngineProfile(_)
            | PreferenceUpdate::UpdateEngineProfile(_)
            | PreferenceUpdate::SetEngineUciOption { .. }
            | PreferenceUpdate::ResetEngineUciOptions(_)
            | PreferenceUpdate::SetShortcut { .. }
            | PreferenceUpdate::ResetShortcut(_)
            | PreferenceUpdate::ResetAllShortcuts => &[],
            // The look of the board: pieces, squares, arrows, evaluation bar, players.
            _ => &[Effect::SyncBoard],
        };
        let mut effects = vec![Effect::PersistPreference(update)];
        effects.extend_from_slice(redraw);
        effects
    }

    fn save_dialog(&self) -> Effect {
        Effect::SavePgnDialog {
            initial_dir: self.current_file_dir(),
            suggested_name: self.store.suggested_filename(),
            partly_read_file: self.store.partly_read_file().map(Path::to_path_buf),
            contents: self.store.serialize_all(),
            token: self.save_token(),
        }
    }

    fn current_file_dir(&self) -> Option<PathBuf> {
        self.store
            .file_path()
            .and_then(Path::parent)
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf)
    }

    const fn next_revision(&mut self) -> u64 {
        self.last_revision = self.last_revision.wrapping_add(1);
        self.last_revision
    }

    /// Capture the active game before an edit, to be passed to [`Self::record_edit`].
    fn edit_snapshot(&self) -> EditSnapshot {
        EditSnapshot {
            game_index: self.store.active_index(),
            tree: self.tree().clone(),
            node: self.current,
            picture_entry: self.store.picture_entry(self.store.active_index()),
            revision: self.edit_revision,
        }
    }

    /// Mark the active game as edited and make the change from `before` undoable.
    ///
    /// Call this after `current` points at the node displayed after the edit.
    fn record_edit(&mut self, kind: EditKind, before: EditSnapshot) {
        self.edit_revision = self.next_revision();
        self.history.record(kind, before, self.current);
        self.read_picture = None;
    }

    fn step_history(&mut self, step: HistoryStep) -> Vec<Effect> {
        if self.batch_run.is_some() {
            return vec![Effect::ShowStatus(
                "Stop the whole-game analysis before using undo or redo.".to_owned(),
            )];
        }
        let popped = match step {
            HistoryStep::Undo => self.history.pop_undo(),
            HistoryStep::Redo => self.history.pop_redo(),
        };
        let (kind, target, origin_node) = match popped {
            Some(HistoryEntry::Edit {
                kind,
                target,
                origin_node,
            }) => (kind, target, origin_node),
            Some(HistoryEntry::Replacement(game)) => return self.swap_replaced_game(*game, step),
            None => {
                return vec![Effect::ShowStatus(
                    match step {
                        HistoryStep::Undo => "Nothing to undo.",
                        HistoryStep::Redo => "Nothing to redo.",
                    }
                    .to_owned(),
                )];
            }
        };

        self.read_picture = None;

        // Another position in place of a game is as good as another game.
        let game_changed = target.game_index != self.store.active_index()
            || matches!(kind, EditKind::CheckPosition | EditKind::SideToMove);
        if game_changed {
            self.store.select_game(target.game_index);
        }
        let picture_entry = self.store.picture_entry(target.game_index);
        if let Some(entry) = target.picture_entry {
            self.store.set_picture_entry(target.game_index, entry);
            if game_changed {
                self.board_flipped = entry.flipped;
            }
        }
        let replaced = self.store.active_game_mut().restore(target.tree);
        let reverse = HistoryEntry::Edit {
            kind,
            target: EditSnapshot {
                game_index: target.game_index,
                tree: replaced,
                node: origin_node,
                picture_entry,
                revision: self.edit_revision,
            },
            origin_node: target.node,
        };
        match step {
            HistoryStep::Undo => self.history.push_redo(reverse),
            HistoryStep::Redo => self.history.push_undo(reverse),
        }
        self.edit_revision = target.revision;

        // A whole-game analysis has no single place in the game, so stay where the user is.
        let stay = !game_changed
            && matches!(kind, EditKind::GameAnalysis(_))
            && self.tree().contains(self.current);
        let node = if stay { self.current } else { target.node };
        let position_changed = game_changed || node != self.current;
        self.current = node;
        self.clear_interaction_state();

        let mut effects = Vec::new();
        if game_changed {
            self.game_picker_open = false;
            effects.push(Effect::GameReplaced);
        }
        if position_changed {
            self.reset_transient_search();
            effects.push(Effect::PositionChanged(node));
        }
        effects.extend([
            Effect::SyncBoard,
            Effect::SyncMoveList,
            Effect::SyncWindowTitle,
        ]);
        let verb = match step {
            HistoryStep::Undo => "Undid",
            HistoryStep::Redo => "Redid",
        };
        let label = kind.label();
        if game_changed {
            effects.push(Effect::ShowStatus(format!(
                "{verb} {label} in game {}",
                target.game_index + 1
            )));
        } else if matches!(
            kind,
            EditKind::GameAnalysis(_) | EditKind::RemoveAutoAnnotations
        ) {
            effects.push(Effect::ShowStatus(format!("{verb} {label}")));
        }
        effects
    }

    /// Load `game` again after undoing or redoing the replacement that had put it aside.
    fn swap_replaced_game(&mut self, game: LoadedGame, step: HistoryStep) -> Vec<Effect> {
        let reverse = HistoryEntry::Replacement(Box::new(self.swap_loaded(game)));
        match step {
            HistoryStep::Undo => self.history.push_redo(reverse),
            HistoryStep::Redo => self.history.push_undo(reverse),
        }
        self.reset_transient_search();
        self.clear_interaction_state();
        self.game_picker_open = false;
        self.game_analysis_open = false;
        self.link_import_open = false;
        let name = self.store.file_name().unwrap_or("untitled game");
        vec![
            Effect::GameReplaced,
            Effect::PositionChanged(self.current),
            Effect::SyncBoard,
            Effect::SyncMoveList,
            Effect::SyncGamePicker,
            Effect::SyncWindowTitle,
            Effect::ShowStatus(format!("Back to {name}")),
        ]
    }

    /// Exchange the loaded store and its bookkeeping with `game`, returning the previous one.
    fn swap_loaded(&mut self, game: LoadedGame) -> LoadedGame {
        self.read_picture = None;
        LoadedGame {
            store: std::mem::replace(&mut self.store, game.store),
            node: std::mem::replace(&mut self.current, game.node),
            store_id: std::mem::replace(&mut self.store_id, game.store_id),
            edit_revision: std::mem::replace(&mut self.edit_revision, game.edit_revision),
            saved_revision: std::mem::replace(&mut self.saved_revision, game.saved_revision),
        }
    }

    /// Replace the loaded store with a clean one under a new identity, displaying the root of its
    /// active game. The replaced store stays available through undo.
    ///
    /// Revisions never repeat, so the new one doubles as the unique store identity.
    fn install_store(&mut self, store: PgnStore) {
        let node = store.active_game().root();
        let id = self.next_revision();
        let previous = self.swap_loaded(LoadedGame {
            store,
            node,
            store_id: id,
            edit_revision: id,
            saved_revision: id,
        });
        self.history.record_replacement(previous);
        self.batch_run = None;
        // The prompt described the replaced game. `Effect::GameReplaced` refreshes it.
        self.close_prompt = None;
    }

    /// Ask about whatever is still unsaved, or close the window if nothing is.
    ///
    /// Without `confirm_unsaved` nothing is asked; the window only waits for a running save.
    fn advance_close(&mut self) -> Vec<Effect> {
        self.close_prompt = if !self.general.confirm_unsaved {
            self.save_in_flight.then_some(ClosePrompt::Saving)
        } else if self.is_dirty() {
            Some(ClosePrompt::UnsavedGame)
        } else if self.unsaved_replaced_count() > 0 {
            Some(ClosePrompt::UnsavedReplacedGames)
        } else {
            None
        };
        let mut effects = vec![Effect::SyncClosePrompt];
        if self.close_prompt.is_none() {
            effects.push(Effect::CloseWindow);
        }
        effects
    }

    /// Stay open because the save the window was waiting for did not happen.
    fn abort_pending_close(&mut self) -> Vec<Effect> {
        if self.close_prompt == Some(ClosePrompt::Saving) {
            self.close_prompt = None;
            vec![Effect::SyncClosePrompt]
        } else {
            Vec::new()
        }
    }

    fn return_to_unsaved_game(&mut self) -> Vec<Effect> {
        if self.close_prompt != Some(ClosePrompt::UnsavedReplacedGames) {
            return Vec::new();
        }
        self.close_prompt = None;
        let target = self
            .history
            .unsaved_replaced_games()
            .next()
            .map(|game| game.store_id);
        // Leaving the displayed game ends its analysis run, which would otherwise block undo.
        self.batch_run = None;
        let mut effects = Vec::new();
        while target.is_some_and(|id| id != self.store_id) && self.history.can_undo() {
            // Only the last step matters to the UI: it replaces the whole game.
            effects = self.step_history(HistoryStep::Undo);
        }
        effects.push(Effect::SyncClosePrompt);
        effects
    }

    const fn save_token(&self) -> SaveToken {
        SaveToken {
            store_id: self.store_id,
            revision: self.edit_revision,
        }
    }

    fn clear_interaction_state(&mut self) -> bool {
        let had_interaction = self.selected_square.is_some() || self.pending_promotion.is_some();
        self.selected_square = None;
        self.pending_promotion = None;
        had_interaction
    }

    fn toggle_shortcut_help(&mut self) -> Vec<Effect> {
        if self.shortcut_help_open {
            self.shortcut_help_open = false;
            return vec![Effect::SyncShortcutHelp];
        }
        if self.modal_open() {
            return Vec::new();
        }
        self.clear_interaction_state();
        self.shortcut_help_open = true;
        vec![Effect::SyncShortcutHelp]
    }

    fn open_about(&mut self) -> Vec<Effect> {
        if self.about_open {
            return Vec::new();
        }
        if self.modal_open() {
            return Vec::new();
        }
        self.clear_interaction_state();
        self.about_open = true;
        vec![Effect::SyncAbout]
    }

    fn cancel_interaction(&mut self) -> Vec<Effect> {
        if self.close_prompt.take().is_some() {
            return vec![Effect::SyncClosePrompt];
        }
        if self.about_open {
            self.about_open = false;
            return vec![Effect::SyncAbout];
        }
        if self.shortcut_help_open {
            self.shortcut_help_open = false;
            return vec![Effect::SyncShortcutHelp];
        }
        if self.link_import_open {
            self.link_import_open = false;
            return vec![Effect::SyncLinkImportDialog];
        }
        if self.game_analysis_open {
            self.game_analysis_open = false;
            return vec![Effect::SyncGameAnalysisDialog];
        }
        if self.game_picker_open {
            self.game_picker_open = false;
            return vec![Effect::SyncGamePicker];
        }
        if self.retry.is_some() && self.pending_promotion.is_none() {
            return self.stop_retry();
        }
        if self.clear_interaction_state() {
            vec![Effect::SyncBoard]
        } else if std::mem::take(&mut self.show_threat) {
            vec![Effect::SyncThreat]
        } else if self.search_focus.clear() {
            vec![Effect::SyncSearchFocus]
        } else {
            Vec::new()
        }
    }

    fn remove_auto_annotations(&mut self) -> Vec<Effect> {
        if !has_auto_annotations(self.tree()) {
            return vec![Effect::ShowStatus(
                "No auto-annotations to remove.".to_owned(),
            )];
        }
        let before = self.edit_snapshot();
        let fallback = self
            .tree()
            .main_line_ancestor(self.current)
            .unwrap_or_else(|_| self.tree().root());
        let summary = strip_auto_annotations(self.store.active_game_mut());
        let mut effects = Vec::new();
        if !self.tree().contains(self.current) {
            self.current = if self.tree().contains(fallback) {
                fallback
            } else {
                self.tree().root()
            };
            self.reset_transient_search();
            self.clear_interaction_state();
            effects.push(Effect::PositionChanged(self.current));
            effects.push(Effect::SyncBoard);
        }
        if !summary.is_empty() {
            self.record_edit(EditKind::RemoveAutoAnnotations, before);
        }
        effects.push(Effect::SyncMoveList);
        effects.push(Effect::SyncWindowTitle);
        effects.push(Effect::ShowStatus(format_strip_summary(&summary)));
        effects
    }

    fn replace_game(&mut self, tree: GameTree) -> Vec<Effect> {
        self.install_store(PgnStore::from_tree(tree));
        self.reset_transient_search();
        self.selected_square = None;
        self.pending_promotion = None;
        self.game_picker_open = false;
        self.game_analysis_open = false;
        self.link_import_open = false;
        vec![
            Effect::GameReplaced,
            Effect::PositionChanged(self.current),
            Effect::SyncBoard,
            Effect::SyncMoveList,
        ]
    }

    fn load_pgn_games(
        &mut self,
        path: PathBuf,
        games: Vec<GameTree>,
        skipped: Option<SkippedGames>,
    ) -> Vec<Effect> {
        let Some(mut store) = PgnStore::from_games(games, Some(path.clone())) else {
            return vec![Effect::ShowError("PGN file contains no games".to_string())];
        };
        if skipped.is_some() {
            store.mark_partly_read();
        }

        let multi = store.is_multi_game();
        let count = store.len();
        self.install_store(store);
        self.reset_transient_search();
        self.selected_square = None;
        self.pending_promotion = None;
        self.game_picker_open = multi;
        self.game_analysis_open = false;
        self.link_import_open = false;

        let filename = path
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("PGN");
        let status = if multi {
            format!("Opened {filename} ({count} games)")
        } else {
            format!("Opened {filename}")
        };

        vec![
            Effect::GameReplaced,
            Effect::PositionChanged(self.current),
            Effect::SyncBoard,
            Effect::SyncMoveList,
            Effect::SyncGamePicker,
            Effect::SyncWindowTitle,
            loaded_message(status, skipped.as_ref()),
            Effect::RememberRecentFile(path),
        ]
    }

    fn handle_pgn_saved(&mut self, path: PathBuf, token: SaveToken) -> Vec<Effect> {
        let filename = path
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("PGN")
            .to_owned();
        if token.store_id != self.store_id {
            // The saved game was replaced meanwhile: its path must not leak into the current one.
            if let Some(game) = self.history.replaced_game_mut(token.store_id) {
                game.store.set_file_path(Some(path.clone()));
                game.saved_revision = token.revision;
            }
            let mut effects = vec![
                Effect::ShowStatus(format!("Saved previous game to {filename}")),
                Effect::RememberRecentFile(path),
            ];
            // While `Saving` after a prompt, the window still waits for the displayed game.
            if self.close_prompt.is_some()
                && (self.close_prompt != Some(ClosePrompt::Saving) || !self.general.confirm_unsaved)
            {
                effects.extend(self.advance_close());
            }
            return effects;
        }
        self.store.set_file_path(Some(path.clone()));
        self.saved_revision = token.revision;
        let status = match self.store.unchecked_note() {
            Some(note) => format!("Saved {filename} — {note}"),
            None => format!("Saved {filename}"),
        };
        let mut effects = vec![
            Effect::SyncWindowTitle,
            Effect::ShowStatus(status),
            Effect::RememberRecentFile(path),
        ];
        if self.close_prompt.is_some() {
            effects.extend(self.advance_close());
        }
        effects
    }

    fn select_game(&mut self, index: usize) -> Vec<Effect> {
        if index >= self.store.len() {
            return vec![Effect::ShowError(format!(
                "Game #{} does not exist in the loaded PGN",
                index + 1
            ))];
        }
        if self.store.needs_check(index) {
            return self.open_unchecked_position(index);
        }
        if index == self.store.active_index() {
            return if self.game_picker_open {
                self.game_picker_open = false;
                vec![Effect::SyncGamePicker]
            } else {
                Vec::new()
            };
        }

        self.store.select_game(index);
        self.current = self.store.active_game().root();
        self.turn_board_as_in_picture();
        self.reset_transient_search();
        self.selected_square = None;
        self.pending_promotion = None;
        self.game_picker_open = false;
        self.game_analysis_open = false;
        self.link_import_open = false;
        vec![
            Effect::GameReplaced,
            Effect::PositionChanged(self.current),
            Effect::SyncBoard,
            Effect::SyncMoveList,
            Effect::SyncGamePicker,
            Effect::SyncWindowTitle,
        ]
    }

    /// Switch to the neighbouring game of the file, or explain why there is none.
    fn step_to_game(&mut self, step: StepDirection) -> Vec<Effect> {
        let active = self.store.active_index();
        let checked = |index: &usize| !self.store.needs_check(*index);
        let target = match step {
            StepDirection::Previous => (0..active).rev().find(checked),
            StepDirection::Next => (active + 1..self.store.len()).find(checked),
        };
        if let Some(index) = target {
            let skipped = index.abs_diff(active) - 1;
            let mut effects = self.select_game(index);
            if skipped > 0 {
                effects.push(Effect::ShowStatus(format!(
                    "Skipped {} not checked yet",
                    counted_positions(skipped)
                )));
            }
            return effects;
        }
        let neighbour = match step {
            StepDirection::Previous => active.checked_sub(1),
            StepDirection::Next => Some(active + 1),
        };
        let note = if !self.store.is_multi_game() {
            SINGLE_GAME_NOTE
        } else if neighbour.is_some_and(|index| self.store.needs_check(index)) {
            ONLY_UNCHECKED_NOTE
        } else if step == StepDirection::Next {
            LAST_GAME_NOTE
        } else {
            FIRST_GAME_NOTE
        };
        vec![Effect::ShowStatus(note.to_owned())]
    }

    /// The position on the board, if it was just read from a picture and nothing was changed since.
    #[must_use]
    pub const fn read_picture(&self) -> Option<&ReadPicture> {
        self.read_picture.as_ref()
    }

    fn offer_picture_review(&mut self, read: ReadPicture) -> Effect {
        let message = read.message();
        self.read_picture = Some(read);
        Effect::OfferPictureReview(message)
    }

    /// Give the move to the other side in the position from a picture that does not tell it.
    fn switch_assumed_side(&mut self) -> Vec<Effect> {
        let Some((mut read, side)) = self
            .read_picture
            .clone()
            .and_then(|read| read.other_side().map(|side| (read, side)))
        else {
            return Vec::new();
        };
        let mut draft = read.result.draft.clone();
        draft.set_turn(side);
        let position = match draft.validate() {
            Ok(position) => position,
            Err(err) => return vec![Effect::ShowError(err.to_string())],
        };
        let before = self.edit_snapshot();
        self.store
            .active_game_mut()
            .restore(GameTree::from_position_state(position));
        self.current = self.tree().root();
        self.record_edit(EditKind::SideToMove, before);
        self.reset_transient_search();
        self.clear_interaction_state();
        read.chosen_side = Some(side);
        vec![
            Effect::GameReplaced,
            Effect::PositionChanged(self.current),
            Effect::SyncBoard,
            Effect::SyncMoveList,
            Effect::SyncWindowTitle,
            self.offer_picture_review(read),
        ]
    }

    /// Load the boards of one picture as a list and open the game picker.
    fn load_picture_boards(
        &mut self,
        source: VisionImageSource,
        image: Arc<RgbaImage>,
        results: Vec<RecognitionResult>,
    ) -> Vec<Effect> {
        let found = format!(
            "Found {} in {}",
            counted_positions(results.len()),
            source.display_label()
        );
        let Some(store) = PgnStore::from_picture(source, image, results) else {
            return Vec::new();
        };
        let unchecked = store.pictures().map_or(0, PictureList::unchecked);
        let message = match unchecked {
            0 => found,
            all if all == store.len() => format!("{found} — all of them to check"),
            some => format!("{found} — {some} to check"),
        };
        let effects = self.load_store(store, Effect::ShowStatus(message));
        self.turn_board_as_in_picture();
        effects
    }

    /// Turn the board as it is in the picture, if the active position comes from one.
    fn turn_board_as_in_picture(&mut self) {
        if let Some(entry) = self.store.picture_entry(self.store.active_index()) {
            self.board_flipped = entry.flipped;
        }
    }

    fn has_picture_entry(&self, entry: PictureEntryId) -> bool {
        entry.store_id == self.store_id && self.store.picture_entry(entry.index).is_some()
    }

    /// The displayed position, if it was read from a picture and has no moves that could be lost
    /// when the Board Editor replaces it.
    #[must_use]
    pub fn replaceable_picture_entry(&self) -> Option<PictureEntryId> {
        let index = self.store.active_index();
        self.store.picture_entry(index)?;
        (self.tree().main_line_len() <= 1).then_some(PictureEntryId {
            store_id: self.store_id,
            index,
        })
    }

    /// Open a position in the Board Editor, beside its picture, instead of on the board.
    fn open_unchecked_position(&mut self, index: usize) -> Vec<Effect> {
        let Some(pictures) = self.store.pictures() else {
            return Vec::new();
        };
        let Some(result) = pictures.result(index) else {
            return Vec::new();
        };
        let mut effects = vec![
            Effect::OpenRecognizedPosition {
                source: pictures.source().clone(),
                image: Arc::clone(pictures.image()),
                result: Box::new(result.clone()),
                entry: Some(PictureEntryId {
                    store_id: self.store_id,
                    index,
                }),
                chosen_side: None,
            },
            Effect::ShowStatus(format!(
                "Position {} is not read for sure — compare it with the picture in Board Editor",
                index + 1
            )),
        ];
        if self.game_picker_open {
            self.game_picker_open = false;
            effects.insert(0, Effect::SyncGamePicker);
        }
        effects
    }

    /// Replace one position of a picture list by the one from the Board Editor. The others stay.
    fn load_checked_position(
        &mut self,
        index: usize,
        position: PositionState,
        analyze: bool,
        flipped: bool,
    ) -> Vec<Effect> {
        self.store.select_game(index);
        self.current = self.tree().root();
        let before = self.edit_snapshot();
        self.store
            .active_game_mut()
            .restore(GameTree::from_position_state(position));
        self.current = self.tree().root();
        self.store.set_picture_entry(
            index,
            PictureEntry {
                reading: Reading::Checked,
                flipped,
            },
        );
        self.record_edit(EditKind::CheckPosition, before);

        self.analysis_enabled = analyze;
        self.board_flipped = flipped;
        self.batch_run = None;
        self.reset_transient_search();
        self.clear_interaction_state();
        self.game_picker_open = false;
        self.game_analysis_open = false;
        self.link_import_open = false;
        let loaded = format!("Loaded position {} of {}", index + 1, self.store.len());
        let unchecked = self.store.pictures().map_or(0, PictureList::unchecked);
        vec![
            Effect::GameReplaced,
            Effect::PositionChanged(self.current),
            Effect::SyncBoard,
            Effect::SyncMoveList,
            Effect::SyncAnalysis,
            Effect::SyncGamePicker,
            Effect::SyncWindowTitle,
            Effect::ShowStatus(match unchecked {
                0 => loaded,
                count => format!("{loaded} — {count} still to check"),
            }),
        ]
    }

    fn load_setup_position(
        &mut self,
        position: PositionState,
        analyze: bool,
        flipped: bool,
    ) -> Vec<Effect> {
        let is_chess960 = position.castling_mode() == CastlingMode::Chess960;
        let tree = GameTree::from_position_state(position);
        self.analysis_enabled = analyze;
        self.board_flipped = flipped;
        let mut effects = self.replace_game(tree);
        effects.push(Effect::SyncAnalysis);
        effects.push(Effect::SyncGamePicker);
        effects.push(Effect::SyncWindowTitle);
        let status = match (is_chess960, analyze) {
            (true, true) => "Loaded Chess960 position — analyzing",
            (true, false) => "Loaded Chess960 position",
            (false, true) => "Loaded position — analyzing",
            (false, false) => "Loaded position",
        };
        effects.push(Effect::ShowStatus(status.to_owned()));
        effects
    }

    fn apply_smart_paste(&mut self, input: &str) -> Vec<Effect> {
        match parse_smart_paste(input) {
            Ok(ParsedPaste::Fen(tree)) => {
                let mut effects = self.replace_game(tree);
                effects.push(Effect::SyncGamePicker);
                effects.push(Effect::SyncWindowTitle);
                effects.push(Effect::ShowStatus("Pasted FEN".to_string()));
                effects
            }
            Ok(ParsedPaste::Pgn(PastedGames { games, skipped })) => {
                let message = pasted_games_message(&games, skipped.as_ref());
                let trees = games.into_iter().map(|game| game.tree);
                self.load_pasted_games(trees.collect(), message)
            }
            Ok(ParsedPaste::Position(position)) => self.load_found_position(position),
            Ok(ParsedPaste::List(list)) => {
                let positions: Option<Vec<_>> = list
                    .items
                    .iter()
                    .map(|item| match item {
                        PastedItem::Position(position) => Some(position.clone()),
                        PastedItem::Link(_) => None,
                    })
                    .collect();
                let Some(positions) = positions else {
                    return vec![Effect::FetchLinkList(LinkList::new(list))];
                };
                let message = pasted_positions_message(&positions);
                let trees = positions.into_iter().map(|position| position.tree);
                self.load_pasted_games(trees.collect(), message)
            }
            Ok(ParsedPaste::Link(link)) => vec![Effect::FetchLink(link)],
            Ok(ParsedPaste::PictureLink(link)) => vec![Effect::FetchPicture(link)],
            Ok(ParsedPaste::EmbeddedPicture(bytes)) => vec![Effect::RecognizeEncodedImage(bytes)],
            Ok(ParsedPaste::Files(files)) => open_pasted_files(&files),
            Err(err) => vec![Effect::ShowError(err.to_string())],
        }
    }

    /// Load a position from a text or a link, seen from the side that the link shows at the bottom.
    fn load_found_position(&mut self, position: FoundPosition) -> Vec<Effect> {
        let message = pasted_positions_message(std::slice::from_ref(&position));
        if let Some(bottom) = position.bottom {
            self.board_flipped = bottom == Color::Black;
        }
        self.load_pasted_games(vec![position.tree], message)
    }

    /// Load games that belong to no file, and open the game picker if there are several.
    fn load_pasted_games(&mut self, games: Vec<GameTree>, message: Effect) -> Vec<Effect> {
        let Some(store) = PgnStore::from_games(games, None) else {
            return vec![Effect::ShowError("PGN contains no games".to_string())];
        };
        self.load_store(store, message)
    }

    fn load_store(&mut self, store: PgnStore, message: Effect) -> Vec<Effect> {
        let multi = store.is_multi_game();
        self.install_store(store);
        self.reset_transient_search();
        self.selected_square = None;
        self.pending_promotion = None;
        self.game_picker_open = multi;
        self.game_analysis_open = false;
        self.link_import_open = false;
        vec![
            Effect::GameReplaced,
            Effect::PositionChanged(self.current),
            Effect::SyncBoard,
            Effect::SyncMoveList,
            Effect::SyncGamePicker,
            Effect::SyncWindowTitle,
            message,
        ]
    }

    fn load_link_list(&mut self, list: LinkList) -> Vec<Effect> {
        let (games, contents, missing, skipped) = list.finish();
        if games.is_empty() {
            return vec![Effect::ShowError(missing.unwrap_or_default())];
        }
        let status = format!("Imported {contents}");
        let message = match missing {
            None => loaded_message(status, skipped.as_ref()),
            Some(missing) => Effect::ShowError(format!("{status} — {missing}")),
        };
        self.load_pasted_games(games, message)
    }

    fn import_link(&mut self, raw: &str) -> Vec<Effect> {
        match parse_link(raw) {
            Ok(ParsedLink::Position(position)) => self.load_found_position(*position),
            Ok(ParsedLink::Fetch(link)) => self.start_fetch(Effect::FetchLink(link)),
            Ok(ParsedLink::Picture(link)) => self.start_fetch(Effect::FetchPicture(link)),
            Err(err) => {
                let msg = format_link_parse_error(&err);
                if self.link_import_open {
                    vec![Effect::ShowLinkImportError(msg)]
                } else {
                    vec![Effect::ShowError(msg)]
                }
            }
        }
    }

    /// Close the import dialog, if it is open, and fetch what was entered there.
    fn start_fetch(&mut self, fetch: Effect) -> Vec<Effect> {
        let mut effects = Vec::new();
        if self.link_import_open {
            self.link_import_open = false;
            effects.push(Effect::SyncLinkImportDialog);
        }
        effects.push(fetch);
        effects
    }

    fn load_imported_link(&mut self, fetched: FetchedLink) -> Vec<Effect> {
        let Some(mut store) = PgnStore::from_games(fetched.games, None) else {
            return vec![Effect::ShowError(format!(
                "{} returned no games — paste the PGN instead",
                fetched.link.site_name()
            ))];
        };

        let target_index = if fetched.initial_game_index < store.len() {
            fetched.initial_game_index
        } else {
            0
        };
        store.select_game(target_index);

        let multi = store.is_multi_game();
        let count = store.len();
        let open_picker = multi
            && !matches!(
                fetched.link,
                ChessLink::LichessStudy {
                    chapter_id: Some(_),
                    ..
                }
            );

        self.install_store(store);
        if let Some(node) = fetched.initial_node
            && self.tree().contains(node)
        {
            self.current = node;
        }
        self.reset_transient_search();
        self.selected_square = None;
        self.pending_promotion = None;
        self.game_picker_open = open_picker;
        self.game_analysis_open = false;
        self.link_import_open = false;

        let status = match &fetched.link {
            ChessLink::LichessStudy {
                study_id,
                chapter_id: None,
            } if multi => format!("Imported Lichess study {study_id} ({count} chapters)"),
            ChessLink::LichessStudy {
                study_id,
                chapter_id: Some(_),
            } if multi => {
                format!(
                    "Imported Lichess study {study_id} (chapter {}/{count})",
                    target_index + 1
                )
            }
            link if multi => format!("Imported {link} ({count} games)"),
            link @ ChessLink::LichessPuzzle { .. } => {
                // As on Lichess, whoever has to find the solution sits at the bottom.
                let turn = self.current_position().turn();
                self.board_flipped = turn == Color::Black;
                let side = turn.fold_wb("White", "Black");
                format!("Imported {link} — {side} to move, the solution is in the move list")
            }
            link => format!("Imported {link}"),
        };

        vec![
            Effect::GameReplaced,
            Effect::PositionChanged(self.current),
            Effect::SyncBoard,
            Effect::SyncMoveList,
            Effect::SyncGamePicker,
            Effect::SyncWindowTitle,
            loaded_message(status, fetched.skipped.as_ref()),
        ]
    }

    /// Go to `target`, except during a retry session, which decides itself what is displayed.
    fn navigate_to(&mut self, target: NodeId) -> Vec<Effect> {
        if self.retry.is_some() {
            return Vec::new();
        }
        self.display_node(target)
    }

    fn display_node(&mut self, target: NodeId) -> Vec<Effect> {
        let cleared = self.clear_interaction_state();
        if target == self.current {
            return if cleared {
                vec![Effect::SyncBoard]
            } else {
                Vec::new()
            };
        }

        self.current = target;
        self.reset_transient_search();
        vec![
            Effect::PositionChanged(target),
            Effect::SyncBoard,
            Effect::SyncMoveList,
        ]
    }

    /// Go to the nearest main-line move marked as a mistake in the given direction, or explain
    /// why there is none.
    ///
    /// A variation counts as directly after the main-line move it replaces: from the better line
    /// added to a mistake, "next" moves on and "previous" returns to that mistake.
    fn step_to_mistake(&mut self, step: StepDirection) -> Vec<Effect> {
        let tree = self.tree();
        let line = tree.main_line();
        let anchor = tree.main_line_ancestor(self.current).unwrap_or(tree.root());
        let anchor_index = line.iter().position(|id| *id == anchor).unwrap_or(0);
        // Moves before `earlier_end` lie behind the current position, from `later_start` ahead.
        let (earlier_end, later_start) = if anchor == self.current {
            (anchor_index, anchor_index + 1)
        } else {
            (anchor_index + 2, anchor_index + 2)
        };
        let is_mistake = |id: &NodeId| {
            tree.node(*id).is_some_and(|node| {
                node.incoming().is_some() && node.annotations().marked_mistake().is_some()
            })
        };

        let target = match step {
            StepDirection::Previous => line.iter().take(earlier_end).rfind(|id| is_mistake(id)),
            StepDirection::Next => line.iter().skip(later_start).find(|id| is_mistake(id)),
        };
        if let Some(&target) = target {
            return self.navigate_to(target);
        }

        let note = if !line.iter().any(is_mistake) {
            NO_MISTAKES_NOTE
        } else if step == StepDirection::Next {
            NO_LATER_MISTAKES_NOTE
        } else {
            NO_EARLIER_MISTAKES_NOTE
        };
        vec![Effect::ShowStatus(note.to_owned())]
    }

    /// Start retrying the mistakes of `side`, or explain why that is not possible.
    fn start_retry(
        &mut self,
        side: Color,
        analysed: &AnalysedLines,
        has_engine: bool,
    ) -> Vec<Effect> {
        if self.batch_run.is_some() {
            return vec![Effect::ShowStatus(
                "Stop the whole-game analysis before retrying mistakes.".to_owned(),
            )];
        }
        let session = match RetrySession::new(self.tree(), side, analysed, has_engine) {
            Ok(session) => session,
            Err(reason) => return vec![Effect::ShowStatus(reason.note(side).to_owned())],
        };
        let before = match self.retry.take() {
            Some(running) => running.before,
            None => ViewBeforeRetry {
                node: self.current,
                search_focus: std::mem::replace(&mut self.search_focus, SearchFocus::All),
                show_threat: std::mem::take(&mut self.show_threat),
            },
        };
        self.retry = Some(ActiveRetry {
            session,
            before,
            revision: self.edit_revision,
            game_index: self.store.active_index(),
        });
        self.show_retry_position()
    }

    /// Run `change` on the retry session, if there is one, and show the result if it did anything.
    fn change_retry(
        &mut self,
        change: impl FnOnce(&mut RetrySession, &GameTree) -> Result<bool, CoreError>,
    ) -> Vec<Effect> {
        let Some(retry) = &mut self.retry else {
            return Vec::new();
        };
        match change(&mut retry.session, self.store.active_game()) {
            Ok(true) => self.show_retry_position(),
            Ok(false) => Vec::new(),
            Err(err) => vec![Effect::SyncRetry, Effect::ShowError(err.to_string())],
        }
    }

    /// Hand the result of the search wanted by the retry session to it, best line first.
    pub fn finish_retry_search(&mut self, lines: Vec<AnalysedLine>) -> Vec<Effect> {
        let effects = self.change_retry(|session, tree| session.finish_search(tree, lines));
        self.leave_empty_retry(effects)
    }

    /// Note that no engine works any more, so a retry session has to go on without one.
    pub fn retry_engine_lost(&mut self) -> Vec<Effect> {
        let effects = self.change_retry(|session, _| Ok(session.lose_engine()));
        self.leave_empty_retry(effects)
    }

    /// Return to the view before the session if the lost engine left nothing to retry.
    fn leave_empty_retry(&mut self, effects: Vec<Effect>) -> Vec<Effect> {
        match &self.retry {
            Some(retry) if retry.session.total() == 0 => self.stop_retry(),
            _ => effects,
        }
    }

    fn show_retry_position(&mut self) -> Vec<Effect> {
        let position = self
            .retry
            .as_ref()
            .and_then(|retry| retry.session.position_id());
        let mut effects = position.map_or_else(Vec::new, |id| self.display_node(id));
        effects.push(Effect::SyncRetry);
        effects
    }

    fn stop_retry(&mut self) -> Vec<Effect> {
        let Some(retry) = self.retry.take() else {
            return Vec::new();
        };
        let mut effects = self.display_node(retry.before.node);
        self.search_focus = retry.before.search_focus;
        self.show_threat = retry.before.show_threat;
        effects.push(Effect::SyncRetry);
        effects
    }

    /// Answer the open mistake with a move entered on the board.
    fn answer_from_board(
        &mut self,
        from: Square,
        to: Square,
        promotion: Option<Role>,
    ) -> Vec<Effect> {
        let position = self.current_position();
        match position
            .resolve_ui_move(from, to, promotion)
            .and_then(|mv| position.play(mv))
        {
            Ok((_, record)) => self.apply_action(Action::AnswerRetry(record.uci)),
            Err(err) => vec![Effect::SyncBoard, Effect::ShowError(err.to_string())],
        }
    }

    /// End the retry session if the game was edited or replaced, or another position is displayed.
    /// Returns whether it ended.
    fn end_outdated_retry(&mut self) -> bool {
        self.retry
            .take_if(|retry| {
                retry.revision != self.edit_revision
                    || retry.game_index != self.store.active_index()
                    || retry.session.position_id() != Some(self.current)
            })
            .is_some()
    }

    fn click_square(&mut self, square: Square) -> Vec<Effect> {
        // Clicking the board while a promotion picker is open dismisses the picker.
        if self.pending_promotion.is_some() {
            self.pending_promotion = None;
            self.selected_square = None;
            return vec![Effect::SyncBoard];
        }

        let position = self.current_position();
        let side_to_move = position.turn();

        let Some(from) = self.selected_square else {
            let is_own_piece = position
                .piece_at(square)
                .is_some_and(|piece| piece.color == side_to_move);
            if is_own_piece {
                self.selected_square = Some(square);
                return vec![Effect::SyncBoard];
            }
            return Vec::new();
        };

        if square == from {
            self.selected_square = None;
            return vec![Effect::SyncBoard];
        }

        if position.needs_promotion(from, square) {
            self.selected_square = None;
            self.pending_promotion = Some(PendingPromotion {
                from,
                to: square,
                color: side_to_move,
            });
            return vec![Effect::SyncBoard];
        }

        // Attempt a move BEFORE re-selecting a friendly piece so king-onto-rook castling works
        // in both Standard and Chess960 modes.
        if let Ok(mv) = position.resolve_ui_move(from, square, None) {
            self.selected_square = None;
            if self.retry.is_some() {
                return self.answer_from_board(from, square, None);
            }
            let before = self.edit_snapshot();
            return match self.store.active_game_mut().add_move(self.current, mv) {
                Ok(next_id) => self.finish_move(next_id, before),
                Err(err) => vec![Effect::SyncBoard, Effect::ShowError(err.to_string())],
            };
        }

        let is_own_piece = position
            .piece_at(square)
            .is_some_and(|piece| piece.color == side_to_move);
        if is_own_piece {
            self.selected_square = Some(square);
        } else {
            self.selected_square = None;
        }
        vec![Effect::SyncBoard]
    }

    fn play_ui_move(&mut self, from: Square, to: Square, promotion: Option<Role>) -> Vec<Effect> {
        let had_interaction = self.clear_interaction_state();

        let position = self.current_position();
        if promotion.is_none() && position.needs_promotion(from, to) {
            self.pending_promotion = Some(PendingPromotion {
                from,
                to,
                color: position.turn(),
            });
            return vec![Effect::SyncBoard];
        }
        if self.retry.is_some() {
            return self.answer_from_board(from, to, promotion);
        }

        let before = self.edit_snapshot();
        match self
            .store
            .active_game_mut()
            .add_move_from_ui(self.current, from, to, promotion)
        {
            Ok(next_id) => self.finish_move(next_id, before),
            Err(err) => {
                let mut effects = Vec::new();
                if had_interaction {
                    effects.push(Effect::SyncBoard);
                }
                effects.push(Effect::ShowError(err.to_string()));
                effects
            }
        }
    }

    fn choose_promotion(&mut self, role: Role) -> Vec<Effect> {
        let Some(pending) = self.pending_promotion.take() else {
            return Vec::new();
        };
        self.selected_square = None;
        if self.retry.is_some() {
            return self.answer_from_board(pending.from, pending.to, Some(role));
        }

        let before = self.edit_snapshot();
        match self.store.active_game_mut().add_move_from_ui(
            self.current,
            pending.from,
            pending.to,
            Some(role),
        ) {
            Ok(next_id) => self.finish_move(next_id, before),
            Err(err) => vec![Effect::SyncBoard, Effect::ShowError(err.to_string())],
        }
    }

    fn play_uci_move(&mut self, uci: &str) -> Vec<Effect> {
        let had_interaction = self.clear_interaction_state();
        let before = self.edit_snapshot();
        match self.store.active_game_mut().add_uci_move(self.current, uci) {
            Ok(next_id) => self.finish_move(next_id, before),
            Err(err) => {
                let mut effects = Vec::new();
                if had_interaction {
                    effects.push(Effect::SyncBoard);
                }
                effects.push(Effect::ShowError(err.to_string()));
                effects
            }
        }
    }

    fn play_uci_line(&mut self, moves: &[String]) -> Vec<Effect> {
        let had_interaction = self.clear_interaction_state();
        let before = self.edit_snapshot();
        let mut node = self.current;
        let mut error = None;
        for uci in moves {
            match self.store.active_game_mut().add_uci_move(node, uci) {
                Ok(next) => node = next,
                Err(err) => {
                    error = Some(err.to_string());
                    break;
                }
            }
        }
        let mut effects = if node != self.current {
            self.finish_move(node, before)
        } else if had_interaction {
            vec![Effect::SyncBoard]
        } else {
            Vec::new()
        };
        effects.extend(error.map(Effect::ShowError));
        effects
    }

    fn play_san_move(&mut self, san: &str) -> Vec<Effect> {
        let had_interaction = self.clear_interaction_state();
        let before = self.edit_snapshot();
        match self.store.active_game_mut().add_san_move(self.current, san) {
            Ok(next_id) => self.finish_move(next_id, before),
            Err(err) => {
                let mut effects = Vec::new();
                if had_interaction {
                    effects.push(Effect::SyncBoard);
                }
                effects.push(Effect::ShowError(err.to_string()));
                effects
            }
        }
    }

    fn finish_move(&mut self, next_id: NodeId, before: EditSnapshot) -> Vec<Effect> {
        self.current = next_id;
        if self.tree().len() > before.tree.len() {
            self.record_edit(EditKind::AddMoves, before);
        }
        self.reset_transient_search();
        vec![
            Effect::PositionChanged(next_id),
            Effect::SyncBoard,
            Effect::SyncMoveList,
        ]
    }

    fn delete_from_here(&mut self) -> Vec<Effect> {
        if self.current == self.tree().root() {
            return self.cancel_interaction();
        }

        let before = self.edit_snapshot();
        match self.store.active_game_mut().delete_subtree(self.current) {
            Ok(parent_id) => {
                self.clear_interaction_state();
                self.current = parent_id;
                self.reset_transient_search();
                self.record_edit(EditKind::DeleteLine, before);
                vec![
                    Effect::PositionChanged(parent_id),
                    Effect::SyncBoard,
                    Effect::SyncMoveList,
                ]
            }
            Err(err) => vec![Effect::ShowError(err.to_string())],
        }
    }
}

/// Message for newly loaded games, with a warning if some of them could not be read.
fn loaded_message(status: String, skipped: Option<&SkippedGames>) -> Effect {
    match skipped {
        None => Effect::ShowStatus(status),
        Some(SkippedGames {
            count: 1,
            first_error,
        }) => Effect::ShowError(format!(
            "{status} — skipped 1 unreadable game ({first_error})"
        )),
        Some(SkippedGames { count, first_error }) => Effect::ShowError(format!(
            "{status} — skipped {count} unreadable games (first: {first_error})"
        )),
    }
}

/// Open the first PGN file or picture, as Luft shows one file at a time.
fn open_pasted_files(files: &[PathBuf]) -> Vec<Effect> {
    let Some(path) = files.iter().find(|path| is_openable_file(path)) else {
        let message = no_usable_file_message(files, "a PGN file or a picture");
        return vec![Effect::ShowError(message)];
    };
    let (opened, open) = if is_pgn_file(path) {
        // Absolute, so that saving does not depend on the working directory.
        let path = std::path::absolute(path).unwrap_or_else(|_| path.clone());
        (path.clone(), Effect::ReadPgnFile(path))
    } else {
        (path.clone(), Effect::RecognizeImageFile(path.clone()))
    };
    let mut effects = vec![open];
    if files.len() > 1 {
        let count = files.len() - 1;
        effects.push(Effect::NoteFilesLeftOut { opened, count });
    }
    effects
}

/// Message for pasted games, which names the first move that could not be played.
fn pasted_games_message(games: &[PastedGame], skipped: Option<&SkippedGames>) -> Effect {
    let mut status = match games.len() {
        1 => "Pasted PGN".to_owned(),
        count => format!("Pasted PGN ({count} games)"),
    };
    let mut stops = games
        .iter()
        .enumerate()
        .flat_map(|(index, game)| game.stops.iter().map(move |stop| (index + 1, stop)));
    let Some((number, first)) = stops.next() else {
        return loaded_message(status, skipped);
    };
    let mut place = first.to_string();
    if first.in_variation {
        place.push_str(" in a variation");
    }
    if games.len() > 1 {
        place.push_str(&format!(" of game {number}"));
    }
    let reason = match first.reason {
        StopReason::Illegal => "not a legal move",
        StopReason::Ambiguous => "several moves are possible",
    };
    status = format!("{status} — stopped at {place}: {reason}");
    match stops.count() {
        0 => {}
        1 => status.push_str(" (and 1 more line)"),
        more => status.push_str(&format!(" (and {more} more lines)")),
    }
    match skipped {
        None => Effect::ShowError(status),
        skipped => loaded_message(status, skipped),
    }
}

/// Status for positions found in a text, which also says what the text does not tell.
fn counted_positions(count: usize) -> String {
    match count {
        1 => "1 position".to_owned(),
        count => format!("{count} positions"),
    }
}

fn pasted_positions_message(positions: &[FoundPosition]) -> Effect {
    let status = match positions.len() {
        1 => "Pasted position".to_owned(),
        count => format!("Pasted {count} positions"),
    };
    if let Some(uci) = positions.iter().find_map(|p| p.illegal_move.as_ref()) {
        return Effect::ShowError(format!("{status} — stopped at {uci}: not a legal move"));
    }
    let assumed = positions.iter().filter(|p| p.turn_assumed).count();
    Effect::ShowStatus(if assumed == 0 {
        status
    } else if assumed == positions.len() {
        format!("{status} — side to move not given, assuming White")
    } else {
        format!("{status} — side to move not given for {assumed} of them, assuming White")
    })
}

fn format_link_parse_error(err: &LinkParseError) -> String {
    match err {
        LinkParseError::Empty => {
            "Enter a Lichess or Chess.com link, or paste a PGN instead.".to_string()
        }
        LinkParseError::InvalidUrl(reason) => {
            format!("{reason} — enter a Lichess or Chess.com link, or paste the PGN instead")
        }
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use luft_core::{BoardDrawing, DrawingColor, Nag, PositionDraft};
    use luft_vision::{OrientationEstimate, PieceClass, SideToMoveInference, SquareRecognition};

    use super::*;
    use crate::arrows::ArrowLabel;
    use crate::config::ScorePov;
    use crate::history::{MAX_REPLACED_GAMES, MAX_UNDO_STEPS};
    use crate::keymap::{Key, KeyChord, Keymap};

    fn dispatch_key(state: &mut AppState, keymap: &Keymap, chord: KeyChord) -> Vec<Effect> {
        let action = keymap
            .lookup(chord, false)
            .expect("expected shortcut to be bound")
            .clone();
        state.apply(action)
    }

    fn load_pgn(pgn: &str) -> Action {
        Action::PgnFileLoaded {
            path: PathBuf::from("game.pgn"),
            games: luft_core::parse_pgn_games(pgn).expect("valid PGN"),
            skipped: None,
        }
    }

    #[test]
    fn mistake_jumps_follow_marked_main_line_moves_in_reading_order() {
        fn san(state: &AppState) -> Option<&str> {
            state.current_node().incoming().map(|m| m.san.as_str())
        }
        fn note(text: &str) -> Vec<Effect> {
            vec![Effect::ShowStatus(text.to_owned())]
        }

        // Nothing is marked in an empty game, nor in one with only good or interesting moves.
        let mut state = AppState::new();
        assert_eq!(state.apply(Action::NextMistake), note(NO_MISTAKES_NOTE));
        assert_eq!(state.apply(Action::PrevMistake), note(NO_MISTAKES_NOTE));

        state.apply(load_pgn(
            "1. e4 $1 e5 $5 2. Nf3 $6 (2. f4 $4 exf4) 2... Nc6 $14 3. Bc4 $14 $2 \
             (3. Bb5 a6 4. Ba4 $2) 3... Nd4 $4 4. c3 *",
        ));
        state.apply(Action::FirstMove);
        let dirty = state.is_dirty();

        // `?!`, `?` (also behind a positional NAG), and `??` count; variations are skipped.
        for expected in ["Nf3", "Bc4", "Nd4"] {
            let effects = state.apply(Action::NextMistake);
            assert!(effects.contains(&Effect::PositionChanged(state.current_node_id())));
            assert_eq!(san(&state), Some(expected));
        }
        let last = state.current_node_id();
        assert_eq!(
            state.apply(Action::NextMistake),
            note(NO_LATER_MISTAKES_NOTE)
        );
        assert_eq!(state.current_node_id(), last);

        // From an unmarked later move, "previous" finds the last mistake again.
        state.apply(Action::LastMove);
        for expected in ["Nd4", "Bc4", "Nf3"] {
            state.apply(Action::PrevMistake);
            assert_eq!(san(&state), Some(expected));
        }
        assert_eq!(
            state.apply(Action::PrevMistake),
            note(NO_EARLIER_MISTAKES_NOTE)
        );
        assert_eq!(san(&state), Some("Nf3"));

        // Inside the variation that replaces 3. Bc4, "next" moves on and "previous" returns to it.
        state.apply(Action::NextMistake);
        state.apply(Action::NextVariation);
        state.apply(Action::NextMove);
        assert_eq!(san(&state), Some("a6"));
        let in_variation = state.current_node_id();
        state.apply(Action::NextMistake);
        assert_eq!(san(&state), Some("Nd4"));
        state.apply(Action::SelectNode(in_variation));
        state.apply(Action::PrevMistake);
        assert_eq!(san(&state), Some("Bc4"));

        // Jumping never edits the game, and new manual marks are found at once.
        assert_eq!(state.is_dirty(), dirty);
        state.apply(Action::FirstMove);
        state.apply(Action::NextMove);
        state.apply(Action::SetMoveNag(Some(Nag::BLUNDER)));
        state.apply(Action::FirstMove);
        state.apply(Action::NextMistake);
        assert_eq!(san(&state), Some("e4"));
    }

    /// Two games; in the first, Black's 1... f6 and 2... g5 are mistakes with known better moves.
    fn retry_state() -> AppState {
        let mut state = AppState::new();
        state.apply(load_pgn(
            "1. e4 f6? { Mistake. e5 was best. } (1... e5 2. Nf3) 2. d4 \
             g5?? { Blunder. e6 was best. } 3. Qh5# 1-0\n\n[White \"B\"]\n\n1. c4 *\n",
        ));
        state.apply(Action::CloseGamePicker);
        state.apply(Action::SelectNode(state.tree().main_line()[3]));
        state
    }

    fn start_retry(side: Color) -> Action {
        Action::StartRetry {
            side,
            analysed: AnalysedLines::new(),
            has_engine: false,
        }
    }

    #[test]
    fn retry_round_leaves_no_trace_in_the_game() {
        let mut state = retry_state();
        // An undone edit: redo must survive the round as well.
        state.apply(Action::SetMoveNag(Some(Nag::GOOD)));
        state.apply(Action::Undo);
        let before = state.clone();
        let line = state.tree().main_line();
        assert_eq!(
            state.apply(Action::RetryMistakes(Color::Black)),
            [Effect::RetryMistakes(Color::Black)]
        );

        let effects = state.apply(start_retry(Color::Black));
        assert!(effects.contains(&Effect::PositionChanged(line[1])));
        assert!(effects.contains(&Effect::SyncRetry));
        assert_eq!(state.current_node_id(), line[1]);

        // A wrong move, an illegal one, and navigation keep the position.
        let effects = state.apply(Action::AnswerRetry("a7a6".to_owned()));
        assert_eq!(effects, [Effect::SyncRetry]);
        let effects = state.apply(Action::AnswerRetry("a7a1".to_owned()));
        assert!(matches!(
            effects.as_slice(),
            [Effect::SyncRetry, Effect::ShowError(_)]
        ));
        for action in [
            Action::NextMove,
            Action::LastMove,
            Action::NextMistake,
            Action::SelectNode(line[4]),
        ] {
            assert_eq!(state.apply(action), []);
        }
        assert_eq!(state.current_node_id(), line[1]);

        state.apply(Action::AnswerRetry("e7e5".to_owned()));
        assert_eq!(state.retry().map(RetrySession::found), Some(1));
        state.apply(Action::NextRetry);
        assert_eq!(state.current_node_id(), line[3]);
        state.apply(Action::ShowRetrySolution);
        state.apply(Action::NextRetry);
        let retry = state.retry().expect("finished round");
        assert_eq!(retry.mistake(), None);
        assert_eq!((retry.found(), retry.total()), (1, 2));

        // Starting again keeps the place to return to.
        state.apply(start_retry(Color::Black));
        assert_eq!(state.current_node_id(), line[1]);
        let effects = state.apply(Action::StopRetry);
        assert!(effects.contains(&Effect::PositionChanged(line[3])));
        assert!(effects.contains(&Effect::SyncRetry));
        assert_eq!(state, before);

        // Without a session the retry actions do nothing.
        for action in [
            Action::AnswerRetry("e7e5".to_owned()),
            Action::ShowRetrySolution,
            Action::NextRetry,
            Action::StopRetry,
        ] {
            assert_eq!(state.apply(action), []);
        }
        assert_eq!(state, before);
    }

    #[test]
    fn board_moves_answer_a_retry_and_escape_restores_the_view() {
        let click = |state: &mut AppState, from, to| {
            state.apply(Action::ClickSquare(from));
            state.apply(Action::ClickSquare(to))
        };
        let mut state = retry_state();
        state.apply(Action::ToggleDrawing(BoardDrawing::from_squares(
            DrawingColor::Green,
            Square::E2,
            Square::E4,
        )));
        state.apply(Action::FocusSearchMove("e7e6".to_owned()));
        state.apply(Action::ToggleThreat);
        assert!(state.search_focus().is_active() && state.show_threat());
        let before = state.clone();

        // The key retries the side at the bottom.
        assert_eq!(
            state.apply(Action::RetryBottomSide),
            [Effect::RetryMistakes(Color::White)]
        );
        state.apply(start_retry(Color::Black));
        assert!(!state.search_focus().is_active() && !state.show_threat());

        // A wrong move leaves everything as it was; nothing else reacts.
        assert_eq!(
            click(&mut state, Square::A7, Square::A6),
            [Effect::SyncRetry]
        );
        assert_eq!(state.selected_square(), None);
        let answered = state.clone();
        for action in [
            Action::ToggleDrawing(BoardDrawing::from_squares(
                DrawingColor::Green,
                Square::E7,
                Square::E5,
            )),
            Action::ClearDrawings,
            Action::PlayEngineLine(0),
            Action::ExcludeTopSearchMove,
            Action::FocusSearchMove("e7e5".to_owned()),
            Action::ToggleThreat,
            Action::IncreaseMultiPv,
            Action::RetryBottomSide,
        ] {
            assert_eq!(state.apply(action), []);
        }
        assert_eq!(state, answered);

        // A drag gives the right answer; then the board takes no moves until the next mistake.
        state.apply(Action::PlayMove {
            from: Square::E7,
            to: Square::E5,
            promotion: None,
        });
        assert_eq!(state.retry().map(RetrySession::found), Some(1));
        assert!(!state.board_accepts_moves());
        assert_eq!(state.apply(Action::ClickSquare(Square::A7)), []);

        // The analysis key shows the solution, goes on, and finally leaves.
        state.apply(Action::ToggleAnalysis);
        assert!(state.board_accepts_moves());
        state.apply(Action::ToggleAnalysis);
        assert!(!state.board_accepts_moves());
        state.apply(Action::ToggleAnalysis);
        assert_eq!(state.retry().and_then(RetrySession::mistake), None);
        assert_eq!(
            state.apply(Action::RetryBottomSide),
            [Effect::RetryMistakes(Color::White)]
        );
        state.apply(Action::ToggleAnalysis);
        assert_eq!(state, before);

        // Escape leaves at once, even with a selected piece, but first closes a dialog.
        state.apply(start_retry(Color::Black));
        state.apply(Action::ClickSquare(Square::A7));
        assert_eq!(state.apply(Action::Deselect), [Effect::SyncBoard]);
        assert!(state.retry().is_some());
        state.apply(Action::ClickSquare(Square::A7));
        state.apply(Action::ToggleShortcutHelp);
        state.apply(Action::CancelInteraction);
        assert!(state.retry().is_some());
        state.apply(Action::ClickSquare(Square::A7));
        state.apply(Action::CancelInteraction);
        assert_eq!(state, before);
    }

    #[test]
    fn a_retry_asks_for_the_promotion_piece() {
        let mut state = AppState::new();
        state.apply(load_pgn(
            "[FEN \"7k/P7/8/8/8/8/8/K7 w - - 0 1\"]\n\n1. Kb1? { Mistake. a8=Q+ was best. } *",
        ));
        let retry = |state: &mut AppState| {
            state.apply(start_retry(Color::White));
            state.apply(Action::ClickSquare(Square::A7));
            state.apply(Action::ClickSquare(Square::A8));
            assert!(state.pending_promotion().is_some());
        };
        // Escape closes the picker before it leaves the session.
        retry(&mut state);
        state.apply(Action::CancelInteraction);
        assert_eq!(state.pending_promotion(), None);
        assert!(state.board_accepts_moves() && state.retry().is_some());

        for (role, found) in [(Role::Knight, 0), (Role::Queen, 1)] {
            retry(&mut state);
            state.apply(Action::ChoosePromotion(role));
            assert_eq!(state.retry().map(RetrySession::found), Some(found));
        }
        assert!(!state.is_dirty());
    }

    #[test]
    fn retry_explains_why_it_cannot_start() {
        let mut state = retry_state();
        let before = state.clone();
        let note = RetryUnavailable::NoMistakes.note(Color::White);
        assert!(is_navigation_note(note));
        assert_eq!(
            state.apply(start_retry(Color::White)),
            [Effect::ShowStatus(note.to_owned())]
        );
        assert_eq!(state, before);

        // A whole-game analysis ends a session and prevents a new one.
        state.apply(start_retry(Color::Black));
        state.begin_batch_run();
        assert_eq!(state.retry(), None);
        assert!(matches!(
            state.apply(start_retry(Color::Black)).as_slice(),
            [Effect::ShowStatus(_)]
        ));
        assert_eq!(state.retry(), None);
    }

    #[test]
    fn editing_replacing_or_switching_the_game_ends_a_retry() {
        let ending = [
            Action::SetComment("note".to_owned()),
            Action::SetMoveNag(None),
            Action::PlaySanMove("a6".to_owned()),
            // Exists already, so this only changes the position.
            Action::PlaySanMove("f6".to_owned()),
            Action::DeleteFromHere,
            Action::Undo,
            Action::NewGame,
            Action::NextGame,
            load_pgn("1. d4 *"),
        ];
        for action in ending {
            let mut state = retry_state();
            // Gives the position before the first mistake a mark to clear and an edit to undo.
            state.apply(Action::SelectNode(state.tree().main_line()[1]));
            state.apply(Action::SetMoveNag(Some(Nag::GOOD)));
            state.apply(start_retry(Color::Black));
            assert!(state.retry().is_some());
            let effects = state.apply(action.clone());
            assert_eq!(state.retry(), None, "{action:?}");
            assert_eq!(effects.last(), Some(&Effect::SyncRetry), "{action:?}");
        }

        // Neither saving nor view changes do.
        let mut state = retry_state();
        state.apply(start_retry(Color::Black));
        let token = SaveToken {
            store_id: state.store_id,
            revision: state.edit_revision,
        };
        for action in [
            Action::FlipBoard,
            Action::SavePgn,
            Action::PgnFileSaved {
                path: PathBuf::from("game.pgn"),
                token,
            },
            Action::SetAnalysis(true),
        ] {
            state.apply(action);
            assert!(state.retry().is_some());
        }
    }

    #[test]
    fn game_steps_visit_every_game_and_keep_edits() {
        fn note(text: &str) -> Vec<Effect> {
            vec![Effect::ShowStatus(text.to_owned())]
        }

        let mut state = AppState::new();
        assert_eq!(state.apply(Action::NextGame), note(SINGLE_GAME_NOTE));
        assert_eq!(state.apply(Action::PrevGame), note(SINGLE_GAME_NOTE));

        state.apply(load_pgn(
            "[White \"A\"]\n\n1. e4 *\n\n[White \"B\"]\n\n1. d4 *\n\n[White \"C\"]\n\n1. c4 *\n",
        ));
        state.apply(Action::CloseGamePicker);
        assert_eq!(state.apply(Action::PrevGame), note(FIRST_GAME_NOTE));

        state.apply(Action::LastMove);
        state.apply(Action::PlaySanMove("e5".to_owned()));
        for expected in [1, 2] {
            let effects = state.apply(Action::NextGame);
            assert!(effects.contains(&Effect::GameReplaced));
            assert_eq!(state.store().active_index(), expected);
            assert_eq!(state.current_node_id(), state.tree().root());
        }
        assert_eq!(state.apply(Action::NextGame), note(LAST_GAME_NOTE));
        assert_eq!(state.store().active_index(), 2);

        // The edit of the first game survives the round trip.
        state.apply(Action::PrevGame);
        state.apply(Action::PrevGame);
        assert_eq!(state.store().active_index(), 0);
        assert_eq!(state.tree().main_line().len(), 3);
        assert!(state.is_dirty());
        for text in [SINGLE_GAME_NOTE, LAST_GAME_NOTE, FIRST_GAME_NOTE] {
            assert!(is_navigation_note(text));
        }
    }

    #[test]
    fn mistake_jumps_from_a_first_move_variation() {
        let mut state = AppState::new();
        state.apply(load_pgn("1. g4 $4 (1. e4 e5) 1... d5 *"));
        state.apply(Action::FirstMove);
        state.apply(Action::NextMove);
        let g4 = state.current_node_id();
        state.apply(Action::NextVariation);
        let e4 = state.current_node_id();
        assert_ne!(g4, e4);

        assert_eq!(
            state.apply(Action::NextMistake),
            vec![Effect::ShowStatus(NO_LATER_MISTAKES_NOTE.to_owned())]
        );
        assert_eq!(state.current_node_id(), e4);
        state.apply(Action::PrevMistake);
        assert_eq!(state.current_node_id(), g4);
    }

    #[test]
    fn click_click_selection_moves_castling_and_cancel() {
        let mut state = AppState::new();
        assert!(!state.is_dirty());
        assert_eq!(state.last_move_squares(), None);

        // Clicking an empty or opponent square when nothing is selected is a no-op.
        assert!(state.apply(Action::ClickSquare(Square::E4)).is_empty());
        assert!(state.apply(Action::ClickSquare(Square::E7)).is_empty());
        assert_eq!(state.selected_square(), None);

        // Select e2 -> exposes legal targets e3, e4.
        assert_eq!(
            state.apply(Action::ClickSquare(Square::E2)),
            vec![Effect::SyncBoard]
        );
        assert_eq!(state.selected_square(), Some(Square::E2));
        let targets = state.legal_targets_for_selection();
        assert_eq!(targets.len(), 2);
        assert!(targets.contains(&Square::E3));
        assert!(targets.contains(&Square::E4));

        // Clicking another friendly piece switches selection; clicking same square deselects.
        assert_eq!(
            state.apply(Action::ClickSquare(Square::D2)),
            vec![Effect::SyncBoard]
        );
        assert_eq!(state.selected_square(), Some(Square::D2));
        assert_eq!(
            state.apply(Action::ClickSquare(Square::D2)),
            vec![Effect::SyncBoard]
        );
        assert_eq!(state.selected_square(), None);

        // Cancel when idle is a no-op; cancel when selected clears selection.
        assert!(state.apply(Action::CancelInteraction).is_empty());
        state.apply(Action::ClickSquare(Square::E2));
        assert_eq!(
            state.apply(Action::CancelInteraction),
            vec![Effect::SyncBoard]
        );
        assert_eq!(state.selected_square(), None);

        // Play 1. e4 via click-click.
        state.apply(Action::ClickSquare(Square::E2));
        let effects = state.apply(Action::ClickSquare(Square::E4));
        let e4_id = state.current_node_id();
        assert_eq!(
            effects,
            vec![
                Effect::PositionChanged(e4_id),
                Effect::SyncBoard,
                Effect::SyncMoveList,
            ]
        );
        assert!(state.is_dirty());
        assert_eq!(state.selected_square(), None);
        assert_eq!(state.last_move_squares(), Some((Square::E2, Square::E4)));

        // Replaying an existing move from a clean tree does not mark dirty or duplicate nodes.
        let existing_tree = state.tree().clone();
        let mut clean_state = AppState::from_tree(existing_tree);
        assert!(!clean_state.is_dirty());
        clean_state.apply(Action::ClickSquare(Square::E2));
        clean_state.apply(Action::ClickSquare(Square::E4));
        assert_eq!(clean_state.current_node_id(), e4_id);
        assert_eq!(clean_state.tree().len(), 2);
        assert!(!clean_state.is_dirty());

        // Standard castling via click-click: king onto rook (e1 -> h1) castles rather than reselecting h1.
        let mut castle_state = AppState::new();
        castle_state.apply(Action::ApplySmartPaste(
            "r3k2r/8/8/8/8/8/8/R3K2R w KQkq - 0 1".to_string(),
        ));
        castle_state.apply(Action::ClickSquare(Square::E1));
        let effects = castle_state.apply(Action::ClickSquare(Square::H1));
        assert!(matches!(effects.first(), Some(Effect::PositionChanged(_))));
        assert_eq!(
            castle_state
                .current_node()
                .incoming()
                .map(|m| m.san.as_str()),
            Some("O-O")
        );
        assert_eq!(
            castle_state.last_move_squares(),
            Some((Square::E1, Square::G1))
        );

        // Chess960 castling via click-click (b1 -> a1).
        castle_state.apply(Action::ApplySmartPaste(
            "rk2r3/pppppppp/8/8/8/8/PPPPPPPP/RK2R3 w AEae - 0 1".to_string(),
        ));
        castle_state.apply(Action::ClickSquare(Square::B1));
        castle_state.apply(Action::ClickSquare(Square::A1));
        assert_eq!(
            castle_state
                .current_node()
                .incoming()
                .map(|m| m.san.as_str()),
            Some("O-O-O")
        );
        assert_eq!(
            castle_state.last_move_squares(),
            Some((Square::B1, Square::A1))
        );
    }

    #[test]
    fn promotion_flow_via_click_play_move_and_cancel() {
        let mut state = AppState::new();
        let effects = state.apply(Action::ApplySmartPaste(
            "7k/P7/8/8/8/8/8/7K w - - 0 1".to_string(),
        ));
        assert_eq!(effects.first(), Some(&Effect::GameReplaced));
        let root = state.current_node_id();

        // PlayMove with promotion=None enters pending promotion state.
        let effects = state.apply(Action::PlayMove {
            from: Square::A7,
            to: Square::A8,
            promotion: None,
        });
        assert_eq!(effects, vec![Effect::SyncBoard]);
        assert_eq!(
            state.pending_promotion(),
            Some(PendingPromotion {
                from: Square::A7,
                to: Square::A8,
                color: Color::White,
            })
        );
        assert_eq!(state.current_node_id(), root);

        // Clicking any square on the board while picker is open dismisses it.
        assert_eq!(
            state.apply(Action::ClickSquare(Square::H1)),
            vec![Effect::SyncBoard]
        );
        assert_eq!(state.pending_promotion(), None);

        // Trigger promotion via click-click and choose Queen.
        state.apply(Action::ClickSquare(Square::A7));
        assert_eq!(
            state.apply(Action::ClickSquare(Square::A8)),
            vec![Effect::SyncBoard]
        );
        assert!(state.pending_promotion().is_some());

        let effects = state.apply(Action::ChoosePromotion(Role::Queen));
        let promo_q = state.current_node_id();
        assert_eq!(
            effects,
            vec![
                Effect::PositionChanged(promo_q),
                Effect::SyncBoard,
                Effect::SyncMoveList,
            ]
        );
        assert_eq!(state.pending_promotion(), None);
        assert_eq!(
            state.current_node().incoming().map(|m| m.san.as_str()),
            Some("a8=Q+")
        );
        assert_eq!(
            state.current_position().checked_king_square(),
            Some(Square::H8)
        );

        // Direct underpromotion via PlayMove creates a sibling variation without opening picker.
        state.apply(Action::PrevMove);
        let effects = state.apply(Action::PlayMove {
            from: Square::A7,
            to: Square::A8,
            promotion: Some(Role::Knight),
        });
        assert!(matches!(effects.first(), Some(Effect::PositionChanged(_))));
        assert_eq!(state.pending_promotion(), None);
        assert_eq!(
            state.current_node().incoming().map(|m| m.san.as_str()),
            Some("a8=N")
        );

        // Invalid promotion choice clears picker and reports an error.
        state.apply(Action::PrevMove);
        state.apply(Action::PlayMove {
            from: Square::A7,
            to: Square::A8,
            promotion: None,
        });
        let err_effects = state.apply(Action::ChoosePromotion(Role::King));
        assert_eq!(state.pending_promotion(), None);
        assert_eq!(err_effects.first(), Some(&Effect::SyncBoard));
        assert!(matches!(err_effects.get(1), Some(Effect::ShowError(_))));
    }

    #[test]
    fn keyboard_navigation_and_nested_variation_edits_via_keymap_and_state() {
        let keymap = Keymap::default();
        let mut state = AppState::new();
        let root = state.current_node_id();

        // Build:
        // 1. e4 e5 2. Nf3 Nc6
        //        (1... c5 2. Nf3 d6
        //                 (2... Nc6 3. d4))
        //        (1... e6 2. d4)
        state.apply(Action::PlaySanMove("e4".to_string()));
        let e4 = state.current_node_id();
        state.apply(Action::PlaySanMove("e5".to_string()));
        let e5 = state.current_node_id();
        state.apply(Action::PlaySanMove("Nf3".to_string()));
        let nf3_main = state.current_node_id();
        state.apply(Action::PlaySanMove("Nc6".to_string()));
        let nc6_main = state.current_node_id();

        // Back to e4 and enter Sicilian variation.
        assert_eq!(
            state.apply(Action::SelectNode(e4)),
            vec![
                Effect::PositionChanged(e4),
                Effect::SyncBoard,
                Effect::SyncMoveList,
            ]
        );
        state.apply(Action::PlayUciMove("c7c5".to_string()));
        let c5 = state.current_node_id();
        state.apply(Action::PlaySanMove("Nf3".to_string()));
        let nf3_sic = state.current_node_id();
        state.apply(Action::PlaySanMove("d6".to_string()));
        let d6_sic = state.current_node_id();

        // Sub-variation 2... Nc6 3. d4 inside Sicilian.
        dispatch_key(&mut state, &keymap, KeyChord::unmodified(Key::Left));
        assert_eq!(state.current_node_id(), nf3_sic);
        state.apply(Action::PlaySanMove("Nc6".to_string()));
        let nc6_sub = state.current_node_id();
        state.apply(Action::PlaySanMove("d4".to_string()));
        let d4_sub = state.current_node_id();

        // Backspace jumps to sub-variation branch point (`nf3_sic`), not all the way to `e4`.
        dispatch_key(&mut state, &keymap, KeyChord::unmodified(Key::Backspace));
        assert_eq!(state.current_node_id(), nf3_sic);

        // Ctrl+R jumps all the way to the nearest ancestor on the main line (`e4`).
        state.apply(Action::SelectNode(d4_sub));
        dispatch_key(&mut state, &keymap, KeyChord::primary(Key::char('r')));
        assert_eq!(state.current_node_id(), e4);

        // Add French variation 1... e6 2. d4.
        state.apply(Action::PlaySanMove("e6".to_string()));
        let e6 = state.current_node_id();
        state.apply(Action::PlaySanMove("d4".to_string()));
        let d4_fr = state.current_node_id();

        // Shift+Left / Shift+Right / Left / Right navigation.
        dispatch_key(&mut state, &keymap, KeyChord::shift(Key::Left));
        assert_eq!(state.current_node_id(), root);
        // Left at root is a no-op.
        assert!(dispatch_key(&mut state, &keymap, KeyChord::unmodified(Key::Left)).is_empty());

        dispatch_key(&mut state, &keymap, KeyChord::shift(Key::Right));
        assert_eq!(state.current_node_id(), nc6_main);
        // Right at leaf is a no-op; Backspace and Ctrl+R on main line are no-ops.
        assert!(dispatch_key(&mut state, &keymap, KeyChord::unmodified(Key::Right)).is_empty());
        assert!(dispatch_key(&mut state, &keymap, KeyChord::unmodified(Key::Backspace)).is_empty());
        assert!(dispatch_key(&mut state, &keymap, KeyChord::primary(Key::char('r'))).is_empty());

        // Step back to e5, then cycle variations with Down / Up: e5 -> c5 -> e6 -> c5 -> e5.
        state.apply(Action::SelectNode(e5));
        assert!(dispatch_key(&mut state, &keymap, KeyChord::unmodified(Key::Up)).is_empty());
        dispatch_key(&mut state, &keymap, KeyChord::unmodified(Key::Down));
        assert_eq!(state.current_node_id(), c5);
        dispatch_key(&mut state, &keymap, KeyChord::unmodified(Key::Down));
        assert_eq!(state.current_node_id(), e6);
        assert!(dispatch_key(&mut state, &keymap, KeyChord::unmodified(Key::Down)).is_empty());
        dispatch_key(&mut state, &keymap, KeyChord::unmodified(Key::Up));
        assert_eq!(state.current_node_id(), c5);

        // Promote French variation up one slot from deep inside (`d4_fr`): [e5, c5, e6] -> [e5, e6, c5].
        state.apply(Action::SelectNode(d4_fr));
        let effects = dispatch_key(&mut state, &keymap, KeyChord::primary(Key::Up));
        assert_eq!(effects, vec![Effect::SyncMoveList]);
        assert_eq!(state.current_node_id(), d4_fr);
        assert_eq!(
            state.tree().node(e4).expect("e4 exists").children(),
            &[e5, e6, c5]
        );

        // Promote deeply nested `d4_sub` all the way to the main line (`Ctrl+L`).
        state.apply(Action::SelectNode(d4_sub));
        let effects = dispatch_key(&mut state, &keymap, KeyChord::primary(Key::char('l')));
        assert_eq!(effects, vec![Effect::SyncMoveList]);
        assert_eq!(
            state.tree().main_line(),
            vec![root, e4, c5, nf3_sic, nc6_sub, d4_sub]
        );
        // Promoting again when already on main line is a no-op.
        assert!(dispatch_key(&mut state, &keymap, KeyChord::primary(Key::char('l'))).is_empty());
        assert!(dispatch_key(&mut state, &keymap, KeyChord::primary(Key::Up)).is_empty());
        assert_eq!(
            state.tree().node(nf3_sic).expect("nf3_sic").children(),
            &[nc6_sub, d6_sic]
        );

        // Delete subtree (`Ctrl+Backspace`) at `nf3_main`: removes nf3_main & nc6_main, moves to `e5`.
        state.apply(Action::SelectNode(nf3_main));
        let effects = dispatch_key(&mut state, &keymap, KeyChord::primary(Key::Backspace));
        assert_eq!(
            effects,
            vec![
                Effect::PositionChanged(e5),
                Effect::SyncBoard,
                Effect::SyncMoveList,
            ]
        );
        assert_eq!(state.current_node_id(), e5);
        assert!(!state.tree().contains(nf3_main));
        assert!(!state.tree().contains(nc6_main));

        // Selecting a deleted NodeId fails gracefully with ShowError.
        let err = state.apply(Action::SelectNode(nc6_main));
        assert!(matches!(err.as_slice(), [Effect::ShowError(_)]));
        assert_eq!(state.current_node_id(), e5);

        // Ctrl+Backspace at root is a safe no-op.
        dispatch_key(&mut state, &keymap, KeyChord::shift(Key::Left));
        assert!(dispatch_key(&mut state, &keymap, KeyChord::primary(Key::Backspace)).is_empty());
        assert_eq!(state.current_node_id(), root);
    }

    #[test]
    fn arrow_label_and_played_move_arrow_options() {
        let mut state = AppState::new();
        assert_eq!(state.analysis_config().arrow_label, ArrowLabel::Score);
        assert!(!state.analysis_config().show_next_move_arrow);
        assert_eq!(
            state.apply(Action::SetArrowLabel(ArrowLabel::Rank)),
            vec![Effect::SyncBoard]
        );
        assert_eq!(state.analysis_config().arrow_label, ArrowLabel::Rank);

        // 1. e4 (1. d4): the played move is the main continuation, only when enabled.
        let root = state.current_node_id();
        state.apply(Action::PlaySanMove("e4".to_string()));
        state.apply(Action::SelectNode(root));
        state.apply(Action::PlaySanMove("d4".to_string()));
        state.apply(Action::SelectNode(root));
        assert_eq!(state.next_move_for_arrows(), None);
        assert_eq!(
            state.apply(Action::ToggleNextMoveArrow),
            vec![Effect::SyncBoard]
        );
        let e4 = state.current_position().parse_uci("e2e4").expect("legal");
        assert_eq!(state.next_move_for_arrows(), Some(e4));
        state.apply(Action::LastMove);
        assert_eq!(state.next_move_for_arrows(), None);
    }

    #[test]
    fn view_toggles_annotations_and_game_replacement() {
        let mut state = AppState::new();
        assert!(!state.board_flipped());
        assert!(state.analysis_config().show_arrows);
        assert!(state.show_eval_bar());

        assert_eq!(state.apply(Action::FlipBoard), vec![Effect::SyncBoard]);
        assert!(state.board_flipped());
        assert_eq!(state.apply(Action::ToggleArrows), vec![Effect::SyncBoard]);
        assert!(!state.analysis_config().show_arrows);
        assert_eq!(state.apply(Action::ToggleEvalBar), vec![Effect::SyncBoard]);
        assert!(!state.show_eval_bar());
        assert_eq!(state.eval_bar_side(), EvalBarSide::Left);
        assert_eq!(
            state.apply(Action::SetEvalBarSide(EvalBarSide::Right)),
            vec![Effect::SyncBoard]
        );
        assert_eq!(state.eval_bar_side(), EvalBarSide::Right);
        assert!(
            !state.show_eval_bar(),
            "choosing a side keeps the bar hidden"
        );

        // Move NAG on root is ignored; ClearDrawings when empty is a no-op.
        assert!(state.apply(Action::SetMoveNag(Some(Nag::GOOD))).is_empty());
        assert!(state.apply(Action::ClearDrawings).is_empty());

        // Play 1. e4 and test drawings, NAGs, and comments.
        state.apply(Action::PlaySanMove("e4".to_string()));
        let arrow = BoardDrawing::from_squares(DrawingColor::Green, Square::E2, Square::E4);
        assert_eq!(
            state.apply(Action::ToggleDrawing(arrow)),
            vec![Effect::SyncBoard]
        );
        assert_eq!(state.current_annotations().drawings, vec![arrow]);
        assert_eq!(state.apply(Action::ClearDrawings), vec![Effect::SyncBoard]);
        assert!(state.current_annotations().drawings.is_empty());

        assert_eq!(
            state.apply(Action::SetMoveNag(Some(Nag::GOOD))),
            vec![Effect::SyncMoveList]
        );
        assert_eq!(state.current_annotations().nags, vec![Nag::GOOD]);
        // Repeating the same NAG toggles it off.
        assert_eq!(
            state.apply(Action::SetMoveNag(Some(Nag::GOOD))),
            vec![Effect::SyncMoveList]
        );
        assert!(state.current_annotations().nags.is_empty());

        assert_eq!(
            state.apply(Action::SetComment("Best by test".to_string())),
            vec![Effect::SyncMoveList]
        );
        assert_eq!(state.current_annotations().comment, "Best by test");
        assert!(
            state
                .apply(Action::SetComment("Best by test".to_string()))
                .is_empty()
        );

        let before_id = state.current_node_id();

        // CopyFen emits CopyToClipboard with the current position's FEN without mutating state.
        let expected_fen = state.current_position().to_fen();
        assert_eq!(
            state.apply(Action::CopyFen),
            vec![Effect::CopyToClipboard(expected_fen)]
        );
        assert_eq!(state.current_node_id(), before_id);

        // CopyPgn emits CopyToClipboard with the full serialized PGN (including comment) without mutating state.
        let expected_pgn = state.tree().to_pgn();
        assert_eq!(expected_pgn, "1. e4 { Best by test } *");
        assert_eq!(
            state.apply(Action::CopyPgn),
            vec![Effect::CopyToClipboard(expected_pgn)]
        );
        assert_eq!(state.current_node_id(), before_id);

        // NewGame resets tree, cursor, dirty flag, and emits GameReplaced.
        let effects = state.apply(Action::NewGame);
        let new_root = state.tree().root();
        assert_eq!(
            effects,
            vec![
                Effect::GameReplaced,
                Effect::PositionChanged(new_root),
                Effect::SyncBoard,
                Effect::SyncMoveList,
            ]
        );
        assert_eq!(state.tree().len(), 1);
        assert_eq!(state.current_node_id(), new_root);
        assert!(!state.is_dirty());
        // View preferences like board flip survive NewGame.
        assert!(state.board_flipped());
    }

    #[test]
    fn multi_game_pgn_open_pick_edit_save_and_revision_tracking() {
        use luft_core::parse_pgn_games;

        let mut state = AppState::new();
        assert_eq!(state.game_count(), 1);
        assert_eq!(state.store().active_index(), 0);
        assert_eq!(state.store().file_path(), None);
        assert!(!state.game_picker_open());

        // OpenPgn emits OpenPgnDialog with no initial dir when no file is loaded.
        assert_eq!(
            state.apply(Action::OpenPgn),
            vec![Effect::OpenPgnDialog { initial_dir: None }]
        );
        let path = PathBuf::from("/tmp/a.pgn");
        assert_eq!(
            state.apply(Action::OpenPgnFile(path.clone())),
            vec![Effect::ReadPgnFile(path)]
        );
        assert_eq!(state.store().file_path(), None);

        // SavePgn on an unsaved game emits SavePgnDialog with suggested filename.
        let save_effects = state.apply(Action::SavePgn);
        assert_eq!(
            save_effects,
            vec![Effect::SavePgnDialog {
                initial_dir: None,
                suggested_name: "game.pgn".to_string(),
                partly_read_file: None,
                contents: "*".to_string(),
                token: state.save_token(),
            }]
        );

        // OpenGamePicker is a no-op for single-game stores.
        assert!(state.apply(Action::OpenGamePicker).is_empty());

        // Loading an empty game list fails safely without mutating state.
        let empty_err = state.apply(Action::PgnFileLoaded {
            path: PathBuf::from("/tmp/empty.pgn"),
            games: Vec::new(),
            skipped: None,
        });
        assert!(matches!(empty_err.as_slice(), [Effect::ShowError(_)]));
        assert_eq!(state.store().file_path(), None);

        // Load a 2-game PGN file -> opens game picker automatically and tracks file path.
        let pgn = "\
[Event \"Game One\"]
[White \"Alpha\"]
[Black \"Beta\"]
[Result \"1-0\"]

1. e4 e5 1-0

[Event \"Game Two\"]
[White \"Gamma\"]
[Black \"Delta\"]
[Result \"*\"]

1. d4 d5 *
";
        let games = parse_pgn_games(pgn).expect("valid two-game PGN");
        let path = PathBuf::from("/tmp/matches/event.pgn");
        let load_effects = state.apply(Action::PgnFileLoaded {
            path: path.clone(),
            games,
            skipped: None,
        });
        assert!(load_effects.contains(&Effect::GameReplaced));
        assert!(load_effects.contains(&Effect::SyncGamePicker));
        assert!(load_effects.contains(&Effect::SyncWindowTitle));
        assert!(load_effects.contains(&Effect::ShowStatus(
            "Opened event.pgn (2 games)".to_string()
        )));
        assert_eq!(state.game_count(), 2);
        assert_eq!(state.store().active_index(), 0);
        assert_eq!(state.store().file_path(), Some(path.as_path()));
        assert!(state.game_picker_open());
        assert!(!state.is_dirty());

        // Esc closes the game picker first.
        assert_eq!(
            state.apply(Action::CancelInteraction),
            vec![Effect::SyncGamePicker]
        );
        assert!(!state.game_picker_open());

        // Reopen picker and select game 2 (index 1).
        assert_eq!(
            state.apply(Action::OpenGamePicker),
            vec![Effect::SyncGamePicker]
        );
        assert!(state.game_picker_open());
        let select_effects = state.apply(Action::SelectGame(1));
        assert!(select_effects.contains(&Effect::GameReplaced));
        assert!(select_effects.contains(&Effect::SyncGamePicker));
        assert!(!state.game_picker_open());
        assert_eq!(state.store().active_index(), 1);
        assert_eq!(state.tree().header("White"), Some("Gamma"));

        // Out-of-bounds game selection fails gracefully.
        assert!(matches!(
            state.apply(Action::SelectGame(99)).as_slice(),
            [Effect::ShowError(_)]
        ));

        // Edit game 2 (append 2. c4) -> marks dirty and bumps revision.
        let token_before_edit = state.save_token();
        state.apply(Action::LastMove);
        state.apply(Action::PlaySanMove("c4".to_string()));
        assert!(state.is_dirty());
        let token_after_edit = state.save_token();
        assert_ne!(token_after_edit, token_before_edit);

        // SavePgn now writes directly to `/tmp/matches/event.pgn` with BOTH games preserved.
        let direct_save = state.apply(Action::SavePgn);
        match direct_save.as_slice() {
            [
                Effect::WritePgnFile {
                    path: saved_path,
                    contents,
                    token,
                },
            ] => {
                assert_eq!(saved_path, &path);
                assert_eq!(*token, token_after_edit);
                let reparsed = parse_pgn_games(contents).expect("saved multi-game PGN must parse");
                assert_eq!(reparsed.len(), 2);
                assert_eq!(reparsed[0].header("White"), Some("Alpha"));
                assert_eq!(reparsed[1].main_line().len(), 4); // root + d4 + d5 + c4
            }
            other => panic!("expected WritePgnFile effect, got {other:?}"),
        }

        // A stale PgnFileSaved completion does NOT clear dirty; the matching revision does.
        state.apply(Action::PgnFileSaved {
            path: path.clone(),
            token: token_before_edit,
        });
        assert!(state.is_dirty());

        let saved_effects = state.apply(Action::PgnFileSaved {
            path: path.clone(),
            token: token_after_edit,
        });
        assert!(!state.is_dirty());
        assert_eq!(
            saved_effects,
            vec![
                Effect::SyncWindowTitle,
                Effect::ShowStatus("Saved event.pgn".to_string()),
                Effect::RememberRecentFile(path.clone()),
            ]
        );

        // SavePgnAs always opens a dialog starting in the current file's directory.
        assert!(matches!(
            state.apply(Action::SavePgnAs).as_slice(),
            [Effect::SavePgnDialog {
                initial_dir: Some(dir),
                suggested_name,
                ..
            }] if dir == Path::new("/tmp/matches") && suggested_name == "event.pgn"
        ));

        // OpenPgn also starts in the current file's directory.
        assert_eq!(
            state.apply(Action::OpenPgn),
            vec![Effect::OpenPgnDialog {
                initial_dir: Some(PathBuf::from("/tmp/matches")),
            }]
        );

        // NewGame resets store to a single untitled clean game.
        state.apply(Action::NewGame);
        assert_eq!(state.game_count(), 1);
        assert_eq!(state.store().active_index(), 0);
        assert_eq!(state.store().file_path(), None);
        assert!(!state.game_picker_open());
        assert!(!state.is_dirty());
    }

    /// Three games, of which the second and third cannot be read.
    const PARTLY_READABLE_PGN: &str = "\
[White \"Alpha\"]

1. e4 e5 *

[White \"Beta\"]

1. e4 e5 2. Ke3 *

[White \"Gamma\"]
[Variant \"Crazyhouse\"]

1. d4 *
";
    const SKIP_NOTE: &str = "skipped 2 unreadable games (first: game 2, ply 3: illegal move `Ke3`)";

    #[test]
    fn saving_a_partly_read_file_never_targets_the_original() {
        let parsed = luft_core::parse_pgn_bytes(PARTLY_READABLE_PGN.as_bytes()).expect("one game");
        let original = PathBuf::from("/tmp/club/round 1.pgn");
        let mut state = AppState::new();
        let effects = state.apply(Action::PgnFileLoaded {
            path: original.clone(),
            games: parsed.games,
            skipped: parsed.skipped,
        });
        assert!(effects.contains(&Effect::ShowError(format!(
            "Opened round 1.pgn — {SKIP_NOTE}"
        ))));
        assert_eq!(state.store().file_path(), Some(original.as_path()));

        let asks_for_new_file = |state: &mut AppState, action: Action| {
            let effects = state.apply(action);
            let [
                Effect::SavePgnDialog {
                    initial_dir: Some(dir),
                    suggested_name,
                    partly_read_file: Some(protected),
                    token,
                    ..
                },
            ] = effects.as_slice()
            else {
                panic!("expected a Save As dialog, got {effects:?}");
            };
            assert_eq!(dir, Path::new("/tmp/club"));
            assert_eq!(protected, &original);
            (suggested_name.clone(), *token)
        };
        state.apply(Action::PlaySanMove("d4".into()));
        for action in [Action::SavePgn, Action::SavePgnAs] {
            let (name, _) = asks_for_new_file(&mut state, action);
            assert_eq!(name, "round 1_readable.pgn");
        }

        // Undoing a replacement brings the protection back as well.
        state.apply(Action::NewGame);
        state.apply(Action::Undo);
        let (_, token) = asks_for_new_file(&mut state, Action::SavePgn);

        // Once saved elsewhere, Save writes there, and Save As still protects the original.
        let copy = PathBuf::from("/tmp/club/readable.pgn");
        state.apply(Action::PgnFileSaved {
            path: copy.clone(),
            token,
        });
        assert!(!state.is_dirty());
        assert!(matches!(
            state.apply(Action::SavePgn).as_slice(),
            [Effect::WritePgnFile { path, .. }] if path == &copy
        ));
        let (name, _) = asks_for_new_file(&mut state, Action::SavePgnAs);
        assert_eq!(name, "readable.pgn");
    }

    #[test]
    fn pasted_files_open_the_first_pgn_or_picture() {
        let mut state = AppState::new();
        let absolute = |path: &str| std::path::absolute(path).expect("absolute path");
        let left_out = |opened: &Path, count| Effect::NoteFilesLeftOut {
            opened: opened.to_path_buf(),
            count,
        };
        let mut paste = |files: &[&str]| {
            state.apply(Action::OpenPastedFiles(
                files.iter().map(PathBuf::from).collect(),
            ))
        };

        let club = absolute("/games/club.PGN");
        assert_eq!(
            paste(&["/games/club.PGN"]),
            [Effect::ReadPgnFile(club.clone())]
        );
        assert_eq!(
            paste(&["/games/notes.txt", "/games/club.PGN", "/games/board.png"]),
            [Effect::ReadPgnFile(club.clone()), left_out(&club, 2)]
        );
        let board = PathBuf::from("/games/board.png");
        assert_eq!(
            paste(&["/games/board.png", "/games/club.PGN"]),
            [
                Effect::RecognizeImageFile(board.clone()),
                left_out(&board, 1)
            ]
        );
        for (files, message) in [
            (
                &["/games/notes.txt"][..],
                "`notes.txt` is not a PGN file or a picture (PNG, JPEG, WebP)",
            ),
            (
                &["/games", "/games/notes.txt"],
                "None of the 2 copied files is a PGN file or a picture (PNG, JPEG, WebP)",
            ),
        ] {
            assert_eq!(paste(files), [Effect::ShowError(message.to_owned())]);
        }

        // Paths as text do the same; a relative one is saved where it was read.
        for (text, effects) in [
            (
                "file:///games/club.PGN\r\nfile:///games/board.png\r\n",
                vec![Effect::ReadPgnFile(club.clone()), left_out(&club, 1)],
            ),
            (
                "games/club.pgn",
                vec![Effect::ReadPgnFile(absolute("games/club.pgn"))],
            ),
        ] {
            assert_eq!(state.apply(Action::ApplySmartPaste(text.into())), effects);
        }
    }

    #[test]
    fn paste_and_link_import_open_the_readable_games_and_name_the_skipped_ones() {
        let mut state = AppState::new();
        let effects = state.apply(Action::ApplySmartPaste(PARTLY_READABLE_PGN.to_owned()));
        assert!(
            effects.contains(&Effect::ShowError(
                "Pasted PGN (2 games) — stopped at 2. Ke3 of game 2: not a legal move \
                 — skipped 1 unreadable game (game 3: unsupported chess variant `Crazyhouse`)"
                    .to_owned()
            )),
            "{effects:?}"
        );
        assert_eq!(state.tree().header("White"), Some("Alpha"));

        let parsed = luft_core::parse_pgn_bytes(
            b"1. e4 *\n\n[Variant \"Horde\"]\n\n1. e4 *\n\n[White \"C\"]\n\n1. d4 *\n",
        )
        .expect("two games");
        let effects = state.apply(Action::LinkImported(FetchedLink {
            link: ChessLink::LichessStudy {
                study_id: "XyZ98765".to_owned(),
                chapter_id: None,
            },
            games: parsed.games,
            skipped: parsed.skipped,
            initial_game_index: 0,
            initial_node: None,
        }));
        assert!(
            effects.contains(&Effect::ShowError(
                "Imported Lichess study XyZ98765 (2 chapters) — skipped 1 unreadable game \
             (game 2: unsupported chess variant `Horde`)"
                    .to_owned()
            ))
        );
        assert!(state.game_picker_open());

        // Without any readable game, the loaded ones stay.
        let effects = state.apply(Action::ApplySmartPaste("1. Ke3 *\n\n1. Qd5 *".to_owned()));
        assert!(matches!(
            effects.as_slice(),
            [Effect::ShowError(message)] if message.contains("game 1, ply 1: illegal move `Ke3`")
        ));
        assert_eq!(state.game_count(), 2);
    }

    #[test]
    fn pasted_games_open_up_to_a_wrong_move_and_the_message_names_it() {
        for (text, plies, message) in [
            (
                "1. e4 e5 2. Sf3 Sc6 3. Lb5",
                5,
                Effect::ShowStatus("Pasted PGN".to_owned()),
            ),
            (
                "1. e4 e5 2. Nf3 Nc6 3. Bb5 a6 4. Qh8 Nf6",
                6,
                Effect::ShowError("Pasted PGN — stopped at 4. Qh8: not a legal move".to_owned()),
            ),
            (
                "1. d4 d5 2. Sf3 Sf6 3. Sd2 e6",
                4,
                Effect::ShowError(
                    "Pasted PGN — stopped at 3. Sd2: several moves are possible".to_owned(),
                ),
            ),
            (
                "1. e4 e5 (1... Ke6) (1... Kd6) (1... Kf6) 2. Nf3",
                3,
                Effect::ShowError(
                    "Pasted PGN — stopped at 1... Ke6 in a variation: not a legal move \
                     (and 2 more lines)"
                        .to_owned(),
                ),
            ),
        ] {
            let mut state = AppState::new();
            let effects = state.apply(Action::ApplySmartPaste(text.to_owned()));
            assert_eq!(effects.last(), Some(&message), "{text}");
            assert_eq!(state.tree().main_line_len() - 1, plies, "{text}");
            assert_eq!(state.store().file_path(), None);
            // The game before the paste is one undo away.
            state.apply(Action::Undo);
            assert_eq!(state.tree().len(), 1, "{text}");
        }
    }

    /// Everything undo and redo must bring back: content, displayed node, and dirty flag.
    fn observable(state: &AppState) -> (String, NodeId, bool) {
        (
            state.tree().to_pgn(),
            state.current_node_id(),
            state.is_dirty(),
        )
    }

    #[test]
    fn undo_and_redo_restore_content_displayed_node_and_dirty_flag_for_every_edit() {
        let mut state = edited_file_state();
        let save = state.apply(Action::SavePgn);
        state.apply(Action::PgnFileSaved {
            path: PathBuf::from("/tmp/old.pgn"),
            token: submitted_save_token(&save),
        });
        let drawing = BoardDrawing::Circle {
            color: DrawingColor::Green,
            square: Square::E4,
        };

        // Each step navigates first where needed, so undo has to bring the user back.
        let steps: Vec<(Option<Action>, Action)> = vec![
            (None, Action::PlaySanMove("e5".into())),
            (Some(Action::PrevMove), Action::PlayUciMove("c7c5".into())),
            (
                None,
                Action::PlayUciLine(vec!["g1f3".into(), "d7d6".into()]),
            ),
            (None, Action::PromoteVariation),
            (
                Some(Action::VariationBranchPoint),
                Action::SetMoveNag(Some(Nag::GOOD)),
            ),
            (None, Action::SetComment("Best by test".into())),
            (None, Action::ToggleDrawing(drawing)),
            (None, Action::ClearDrawings),
            (Some(Action::NextMove), Action::DeleteFromHere),
        ];

        let mut history = Vec::new();
        for (navigate, edit) in steps {
            if let Some(action) = navigate {
                state.apply(action);
            }
            let before = observable(&state);
            state.apply(edit.clone());
            let after = observable(&state);
            assert_ne!(before.0, after.0, "{edit:?} must change the game");
            assert!(after.2, "{edit:?} must leave unsaved edits");
            history.push((before, after, edit));
        }

        for (before, _, edit) in history.iter().rev() {
            assert!(state.can_undo());
            state.apply(Action::LastMove);
            state.apply(Action::Undo);
            assert_eq!(&observable(&state), before, "undoing {edit:?}");
        }
        assert!(!state.is_dirty(), "back at the saved content");

        for (_, after, edit) in &history {
            assert!(state.can_redo());
            state.apply(Action::FirstMove);
            state.apply(Action::Redo);
            assert_eq!(&observable(&state), after, "redoing {edit:?}");
        }
        assert_eq!(
            state.apply(Action::Redo),
            vec![Effect::ShowStatus("Nothing to redo.".to_owned())]
        );

        // The first move predates the save: undoing past the save leaves unsaved edits again.
        for _ in 0..=history.len() {
            state.apply(Action::Undo);
        }
        assert_eq!(state.tree().len(), 1);
        assert_eq!(state.store().file_path(), Some(Path::new("/tmp/old.pgn")));
        assert!(state.is_dirty());

        // The very first step was opening the file.
        state.apply(Action::Undo);
        assert_eq!(state.store().file_path(), None);
        assert!(!state.is_dirty());
        assert_eq!(
            state.apply(Action::Undo),
            vec![Effect::ShowStatus("Nothing to undo.".to_owned())]
        );
    }

    #[test]
    fn comment_typing_is_one_undo_step_until_navigation_or_save() {
        let mut state = AppState::new();
        state.apply(Action::PlaySanMove("e4".into()));
        let e4 = state.current_node_id();
        let type_text = |state: &mut AppState, texts: &[&str]| {
            for text in texts {
                state.apply(Action::SetComment((*text).to_owned()));
            }
        };
        let comment = |state: &AppState| state.tree().annotations(e4).expect("e4").comment.clone();

        type_text(&mut state, &["G", "Go", "Good"]);
        let save = state.apply(Action::SavePgnAs);
        type_text(&mut state, &["Good m", "Good move"]);
        state.apply(Action::PrevMove);
        state.apply(Action::NextMove);
        type_text(&mut state, &["Good move!"]);

        state.apply(Action::Undo);
        assert_eq!(comment(&state), "Good move");
        state.apply(Action::Undo);
        assert_eq!(comment(&state), "Good");
        assert!(state.is_dirty());

        // The save completes while its exact content is displayed again.
        state.apply(Action::PgnFileSaved {
            path: PathBuf::from("/tmp/good.pgn"),
            token: submitted_save_token(&save),
        });
        assert!(!state.is_dirty());
        state.apply(Action::Redo);
        assert_eq!(comment(&state), "Good move");
        assert!(state.is_dirty());
        state.apply(Action::Undo);
        state.apply(Action::Undo);
        assert_eq!(comment(&state), "");
        assert!(state.is_dirty());
    }

    #[test]
    fn undone_moves_never_lend_their_node_id_and_new_edits_drop_redo() {
        let mut state = AppState::new();
        state.apply(Action::PlaySanMove("e4".into()));
        let e4 = state.current_node_id();
        let effects = state.apply(Action::Undo);
        let root = state.tree().root();
        assert_eq!(state.current_node_id(), root);
        assert!(effects.contains(&Effect::PositionChanged(root)));

        state.apply(Action::PlaySanMove("d4".into()));
        assert_ne!(state.current_node_id(), e4);
        assert!(!state.tree().contains(e4));
        assert!(!state.can_redo());

        // Selecting an existing move is no edit and keeps the redo steps.
        state.apply(Action::PlaySanMove("d5".into()));
        state.apply(Action::Undo);
        state.apply(Action::PrevMove);
        state.apply(Action::PlaySanMove("d4".into()));
        assert!(state.can_redo());

        // Replacing the game is a step of its own, so it drops the redo steps as well.
        state.apply(Action::NewGame);
        assert!(state.can_undo() && !state.can_redo());
        assert!(!state.is_dirty());
    }

    #[test]
    fn undo_returns_to_the_edited_game_of_a_multi_game_file() {
        let mut state = AppState::new();
        state.apply(Action::PgnFileLoaded {
            path: PathBuf::from("/tmp/two.pgn"),
            games: vec![GameTree::new(), GameTree::new()],
            skipped: None,
        });
        state.apply(Action::PlaySanMove("e4".into()));
        state.apply(Action::SelectGame(1));
        state.apply(Action::PlaySanMove("d4".into()));

        let effects = state.apply(Action::Undo);
        assert_eq!(state.store().active_index(), 1);
        assert!(!effects.contains(&Effect::GameReplaced));

        // `NodeId`s are per game, so switching games must clear the analysis cache.
        let effects = state.apply(Action::Undo);
        assert_eq!(state.store().active_index(), 0);
        assert_eq!(state.tree().len(), 1);
        assert_eq!(effects.first(), Some(&Effect::GameReplaced));
        assert!(effects.contains(&Effect::ShowStatus("Undid move in game 1".into())));
        assert!(!state.is_dirty());

        state.apply(Action::Redo);
        state.apply(Action::Redo);
        assert_eq!(state.store().active_index(), 1);
        assert_eq!(state.tree().len(), 2);
    }

    #[test]
    fn undo_history_is_bounded_and_drops_the_oldest_steps() {
        let mut state = AppState::new();
        for step in 0..MAX_UNDO_STEPS + 5 {
            state.apply(Action::SetComment(format!("note {step}")));
            state.apply(Action::PrevMove); // ends the typing group
        }
        let mut undone = 0;
        while state.can_undo() {
            state.apply(Action::Undo);
            undone += 1;
        }
        assert_eq!(undone, MAX_UNDO_STEPS);
        assert_eq!(state.current_annotations().comment, "note 4");
        assert!(state.is_dirty());
    }

    /// Token carried by the single save effect in `effects`.
    fn submitted_save_token(effects: &[Effect]) -> SaveToken {
        match effects {
            [Effect::WritePgnFile { token, .. } | Effect::SavePgnDialog { token, .. }] => *token,
            other => panic!("expected one save effect, got {other:?}"),
        }
    }

    /// State with one unsaved move in a game opened from `/tmp/old.pgn`.
    fn edited_file_state() -> AppState {
        let mut state = AppState::new();
        state.apply(Action::PgnFileLoaded {
            path: PathBuf::from("/tmp/old.pgn"),
            games: vec![GameTree::new()],
            skipped: None,
        });
        state.apply(Action::PlaySanMove("e4".to_string()));
        assert!(state.is_dirty());
        state
    }

    /// Every way to replace the loaded games.
    fn replacements() -> Vec<Action> {
        vec![
            Action::NewGame,
            Action::PgnFileLoaded {
                path: PathBuf::from("/tmp/other.pgn"),
                games: vec![GameTree::new(), GameTree::new()],
                skipped: None,
            },
            Action::ApplySmartPaste("1. d4 d5 *".to_owned()),
            Action::ApplySmartPaste("8/8/8/4k3/8/8/4P3/4K3 w - - 0 1".to_owned()),
            Action::LoadSetupPosition {
                position: PositionState::from_fen(
                    "8/8/8/4k3/8/8/4P3/4K3 w - - 0 1",
                    CastlingMode::Standard,
                )
                .expect("valid FEN"),
                analyze: false,
                flipped: false,
                replaces: None,
            },
            Action::LinkImported(FetchedLink {
                link: ChessLink::LichessGame {
                    id: "abcdefgh".to_owned(),
                },
                games: vec![GameTree::new()],
                skipped: None,
                initial_game_index: 0,
                initial_node: None,
            }),
        ]
    }

    /// Everything of the loaded store that replacing it and undoing that must preserve.
    fn loaded_view(state: &AppState) -> (PgnStore, NodeId, bool, SaveToken) {
        (
            state.store().clone(),
            state.current_node_id(),
            state.is_dirty(),
            state.save_token(),
        )
    }

    #[test]
    fn every_game_replacement_can_be_undone_and_redone() {
        for replace in replacements() {
            let mut state = AppState::new();
            state.apply(Action::PgnFileLoaded {
                path: PathBuf::from("/tmp/two.pgn"),
                games: vec![GameTree::new(), GameTree::new()],
                skipped: None,
            });
            state.apply(Action::SelectGame(1));
            state.apply(Action::PlaySanMove("e4".into()));
            state.apply(Action::PlaySanMove("e5".into()));
            state.apply(Action::PrevMove);
            let before = loaded_view(&state);
            assert!(before.2, "{replace:?}");

            state.apply(replace.clone());
            state.apply(Action::CloseGamePicker);
            let after = loaded_view(&state);
            assert!(!after.2, "{replace:?}");
            assert_ne!(before.3.store_id, after.3.store_id, "{replace:?}");

            let effects = state.apply(Action::Undo);
            assert_eq!(loaded_view(&state), before, "undoing {replace:?}");
            assert_eq!(effects.first(), Some(&Effect::GameReplaced));
            assert!(effects.contains(&Effect::PositionChanged(before.1)));
            assert!(effects.contains(&Effect::ShowStatus("Back to two.pgn".into())));

            state.apply(Action::Redo);
            assert_eq!(loaded_view(&state), after, "redoing {replace:?}");

            // The edits made before the replacement are still there to undo, too.
            for _ in 0..3 {
                state.apply(Action::Undo);
            }
            assert_eq!(state.store().active_index(), 1);
            assert_eq!(state.tree().len(), 1);
            assert!(!state.is_dirty(), "{replace:?}");
        }
    }

    #[test]
    fn failed_replacements_add_no_undo_step() {
        let mut state = AppState::new();
        state.apply(Action::PgnFileLoaded {
            path: PathBuf::from("/tmp/empty.pgn"),
            games: Vec::new(),
            skipped: None,
        });
        state.apply(Action::ApplySmartPaste("not chess".into()));
        assert!(!state.can_undo());
    }

    #[test]
    fn late_save_of_a_replaced_game_reaches_it_through_undo() {
        for (save, saved_path) in [
            (Action::SavePgn, "/tmp/old.pgn"),
            (Action::SavePgnAs, "/tmp/copy.pgn"),
        ] {
            // Completing while the game is replaced, and completing after it was brought back.
            for undo_first in [false, true] {
                let mut state = edited_file_state();
                let token = submitted_save_token(&state.apply(save.clone()));
                state.apply(Action::NewGame);
                if undo_first {
                    state.apply(Action::Undo);
                }
                state.apply(Action::PgnFileSaved {
                    path: PathBuf::from(saved_path),
                    token,
                });
                if !undo_first {
                    assert_eq!(state.store().file_path(), None);
                    state.apply(Action::Undo);
                }
                assert_eq!(state.store().file_path(), Some(Path::new(saved_path)));
                assert!(!state.is_dirty(), "{save:?}, undo first: {undo_first}");
                state.apply(Action::Undo);
                assert!(state.is_dirty(), "the undone move is still in the file");
            }
        }
    }

    #[test]
    fn history_limits_never_drop_replaced_games_with_unsaved_edits() {
        let mut state = edited_file_state();
        state.apply(Action::NewGame);
        for step in 0..MAX_UNDO_STEPS + 5 {
            state.apply(Action::SetMoveNag(None));
            state.apply(Action::SetComment(format!("note {step}")));
        }
        let token = submitted_save_token(&state.apply(Action::SavePgnAs));
        state.apply(Action::PgnFileSaved {
            path: PathBuf::from("/tmp/notes.pgn"),
            token,
        });
        for _ in 0..MAX_REPLACED_GAMES + 5 {
            state.apply(Action::NewGame);
        }

        assert_eq!(state.unsaved_replaced_count(), 1);
        let mut steps = 0;
        while state.store().file_path() != Some(Path::new("/tmp/old.pgn")) {
            assert!(state.can_undo(), "the unsaved game must stay reachable");
            state.apply(Action::Undo);
            steps += 1;
        }
        // The saved game with the notes was dropped along with its edits.
        assert_eq!(steps, MAX_REPLACED_GAMES);
        assert!(state.is_dirty());
        assert_eq!(state.tree().to_pgn(), "1. e4 *");
    }

    /// `state` with `[general].confirm_unsaved` turned on.
    fn confirming(mut state: AppState) -> AppState {
        state.apply(Action::UpdatePreference(PreferenceUpdate::ConfirmUnsaved(
            true,
        )));
        state
    }

    #[test]
    fn closing_without_unsaved_changes_needs_no_prompt() {
        let close = vec![Effect::SyncClosePrompt, Effect::CloseWindow];
        let mut state = confirming(AppState::new());
        assert_eq!(state.apply(Action::RequestClose), close);

        // Undone edits and replaced games without edits are nothing to ask about.
        let mut state = confirming(edited_file_state());
        state.apply(Action::Undo);
        state.apply(Action::NewGame);
        assert_eq!(state.apply(Action::RequestClose), close);
        assert_eq!(state.close_prompt(), None);
    }

    #[test]
    fn closing_without_confirmation_only_waits_for_a_running_save() {
        let close = vec![Effect::SyncClosePrompt, Effect::CloseWindow];
        // Off by default: neither the displayed nor a replaced unsaved game is asked about.
        let mut state = edited_file_state();
        state.apply(Action::NewGame);
        state.apply(Action::PlaySanMove("d4".into()));
        assert!(state.is_dirty() && state.unsaved_replaced_count() == 1);
        assert_eq!(state.apply(Action::RequestClose), close);

        // A save of the displayed or an already replaced game must finish first.
        for replace in [false, true] {
            for succeeds in [false, true] {
                let mut state = edited_file_state();
                let token = submitted_save_token(&state.apply(Action::SavePgn));
                if replace {
                    state.apply(Action::NewGame);
                }
                state.set_save_in_flight(true);
                let effects = state.apply(Action::RequestClose);
                assert_eq!(effects, vec![Effect::SyncClosePrompt]);
                assert_eq!(state.close_prompt(), Some(ClosePrompt::Saving));

                state.set_save_in_flight(false);
                let effects = state.apply(if succeeds {
                    Action::PgnFileSaved {
                        path: PathBuf::from("/tmp/old.pgn"),
                        token,
                    }
                } else {
                    Action::FileIoFailed("disk full".into())
                });
                // A failed save keeps the window open, so the error is seen.
                assert_eq!(effects.contains(&Effect::CloseWindow), succeeds);
                assert_eq!(state.close_prompt(), None);
            }
        }
    }

    #[test]
    fn closing_with_unsaved_changes_saves_discards_or_stays() {
        let closes = |effects: &[Effect]| effects.contains(&Effect::CloseWindow);
        let saved = |token| Action::PgnFileSaved {
            path: PathBuf::from("/tmp/old.pgn"),
            token,
        };
        let asking = || {
            let mut state = confirming(edited_file_state());
            let effects = state.apply(Action::RequestClose);
            assert_eq!(effects, vec![Effect::SyncClosePrompt]);
            assert_eq!(state.close_prompt(), Some(ClosePrompt::UnsavedGame));
            assert!(state.modal_open());
            assert!(state.apply(Action::RequestClose).is_empty());
            state
        };
        let saving = || {
            let mut state = asking();
            let effects = state.apply(Action::SaveAndClose);
            assert_eq!(state.close_prompt(), Some(ClosePrompt::Saving));
            assert!(!closes(&effects), "must wait for the write");
            assert!(state.apply(Action::DiscardAndClose).is_empty());
            let token = submitted_save_token(&effects[..1]);
            (state, token)
        };

        let mut state = asking();
        assert!(closes(&state.apply(Action::DiscardAndClose)));

        for stay in [Action::CancelClose, Action::CancelInteraction] {
            let mut state = asking();
            assert_eq!(state.apply(stay), vec![Effect::SyncClosePrompt]);
            assert_eq!(state.close_prompt(), None);
            assert!(state.is_dirty());
        }

        let (mut state, token) = saving();
        assert!(closes(&state.apply(saved(token))));

        // A failed or cancelled save, or cancelling while waiting, keeps the window open.
        for abort in [
            Action::FileIoFailed("disk full".into()),
            Action::FileDialogCancelled,
            Action::CancelClose,
        ] {
            let (mut state, token) = saving();
            let effects = state.apply(abort.clone());
            assert!(effects.contains(&Effect::SyncClosePrompt), "{abort:?}");
            assert!(!closes(&effects), "{abort:?}");
            assert_eq!(state.close_prompt(), None, "{abort:?}");
            assert!(!closes(&state.apply(saved(token))), "{abort:?}");
        }

        // Edits newer than the save that completed: ask again instead of losing them.
        let mut state = confirming(edited_file_state());
        let old_token = submitted_save_token(&state.apply(Action::SavePgn));
        state.apply(Action::PlaySanMove("e5".into()));
        state.apply(Action::RequestClose);
        state.apply(Action::SaveAndClose);
        assert!(!closes(&state.apply(saved(old_token))));
        assert_eq!(state.close_prompt(), Some(ClosePrompt::UnsavedGame));

        // A save started before the prompt opened leaves nothing to ask about.
        let mut state = confirming(edited_file_state());
        let token = submitted_save_token(&state.apply(Action::SavePgn));
        state.apply(Action::RequestClose);
        assert!(closes(&state.apply(saved(token))));

        // Another game arriving (e.g. a finished link import) ends the question.
        let mut state = asking();
        state.apply(Action::NewGame);
        assert_eq!(state.close_prompt(), None);
    }

    #[test]
    fn closing_asks_about_unsaved_replaced_games_and_goes_back_to_the_latest() {
        let mut state = confirming(edited_file_state());
        state.apply(Action::NewGame);
        state.apply(Action::PlaySanMove("d4".into()));
        state.apply(Action::NewGame);
        state.apply(Action::ApplySmartPaste("1. c4 *".into()));
        assert_eq!(state.unsaved_replaced_count(), 2);

        state.apply(Action::RequestClose);
        assert_eq!(
            state.close_prompt(),
            Some(ClosePrompt::UnsavedReplacedGames)
        );
        assert!(state.apply(Action::SaveAndClose).is_empty());
        let effects = state.apply(Action::ReturnToUnsavedGame);
        assert!(effects.contains(&Effect::GameReplaced));
        assert_eq!(state.close_prompt(), None);
        assert_eq!(state.tree().to_pgn(), "1. d4 *");
        assert!(state.is_dirty());

        // Saving this one moves on to the older one instead of closing.
        state.apply(Action::RequestClose);
        let token = submitted_save_token(&state.apply(Action::SaveAndClose)[..1]);
        let effects = state.apply(Action::PgnFileSaved {
            path: PathBuf::from("/tmp/d4.pgn"),
            token,
        });
        assert!(!effects.contains(&Effect::CloseWindow));
        assert_eq!(
            state.close_prompt(),
            Some(ClosePrompt::UnsavedReplacedGames)
        );
        state.apply(Action::ReturnToUnsavedGame);
        assert_eq!(state.tree().to_pgn(), "1. e4 *");
        assert_eq!(state.store().file_path(), Some(Path::new("/tmp/old.pgn")));

        // Discarding covers every unsaved game.
        state.apply(Action::NewGame);
        state.apply(Action::RequestClose);
        let effects = state.apply(Action::DiscardAndClose);
        assert!(effects.contains(&Effect::CloseWindow));
    }

    #[test]
    fn save_completing_after_game_replacement_never_touches_the_new_game() {
        let replacements = [
            (Action::NewGame, None),
            (
                Action::PgnFileLoaded {
                    path: PathBuf::from("/tmp/other.pgn"),
                    games: vec![GameTree::new()],
                    skipped: None,
                },
                Some(Path::new("/tmp/other.pgn")),
            ),
            (Action::ApplySmartPaste("1. d4 d5 *".to_string()), None),
            (
                Action::ApplySmartPaste(
                    "r1bqkbnr/pppp1ppp/2n5/4p3/4P3/5N2/PPPP1PPP/RNBQKB1R w KQkq - 2 3".to_string(),
                ),
                None,
            ),
        ];

        for (save, saved_path) in [
            (Action::SavePgn, "/tmp/old.pgn"),
            (Action::SavePgnAs, "/tmp/copy.pgn"),
        ] {
            for (replace, expected_path) in &replacements {
                let context = format!("{save:?} then {replace:?}");
                let mut state = edited_file_state();
                let token = submitted_save_token(&state.apply(save.clone()));

                let replaced = state.apply(replace.clone());
                assert!(replaced.contains(&Effect::GameReplaced), "{context}");
                state.apply(Action::PlaySanMove("a3".to_string()));
                assert!(state.is_dirty(), "{context}");

                let effects = state.apply(Action::PgnFileSaved {
                    path: PathBuf::from(saved_path),
                    token,
                });
                let filename = saved_path.trim_start_matches("/tmp/");
                assert_eq!(
                    effects,
                    vec![
                        Effect::ShowStatus(format!("Saved previous game to {filename}")),
                        Effect::RememberRecentFile(PathBuf::from(saved_path)),
                    ],
                    "{context}"
                );
                assert_eq!(state.store().file_path(), *expected_path, "{context}");
                assert!(state.is_dirty(), "{context}");

                // The next Ctrl+S targets the new game's own file, or asks for one.
                match (state.apply(Action::SavePgn).as_slice(), expected_path) {
                    ([Effect::WritePgnFile { path, .. }], Some(expected)) => {
                        assert_eq!(path, expected, "{context}");
                    }
                    ([Effect::SavePgnDialog { .. }], None) => {}
                    (other, _) => panic!("{context}: unexpected save effects {other:?}"),
                }
            }
        }
    }

    #[test]
    fn save_completing_after_edits_to_the_same_store_keeps_path_and_stays_dirty() {
        for (save, saved_path) in [
            (Action::SavePgn, "/tmp/old.pgn"),
            (Action::SavePgnAs, "/tmp/copy.pgn"),
        ] {
            let mut state = edited_file_state();
            let token = submitted_save_token(&state.apply(save.clone()));
            state.apply(Action::PlaySanMove("e5".to_string()));

            state.apply(Action::PgnFileSaved {
                path: PathBuf::from(saved_path),
                token,
            });
            assert_eq!(state.store().file_path(), Some(Path::new(saved_path)));
            assert!(state.is_dirty(), "{save:?}: the later edit is not on disk");

            // Saving again writes the newer revision to the same file and clears `dirty`.
            let effects = state.apply(Action::SavePgn);
            assert!(matches!(
                effects.as_slice(),
                [Effect::WritePgnFile { path, .. }] if path == Path::new(saved_path)
            ));
            state.apply(Action::PgnFileSaved {
                path: PathBuf::from(saved_path),
                token: submitted_save_token(&effects),
            });
            assert!(!state.is_dirty());
        }
    }

    #[test]
    fn smart_paste_handles_fen_single_and_multi_pgn_urls_and_errors() {
        let mut state = AppState::new();
        assert_eq!(
            state.apply(Action::SmartPaste),
            vec![Effect::ReadClipboardForSmartPaste]
        );

        // Paste a FEN position -> replaces game, clears file path, emits Pasted FEN status.
        let fen = "r1bqkbnr/pppp1ppp/2n5/4p3/4P3/5N2/PPPP1PPP/RNBQKB1R w KQkq - 2 3";
        let effects = state.apply(Action::ApplySmartPaste(fen.to_string()));
        assert!(effects.contains(&Effect::GameReplaced));
        assert!(effects.contains(&Effect::ShowStatus("Pasted FEN".to_string())));
        assert_eq!(state.current_position().to_fen(), fen);
        assert_eq!(state.game_count(), 1);
        assert!(!state.game_picker_open());

        // Pasting a Lichess or Chess.com URL leaves current game untouched and emits FetchLink.
        let before_fen = state.current_position().to_fen();
        let url_effects = state.apply(Action::ApplySmartPaste(
            "https://lichess.org/AbCdEfGh1234".to_string(),
        ));
        assert_eq!(
            url_effects,
            vec![Effect::FetchLink(ChessLink::LichessGame {
                id: "AbCdEfGh".to_string(),
            })]
        );
        assert_eq!(state.current_position().to_fen(), before_fen);

        let chesscom_effects = state.apply(Action::ApplySmartPaste(
            "https://www.chess.com/game/live/123456789012".to_string(),
        ));
        assert_eq!(
            chesscom_effects,
            vec![Effect::FetchLink(ChessLink::ChessComGame {
                kind: crate::link_import::ChessComGameKind::Live,
                id: "123456789012".to_string(),
            })]
        );
        assert_eq!(state.current_position().to_fen(), before_fen);

        // Pasting an unsupported URL emits ShowError suggesting PGN paste and leaves game untouched.
        let bad_url_effects = state.apply(Action::ApplySmartPaste(
            "https://example.org/chess/game/42".to_string(),
        ));
        assert!(matches!(
            bad_url_effects.as_slice(),
            [Effect::ShowError(msg)] if msg.contains("example.org") && msg.contains("PGN")
        ));
        assert_eq!(state.current_position().to_fen(), before_fen);

        // Pasting garbage emits ShowError and leaves current position untouched.
        let err_effects = state.apply(Action::ApplySmartPaste("not chess data".to_string()));
        assert!(matches!(err_effects.as_slice(), [Effect::ShowError(_)]));
        assert_eq!(state.current_position().to_fen(), before_fen);

        // Pasting a multi-game PGN populates PgnStore and opens the game picker.
        let multi_pgn = "1. e4 e5 *\n\n1. d4 d5 *\n";
        let pgn_effects = state.apply(Action::ApplySmartPaste(multi_pgn.to_string()));
        assert!(pgn_effects.contains(&Effect::GameReplaced));
        assert!(pgn_effects.contains(&Effect::ShowStatus("Pasted PGN (2 games)".to_string())));
        assert_eq!(state.game_count(), 2);
        assert_eq!(state.store().file_path(), None);
        assert!(state.game_picker_open());
    }

    #[test]
    fn pasted_text_opens_its_positions_and_says_what_is_missing() {
        let mut state = AppState::new();
        let mut paste = |text: &str| {
            let effects = state.apply(Action::ApplySmartPaste(text.to_owned()));
            assert!(effects.contains(&Effect::GameReplaced), "{text}");
            let titles: Vec<_> = state.store().summaries();
            let titles: Vec<_> = titles.into_iter().map(|game| game.title).collect();
            assert_eq!(state.game_picker_open(), titles.len() > 1);
            (effects.last().cloned(), titles)
        };
        let status = |message: &str| Some(Effect::ShowStatus(message.to_owned()));
        const KINGS: &str = "8/8/8/4k3/8/8/4P3/4K3";

        let (message, titles) = paste(&format!("Look: {KINGS} b - - 0 1"));
        assert_eq!(message, status("Pasted position"));
        assert_eq!(titles, ["Position 1, Black to move"]);
        let (message, _) = paste(KINGS);
        assert_eq!(
            message,
            status("Pasted position — side to move not given, assuming White")
        );
        let (message, titles) = paste(&format!("{KINGS} b\n{}\n", KINGS.replace("4P3", "3P4")));
        assert_eq!(
            message,
            status("Pasted 2 positions — side to move not given for 1 of them, assuming White")
        );
        assert_eq!(
            titles,
            ["Position 1, Black to move", "Position 2, White to move"]
        );
        let (message, titles) = paste("position startpos moves e2e4 e2e4");
        assert_eq!(
            message,
            Some(Effect::ShowError(
                "Pasted position — stopped at e2e4: not a legal move".to_owned()
            ))
        );
        assert_eq!(titles, ["Game 1"]);
    }

    #[test]
    fn link_import_dialog_validation_and_fetched_single_and_study_games() {
        let mut state = AppState::new();
        assert!(!state.link_import_open());
        assert!(!state.modal_open());

        // Open dialog via File -> Import from Link...
        assert_eq!(
            state.apply(Action::OpenLinkImport),
            vec![Effect::SyncLinkImportDialog]
        );
        assert!(state.link_import_open());
        assert!(state.modal_open());

        // Invalid submission keeps dialog open and reports a dialog error suggesting PGN paste.
        let invalid = state.apply(Action::ImportLink("https://lichess.org/training".into()));
        assert!(matches!(
            invalid.as_slice(),
            [Effect::ShowLinkImportError(msg)] if msg.contains("PGN")
        ));
        assert!(state.link_import_open());

        // Esc closes the link import dialog.
        assert_eq!(
            state.apply(Action::CancelInteraction),
            vec![Effect::SyncLinkImportDialog]
        );
        assert!(!state.link_import_open());
        assert!(!state.modal_open());

        // Valid submission closes dialog and emits FetchLink.
        state.apply(Action::OpenLinkImport);
        let submit = state.apply(Action::ImportLink(
            "https://lichess.org/study/XyZ98765/ChApTeR2".into(),
        ));
        assert_eq!(
            submit,
            vec![
                Effect::SyncLinkImportDialog,
                Effect::FetchLink(ChessLink::LichessStudy {
                    study_id: "XyZ98765".to_string(),
                    chapter_id: Some("ChApTeR2".to_string()),
                }),
            ]
        );
        assert!(!state.link_import_open());

        // Cancel emits CancelLinkImport.
        assert_eq!(
            state.apply(Action::CancelLinkImport),
            vec![Effect::CancelLinkImport]
        );

        // Linked study chapter loads all chapters, selects `initial_game_index`, and keeps picker closed.
        let chapter_games =
            luft_core::parse_pgn_games("1. e4 e5 *\n\n1. d4 d5 *\n").expect("two chapters");
        let chapter_effects = state.apply(Action::LinkImported(FetchedLink {
            link: ChessLink::LichessStudy {
                study_id: "XyZ98765".to_string(),
                chapter_id: Some("ChApTeR2".to_string()),
            },
            games: chapter_games,
            skipped: None,
            initial_game_index: 1,
            initial_node: None,
        }));
        assert!(chapter_effects.contains(&Effect::GameReplaced));
        assert!(chapter_effects.contains(&Effect::ShowStatus(
            "Imported Lichess study XyZ98765 (chapter 2/2)".to_string()
        )));
        assert_eq!(state.game_count(), 2);
        assert_eq!(state.store().active_index(), 1);
        assert!(!state.game_picker_open());

        // Whole study without chapter ID opens the game picker so the user can pick a chapter.
        let study_games =
            luft_core::parse_pgn_games("1. c4 e5 *\n\n1. Nf3 d5 *\n").expect("two chapters");
        let study_effects = state.apply(Action::LinkImported(FetchedLink {
            link: ChessLink::LichessStudy {
                study_id: "XyZ98765".to_string(),
                chapter_id: None,
            },
            games: study_games,
            skipped: None,
            initial_game_index: 0,
            initial_node: None,
        }));
        assert!(study_effects.contains(&Effect::ShowStatus(
            "Imported Lichess study XyZ98765 (2 chapters)".to_string()
        )));
        assert_eq!(state.store().active_index(), 0);
        assert!(state.game_picker_open());

        // Failed import reports error without altering the active game.
        let before = state.tree().to_pgn();
        let fail_effects = state.apply(Action::LinkImportFailed(
            "Request to Lichess timed out — try again or paste the PGN instead".to_string(),
        ));
        assert!(matches!(fail_effects.as_slice(), [Effect::ShowError(_)]));
        assert_eq!(state.tree().to_pgn(), before);
    }

    #[test]
    fn positions_and_puzzles_from_links_open_from_the_right_side() {
        const LINK: &str = "https://lichess.org/analysis/8/8/8/4k3/8/8/4P3/4K3_w_-_-_0_1";
        let mut state = AppState::new();
        let effects = state.apply(Action::ApplySmartPaste(format!("{LINK}?color=black")));
        assert_eq!(
            effects.last(),
            Some(&Effect::ShowStatus("Pasted position".to_owned()))
        );
        assert!(state.board_flipped());
        // Without a side in the link, the board stays as it is, as for a pasted FEN.
        state.apply(Action::ApplySmartPaste(LINK.to_owned()));
        assert!(state.board_flipped());

        // The dialog opens the same links.
        state.apply(Action::OpenLinkImport);
        let effects = state.apply(Action::ImportLink(format!("{LINK}?color=white")));
        assert!(effects.contains(&Effect::GameReplaced));
        assert!(!state.link_import_open() && !state.board_flipped());
        state.apply(Action::OpenLinkImport);
        let effects = state.apply(Action::ImportLink("https://example.org/a.png".to_owned()));
        assert!(matches!(
            effects.as_slice(),
            [Effect::SyncLinkImportDialog, Effect::FetchPicture(picture)]
                if picture.host == "example.org"
        ));
        assert!(!state.link_import_open());

        // A puzzle opens where it starts, with the side that has to find the move at the bottom.
        let mut game = GameTree::new();
        let start = game.add_san_move(game.root(), "e4").expect("e4");
        game.add_san_move(start, "e5").expect("e5");
        let id = "SzQDy".to_owned();
        let effects = state.apply(Action::LinkImported(FetchedLink {
            link: ChessLink::LichessPuzzle { id },
            games: vec![game],
            skipped: None,
            initial_game_index: 0,
            initial_node: Some(start),
        }));
        assert_eq!(state.current_node_id(), start);
        assert!(effects.contains(&Effect::PositionChanged(start)));
        assert!(state.board_flipped());
        assert_eq!(
            effects.last(),
            Some(&Effect::ShowStatus(
                "Imported Lichess puzzle SzQDy — Black to move, the solution is in the move list"
                    .to_owned()
            ))
        );
    }

    #[test]
    fn engine_lines_play_through_the_tree_reusing_existing_moves() {
        let mut state = AppState::new();
        let root = state.current_node_id();
        state.apply(Action::PlaySanMove("e4".to_string()));
        let e4 = state.current_node_id();
        state.apply(Action::SelectNode(root));
        state.apply(Action::ClickSquare(Square::G1));

        let line =
            |moves: &[&str]| Action::PlayUciLine(moves.iter().map(|m| (*m).to_owned()).collect());
        let effects = state.apply(line(&["e2e4", "e7e5", "g1f3"]));
        let nf3 = state.current_node_id();
        assert_eq!(
            effects,
            vec![
                Effect::PositionChanged(nf3),
                Effect::SyncBoard,
                Effect::SyncMoveList
            ]
        );
        assert_eq!(state.selected_square(), None);
        assert_eq!(state.tree().len(), 4, "e4 is reused, e5 and Nf3 are added");
        let parent = |id| state.tree().parent(id).ok().flatten().expect("parent");
        assert_eq!(parent(parent(nf3)), e4);

        // An illegal move stops the line there and reports it.
        state.apply(Action::SelectNode(root));
        let effects = state.apply(line(&["d2d4", "e2e5"]));
        let d4 = state.current_node_id();
        assert_eq!(effects.first(), Some(&Effect::PositionChanged(d4)));
        assert!(matches!(effects.last(), Some(Effect::ShowError(_))));
        assert!(state.apply(line(&[])).is_empty());

        // Ranked engine lines are resolved by the UI shell.
        assert_eq!(
            state.apply(Action::PlayEngineLine(2)),
            vec![Effect::PlayEngineLine(2)]
        );
    }

    #[test]
    fn config_defaults_and_preference_updates_stay_distinct_from_session_view_toggles() {
        let mut cfg = AppConfig::default();
        cfg.general.score_pov = ScorePov::SideToMove;
        cfg.general.eval_bar = EvalBarPlacement::Hidden;
        cfg.analysis.show_arrows = false;
        cfg.analysis.arrow_label = ArrowLabel::Winrate;
        cfg.analysis.show_next_move_arrow = true;
        cfg.analysis.show_lc0_stats = true;

        let mut state = AppState::new();
        state.apply_config(&cfg);
        assert_eq!(state.general_config().score_pov, ScorePov::SideToMove);
        assert!(!state.show_eval_bar());
        assert_eq!(state.eval_bar_side(), EvalBarSide::Left);
        assert!(!state.analysis_config().show_arrows);
        assert_eq!(state.analysis_config().arrow_label, ArrowLabel::Winrate);
        assert!(state.analysis_config().show_next_move_arrow);
        assert!(state.analysis_config().show_lc0_stats);

        // Session-only toggles never emit PersistPreference.
        assert_eq!(state.apply(Action::ToggleArrows), vec![Effect::SyncBoard]);
        assert_eq!(state.apply(Action::ToggleEvalBar), vec![Effect::SyncBoard]);
        assert_eq!(
            state.apply(Action::ToggleEngineStats),
            vec![Effect::SyncAnalysisView]
        );
        assert_eq!(
            state.apply(Action::OpenPreferences),
            vec![Effect::OpenPreferences]
        );

        // Preference updates emit PersistPreference plus the right UI/engine effects.
        assert_eq!(
            state.apply(Action::UpdatePreference(PreferenceUpdate::ScorePov(
                ScorePov::White
            ))),
            vec![
                Effect::PersistPreference(PreferenceUpdate::ScorePov(ScorePov::White)),
                Effect::SyncBoard,
                Effect::SyncAnalysisView,
            ]
        );
        assert_eq!(state.general_config().score_pov, ScorePov::White);

        assert_eq!(
            state.apply(Action::UpdatePreference(PreferenceUpdate::EvalBar(
                EvalBarPlacement::Right
            ))),
            vec![
                Effect::PersistPreference(PreferenceUpdate::EvalBar(EvalBarPlacement::Right)),
                Effect::SyncBoard,
            ]
        );
        assert!(state.show_eval_bar());
        assert_eq!(state.eval_bar_side(), EvalBarSide::Right);

        // Hiding via Preferences keeps the last side so pressing B later restores it.
        state.apply(Action::UpdatePreference(PreferenceUpdate::EvalBar(
            EvalBarPlacement::Hidden,
        )));
        assert!(!state.show_eval_bar());
        assert_eq!(state.eval_bar_side(), EvalBarSide::Right);

        assert_eq!(
            state.apply(Action::UpdatePreference(
                PreferenceUpdate::DefaultNodeLimit(Some(2_000_000))
            )),
            vec![
                Effect::PersistPreference(PreferenceUpdate::DefaultNodeLimit(Some(2_000_000))),
                Effect::SyncAnalysis,
            ]
        );
    }

    #[test]
    fn drawings_edited_alongside_comments_and_tags_round_trip_through_copy_save_and_paste() {
        let initial_pgn = "\
[Event \"Drawing Round-Trip\"]
[Result \"*\"]

{ [%csl Ge4] Root intro. }
1. e4 { [%eval 0.20] [%clk 0:10:00] [%cal Ge2e4] [%emt 0:00:01] Strong centre. }
1... e5 { [%csl Rd5] [%cal Rc7c5] Keep prose intact. } *";

        let mut state = AppState::new();
        state.apply(Action::ApplySmartPaste(initial_pgn.to_string()));
        assert!(!state.is_dirty());

        // Root node: loaded circle on e4; add an arrow and another circle.
        assert_eq!(
            state.current_annotations().drawings,
            vec![BoardDrawing::Circle {
                color: DrawingColor::Green,
                square: Square::E4,
            }]
        );
        state.apply(Action::ToggleDrawing(BoardDrawing::Arrow {
            color: DrawingColor::Blue,
            from: Square::G1,
            to: Square::F3,
        }));
        state.apply(Action::ToggleDrawing(BoardDrawing::Circle {
            color: DrawingColor::Yellow,
            square: Square::D4,
        }));
        assert!(state.is_dirty());

        // Move 1. e4: recolour existing e2->e4 arrow from Green to Red, add a circle, and update prose.
        state.apply(Action::NextMove);
        state.apply(Action::ToggleDrawing(BoardDrawing::Arrow {
            color: DrawingColor::Red,
            from: Square::E2,
            to: Square::E4,
        }));
        state.apply(Action::ToggleDrawing(BoardDrawing::Circle {
            color: DrawingColor::Green,
            square: Square::F7,
        }));
        state.apply(Action::SetComment("Updated prose note.".to_string()));

        // Move 1... e5: clear all drawings while preserving prose.
        state.apply(Action::NextMove);
        state.apply(Action::ClearDrawings);

        // Export via CopyPgn and SavePgn, verifying both produce the same annotated PGN.
        let copied_pgn = match state.apply(Action::CopyPgn).as_slice() {
            [Effect::CopyToClipboard(pgn)] => pgn.clone(),
            other => panic!("expected CopyToClipboard, got {other:?}"),
        };
        let saved_pgn = match state.apply(Action::SavePgn).as_slice() {
            [Effect::SavePgnDialog { contents, .. }] => contents.clone(),
            other => panic!("expected SavePgnDialog, got {other:?}"),
        };
        assert_eq!(copied_pgn, saved_pgn);
        assert!(copied_pgn.contains("{ [%csl Ge4,Yd4] [%cal Bg1f3] Root intro. }"));
        assert!(copied_pgn.contains(
            "{ [%eval 0.20] [%clk 0:10:00] [%cal Re2e4] [%csl Gf7] [%emt 0:00:01] Updated prose note. }"
        ));
        assert!(copied_pgn.contains("1... e5 { Keep prose intact. }"));
        assert!(!copied_pgn.contains("Rd5"));
        assert!(!copied_pgn.contains("Rc7c5"));

        // Re-import via Smart Paste and verify every node's drawings, prose, and tags survived.
        let mut reloaded = AppState::new();
        reloaded.apply(Action::ApplySmartPaste(copied_pgn));
        let root_ann = reloaded.current_annotations();
        assert_eq!(root_ann.comment, "Root intro.");
        assert_eq!(
            root_ann.drawings,
            vec![
                BoardDrawing::Circle {
                    color: DrawingColor::Green,
                    square: Square::E4,
                },
                BoardDrawing::Circle {
                    color: DrawingColor::Yellow,
                    square: Square::D4,
                },
                BoardDrawing::Arrow {
                    color: DrawingColor::Blue,
                    from: Square::G1,
                    to: Square::F3,
                },
            ]
        );

        reloaded.apply(Action::NextMove);
        let e4_ann = reloaded.current_annotations();
        assert_eq!(e4_ann.eval.as_deref(), Some("0.20"));
        assert_eq!(e4_ann.clock.as_deref(), Some("0:10:00"));
        assert_eq!(
            e4_ann.extra_commands,
            vec![luft_core::CommentCommand::new("emt", "0:00:01")]
        );
        assert_eq!(e4_ann.comment, "Updated prose note.");
        assert_eq!(
            e4_ann.drawings,
            vec![
                BoardDrawing::Arrow {
                    color: DrawingColor::Red,
                    from: Square::E2,
                    to: Square::E4,
                },
                BoardDrawing::Circle {
                    color: DrawingColor::Green,
                    square: Square::F7,
                },
            ]
        );

        reloaded.apply(Action::NextMove);
        let e5_ann = reloaded.current_annotations();
        assert!(e5_ann.drawings.is_empty());
        assert_eq!(e5_ann.comment, "Keep prose intact.");
    }

    #[test]
    fn game_analysis_dialog_toggle_and_remove_auto_annotations_preserves_user_edits() {
        use luft_core::{AutoAnnotateOptions, Eval, PositionAnalysis, Score};
        use luft_engine::{BatchOptions, BatchPlan};

        let mut state = AppState::new();
        assert!(!state.game_analysis_open());
        assert!(!state.has_auto_annotations());

        assert_eq!(
            state.apply(Action::OpenGameAnalysis),
            vec![Effect::SyncGameAnalysisDialog]
        );
        assert!(state.game_analysis_open());
        assert!(state.modal_open());

        // Esc closes the Whole-Game Analysis dialog.
        assert_eq!(
            state.apply(Action::CancelInteraction),
            vec![Effect::SyncGameAnalysisDialog]
        );
        assert!(!state.game_analysis_open());

        // Removing when none exist reports cleanly without dirtying the game.
        let noop = state.apply(Action::RemoveAutoAnnotations);
        assert_eq!(
            noop,
            vec![Effect::ShowStatus(
                "No auto-annotations to remove.".to_owned()
            )]
        );

        // Build 1. f3 e5 2. g4 (blunder) and annotate via BatchAnnotationTracker + user note.
        state.apply(Action::PlaySanMove("f3".to_owned()));
        state.apply(Action::PlaySanMove("e5".to_owned()));
        let e5 = state.current_node_id();
        state.apply(Action::PlaySanMove("g4".to_owned()));
        let g4 = state.current_node_id();
        state.apply(Action::SetComment("My manual note.".to_owned()));

        let plan = BatchPlan::for_main_line(
            state.tree(),
            &BatchOptions::default(),
            luft_core::EngineKind::AlphaBeta,
        )
        .expect("plan");
        let mut tracker = BatchAnnotationTracker::new(plan, AutoAnnotateOptions::default());
        let fake_search = {
            let mut m = luft_engine::SearchMachine::new(luft_engine::SearchConfig::default());
            let t = GameTree::new();
            m.set_desired(
                luft_engine::SearchRequest::for_node(
                    &t,
                    t.root(),
                    luft_engine::SearchLimit::Infinite,
                )
                .expect("root"),
            );
            m.handle_event(&luft_engine::EngineEvent::Ready {
                identity: luft_engine::EngineIdentity {
                    pid: 1,
                    name: None,
                    author: None,
                    kind: luft_core::EngineKind::AlphaBeta,
                    options: Vec::new(),
                    show_hidden: false,
                    skipped_options: Vec::new(),
                },
            })
            .into_iter()
            .find_map(|a| match a {
                luft_engine::SearchAction::Started { search, .. } => Some(search),
                _ => None,
            })
            .expect("search")
        };

        let res = |node, score, pv: &[&str]| BatchPositionResult {
            node,
            search: fake_search,
            analysis: Some(PositionAnalysis {
                eval: Eval {
                    score: Some(score),
                    ..Eval::default()
                },
                best_pv: pv.iter().map(|s| (*s).to_owned()).collect(),
            }),
            best_move: pv.first().map(|s| (*s).to_owned()),
            depth: Some(12),
            nodes: Some(10_000),
        };

        let unannotated = observable(&state);
        state.begin_batch_run();
        state.apply_batch_position(
            &mut tracker,
            &res(
                g4,
                Score::Mate {
                    winner: Color::Black,
                    moves: 1,
                },
                &["d8h4"],
            ),
        );
        let upd = state.apply_batch_position(&mut tracker, &res(e5, Score::Cp(-20), &["d2d4"]));
        assert!(upd.tree_changed);
        assert!(state.has_auto_annotations());

        // Undo waits for the run to end, then reverts all of its annotations in one step.
        let annotated = observable(&state);
        assert!(!state.can_undo());
        assert!(matches!(
            state.apply(Action::Undo).as_slice(),
            [Effect::ShowStatus(msg)] if msg.contains("Stop the whole-game analysis")
        ));
        assert_eq!(observable(&state), annotated);
        state.end_batch_run();
        state.apply(Action::Undo);
        assert_eq!(observable(&state), unannotated);
        state.apply(Action::Redo);
        assert_eq!(observable(&state), annotated);

        // Move the cursor inside the auto-generated best-line sibling (`2. d4`) before stripping!
        let auto_var_node = state.tree().node(e5).expect("e5").children()[1];
        assert!(state.follow_batch_node(auto_var_node));
        assert_eq!(state.current_node_id(), auto_var_node);

        let strip_effects = state.apply(Action::RemoveAutoAnnotations);
        assert!(!state.has_auto_annotations());
        // Cursor safely fell back to surviving main-line ancestor (`e5`).
        assert_eq!(state.current_node_id(), e5);
        assert!(strip_effects.contains(&Effect::PositionChanged(e5)));
        assert!(strip_effects.contains(&Effect::SyncBoard));
        assert!(strip_effects.contains(&Effect::SyncMoveList));
        // User manual comment on `g4` survived intact while auto NAG/eval/note/variation vanished.
        let g4_ann = state.tree().node(g4).expect("g4").annotations();
        assert_eq!(g4_ann.comment, "My manual note.");
        assert_eq!(g4_ann.eval, None);
        assert_eq!(g4_ann.move_nag(), None);
        assert_eq!(state.tree().node(e5).expect("e5").children().len(), 1);

        // Undoing the removal brings the annotations and the cursor inside them back.
        state.apply(Action::Undo);
        assert_eq!(state.current_node_id(), auto_var_node);
        assert_eq!(state.tree().to_pgn(), annotated.0);
        state.apply(Action::Redo);
        assert_eq!(state.current_node_id(), e5);
        assert!(!state.has_auto_annotations());
    }

    #[test]
    fn engine_io_log_toggles_and_about_dialog_lifecycle() {
        let mut state = AppState::new();
        assert!(!state.engine_io_logging());
        assert!(!state.about_open());
        assert!(!state.modal_open());

        assert_eq!(
            state.apply(Action::ToggleEngineIoLog),
            vec![Effect::SyncEngineIoLog]
        );
        assert!(state.engine_io_logging());
        assert_eq!(state.apply(Action::SetEngineIoLog(true)), Vec::new());
        assert_eq!(
            state.apply(Action::SetEngineIoLog(false)),
            vec![Effect::SyncEngineIoLog]
        );
        assert!(!state.engine_io_logging());
        assert_eq!(
            state.apply(Action::OpenEngineIoLog),
            vec![Effect::OpenEngineIoLog]
        );

        assert_eq!(state.apply(Action::OpenAbout), vec![Effect::SyncAbout]);
        assert!(state.about_open());
        assert!(state.modal_open());
        // Other modals cannot open while About is open.
        assert_eq!(state.apply(Action::ToggleShortcutHelp), Vec::new());
        // Esc (`CancelInteraction`) closes About cleanly.
        assert_eq!(
            state.apply(Action::CancelInteraction),
            vec![Effect::SyncAbout]
        );
        assert!(!state.about_open());
        assert!(!state.modal_open());
    }

    #[test]
    fn open_board_editor_emits_effect_without_disrupting_game_or_analysis() {
        let mut state = AppState::new();
        let _ = state.apply(Action::PlaySanMove("e4".to_owned()));
        let _ = state.apply(Action::SetAnalysis(true));
        let pos_before = state.current_position().clone();
        let node_before = state.current_node_id();

        assert_eq!(
            state.apply(Action::OpenBoardEditor),
            vec![Effect::OpenBoardEditor]
        );
        assert_eq!(state.current_position(), &pos_before);
        assert_eq!(state.current_node_id(), node_before);
        assert!(state.analysis_enabled());
    }

    #[test]
    fn load_setup_position_replaces_game_and_controls_analysis_state() {
        let mut state = AppState::new();
        let _ = state.apply(Action::PlaySanMove("e4".to_owned()));
        let _ = state.apply(Action::SetAnalysis(true));
        assert!(state.analysis_enabled());

        // "Load Position" replaces the game with the custom position and stops analysis.
        let puzzle =
            PositionState::from_fen("4k3/8/8/8/8/8/3Q4/4K3 w - - 0 1", CastlingMode::Standard)
                .expect("puzzle fen");
        let effects = state.apply(Action::LoadSetupPosition {
            position: puzzle.clone(),
            analyze: false,
            flipped: true,
            replaces: None,
        });
        assert!(effects.contains(&Effect::GameReplaced));
        assert!(effects.contains(&Effect::SyncAnalysis));
        assert!(effects.contains(&Effect::ShowStatus("Loaded position".to_owned())));
        assert_eq!(state.current_position(), &puzzle);
        assert!(!state.analysis_enabled());
        assert!(state.board_flipped());
        assert!(!state.is_dirty());

        // "Load & Analyze" on a Chess960 position replaces the game, starts analysis, and syncs flip.
        let pos960 = luft_core::PositionDraft::chess960(0)
            .expect("sp 0")
            .validate()
            .expect("valid sp 0");
        let effects = state.apply(Action::LoadSetupPosition {
            position: pos960.clone(),
            analyze: true,
            flipped: false,
            replaces: None,
        });
        assert!(effects.contains(&Effect::GameReplaced));
        assert!(effects.contains(&Effect::SyncAnalysis));
        assert!(effects.contains(&Effect::ShowStatus(
            "Loaded Chess960 position — analyzing".to_owned()
        )));
        assert_eq!(state.current_position(), &pos960);
        assert_eq!(state.tree().castling_mode(), CastlingMode::Chess960);
        assert!(state.analysis_enabled());
        assert!(!state.board_flipped());
    }

    #[test]
    fn image_import_and_smart_paste_image_actions_emit_expected_effects() {
        let mut state = AppState::new();

        assert_eq!(
            state.apply(Action::ImportImage),
            vec![Effect::OpenImageDialog { initial_dir: None }]
        );

        assert_eq!(
            state.apply(Action::ApplySmartPaste(
                "/home/user/Screenshots/chess_board.png".to_owned()
            )),
            vec![Effect::RecognizeImageFile(PathBuf::from(
                "/home/user/Screenshots/chess_board.png"
            ))]
        );

        assert_eq!(
            state.apply(Action::ApplySmartPaste(
                "file:///tmp/my%20diagram.webp".to_owned()
            )),
            vec![Effect::RecognizeImageFile(PathBuf::from(
                "/tmp/my diagram.webp"
            ))]
        );

        let img = Arc::new(
            RgbaImage::from_rgba(2, 2, vec![128u8; 16]).expect("valid 2x2 RGBA test image"),
        );
        assert_eq!(
            state.apply(Action::RecognizeClipboardImage(Arc::clone(&img))),
            vec![Effect::RecognizeClipboardImage(img)]
        );

        assert_eq!(
            state.apply(Action::CancelImageRecognition),
            vec![Effect::CancelImageRecognition]
        );

        assert_eq!(
            state.apply(Action::ImageRecognitionFailed(
                "No chessboard detected".to_owned()
            )),
            vec![Effect::ShowError("No chessboard detected".to_owned())]
        );

        let img2 = Arc::new(
            RgbaImage::from_rgba(64, 64, vec![90u8; 64 * 64 * 4]).expect("valid 64x64 RGBA"),
        );
        let source = VisionImageSource::Clipboard;
        assert_eq!(
            state.apply(Action::ImageBoardNotFound {
                source: source.clone(),
                image: Arc::clone(&img2),
                error: "No chessboard detected in clipboard image".to_owned(),
            }),
            vec![
                Effect::OpenBoardEditorForCrop {
                    source: source.clone(),
                    image: Arc::clone(&img2),
                    error: "No chessboard detected in clipboard image".to_owned(),
                },
                Effect::ShowStatus(
                    "No chessboard auto-detected in clipboard image — drag a crop box in Board Editor"
                        .to_owned()
                ),
            ]
        );

        let rect = BoardRect {
            x: 8,
            y: 8,
            width: 48,
            height: 48,
        };
        assert_eq!(
            state.apply(Action::RecognizeImageCrop {
                source: source.clone(),
                image: Arc::clone(&img2),
                rect,
            }),
            vec![Effect::RecognizeImageCrop {
                source,
                image: img2,
                rect,
            }]
        );
    }

    #[test]
    fn fast_image_paste_loads_high_confidence_directly_and_falls_back_to_editor_otherwise() {
        let make_result = |fen: &str,
                           orientation: BoardOrientation,
                           ambiguous: bool,
                           sq_conf: f32,
                           low_sq: Option<Square>| {
            let draft =
                PositionDraft::from_fen_smart(fen, CastlingMode::Standard).expect("valid fen");
            let squares: Box<[SquareRecognition; 64]> = Box::new(std::array::from_fn(|i| {
                let sq = Square::ALL[i];
                let cls = PieceClass::from_piece(draft.piece_at(sq));
                let is_low = low_sq == Some(sq);
                let conf = if is_low { 0.65 } else { sq_conf };
                SquareRecognition {
                    square: sq,
                    raw_class: cls,
                    raw_confidence: conf,
                    final_class: cls,
                    confidence: conf,
                    margin: 0.9,
                    repaired: false,
                    repair_reason: None,
                    low_confidence: is_low,
                }
            }));
            let overall = if low_sq.is_some() { 0.84 } else { sq_conf };
            Box::new(RecognitionResult {
                draft,
                orientation: OrientationEstimate {
                    orientation,
                    white_bottom_score: if orientation == BoardOrientation::WhiteBottom {
                        9.0
                    } else {
                        0.5
                    },
                    black_bottom_score: if orientation == BoardOrientation::BlackBottom {
                        9.0
                    } else {
                        0.5
                    },
                    confidence: if ambiguous { 0.55 } else { 0.99 },
                    ambiguous,
                },
                side_to_move: SideToMoveInference::AssumedFromBottom(luft_core::Color::White),
                light_on_right: true,
                squares,
                overall_confidence: overall,
                localization: None,
                board_rect: None,
            })
        };

        let img = Arc::new(RgbaImage::from_rgba(2, 2, vec![128u8; 16]).expect("rgba"));
        let target_fen = "rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR w KQkq - 0 1";

        // 1. With `fast_image_paste` off, even a 99% result opens Board Editor.
        let mut state = AppState::new();
        assert!(state.general.fast_image_paste);
        state.apply(Action::UpdatePreference(PreferenceUpdate::FastImagePaste(
            false,
        )));
        let start_fen = state.current_position().to_fen();
        let high_res = make_result(target_fen, BoardOrientation::BlackBottom, false, 0.99, None);
        let effects = state.apply(Action::ImageRecognitionCompleted {
            source: VisionImageSource::Clipboard,
            image: Arc::clone(&img),
            result: high_res.clone(),
            allow_fast_paste: true,
        });
        assert!(
            effects
                .iter()
                .any(|e| matches!(e, Effect::OpenRecognizedPosition { .. })),
            "fast_image_paste=false must open Board Editor"
        );
        assert_eq!(state.current_position().to_fen(), start_fen);

        // 2. Enable fast_image_paste via PreferenceUpdate: high-confidence paste loads directly
        //    onto the main board and preserves Black-bottom orientation without opening editor.
        state.apply(Action::UpdatePreference(PreferenceUpdate::FastImagePaste(
            true,
        )));
        let effects = state.apply(Action::ImageRecognitionCompleted {
            source: VisionImageSource::Clipboard,
            image: Arc::clone(&img),
            result: high_res.clone(),
            allow_fast_paste: true,
        });
        assert!(
            !effects
                .iter()
                .any(|e| matches!(e, Effect::OpenRecognizedPosition { .. })),
            "fast_image_paste=true with high confidence must skip Board Editor"
        );
        assert!(effects.iter().any(|e| matches!(e, Effect::GameReplaced)));
        assert_eq!(state.current_position().to_fen(), target_fen);
        assert!(state.board_flipped());

        // 3. Low-confidence square falls back to Board Editor even with fast_image_paste=true.
        let low_res = make_result(
            "4k3/8/8/8/3Q4/8/8/4K3 w - - 0 1",
            BoardOrientation::WhiteBottom,
            false,
            0.99,
            Some(Square::D4),
        );
        let effects = state.apply(Action::ImageRecognitionCompleted {
            source: VisionImageSource::Clipboard,
            image: Arc::clone(&img),
            result: low_res,
            allow_fast_paste: true,
        });
        assert!(
            effects
                .iter()
                .any(|e| matches!(e, Effect::OpenRecognizedPosition { .. })),
            "low-confidence square must fall back to Board Editor"
        );
        assert_eq!(state.current_position().to_fen(), target_fen);

        // 4. Ambiguous orientation falls back to Board Editor even with 99% square confidence.
        let ambig_res = make_result(
            "4k3/8/8/8/3Q4/8/8/4K3 w - - 0 1",
            BoardOrientation::WhiteBottom,
            true,
            0.99,
            None,
        );
        let effects = state.apply(Action::ImageRecognitionCompleted {
            source: VisionImageSource::Clipboard,
            image: Arc::clone(&img),
            result: ambig_res,
            allow_fast_paste: true,
        });
        assert!(
            effects
                .iter()
                .any(|e| matches!(e, Effect::OpenRecognizedPosition { .. })),
            "ambiguous orientation must fall back to Board Editor"
        );

        // 5. Pasting from inside Board Editor (`allow_fast_paste = false`) always stays in editor.
        let effects = state.apply(Action::ImageRecognitionCompleted {
            source: VisionImageSource::Clipboard,
            image: Arc::clone(&img),
            result: high_res,
            allow_fast_paste: false,
        });
        assert!(
            effects
                .iter()
                .any(|e| matches!(e, Effect::OpenRecognizedPosition { .. })),
            "editor-originated paste must stay in Board Editor"
        );
    }

    /// Loads a position that was read for sure, and returns the message about it.
    fn load_read_picture(state: &mut AppState, fen: &str, turn: SideToMoveInference) -> String {
        let draft = PositionDraft::from_fen_smart(fen, CastlingMode::Standard).expect("valid fen");
        let squares = Box::new(std::array::from_fn(|index| {
            let class = PieceClass::from_piece(draft.piece_at(Square::ALL[index]));
            SquareRecognition {
                square: Square::ALL[index],
                raw_class: class,
                raw_confidence: 0.97,
                final_class: class,
                confidence: 0.97,
                margin: 0.95,
                repaired: false,
                repair_reason: None,
                low_confidence: false,
            }
        }));
        let result = Box::new(RecognitionResult {
            draft,
            orientation: OrientationEstimate {
                orientation: BoardOrientation::BlackBottom,
                white_bottom_score: 0.5,
                black_bottom_score: 9.0,
                confidence: 0.99,
                ambiguous: false,
            },
            side_to_move: turn,
            light_on_right: true,
            squares,
            overall_confidence: 0.97,
            localization: None,
            board_rect: None,
        });
        let image = Arc::new(RgbaImage::from_rgba(2, 2, vec![128; 16]).expect("rgba"));
        let effects = state.apply(Action::ImageRecognitionCompleted {
            source: VisionImageSource::Clipboard,
            image,
            result,
            allow_fast_paste: true,
        });
        picture_message(&effects).expect("message about the picture")
    }

    fn picture_message(effects: &[Effect]) -> Option<String> {
        effects.iter().find_map(|effect| match effect {
            Effect::OfferPictureReview(text) => Some(text.clone()),
            _ => None,
        })
    }

    #[test]
    fn an_assumed_side_to_move_can_be_switched_and_undone() {
        const BLACK: &str = "4k3/8/8/8/3Q4/8/8/4K3 b - - 0 1";
        const WHITE: &str = "4k3/8/8/8/3Q4/8/8/4K3 w - - 0 1";
        let mut state = AppState::new();
        let assumed = SideToMoveInference::AssumedFromBottom(Color::Black);
        assert_eq!(
            load_read_picture(&mut state, BLACK, assumed),
            "Loaded position from clipboard image — side to move not shown, assuming Black"
        );
        assert!(!state.is_dirty());

        let effects = state.apply(Action::SwitchAssumedSide);
        assert_eq!(
            picture_message(&effects).as_deref(),
            Some("Loaded position from clipboard image — White to move")
        );
        // The engine has to look at the other position.
        assert!(effects.contains(&Effect::PositionChanged(state.current_node_id())));
        assert_eq!(state.current_position().to_fen(), WHITE);
        assert!(state.board_flipped());

        // The Board Editor gets the side that was chosen, and the button leads back.
        let effects = state.apply(Action::ReviewReadPicture);
        assert!(matches!(
            effects.as_slice(),
            [Effect::OpenRecognizedPosition {
                entry: None,
                chosen_side: Some(Color::White),
                ..
            }]
        ));
        state.apply(Action::SwitchAssumedSide);
        assert_eq!(state.current_position().to_fen(), BLACK);

        for fen in [WHITE, BLACK] {
            let effects = state.apply(Action::Undo);
            assert_eq!(state.current_position().to_fen(), fen);
            assert!(effects.contains(&Effect::PositionChanged(state.current_node_id())));
            assert_eq!(state.read_picture(), None);
        }
        state.apply(Action::Redo);
        assert_eq!(state.current_position().to_fen(), WHITE);
    }

    #[test]
    fn a_position_from_a_picture_can_be_checked_until_the_game_changes() {
        const FEN: &str = "4k3/8/8/8/3Q4/8/8/4K3 w - - 0 1";
        let told = SideToMoveInference::DeducedFromLastMove(Color::White);
        let mut state = AppState::new();
        assert_eq!(
            load_read_picture(&mut state, FEN, told),
            "Loaded position from clipboard image"
        );
        // The picture tells the side to move, so there is nothing to switch.
        assert!(state.apply(Action::SwitchAssumedSide).is_empty());
        assert_eq!(state.apply(Action::ReviewReadPicture).len(), 1);
        state.apply(Action::PlayUciMove("d4d5".to_owned()));
        assert_eq!(state.read_picture(), None);
        assert!(state.apply(Action::ReviewReadPicture).is_empty());

        for change in [Action::NewGame, Action::Undo] {
            load_read_picture(&mut state, FEN, told);
            state.apply(change);
            assert_eq!(state.read_picture(), None);
        }
    }

    #[test]
    fn search_focus_actions_auto_reset_on_navigation_game_replace_and_escape() {
        let mut state = AppState::new();
        assert!(!state.search_focus().is_active());

        // Focus a legal move -> emits SyncSearchFocus; duplicate is a no-op.
        assert_eq!(
            state.apply(Action::FocusSearchMove("e2e4".to_owned())),
            vec![Effect::SyncSearchFocus]
        );
        assert!(matches!(state.search_focus(), SearchFocus::Focus(_)));
        assert!(
            state
                .apply(Action::FocusSearchMove("e2e4".to_owned()))
                .is_empty()
        );
        // Illegal move is ignored.
        assert!(
            state
                .apply(Action::FocusSearchMove("e2e5".to_owned()))
                .is_empty()
        );

        // Esc cancels square selection first before clearing search focus.
        state.apply(Action::ClickSquare(Square::E2));
        assert_eq!(state.selected_square(), Some(Square::E2));
        assert_eq!(
            state.apply(Action::CancelInteraction),
            vec![Effect::SyncBoard]
        );
        assert!(state.search_focus().is_active());

        // Second Esc clears search focus.
        assert_eq!(
            state.apply(Action::CancelInteraction),
            vec![Effect::SyncSearchFocus]
        );
        assert!(!state.search_focus().is_active());
        assert!(state.apply(Action::CancelInteraction).is_empty());

        // Quick-exclude emits ExcludeTopSearchMove effect for the UI shell to resolve.
        assert_eq!(
            state.apply(Action::ExcludeTopSearchMove),
            vec![Effect::ExcludeTopSearchMove]
        );

        // Playing a move auto-resets search focus.
        state.apply(Action::ExcludeSearchMove("e2e4".to_owned()));
        assert!(matches!(state.search_focus(), SearchFocus::Exclude(_)));
        state.apply(Action::PlaySanMove("d4".to_owned()));
        assert!(!state.search_focus().is_active());

        // Stepping back auto-resets search focus.
        state.apply(Action::ExcludeSearchMove("d7d5".to_owned()));
        assert!(matches!(state.search_focus(), SearchFocus::Exclude(_)));
        state.apply(Action::PrevMove);
        assert!(!state.search_focus().is_active());

        // Game replacement (`NewGame`) auto-resets search focus.
        state.apply(Action::FocusSearchMove("g1f3".to_owned()));
        assert!(matches!(state.search_focus(), SearchFocus::Focus(_)));
        state.apply(Action::NewGame);
        assert!(!state.search_focus().is_active());
    }

    #[test]
    fn show_threat_toggles_explains_unavailable_positions_and_auto_resets() {
        let mut state = AppState::new();
        assert!(!state.show_threat());
        assert!(state.apply(Action::ClearThreat).is_empty());

        // Toggle on / off from the start position.
        assert_eq!(state.apply(Action::ToggleThreat), vec![Effect::SyncThreat]);
        assert!(state.show_threat());
        assert_eq!(state.apply(Action::ToggleThreat), vec![Effect::SyncThreat]);
        assert!(!state.show_threat());

        // Hide button clears it; the game tree is never touched.
        let len = state.tree().len();
        state.apply(Action::ToggleThreat);
        assert_eq!(state.apply(Action::ClearThreat), vec![Effect::SyncThreat]);
        assert!(!state.show_threat());
        assert_eq!(state.tree().len(), len);
        assert!(!state.is_dirty());

        // Navigation and move play auto-clear the threat.
        state.apply(Action::ToggleThreat);
        state.apply(Action::PlaySanMove("e4".to_owned()));
        assert!(!state.show_threat());
        state.apply(Action::ToggleThreat);
        state.apply(Action::PrevMove);
        assert!(!state.show_threat());

        // Esc: selection first, then the threat, then the move filter.
        state.apply(Action::ExcludeSearchMove("e2e4".to_owned()));
        state.apply(Action::ToggleThreat);
        assert!(state.search_focus().is_active() && state.show_threat());
        state.apply(Action::ClickSquare(Square::D2));
        assert_eq!(
            state.apply(Action::CancelInteraction),
            vec![Effect::SyncBoard]
        );
        assert!(state.show_threat());
        assert_eq!(
            state.apply(Action::CancelInteraction),
            vec![Effect::SyncThreat]
        );
        assert!(!state.show_threat());
        assert!(state.search_focus().is_active());
        assert_eq!(
            state.apply(Action::CancelInteraction),
            vec![Effect::SyncSearchFocus]
        );

        // Starting or stopping continuous analysis ends the threat search.
        state.apply(Action::ToggleThreat);
        assert_eq!(
            state.apply(Action::ToggleAnalysis),
            vec![Effect::SyncAnalysis, Effect::SyncThreat]
        );
        assert!(!state.show_threat());
        state.apply(Action::ToggleThreat);
        assert_eq!(
            state.apply(Action::SetAnalysis(true)),
            vec![Effect::SyncThreat]
        );
        assert!(state.apply(Action::SetAnalysis(true)).is_empty());

        // Game replacement (board editor / FEN load) clears it.
        state.apply(Action::ToggleThreat);
        state.apply(Action::ApplySmartPaste(
            "4k3/8/8/8/8/8/8/4K2R w K - 0 1".to_owned(),
        ));
        assert!(!state.show_threat());

        // In check, checkmate, and opponent-stalemated positions emit a non-fatal status note.
        for (fen, note) in [
            (
                "4k3/8/8/8/8/8/4r3/4K3 w - - 0 1",
                "Show Threat is unavailable while in check.",
            ),
            (
                "rnb1kbnr/pppp1ppp/8/4p3/6Pq/5P2/PPPPP2P/RNBQKBNR w KQkq - 1 3",
                "Show Threat is unavailable: the game is over.",
            ),
            (
                "k7/2Q5/1K6/8/8/8/8/8 w - - 0 1",
                "Show Threat is unavailable: the opponent has no legal moves.",
            ),
        ] {
            state.apply(Action::ApplySmartPaste(fen.to_owned()));
            assert_eq!(
                state.apply(Action::ToggleThreat),
                vec![Effect::ShowStatus(note.to_owned())],
                "{fen}"
            );
            assert!(!state.show_threat());
        }
    }
}

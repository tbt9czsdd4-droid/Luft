//! Luft desktop chess analysis GUI.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(all(feature = "dev-mcp", not(debug_assertions)))]
compile_error!("The `dev-mcp` feature is debug-only and must not be enabled in release builds.");

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::Write;
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use luft::{
    APP_ID, AnalysisCache, AnalysisRowView, AppState, AssetRoots, BatchAnnotationTracker,
    BoardAnimationState, BoardEditorState, BoardPointerController, BoardPreview, BoardTheme,
    ChessLink, ConfigStore, EngineFinder, EngineIoLog, EngineLogFilter, EngineProbeEvent,
    EngineProbeKey, EngineProbeWorker, EngineProfile, EngineSearchResult, EngineSession,
    EvalGraphView, FileIoEvent, FileIoRequest, FileIoWorker, FoundEngine, GameAnalysisForm,
    GamePicker, Keymap, KnownEngine, LineHover, LinkImportEvent, LinkImportWorker, LinkList,
    MAX_ANIMATED_PIECES, MoveListView, PictureLink, PieceSet, RepaintThrottle, SuggestedSettings,
    VisionEvent, VisionRequest, VisionWorker, WindowConfig, WindowLayout, parse_startup_args,
    resolve_board_theme,
};
use luft_core::{
    AutoAnnotateOptions, AutoAnnotateSummary, Color, GameReport, NodeId, OpeningIndex, Square,
};
use luft_engine::{BatchEvent, BatchProgress, BatchRunner, EngineIdentity, EngineWaker};
use luft_vision::RgbaImage;
use slint::{ComponentHandle, Image, SharedString, Timer, VecModel};

use crate::controller::{apply_board_theme, load_configured_pieces};
use crate::ui::{
    AnalysisRow, ArrowHeadLabel, BoardArrow, BoardEditorWindow, BoardSquare, EditorBoardSquare,
    EditorCastlingOption, EditorPaletteItem, EngineLogRow, EngineLogWindow, EvalBar,
    EvalGraphMarkerItem, EvalGraphTickItem, GamePickerItem, MainWindow, MoveListRow,
    PreferencesWindow, PvMove, RunningMove, UciOptionRow,
};
use crate::wiring::{wire_main_window_close, wire_ui_callbacks};

mod controller;
#[cfg(test)]
mod tests;
mod wiring;

#[allow(clippy::unwrap_used, clippy::expect_used)]
mod ui {
    slint::include_modules!();
}

type PieceAtlas = HashMap<&'static str, Image>;

/// Lazily loaded piece-set thumbnails and board-theme swatches for Preferences -> Board & Pieces.
struct PieceSetEntry {
    set: PieceSet,
    preview_light: Image,
    preview_dark: Image,
}

struct BoardThemeEntry {
    theme: BoardTheme,
    texture: Option<Image>,
}

struct AssetCatalog {
    piece_sets: Vec<PieceSetEntry>,
    board_themes: Vec<BoardThemeEntry>,
}

struct LoadedAssetCatalog {
    piece_sets: Vec<PieceSet>,
    board_themes: Vec<(
        BoardTheme,
        Option<slint::SharedPixelBuffer<slint::Rgba8Pixel>>,
    )>,
}

/// Log startup asset warnings and add them to the status banner (after any config warning).
fn show_startup_warnings(controller: &mut UiController, window: &MainWindow, warnings: &[String]) {
    if warnings.is_empty() {
        return;
    }
    for warning in warnings {
        eprintln!("luft: {warning}");
    }
    let assets = format!("Board and pieces: {}", warnings.join("; "));
    let existing = window.get_status_banner_text();
    let text = if existing.is_empty() {
        assets
    } else {
        format!("{existing} | {assets}")
    };
    controller.set_banner(window, &text, true);
}

/// Clipboard read/write sink abstracted for deterministic headless testing.
trait ClipboardSink {
    fn set_text(&mut self, text: &str) -> Result<()>;
    fn get_text(&mut self) -> Result<Option<String>>;
    fn get_image(&mut self) -> Result<Option<RgbaImage>>;
    /// Files that were copied in the file manager; empty if there are none.
    fn get_files(&mut self) -> Result<Vec<PathBuf>>;
}

/// Lazily initialized system clipboard kept alive for the window lifetime so Linux X11/Wayland
/// selection ownership persists after copying.
struct SystemClipboard {
    inner: Option<arboard::Clipboard>,
}

impl SystemClipboard {
    const fn new() -> Self {
        Self { inner: None }
    }

    fn ensure_initialized(&mut self) -> Result<&mut arboard::Clipboard> {
        if self.inner.is_none() {
            let clipboard =
                arboard::Clipboard::new().context("failed to initialize system clipboard")?;
            self.inner = Some(clipboard);
        }
        // INVARIANT: `self.inner` was just populated above if it was `None`.
        #[allow(clippy::expect_used)]
        Ok(self
            .inner
            .as_mut()
            .expect("SystemClipboard::inner must be initialized"))
    }
}

impl ClipboardSink for SystemClipboard {
    fn set_text(&mut self, text: &str) -> Result<()> {
        self.ensure_initialized()?
            .set_text(text.to_owned())
            .context("failed to write text to system clipboard")
    }

    fn get_text(&mut self) -> Result<Option<String>> {
        match self.ensure_initialized()?.get_text() {
            Ok(text) => Ok(Some(text)),
            Err(arboard::Error::ContentNotAvailable) => Ok(None),
            Err(err) => Err(err).context("failed to read text from system clipboard"),
        }
    }

    fn get_image(&mut self) -> Result<Option<RgbaImage>> {
        match self.ensure_initialized()?.get_image() {
            Ok(img) => {
                let width = u32::try_from(img.width)
                    .context("clipboard image width exceeds supported range")?;
                let height = u32::try_from(img.height)
                    .context("clipboard image height exceeds supported range")?;
                let rgba = RgbaImage::from_rgba(width, height, img.bytes.into_owned())
                    .context("clipboard returned invalid RGBA image data")?;
                Ok(Some(rgba))
            }
            Err(arboard::Error::ContentNotAvailable) => Ok(None),
            Err(err) => Err(err).context("failed to read image from system clipboard"),
        }
    }

    fn get_files(&mut self) -> Result<Vec<PathBuf>> {
        match self.ensure_initialized()?.get().file_list() {
            Ok(files) => Ok(files),
            Err(arboard::Error::ContentNotAvailable) => Ok(Vec::new()),
            Err(err) => Err(err).context("failed to read copied files from system clipboard"),
        }
    }
}

/// Non-blocking file I/O driver abstracted for deterministic headless testing.
trait FileIoSink {
    fn submit(&mut self, request: FileIoRequest);
    fn drain_events(&mut self) -> Vec<FileIoEvent>;
    fn has_pending_work(&self) -> bool {
        false
    }
    fn save_in_flight(&self) -> bool {
        false
    }
}

impl FileIoSink for FileIoWorker {
    fn submit(&mut self, request: FileIoRequest) {
        FileIoWorker::submit(self, request);
    }

    fn drain_events(&mut self) -> Vec<FileIoEvent> {
        FileIoWorker::drain_events(self)
    }

    fn has_pending_work(&self) -> bool {
        FileIoWorker::has_pending_work(self)
    }

    fn save_in_flight(&self) -> bool {
        FileIoWorker::save_in_flight(self)
    }
}

/// Non-blocking HTTP link-import driver abstracted for deterministic headless testing.
trait LinkImportSink {
    fn submit(&mut self, link: ChessLink) -> u64;
    fn submit_picture(&mut self, picture: PictureLink) -> u64;
    fn drain_events(&mut self) -> Vec<LinkImportEvent>;
}

impl LinkImportSink for LinkImportWorker {
    fn submit(&mut self, link: ChessLink) -> u64 {
        LinkImportWorker::submit(self, link)
    }

    fn submit_picture(&mut self, picture: PictureLink) -> u64 {
        LinkImportWorker::submit_picture(self, picture)
    }

    fn drain_events(&mut self) -> Vec<LinkImportEvent> {
        LinkImportWorker::drain_events(self)
    }
}

/// Live UI state for an in-flight background link import.
struct ActiveLinkImport {
    request_id: u64,
    status: String,
    /// The list that the link belongs to, if a pasted text has several.
    list: Option<LinkList>,
}

/// Non-blocking offline board-vision driver abstracted for deterministic headless testing.
trait VisionSink {
    fn submit(&mut self, request: VisionRequest) -> u64;
    fn cancel(&mut self);
    fn drain_events(&mut self) -> Vec<VisionEvent>;
}

impl VisionSink for VisionWorker {
    fn submit(&mut self, request: VisionRequest) -> u64 {
        VisionWorker::submit(self, request)
    }

    fn cancel(&mut self) {
        VisionWorker::cancel(self);
    }

    fn drain_events(&mut self) -> Vec<VisionEvent> {
        VisionWorker::drain_events(self)
    }
}

/// Live UI state for an in-flight background board recognition job.
struct ActiveVision {
    request_id: u64,
    from_editor: bool,
}

/// Non-blocking UCI option probe driver abstracted for deterministic headless testing.
trait EngineProbeSink {
    fn start_probe(&mut self, key: EngineProbeKey);
    fn drain_events(&mut self) -> Vec<EngineProbeEvent>;
}

impl EngineProbeSink for EngineProbeWorker {
    fn start_probe(&mut self, key: EngineProbeKey) {
        EngineProbeWorker::start_probe(self, key);
    }

    fn drain_events(&mut self) -> Vec<EngineProbeEvent> {
        EngineProbeWorker::drain(self)
    }
}

/// Non-blocking search for installed engines abstracted for deterministic headless testing.
trait EngineFinderSink {
    /// Returns `false` if the search could not be started.
    fn start(&mut self, find_engines: bool) -> bool;
    fn drain(&mut self) -> Vec<EngineSearchResult>;
}

impl EngineFinderSink for EngineFinder {
    fn start(&mut self, find_engines: bool) -> bool {
        EngineFinder::start(self, find_engines)
    }

    fn drain(&mut self) -> Vec<EngineSearchResult> {
        EngineFinder::drain(self)
    }
}

/// Engine offered in the status banner, exactly as its text describes it.
struct EngineOffer {
    profile: EngineProfile,
    /// The user had asked for analysis, so it starts once the engine is added.
    analyse: bool,
}

/// State of the one-click engine setup.
struct EngineSetup {
    finder: Box<dyn EngineFinderSink>,
    /// Search in progress, and whether it looks for engines or only works out settings.
    searching: Option<bool>,
    suggested: Option<SuggestedSettings>,
    found: Vec<FoundEngine>,
    /// The running search was started to offer engines in the banner.
    offer_on_result: bool,
    /// That search was caused by a request to analyse.
    analysis_requested: bool,
    offer: Option<EngineOffer>,
    /// Profiles created with "+ Add Engine" since Luft was started, for which suggested settings
    /// are shown.
    new_profile_ids: Vec<String>,
}

impl EngineSetup {
    fn new(finder: Box<dyn EngineFinderSink>) -> Self {
        Self {
            finder,
            searching: None,
            offer_on_result: false,
            suggested: None,
            found: Vec::new(),
            analysis_requested: false,
            offer: None,
            new_profile_ids: Vec::new(),
        }
    }
}

/// Cached UCI option discovery state for one `(path, args)` engine binary.
enum EngineProbeState {
    Probing,
    Ready(EngineIdentity),
    Failed(String),
}

/// Launches an engine profile (real process, or a scripted session in tests).
type EngineFactory = Box<dyn Fn(&EngineProfile) -> Result<EngineSession>>;

/// Where an active whole-game batch analysis is executing.
enum BatchBackend {
    /// Driven on `UiController::engine` (warm session, avoids reloading weights/binary).
    WarmSession,
    /// Driven on a dedicated background worker thread for a non-active engine profile.
    Dedicated {
        runner: BatchRunner,
        events: std::sync::mpsc::Receiver<BatchEvent>,
    },
}

/// Live state for an in-flight whole-game batch analysis.
struct ActiveBatch {
    engine_name: String,
    backend: BatchBackend,
    annotate_options: AutoAnnotateOptions,
    tracker: Option<BatchAnnotationTracker>,
    progress: BatchProgress,
    summary: AutoAnnotateSummary,
    follow_board: bool,
    cancelling: bool,
}

/// Optional quick action button offered inside the dismissible status/error banner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BannerAction {
    OpenEnginesPreferences,
    OpenEngineIoLog,
    /// Add the engine in `EngineSetup::offer`.
    AddFoundEngine(KnownEngine),
    CancelImageRecognition,
    /// Compare the position just loaded with its picture in the Board Editor.
    ReviewReadPicture,
    /// Give the move to this side, as the picture does not tell whose move it is.
    SwitchAssumedSide(Color),
}

impl BannerAction {
    const fn label(self) -> &'static str {
        match self {
            Self::OpenEnginesPreferences => "Open Engines",
            Self::OpenEngineIoLog => "Engine Log",
            Self::AddFoundEngine(KnownEngine::Stockfish) => "Add Stockfish",
            Self::AddFoundEngine(KnownEngine::Lc0) => "Add Lc0",
            Self::CancelImageRecognition => "Cancel",
            Self::ReviewReadPicture => "Review",
            Self::SwitchAssumedSide(Color::White) => "White to move",
            Self::SwitchAssumedSide(Color::Black) => "Black to move",
        }
    }
}

/// UI-thread controller owning `AppState`, persisted `ConfigStore`, drag state, `Keymap`,
/// clipboard handle, file I/O worker, engine session, analysis cache, and cached move-list lookup.
/// Active alpha-beta engine's live `MultiPV` state for the engine pane stepper and `+`/`-` keys.
/// Owns lazily instantiated secondary Slint windows on the main stack so `UiController` only
/// retains weak handles and avoids reference cycles with window callbacks.
#[derive(Default)]
struct SecondaryWindows {
    preferences: Option<PreferencesWindow>,
    engine_log: Option<EngineLogWindow>,
    board_editor: Option<BoardEditorWindow>,
}

impl SecondaryWindows {
    fn hide_all(&self) {
        if let Some(pref) = &self.preferences {
            let _ = pref.hide();
        }
        if let Some(log_win) = &self.engine_log {
            let _ = log_win.hide();
        }
        if let Some(editor_win) = &self.board_editor {
            let _ = editor_win.hide();
        }
    }

    fn clear(&mut self) {
        self.preferences = None;
        self.engine_log = None;
        self.board_editor = None;
    }
}

/// UI parts that drained engine output has made stale, repainted together by
/// [`UiController::paint_engine_output`].
#[derive(Default)]
struct EngineRefresh {
    /// Analysis panel header only.
    status: bool,
    /// Analysis panel, arrows, eval bar, and eval graph.
    analysis: bool,
    engine_log: bool,
    /// New I/O log rows arrived, so the log viewer scrolls to the end.
    engine_log_rows: bool,
    engine_preferences: bool,
    batch_progress: bool,
    game_analysis_dialog: bool,
    board: bool,
    /// The board jumped, so it must not animate.
    snap_board: bool,
    move_list: bool,
    menu: bool,
    window_title: bool,
    /// Position the board follows a whole-game analysis to. Applied only when painting, so the
    /// displayed position and `AppState` never disagree.
    follow_node: Option<NodeId>,
    /// Must not wait for the repaint throttle.
    urgent: bool,
}

impl EngineRefresh {
    fn is_empty(&self) -> bool {
        !(self.status
            || self.analysis
            || self.engine_log
            || self.engine_preferences
            || self.batch_progress
            || self.game_analysis_dialog
            || self.board
            || self.move_list
            || self.menu
            || self.window_title
            || self.follow_node.is_some())
    }
}

/// What one [`UiController::drain_engine`] pass found.
#[derive(Default)]
struct EngineDrain {
    events_handled: usize,
    search_started: bool,
    /// The newest search reported a line, or ended.
    result_received: bool,
}

/// Weak handles used by on-demand timers and lazy secondary window constructors without cycles.
#[derive(Clone)]
struct UiHost {
    main_window: slint::Weak<MainWindow>,
    controller: Weak<RefCell<UiController>>,
    secondary_windows: Option<Weak<RefCell<SecondaryWindows>>>,
}

/// The number of lines that the stepper in the engine pane shows and changes.
struct LineCount {
    setting: LineSetting,
    current: i64,
    min: i64,
    max: i64,
}

/// Where a [`LineCount`] is saved.
enum LineSetting {
    /// `MultiPV` of this engine profile, so the engine searches as many lines.
    MultiPv(String),
    /// Moves listed for Lc0 and similar engines, which always search with many lines.
    MctsLines,
}

/// Interactive board, move list, clipboard, file I/O, and engine controller owned by the UI thread.
struct UiController {
    state: AppState,
    config: ConfigStore,
    pointer: BoardPointerController,
    keymap: Keymap,
    asset_roots: AssetRoots,
    pieces: PieceAtlas,
    active_theme: BoardTheme,
    active_theme_texture: Option<Image>,
    asset_catalog: Option<AssetCatalog>,
    asset_catalog_rx: Option<std::sync::mpsc::Receiver<LoadedAssetCatalog>>,
    board_catalog_synced_selection: Option<(String, String)>,
    move_list: MoveListView,
    /// Cached main-line evaluation graph projection for hit-testing clicks/hovers.
    eval_graph: EvalGraphView,
    /// Currently hovered main-line point index on the evaluation graph, if any.
    eval_graph_hover: Option<usize>,
    /// Last node whose comment was synced to the comment editor (to reset scroll on node switches).
    last_comment_node: Option<NodeId>,
    clipboard: Box<dyn ClipboardSink>,
    file_io: Box<dyn FileIoSink>,
    link_import: Box<dyn LinkImportSink>,
    active_link_import: Option<ActiveLinkImport>,
    vision: Box<dyn VisionSink>,
    active_vision: Option<ActiveVision>,
    link_import_url_text: String,
    link_import_error: String,
    engine_factory: Option<EngineFactory>,
    /// Launched lazily on the first `Space` (or warm batch run for the active profile).
    engine: Option<EngineSession>,
    /// Bounded raw UCI I/O debug log ring buffer (populated only when logging is toggled on).
    engine_io_log: EngineIoLog,
    /// Separate non-modal Engine I/O Log viewer window (kept hidden until opened).
    engine_log_window: Option<slint::Weak<EngineLogWindow>>,
    /// True while the Engine I/O Log viewer window is currently shown.
    engine_log_visible: bool,
    /// Separate non-modal Board Editor window (kept hidden until opened via `Ctrl+E` or File menu).
    board_editor_window: Option<slint::Weak<BoardEditorWindow>>,
    /// True while the Board Editor window is currently shown.
    board_editor_visible: bool,
    /// Independent position draft and pointer/tool state for the Board Editor window.
    board_editor_state: BoardEditorState,
    /// Persistent Slint models bound once to `BoardEditorWindow` and updated in place.
    board_editor_squares_model: Rc<VecModel<EditorBoardSquare>>,
    board_editor_top_palette_model: Rc<VecModel<EditorPaletteItem>>,
    board_editor_bottom_palette_model: Rc<VecModel<EditorPaletteItem>>,
    board_editor_white_castling_model: Rc<VecModel<EditorCastlingOption>>,
    board_editor_black_castling_model: Rc<VecModel<EditorCastlingOption>>,
    board_editor_ep_options_model: Rc<VecModel<SharedString>>,
    /// Cached Slint images for the Board Editor's vision review thumbnail & Adjust Crop preview.
    board_editor_vision_image_gen: u64,
    board_editor_vision_thumbnail: Image,
    board_editor_crop_image: Image,
    /// Persistent Slint row model for the virtualized Engine I/O Log `ListView`.
    engine_log_rows_model: Rc<VecModel<EngineLogRow>>,
    /// Snapshot of the log buffer state currently reflected in `engine_log_rows_model`.
    engine_log_synced_seq: u64,
    engine_log_synced_gen: u64,
    engine_log_synced_filter: EngineLogFilter,
    engine_log_synced_hide_info: bool,
    engine_log_model_initialized: bool,
    /// Optional quick action attached to the current status/error banner.
    /// Buttons of the message on display, from left to right.
    banner_actions: [Option<BannerAction>; 2],
    /// On-demand one-shot timer that hides a message which needs no answer.
    banner_timer: Option<Timer>,
    analysis: AnalysisCache,
    /// Present while `engine` was started only for the running retry session: takes its results,
    /// so that `analysis` stays as it was, and marks the engine to be shut down afterwards.
    retry_analysis: Option<AnalysisCache>,
    /// Engine name that populated `analysis` when no interactive `EngineSession` is active.
    last_analysis_engine_name: Option<String>,
    /// Persistent session form values for the Whole-Game Analysis dialog.
    game_analysis_form: GameAnalysisForm,
    /// Currently running whole-game batch analysis, if any.
    active_batch: Option<ActiveBatch>,
    /// Move (UCI) of each engine arrowhead square as last drawn, for one-click play.
    head_moves: Vec<(Square, String)>,
    /// Analysis panel rows as last shown (hover and clicks refer to them by position).
    analysis_rows: Vec<AnalysisRowView>,
    /// Persistent Slint models bound once to `MainWindow` and updated in place to avoid widget churn.
    squares_model: Rc<VecModel<BoardSquare>>,
    move_rows_model: Rc<VecModel<MoveListRow>>,
    move_rows_initialized: bool,
    /// The same moves as running text; only the list of the displayed layout is filled.
    running_moves_model: Rc<VecModel<RunningMove>>,
    user_drawings_model: Rc<VecModel<BoardArrow>>,
    engine_arrows_model: Rc<VecModel<BoardArrow>>,
    engine_arrow_labels_model: Rc<VecModel<ArrowHeadLabel>>,
    eval_graph_markers_model: Rc<VecModel<EvalGraphMarkerItem>>,
    eval_graph_ticks_model: Rc<VecModel<EvalGraphTickItem>>,
    eval_graph_initialized: bool,
    /// Report shown in the strip above the evaluation graph, if any.
    shown_report: Option<GameReport>,
    last_eval_bar: Option<EvalBar>,
    /// Filter and selection of the game picker while it is open.
    game_picker: Option<GamePicker>,
    /// The boards beside the positions of the open picker, by index of the game. Empty unless the
    /// positions were read from a picture.
    game_picker_pictures: Vec<Image>,
    game_picker_items_model: Rc<VecModel<GamePickerItem>>,
    /// Slint model of `analysis_rows`, updated in place (see `controller::update_model_in_place`).
    analysis_rows_model: Rc<VecModel<AnalysisRow>>,
    /// Move models of the panel rows by row position, likewise updated in place.
    pv_models: Vec<Rc<VecModel<PvMove>>>,
    /// Moves per line in `analysis_rows`, as many as the panel width can show.
    pv_move_limit: usize,
    /// Hovered part of the analysis panel.
    line_hover: Option<LineHover>,
    /// Line preview, or answer of a retry session, the board currently shows instead of the current
    /// position.
    preview: Option<BoardPreview>,
    /// Separate Preferences window (kept hidden until opened via `Ctrl+,` or Edit menu).
    preferences: Option<slint::Weak<PreferencesWindow>>,
    /// Profile id currently selected for editing in Preferences -> Engines.
    selected_engine_pref_id: Option<String>,
    /// Background UCI option probe worker and per-`(path, args)` identity cache.
    engine_probes: Box<dyn EngineProbeSink>,
    probe_cache: HashMap<EngineProbeKey, EngineProbeState>,
    engine_setup: EngineSetup,
    uci_option_filter: String,
    uci_option_modified_only: bool,
    uci_option_sync_gen: i32,
    uci_option_rows_model: Rc<VecModel<UciOptionRow>>,
    /// Action id currently listening for a keypress in Preferences -> Shortcuts.
    shortcut_recording_id: Option<String>,
    /// Last inline status or error message shown in Preferences -> Shortcuts (`(message, is_error)`).
    shortcut_notice: Option<(String, bool)>,
    /// Most recent non-maximized, non-minimized logical `(width, height)` seen on `MainWindow`.
    window_geometry_last_normal: Option<(u32, u32)>,
    /// Pending resized `[window]` geometry waiting for `WINDOW_GEOMETRY_SAVE_DEBOUNCE` to elapse.
    window_geometry_pending: Option<(WindowConfig, Instant)>,
    /// On-demand one-shot timer debouncing `[window]` persistence after resize events.
    window_geometry_timer: Option<Timer>,
    /// On-demand timer draining background workers (file I/O, link import, vision, probes, assets).
    /// Runs only while at least one background task is in flight; stopped completely at rest.
    background_poll_timer: Option<Timer>,
    /// Lets engine workers announce waiting output on the UI thread (set with `ui_host`).
    engine_waker: Option<EngineWaker>,
    /// Paces repaints of engine output.
    engine_throttle: RepaintThrottle,
    /// One-shot timer painting held-back engine output; stopped while no engine is talking.
    engine_repaint_timer: Option<Timer>,
    /// Drained engine output not painted yet.
    engine_refresh: EngineRefresh,
    /// Accumulated smooth-scroll delta (logical px) for mouse/trackpad move navigation.
    wheel_scroll_accum: f32,
    /// Timestamp of the last scroll-wheel move-navigation event.
    wheel_scroll_last: Option<Instant>,
    /// Active single-ply piece glide animation state (idle at rest, zero allocations per move).
    board_anim: BoardAnimationState,
    /// Landing squares currently hidden in `squares_model` while `board_anim` is in flight.
    board_anim_hidden: [Option<Square>; MAX_ANIMATED_PIECES],
    /// On-demand Slint timer driving `board_anim`; started only while active and stopped at rest.
    board_anim_timer: Option<Timer>,
    /// Weak handles used by on-demand timers and lazy secondary window creation without cycles.
    ui_host: Option<UiHost>,
    /// Last displayed game-tree node on the main board (for 1-ply transition detection).
    last_board_node: NodeId,
    /// Last displayed board orientation (to cancel animations on flip).
    last_board_flipped: bool,
    /// Lazily loaded offline ECO opening index (`None` = not yet loaded, `Some(None)` = unavailable).
    opening_index: Option<Option<OpeningIndex>>,
    /// One-shot off-thread ECO dataset loader channel (active only during the first lazy load).
    opening_index_rx: Option<std::sync::mpsc::Receiver<Option<OpeningIndex>>>,
    /// Startup warning to keep visible once the file from the command line has loaded.
    startup_warning: Option<SharedString>,
    /// The file that is being opened out of several pasted ones, and the number of the others.
    files_left_out: Option<(PathBuf, usize)>,
}

fn apply_saved_window_geometry(window: &MainWindow, geometry: WindowConfig) {
    let (width, height) = geometry.effective_size();
    window.set_initial_width(width as f32);
    window.set_initial_height(height as f32);
    window
        .window()
        .set_size(slint::LogicalSize::new(width as f32, height as f32));
    window.set_custom_panel_width(geometry.panel_width.unwrap_or(0) as f32);
    window.set_nibbler_layout(geometry.layout == WindowLayout::Nibbler);
    window.set_custom_bottom_height(geometry.bottom_height.unwrap_or(0) as f32);
    if geometry.maximized {
        window.window().set_maximized(true);
    }
}

fn main() -> Result<()> {
    let startup_args = parse_startup_args(std::env::args_os().skip(1));
    if let Some(text) = startup_args.print {
        // The reader may be gone already, as in `luft --help | head -1`.
        let _ = writeln!(std::io::stdout(), "{text}");
        return Ok(());
    }
    for warning in &startup_args.warnings {
        eprintln!("luft: {warning}");
    }

    let config = ConfigStore::load();
    let roots = AssetRoots::discover(config.path());
    let board = config.config().board.clone();
    let mut asset_warnings = Vec::new();
    let pieces = load_configured_pieces(&roots, &board.pieces, &mut asset_warnings)?;
    let (theme, theme_warnings) = resolve_board_theme(&roots, &board.theme);
    asset_warnings.extend(theme_warnings);
    let controller = Rc::new(RefCell::new(UiController::with_startup_assets(
        pieces,
        config,
        roots,
        theme.clone(),
    )));

    let window = MainWindow::new().context("failed to create Slint main window")?;
    // Match the Wayland/X11 desktop entry (`luft.desktop`) before any window is shown.
    let _ = slint::set_xdg_app_id(APP_ID);
    let saved_window_geometry = controller.borrow().config.config().window;
    apply_saved_window_geometry(&window, saved_window_geometry);
    // Secondary windows (`PreferencesWindow`, `EngineLogWindow`, `BoardEditorWindow`) are
    // instantiated lazily on first open so startup stays lean and idle memory stays low.
    let secondary_windows = Rc::new(RefCell::new(SecondaryWindows::default()));
    controller
        .borrow_mut()
        .attach_secondary_windows(Rc::downgrade(&secondary_windows));
    controller.borrow_mut().sync_all(&window);
    let (theme_texture, theme_warn) = apply_board_theme(&window, &theme, None);
    asset_warnings.extend(theme_warn);
    controller
        .borrow_mut()
        .set_active_theme(theme, theme_texture);
    show_startup_warnings(&mut controller.borrow_mut(), &window, &asset_warnings);

    // All background, engine, window-resize, and animation timers are started strictly on demand
    // and stopped when idle for true zero-idle wakeups.
    wire_ui_callbacks(&window, Rc::clone(&controller));
    wire_main_window_close(&window, Rc::clone(&controller));
    if let Some(path) = startup_args.pgn_path {
        controller.borrow_mut().open_startup_file(path, &window);
    }
    controller.borrow_mut().offer_engines_if_none();
    if saved_window_geometry.maximized {
        let win_weak = window.as_weak();
        Timer::single_shot(Duration::ZERO, move || {
            if let Some(win) = win_weak.upgrade() {
                win.window().set_maximized(true);
            }
        });
    }

    let run_result = window.run().context("Slint event loop exited with error");
    {
        let mut ctrl = controller.borrow_mut();
        ctrl.save_window_geometry_now(&window);
        ctrl.stop_all_timers();
    }
    secondary_windows.borrow_mut().clear();
    run_result
}

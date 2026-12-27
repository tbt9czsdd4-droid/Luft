//! Headless application modules (`Action`, `AppState`, `Effect`, and `Keymap`) for Luft.
//!
//! Kept independent of Slint window creation so every state transition, tree edit,
//! navigation command, and keymap lookup is testable without opening a window.

/// Desktop application identifier (matches `assets/desktop/luft.desktop` and XDG `app_id`).
pub const APP_ID: &str = "luft";

pub mod action;
pub mod analysis;
pub mod animation;
pub mod arrows;
mod atomic_write;
pub mod batch_analysis;
pub mod board;
pub mod board_editor;
pub mod cli;
pub mod config;
pub mod drawings;
pub mod engine_log;
pub mod engine_session;
pub mod engine_setup;
pub mod eval_bar;
pub mod eval_graph;
pub mod file_io;
pub mod game_picker;
pub mod history;
pub mod keymap;
pub mod link_fetch;
pub mod link_import;
pub mod link_list;
pub mod menu;
pub mod movelist;
pub mod paste;
pub mod pgn_store;
pub mod picture_fetch;
pub mod picture_list;
pub mod players;
pub mod preferences;
pub mod preview;
mod read_picture;
pub mod repaint;
pub mod retry;
pub mod state;
pub mod text_search;
pub mod themes;
pub mod vision_worker;

pub use action::Action;
pub use analysis::{
    AnalysisCache, AnalysisLine, AnalysisRowView, NodeAnalysis, PvMoveView, SearchFocus,
    SearchFocusBannerKind, THREAT_PV_PLIES, canonicalize_legal_uci, format_catch_up_progress,
    format_count, format_lc0_stats, format_progress, format_san_line, format_score_for,
    format_uci_san, project_analysis_rows, san_line_moves, threat_banner_label, threat_position,
    threat_unavailable_reason,
};
pub use animation::{
    AnimatedPiece, AnimatedSpriteView, AnimationChange, AnimationPolicy, AnimationTick,
    BoardAnimationState, DEFAULT_MOVE_ANIMATION_DURATION, MAX_ANIMATED_PIECES, MoveTransition,
    TransitionDirection, castle_rook_dest, ease_out_cubic, plan_node_transition,
};
pub use arrows::{
    ARROW_ALPHA, ARROW_BEST_WIDTH, ARROW_VIEWBOX_SIZE, ArrowClass, ArrowLabel, ArrowLayer,
    ArrowOptions, ArrowShape, ArrowStyle, EngineArrow, HeadLabel, KnightArrowStyle,
    StyledArrowPath, THREAT_RGB, arrow_layer_styled, arrow_shape_styled, engine_arrows,
    is_knight_move, preview_arrow_layer, single_arrow_path, threat_arrow_path,
};
pub use batch_analysis::{
    BatchAnnotationTracker, BatchAnnotationUpdate, BatchLimitKind, DEPTH_PRESETS, GameAnalysisForm,
    GameAnalysisPreview, MOVETIME_PRESETS, NODES_PRESETS, direction_from_index, direction_to_index,
    format_batch_outcome_message, format_duration_estimate, format_error_tally,
    format_movetime_input, format_nodes_input, format_strip_summary, inferred_engine_kind,
    parse_depth_input, parse_movetime_input, parse_nodes_input, parse_optional_move_number,
    sides_from_index, sides_to_index,
};
pub use board::{
    BoardPointerController, DragGhostView, PROMOTION_ROLES, PointerMoveUpdate, PromotionChoiceView,
    SquareView, grid_to_square, normalized_to_square, outside_coordinate_labels, piece_asset_code,
    project_promotion_choices, project_squares, promotion_role_from_index, square_to_grid,
};
pub use board_editor::{
    BoardEditorState, EditorCastlingOptionView, EditorCropOverlayView, EditorDragGhostView,
    EditorMetadataView, EditorPointerUpdate, EditorSquareView, EditorTool, EditorValidationView,
    EditorVisionReviewView, MIN_CROP_SIDE_PX, PALETTE_ROLES, PaletteItemView,
    piece_from_asset_code,
};
pub use cli::{StartupArgs, parse_startup_args};
pub use config::{
    AnalysisConfig, AppConfig, BoardConfig, BoardCoordinates, CONFIG_PATH_ENV,
    CONFIG_SCHEMA_VERSION, ConfigLoadResult, ConfigStore, DEFAULT_WINDOW_HEIGHT,
    DEFAULT_WINDOW_WIDTH, EngineKindOverride, EngineProfile, EvalBarPlacement, GeneralConfig,
    MAX_MCTS_LINES, MAX_RECENT_FILES, MAX_WINDOW_HEIGHT, MAX_WINDOW_WIDTH, MIN_BOTTOM_HEIGHT,
    MIN_PANEL_WIDTH, MIN_WINDOW_HEIGHT, MIN_WINDOW_WIDTH, MoveAnimation, OpeningNamePosition,
    ScorePov, UciOptionValue, WindowConfig, WindowLayout, backup_path_for, load_config_from_path,
    resolve_config_path, save_config_to_path,
};
pub use drawings::{
    USER_ARROW_WIDTH, USER_DRAWING_ALPHA, USER_DRAWING_PREVIEW_ALPHA, UserDrawingPath,
    drawing_color_from_modifiers, drawing_color_rgb, project_user_drawings, user_arrow_path,
    user_circle_path,
};
pub use engine_log::{
    EngineIoLog, EngineLogFilter, EngineLogRowView, MAX_ENGINE_LOG_ENTRIES, MAX_VISIBLE_LOG_ROWS,
    StoredLogEntry, format_elapsed,
};
pub use engine_session::{
    DrainReport, ENGINE_PROBE_TIMEOUT, EngineLink, EngineProbeEvent, EngineProbeKey,
    EngineProbeWorker, EngineSession, MAX_EVENTS_PER_DRAIN,
};
pub use engine_setup::{
    EngineFinder, EngineSearchResult, FoundEngine, KnownEngine, SuggestedSettings,
};
pub use eval_bar::{EvalBarSide, EvalBarView, eval_bar_view};
pub use eval_graph::{
    EVAL_GRAPH_VIEWBOX_HEIGHT, EVAL_GRAPH_VIEWBOX_WIDTH, EvalGraphMarker, EvalGraphMarkerKind,
    EvalGraphPoint, EvalGraphReadout, EvalGraphTick, EvalGraphView, format_accuracy,
    project_eval_graph,
};
pub use file_io::{
    FileIoEvent, FileIoRequest, FileIoWorker, PathPickTarget, describe_io_error,
    read_and_parse_pgn_file, write_pgn_file,
};
pub use game_picker::GamePicker;
pub use history::{
    EditHistory, EditKind, EditSnapshot, HistoryEntry, LoadedGame, MAX_REPLACED_GAMES,
    MAX_UNDO_STEPS,
};
pub use keymap::{
    Key, KeyBinding, KeyChord, Keymap, Modifiers, RebindOutcome, ShortcutCategory, ShortcutScope,
    ShortcutSpec, shortcut_catalog, shortcut_spec_by_id,
};
pub use link_fetch::{
    ChessComCallbackInfo, FetchedLink, HTTP_CONNECT_TIMEOUT, HTTP_REQUEST_TIMEOUT,
    LINK_IMPORT_USER_AGENT, LinkFetchError, LinkImportEvent, LinkImportWorker, MAX_RESPONSE_BYTES,
    chesscom_archive_url, chesscom_callback_url, find_chesscom_game_pgn_in_archive,
    lichess_broadcast_export_url, lichess_game_export_url, lichess_puzzle_url,
    lichess_study_export_url, parse_chesscom_callback_json,
};
pub use link_import::{
    ChessComGameKind, ChessLink, LinkParseError, ParsedLink, PictureLink, parse_chess_url,
    parse_link,
};
pub use link_list::LinkList;
pub use menu::{
    AnalysisContextCommand, Menu, MenuEntry, MenuGroup, MoveContextCommand, MoveContextMenuState,
    Submenu, menu_bar, project_move_context_menu,
};
pub use movelist::{
    MAIN_ROW_HEIGHT_PX, MoveListRowView, MoveListView, MoveRowKind, MoveTokenView, RunningMoveView,
    VARIATION_ROW_HEIGHT_PX, project_move_list, project_running_text,
};
pub use paste::{
    ParsedPaste, PasteError, SUPPORTED_IMAGE_EXTENSIONS, has_supported_image_extension,
    is_openable_file, is_pgn_file, no_usable_file_message, parse_file_paste, parse_smart_paste,
};
pub use pgn_store::{GameSummary, PgnStore, SaveToken};
pub use picture_fetch::MAX_PICTURE_BYTES;
pub use picture_list::{PictureEntry, PictureEntryId, PictureList, Reading};
pub use players::{PlayerLineView, PlayerLinesView, project_player_lines};
pub use preferences::{
    PreferenceUpdate, ShortcutOverviewRow, UciOptionRowView, UciOptionWidgetKind,
    UciOptionsProjection, effective_identity_for_profile, format_cli_args,
    format_engine_node_limit, format_loss, format_node_limit_input, format_visit_share_percent,
    infer_engine_name_from_path, is_hidden_uci_option, nibbler_default_for_option,
    normalize_uci_option_override, option_invalidates_analysis_cache, parse_cli_args,
    parse_engine_node_limit, parse_loss_input, parse_node_limit, parse_spin_input,
    parse_visit_share_percent_input, piece_set_display_name, project_shortcut_cheat_sheet,
    project_shortcuts_overview, project_uci_option_rows, step_hash_mb_bounded, step_spin_option,
};
pub use preview::{BoardPreview, LineHover, hover_is_valid, hovered_preview, preview_after};
pub use read_picture::ReadPicture;
pub use repaint::{ENGINE_REPAINT_INTERVAL, RepaintThrottle};
pub use retry::{
    AnalysedLine, AnalysedLines, MIN_ANALYSED_VISITS, MIN_COMPARED_VISITS, Rejection,
    RetryCardView, RetryFeedback, RetryMistake, RetrySearch, RetrySession, RetryStatus,
    RetryUnavailable, analysed_lines, project_retry_card,
};
pub use state::{AppState, ClosePrompt, Effect, PendingPromotion, is_navigation_note};
pub use text_search::{MAX_PASTED_LINKS, PastedItem, PastedList};
pub use themes::{
    AssetRoots, AssetSource, BOARD_THEME_SCHEMA_VERSION, BoardTheme, DEFAULT_BOARD_THEME,
    DEFAULT_PIECE_SET, DEFAULT_VISION_MODEL_FILENAME, FEATURED_BOARD_THEMES, PIECE_CODES, PieceSet,
    Rgb, find_board_themes, find_piece_sets, locate_bundled_assets, locate_vision_model,
    resolve_board_theme, resolve_piece_set,
};
pub use vision_worker::{
    VisionEvent, VisionImageSource, VisionRequest, VisionWorker, format_recognition_summary,
    format_vision_error,
};

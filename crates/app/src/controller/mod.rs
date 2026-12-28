//! [`UiController`] behaviour, one module per area. This one builds the controller, applies
//! action effects, and polls background workers.

mod analysis_view;
mod assets;
mod board;
mod board_editor;
mod engine;
mod engine_log;
mod engine_options;
mod engine_setup;
mod game_analysis;
mod import;
mod menu;
mod move_list;
mod preferences;
mod retry;
mod window;

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::{Duration, Instant};

use luft::{
    Action, AnalysisCache, AnimationPolicy, AppState, AssetRoots, BoardAnimationState,
    BoardEditorState, BoardPointerController, BoardTheme, ChessLink, ConfigStore, Effect,
    EngineFinder, EngineIoLog, EngineLogFilter, EngineProbeWorker, EvalGraphView, FileIoRequest,
    FileIoWorker, GameAnalysisForm, Keymap, LinkImportWorker, LinkList, MAX_ANIMATED_PIECES,
    PathPickTarget, PictureLink, RepaintThrottle, Rgb, VisionImageSource, VisionRequest,
    VisionWorker, is_navigation_note, project_move_list,
};
use luft_engine::EngineWaker;
use luft_vision::PostprocessOptions;
use slint::{Image, Model, ModelRc, Timer, TimerMode, VecModel};

use crate::ui::MainWindow;
use crate::{
    ClipboardSink, EngineFinderSink, EngineProbeState, EngineRefresh, EngineSetup, FileIoSink,
    PieceAtlas, SecondaryWindows, SystemClipboard, UiController, UiHost,
};

#[cfg(test)]
use crate::{EngineFactory, EngineProbeSink, LinkImportSink, VisionSink};
#[cfg(test)]
use luft::resolve_board_theme;

#[cfg(test)]
pub(crate) use assets::{BOARD_SWATCH_MAX_PX, downsample_texture_swatch, load_piece_images};
pub(crate) use assets::{apply_board_theme, load_configured_pieces};
#[cfg(test)]
pub(crate) use board::build_board_squares;
pub(crate) use engine_options::{set_engine_path, uci_option_string};
#[cfg(test)]
pub(crate) use menu::key_chord_to_slint_keys;
pub(crate) use menu::slint_text_to_key;
pub(crate) use preferences::{
    ENGINE_NODE_LIMIT_PRESETS, LC0_BACKEND_PRESETS, LOSS_FINE_STEP, NODE_LIMIT_PRESETS,
    VISIT_SHARE_STEP,
};
#[cfg(test)]
pub(crate) use window::BANNER_DURATION;

const FILE_IO_POLL_INTERVAL: Duration = Duration::from_millis(60);

fn slint_color(rgb: Rgb) -> slint::Color {
    slint::Color::from_rgb_u8(rgb.r, rgb.g, rgb.b)
}

/// Makes `model` hold `items`, changing only rows that differ, so Slint keeps the element
/// instances (and their hover state) of unchanged rows instead of rebuilding them.
fn update_model_in_place<T: Clone + PartialEq + 'static>(
    model: &VecModel<T>,
    items: impl IntoIterator<Item = T>,
) {
    let mut len = 0;
    for (i, item) in items.into_iter().enumerate() {
        if i < model.row_count() {
            if model.row_data(i).as_ref() != Some(&item) {
                model.set_row_data(i, item);
            }
        } else {
            model.push(item);
        }
        len = i + 1;
    }
    while model.row_count() > len {
        model.remove(model.row_count() - 1);
    }
}

/// Empties `model`. An empty one is left alone, because Slint counts every `clear` as a change.
fn clear_model<T: Clone + 'static>(model: &VecModel<T>) {
    if model.row_count() > 0 {
        model.clear();
    }
}

pub(crate) fn initial_dir_for_path(path: &Path) -> Option<PathBuf> {
    if path.is_dir() {
        return Some(path.to_path_buf());
    }
    path.parent()
        .filter(|p| !p.as_os_str().is_empty() && p.is_dir())
        .map(Path::to_path_buf)
}

impl UiController {
    pub(crate) fn with_startup_assets(
        pieces: PieceAtlas,
        config: ConfigStore,
        asset_roots: AssetRoots,
        active_theme: BoardTheme,
    ) -> Self {
        Self::with_sinks_and_assets(
            pieces,
            config,
            asset_roots,
            active_theme,
            Box::new(SystemClipboard::new()),
            Box::new(FileIoWorker::new()),
            Box::new(EngineFinder::new()),
        )
    }

    #[cfg(test)]
    pub(crate) fn with_sinks(
        pieces: PieceAtlas,
        config: ConfigStore,
        clipboard: Box<dyn ClipboardSink>,
        file_io: Box<dyn FileIoSink>,
    ) -> Self {
        let asset_roots = AssetRoots::discover(config.path());
        let (active_theme, _) = resolve_board_theme(&asset_roots, &config.config().board.theme);
        Self::with_sinks_and_assets(
            pieces,
            config,
            asset_roots,
            active_theme,
            clipboard,
            file_io,
            Box::new(crate::tests::NoEngineFinder),
        )
    }

    fn with_sinks_and_assets(
        pieces: PieceAtlas,
        config: ConfigStore,
        asset_roots: AssetRoots,
        active_theme: BoardTheme,
        clipboard: Box<dyn ClipboardSink>,
        file_io: Box<dyn FileIoSink>,
        engine_finder: Box<dyn EngineFinderSink>,
    ) -> Self {
        let mut state = AppState::new();
        state.apply_config(config.config());
        let (keymap, _) = Keymap::from_overrides(&config.config().shortcuts);
        let move_list = project_move_list(&state);
        let initial_normal_window =
            match (config.config().window.width, config.config().window.height) {
                (Some(w), Some(h)) => Some((w, h)),
                _ => None,
            };
        let vision = Box::new(VisionWorker::new(asset_roots.clone()));
        let initial_board_node = state.current_node_id();
        let initial_board_flipped = state.board_flipped();
        Self {
            state,
            config,
            pointer: BoardPointerController::new(),
            keymap,
            asset_roots,
            pieces,
            active_theme,
            active_theme_texture: None,
            asset_catalog: None,
            asset_catalog_rx: None,
            board_catalog_synced_selection: None,
            move_list,
            eval_graph: EvalGraphView::default(),
            eval_graph_hover: None,
            last_comment_node: None,
            clipboard,
            file_io,
            link_import: Box::new(LinkImportWorker::new()),
            active_link_import: None,
            vision,
            active_vision: None,
            link_import_url_text: String::new(),
            link_import_error: String::new(),
            engine_factory: None,
            engine: None,
            engine_io_log: EngineIoLog::new(),
            engine_log_window: None,
            engine_log_visible: false,
            board_editor_window: None,
            board_editor_visible: false,
            board_editor_state: BoardEditorState::default(),
            board_editor_squares_model: Rc::new(VecModel::default()),
            board_editor_top_palette_model: Rc::new(VecModel::default()),
            board_editor_bottom_palette_model: Rc::new(VecModel::default()),
            board_editor_white_castling_model: Rc::new(VecModel::default()),
            board_editor_black_castling_model: Rc::new(VecModel::default()),
            board_editor_ep_options_model: Rc::new(VecModel::default()),
            board_editor_vision_image_gen: 0,
            board_editor_vision_thumbnail: Image::default(),
            board_editor_crop_image: Image::default(),
            engine_log_rows_model: Rc::new(VecModel::default()),
            engine_log_synced_seq: 0,
            engine_log_synced_gen: 0,
            engine_log_synced_filter: EngineLogFilter::All,
            engine_log_synced_hide_info: false,
            engine_log_model_initialized: false,
            banner_actions: [None; 2],
            banner_timer: None,
            analysis: AnalysisCache::new(),
            retry_analysis: None,
            last_analysis_engine_name: None,
            game_analysis_form: GameAnalysisForm::default(),
            active_batch: None,
            head_moves: Vec::new(),
            analysis_rows: Vec::new(),
            squares_model: Rc::new(VecModel::default()),
            move_rows_model: Rc::new(VecModel::default()),
            move_rows_initialized: false,
            running_moves_model: Rc::new(VecModel::default()),
            user_drawings_model: Rc::new(VecModel::default()),
            engine_arrows_model: Rc::new(VecModel::default()),
            engine_arrow_labels_model: Rc::new(VecModel::default()),
            eval_graph_markers_model: Rc::new(VecModel::default()),
            eval_graph_ticks_model: Rc::new(VecModel::default()),
            eval_graph_initialized: false,
            shown_report: None,
            last_eval_bar: None,
            game_picker: None,
            game_picker_pictures: Vec::new(),
            game_picker_items_model: Rc::new(VecModel::default()),
            analysis_rows_model: Rc::new(VecModel::default()),
            pv_models: Vec::new(),
            pv_move_limit: analysis_view::MIN_PV_MOVES,
            line_hover: None,
            preview: None,
            preferences: None,
            selected_engine_pref_id: None,
            engine_probes: Box::new(EngineProbeWorker::new()),
            probe_cache: HashMap::new(),
            engine_setup: EngineSetup::new(engine_finder),
            uci_option_filter: String::new(),
            uci_option_modified_only: false,
            uci_option_sync_gen: 0,
            uci_option_rows_model: Rc::new(VecModel::default()),
            shortcut_recording_id: None,
            shortcut_notice: None,
            window_geometry_last_normal: initial_normal_window,
            window_geometry_pending: None,
            window_geometry_timer: None,
            background_poll_timer: None,
            engine_waker: None,
            engine_throttle: RepaintThrottle::default(),
            engine_repaint_timer: None,
            engine_refresh: EngineRefresh::default(),
            wheel_scroll_accum: 0.0,
            wheel_scroll_last: None,
            board_anim: BoardAnimationState::new(),
            board_anim_hidden: [None; MAX_ANIMATED_PIECES],
            board_anim_timer: None,
            ui_host: None,
            last_board_node: initial_board_node,
            last_board_flipped: initial_board_flipped,
            opening_index: None,
            opening_index_rx: None,
            startup_warning: None,
            files_left_out: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn with_engine_factory(mut self, factory: EngineFactory) -> Self {
        self.engine_factory = Some(factory);
        self
    }

    #[cfg(test)]
    pub(crate) fn with_engine_probes(mut self, probes: Box<dyn EngineProbeSink>) -> Self {
        self.engine_probes = probes;
        self
    }

    #[cfg(test)]
    pub(crate) fn with_engine_finder(mut self, finder: Box<dyn EngineFinderSink>) -> Self {
        self.engine_setup = EngineSetup::new(finder);
        self
    }

    #[cfg(test)]
    pub(crate) fn with_link_import(mut self, link_import: Box<dyn LinkImportSink>) -> Self {
        self.link_import = link_import;
        self
    }

    #[cfg(test)]
    pub(crate) fn with_vision(mut self, vision: Box<dyn VisionSink>) -> Self {
        self.vision = vision;
        self
    }

    fn bind_persistent_models(&self, window: &MainWindow) {
        window.set_squares(ModelRc::from(Rc::clone(&self.squares_model)));
        window.set_move_rows(ModelRc::from(Rc::clone(&self.move_rows_model)));
        window.set_running_moves(ModelRc::from(Rc::clone(&self.running_moves_model)));
        window.set_user_drawings(ModelRc::from(Rc::clone(&self.user_drawings_model)));
        window.set_engine_arrows(ModelRc::from(Rc::clone(&self.engine_arrows_model)));
        window.set_engine_arrow_labels(ModelRc::from(Rc::clone(&self.engine_arrow_labels_model)));
        window.set_eval_graph_markers(ModelRc::from(Rc::clone(&self.eval_graph_markers_model)));
        window.set_eval_graph_ticks(ModelRc::from(Rc::clone(&self.eval_graph_ticks_model)));
        window.set_game_picker_items(ModelRc::from(Rc::clone(&self.game_picker_items_model)));
        window.set_analysis_rows(ModelRc::from(Rc::clone(&self.analysis_rows_model)));
    }

    pub(crate) fn sync_all(&mut self, window: &MainWindow) {
        self.bind_persistent_models(window);
        window.set_scroll_wheel_navigation(self.config.config().general.scroll_wheel_navigation);
        self.last_board_node = self.state.current_node_id();
        self.last_board_flipped = self.state.board_flipped();
        self.cancel_board_animation(window, false);
        self.sync_board(window);
        self.sync_move_list(window);
        self.sync_menu_shortcuts(window);
        self.sync_shortcut_help(window);
        self.sync_about(window);
        self.sync_close_prompt(window);
        self.sync_game_picker(window);
        self.sync_link_import_dialog(window, false);
        self.sync_link_import_progress(window);
        self.sync_game_analysis_dialog(window, false);
        self.sync_batch_progress(window);
        self.sync_window_title(window);
        self.sync_engine_menu(window);
        self.sync_analysis_view(window);
        if let Some(warning) = self.config.startup_warning().map(str::to_owned) {
            eprintln!("luft: {warning}");
            self.set_banner(window, &warning, true);
        }
    }

    pub(crate) fn attach_ui_host(
        &mut self,
        main_window: slint::Weak<MainWindow>,
        controller: Weak<RefCell<UiController>>,
    ) {
        let secondary_windows = self
            .ui_host
            .as_ref()
            .and_then(|host| host.secondary_windows.clone());
        self.ui_host = Some(UiHost {
            main_window,
            controller,
            secondary_windows,
        });
    }

    /// Lets engine workers post `engine-output-ready` to the UI event loop.
    pub(crate) fn attach_engine_waker(&mut self, main_window: slint::Weak<MainWindow>) {
        self.engine_waker = Some(EngineWaker::new(move || {
            // Fails only once the event loop is gone, when nobody needs the output any more.
            let _ = main_window.upgrade_in_event_loop(|win| win.invoke_engine_output_ready());
        }));
    }

    pub(crate) fn attach_secondary_windows(
        &mut self,
        secondary_windows: Weak<RefCell<SecondaryWindows>>,
    ) {
        if let Some(host) = &mut self.ui_host {
            host.secondary_windows = Some(secondary_windows);
        } else {
            self.ui_host = Some(UiHost {
                main_window: slint::Weak::default(),
                controller: Weak::new(),
                secondary_windows: Some(secondary_windows),
            });
        }
    }

    fn needs_background_poll(&self) -> bool {
        self.file_io.has_pending_work()
            || self.active_link_import.is_some()
            || self.active_vision.is_some()
            || self.asset_catalog_rx.is_some()
            || self.opening_index_rx.is_some()
            || self.engine_setup.searching.is_some()
            || self
                .probe_cache
                .values()
                .any(|state| matches!(state, EngineProbeState::Probing))
    }

    pub(crate) fn sync_background_poll_timer(&mut self) {
        if !self.needs_background_poll() {
            if let Some(timer) = &self.background_poll_timer {
                timer.stop();
            }
            return;
        }
        if self
            .background_poll_timer
            .as_ref()
            .is_some_and(Timer::running)
        {
            return;
        }
        let Some(host) = self.ui_host.clone() else {
            return;
        };
        let win_weak = host.main_window;
        let ctrl_weak = host.controller;
        let timer = self
            .background_poll_timer
            .get_or_insert_with(Timer::default);
        timer.start(TimerMode::Repeated, FILE_IO_POLL_INTERVAL, move || {
            let Some(win) = win_weak.upgrade() else {
                return;
            };
            let Some(ctrl_rc) = ctrl_weak.upgrade() else {
                return;
            };
            if let Ok(mut ctrl) = ctrl_rc.try_borrow_mut() {
                ctrl.poll_background(&win);
            }
        });
    }

    pub(crate) fn poll_background(&mut self, window: &MainWindow) {
        self.poll_file_io(window);
        self.poll_link_import(window);
        self.poll_vision(window);
        self.poll_engine_probes(window);
        self.poll_engine_search(window);
        self.poll_asset_catalog();
        self.poll_opening_index(window);
        self.sync_background_poll_timer();
    }

    pub(crate) fn stop_all_timers(&mut self) {
        self.stop_board_animation_timer();
        self.stop_window_geometry_timer();
        self.stop_banner_timer();
        if let Some(timer) = &self.background_poll_timer {
            timer.stop();
        }
        if let Some(timer) = &self.engine_repaint_timer {
            timer.stop();
        }
    }

    #[cfg(test)]
    pub(crate) fn is_background_poll_timer_running(&self) -> bool {
        self.background_poll_timer
            .as_ref()
            .is_some_and(Timer::running)
    }

    pub(crate) fn apply_effects(&mut self, effects: &[Effect], window: &MainWindow) {
        self.apply_effects_with_policy(effects, window, AnimationPolicy::AnimateSinglePly);
    }

    pub(crate) fn apply_effects_with_policy(
        &mut self,
        effects: &[Effect],
        window: &MainWindow,
        animation_policy: AnimationPolicy,
    ) {
        let mut needs_board = false;
        let mut needs_move_list = false;
        let mut needs_game_picker = false;
        let mut needs_game_analysis_dialog = false;
        let mut needs_link_import_dialog = false;
        let mut needs_window_title = false;
        let mut status_update: Option<(&str, bool)> = None;
        let mut picture_message = None;
        let mut game_replaced = false;
        let mut needs_engine = false;
        let mut needs_analysis_view = false;
        let mut switch_engine: Option<&str> = None;
        let mut play_engine_line = None;
        let mut retry_side = None;
        let mut exclude_top_move = false;
        let mut step_multipv: Option<i64> = None;
        let mut cancel_batch = false;
        let mut fetch_link: Option<ChessLink> = None;
        let mut fetch_link_list: Option<LinkList> = None;
        let mut fetch_picture: Option<PictureLink> = None;
        let mut cancel_link_import = false;
        let mut link_import_error: Option<&str> = None;

        // An answer shown on the board is not where the next position is reached from.
        let showed_retry_answer = window.get_retry_active() && self.preview.is_some();
        let position_changed = effects
            .iter()
            .any(|effect| matches!(effect, Effect::PositionChanged(_)));
        let mut close_window = false;
        for effect in effects {
            match effect {
                Effect::SyncBoard => {
                    needs_board = true;
                    needs_window_title = true;
                }
                Effect::SyncMoveList => {
                    needs_move_list = true;
                    needs_window_title = true;
                }
                Effect::SyncGamePicker => {
                    needs_game_picker = true;
                }
                Effect::SyncGameAnalysisDialog => {
                    needs_game_analysis_dialog = true;
                }
                Effect::SyncLinkImportDialog => {
                    needs_link_import_dialog = true;
                }
                Effect::ShowLinkImportError(msg) => {
                    link_import_error = Some(msg.as_str());
                }
                Effect::FetchLink(link) => {
                    fetch_link = Some(link.clone());
                }
                Effect::FetchLinkList(list) => {
                    fetch_link_list = Some(list.clone());
                }
                Effect::FetchPicture(link) => {
                    fetch_picture = Some(link.clone());
                }
                Effect::CancelLinkImport => {
                    cancel_link_import = true;
                }
                Effect::CancelGameAnalysis => {
                    cancel_batch = true;
                }
                Effect::SyncWindowTitle => {
                    needs_window_title = true;
                }
                Effect::PositionChanged(_) => {
                    // User navigated manually: pause live batch board-following so we don't yank
                    // the board away from the position they chose to inspect.
                    if let Some(batch) = &mut self.active_batch
                        && batch.follow_board
                    {
                        batch.follow_board = false;
                        self.sync_batch_progress(window);
                    }
                    // The board shows the new position, not a preview, restricted, or threat search from the old one.
                    self.analysis.clear_restricted();
                    self.analysis.clear_threat();
                    self.line_hover = None;
                    self.preview = None;
                    needs_board = true;
                    needs_move_list = true;
                    needs_engine = true;
                }
                Effect::SyncAnalysis => {
                    needs_engine = true;
                    needs_board = true;
                }
                Effect::SyncSearchFocus => {
                    self.analysis.clear_restricted();
                    self.line_hover = None;
                    self.preview = None;
                    needs_engine = true;
                    needs_board = true;
                    needs_analysis_view = true;
                }
                Effect::ExcludeTopSearchMove => exclude_top_move = true,
                Effect::SyncThreat => {
                    self.analysis.clear_threat();
                    needs_engine = true;
                    needs_analysis_view = true;
                }
                Effect::SwitchEngine(id) => switch_engine = Some(id),
                Effect::SyncAnalysisView => needs_analysis_view = true,
                Effect::SyncEngineIoLog => self.sync_engine_io_logging(window),
                Effect::OpenEngineIoLog => self.open_engine_log_window(window),
                Effect::OpenBoardEditor => self.open_board_editor(),
                Effect::PlayEngineLine(rank) => play_engine_line = Some(*rank),
                Effect::RetryMistakes(side) => retry_side = Some(*side),
                Effect::SyncRetry => {
                    self.sync_retry_card(window);
                    self.handle_eval_graph_unhover(window);
                    if !self.awaits_retry_search() {
                        self.analysis.clear_restricted();
                    }
                    self.analysis.clear_threat();
                    self.line_hover = None;
                    self.preview = self.retry_preview();
                    // The board shows a good answer as played and takes a wrong one back.
                    needs_board = true;
                    needs_move_list = true;
                    needs_engine = true;
                }
                Effect::StepMultiPv(delta) => step_multipv = Some(*delta),
                Effect::OpenPreferences => self.open_preferences(),
                Effect::SyncShortcutHelp => self.sync_shortcut_help(window),
                Effect::SyncAbout => self.sync_about(window),
                Effect::SyncClosePrompt => self.sync_close_prompt(window),
                Effect::CloseWindow => close_window = true,
                Effect::ToggleWindowLayout => self.toggle_window_layout(window),
                Effect::PersistPreference(update) => self.persist_preference(update, window),
                Effect::PickEnginePath {
                    target,
                    initial_dir,
                } => {
                    let (title, pick_directory) = match target {
                        PathPickTarget::EngineBinary { .. } => {
                            ("Choose UCI Engine Executable", false)
                        }
                        PathPickTarget::EngineWeightsFile { .. } => {
                            ("Choose Lc0 Weights File", false)
                        }
                        PathPickTarget::EngineSyzygyPath { .. } => {
                            ("Choose Syzygy Tablebase Folder", true)
                        }
                    };
                    self.file_io.submit(FileIoRequest::PickPath {
                        target: target.clone(),
                        title: title.to_owned(),
                        initial_dir: initial_dir.clone(),
                        pick_directory,
                    });
                }
                Effect::PressEngineButton { profile_id, name } => {
                    let triggered_name = if let Some((session, analysis)) =
                        self.engine_and_analysis()
                        && session.profile_id() == profile_id
                        && session.is_ready()
                    {
                        let engine_name = session.display_name().to_owned();
                        let report = session.set_option(name, "", analysis);
                        self.handle_engine_report(&report, window);
                        needs_analysis_view = true;
                        Some(engine_name)
                    } else {
                        None
                    };
                    if let Some(engine_name) = triggered_name {
                        self.set_banner(
                            window,
                            &format!("Triggered \"{name}\" on {engine_name}"),
                            false,
                        );
                    }
                }
                Effect::GameReplaced => {
                    self.abort_active_batch_for_game_change(window);
                    if self.active_link_import.take().is_some() {
                        self.sync_link_import_progress(window);
                    }
                    self.last_analysis_engine_name = None;
                    self.line_hover = None;
                    self.preview = None;
                    self.eval_graph_hover = None;
                    self.last_comment_node = None;
                    self.game_picker = None;
                    game_replaced = true;
                    needs_engine = true;
                    needs_board = true;
                    needs_move_list = true;
                    needs_game_picker = true;
                    needs_game_analysis_dialog = true;
                    needs_link_import_dialog = true;
                    needs_window_title = true;
                    self.sync_close_prompt(window);
                }
                Effect::CopyToClipboard(text) => {
                    if let Err(err) = self.clipboard.set_text(text) {
                        eprintln!("luft: {err:#}");
                        status_update = Some(("Failed to copy to clipboard", true));
                    }
                }
                Effect::ReadClipboardForSmartPaste => {
                    self.handle_smart_paste_from_clipboard(window);
                }
                Effect::OpenPgnDialog { initial_dir } => {
                    self.file_io.submit(FileIoRequest::OpenPgnDialog {
                        initial_dir: initial_dir.clone(),
                    });
                }
                Effect::ReadPgnFile(path) => {
                    self.files_left_out = None;
                    self.file_io
                        .submit(FileIoRequest::ReadPgnFile { path: path.clone() });
                }
                Effect::RememberRecentFile(path) => self.remember_recent_file(path, window),
                Effect::ClearRecentFiles => self.clear_recent_files(window),
                Effect::OpenImageDialog { initial_dir } => {
                    self.file_io.submit(FileIoRequest::OpenImageDialog {
                        initial_dir: initial_dir.clone(),
                    });
                }
                Effect::RecognizeImageFile(path) => {
                    self.start_vision_recognition(
                        VisionRequest::RecognizeFile { path: path.clone() },
                        window,
                        false,
                    );
                }
                Effect::RecognizeClipboardImage(image) => {
                    self.start_vision_recognition(
                        VisionRequest::RecognizeImage {
                            source: VisionImageSource::Clipboard,
                            image: Arc::clone(image),
                        },
                        window,
                        false,
                    );
                }
                Effect::RecognizeEncodedImage(bytes) => {
                    self.start_vision_recognition(
                        VisionRequest::RecognizeEncoded {
                            bytes: Arc::clone(bytes),
                        },
                        window,
                        false,
                    );
                }
                Effect::NoteFilesLeftOut { opened, count } => {
                    self.files_left_out = Some((opened.clone(), *count));
                }
                Effect::RecognizeImageCrop {
                    source,
                    image,
                    rect,
                } => {
                    self.start_vision_recognition(
                        VisionRequest::RecognizeCrop {
                            source: source.clone(),
                            image: Arc::clone(image),
                            rect: *rect,
                            options: PostprocessOptions::default(),
                        },
                        window,
                        true,
                    );
                }
                Effect::CancelImageRecognition => {
                    self.cancel_vision_recognition(window);
                }
                Effect::OpenRecognizedPosition {
                    source,
                    image,
                    result,
                    entry,
                    chosen_side,
                } => {
                    self.open_recognized_position(source, image, result, *entry, *chosen_side);
                }
                Effect::OpenBoardEditorForCrop {
                    source,
                    image,
                    error,
                } => {
                    self.open_board_editor_for_crop(source, image, error);
                }
                Effect::SavePgnDialog {
                    initial_dir,
                    suggested_name,
                    partly_read_file,
                    contents,
                    token,
                } => {
                    self.file_io.submit(FileIoRequest::SavePgnDialog {
                        initial_dir: initial_dir.clone(),
                        suggested_name: suggested_name.clone(),
                        partly_read_file: partly_read_file.clone(),
                        contents: contents.clone(),
                        token: *token,
                    });
                }
                Effect::WritePgnFile {
                    path,
                    contents,
                    token,
                } => {
                    self.file_io.submit(FileIoRequest::WritePgnFile {
                        path: path.clone(),
                        contents: contents.clone(),
                        token: *token,
                    });
                }
                Effect::ShowStatus(msg) => {
                    status_update = Some((msg.as_str(), false));
                }
                Effect::ShowError(msg) => {
                    eprintln!("luft: {msg}");
                    status_update = Some((msg.as_str(), true));
                }
                Effect::OfferPictureReview(msg) => picture_message = Some(msg.as_str()),
            }
        }

        if let Some((msg, is_error)) = status_update {
            self.set_banner(window, msg, is_error);
        } else if let Some(msg) = picture_message {
            self.show_picture_banner(window, msg);
        } else if game_replaced
            || (self.is_picture_banner() && self.state.read_picture().is_none())
            || (position_changed && is_navigation_note(&window.get_status_banner_text()))
        {
            self.clear_banner(window);
        }

        let will_sync_engine = needs_engine && switch_engine.is_none();
        if needs_board || game_replaced {
            let effective_policy = if game_replaced || showed_retry_answer {
                AnimationPolicy::Snap
            } else {
                animation_policy
            };
            self.reconcile_board_animation(window, effective_policy, Instant::now());
        }
        if needs_board {
            if will_sync_engine {
                self.sync_board_only(window);
            } else {
                self.sync_board(window);
            }
        }
        if needs_move_list {
            if will_sync_engine {
                self.sync_move_list_only(window);
            } else {
                self.sync_move_list(window);
            }
        }
        if needs_game_picker {
            self.sync_game_picker(window);
        }
        if needs_game_analysis_dialog {
            self.sync_game_analysis_dialog(window, true);
        }
        if needs_link_import_dialog {
            self.sync_link_import_dialog(window, true);
        }
        if let Some(msg) = link_import_error {
            self.link_import_error = msg.to_owned();
            self.sync_link_import_dialog_fields(window);
        }
        if cancel_link_import {
            self.cancel_link_import(window);
        }
        if let Some(link) = fetch_link {
            self.start_link_import(link, None, window);
        }
        if let Some(list) = fetch_link_list {
            self.continue_link_list(list, window);
        }
        if let Some(link) = fetch_picture {
            self.start_picture_download(link, window);
        }
        if needs_window_title {
            self.sync_window_title(window);
        }
        if needs_board
            || needs_move_list
            || needs_game_picker
            || needs_game_analysis_dialog
            || needs_link_import_dialog
            || needs_analysis_view
        {
            self.sync_menu(window);
        }
        if cancel_batch {
            self.cancel_game_analysis(window);
        }
        if game_replaced {
            // `NodeId`s restart in a new tree: cached analysis no longer applies.
            self.analysis.clear();
            if let Some((session, analysis)) = self.engine_and_analysis() {
                let report = session.new_game(analysis);
                self.handle_engine_report(&report, window);
            }
        }
        if let Some(id) = switch_engine {
            self.switch_engine(id, window);
        } else if needs_engine {
            self.sync_engine(window);
        } else if needs_analysis_view {
            self.sync_analysis_view(window);
        }
        if let Some(rank) = play_engine_line {
            self.play_engine_line(rank, window);
        }
        if let Some(side) = retry_side {
            self.start_retry(side, window);
        }
        if exclude_top_move {
            self.exclude_top_search_move(window);
        }
        if let Some(delta) = step_multipv {
            self.step_line_count(delta, window);
        }
        self.sync_background_poll_timer();
        if close_window {
            self.close_main_window(window);
        }
    }

    pub(crate) fn dispatch(&mut self, window: &MainWindow, action: Action) {
        let animation_policy = match action {
            Action::FirstMove
            | Action::LastMove
            | Action::FlipBoard
            | Action::ChoosePromotion(_) => AnimationPolicy::Snap,
            _ => AnimationPolicy::AnimateSinglePly,
        };
        let reset_drag = self.pointer.reset();
        let effects = self.state.apply(action);
        if effects.is_empty() && reset_drag {
            self.sync_board(window);
        } else {
            self.apply_effects_with_policy(&effects, window, animation_policy);
        }
    }
}

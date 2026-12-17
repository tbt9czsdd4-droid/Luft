//! Luft desktop chess analysis GUI.

#[cfg(all(feature = "dev-mcp", not(debug_assertions)))]
compile_error!("The `dev-mcp` feature is debug-only and must not be enabled in release builds.");

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use anyhow::{Context, Result};
use luft::{
    ARROW_ALPHA, Action, AnalysisCache, AnalysisRowView, AppState, ArrowLabel, AssetRoots,
    AssetSource, BoardCoordinates, BoardPointerController, BoardPreview, BoardTheme, ConfigStore,
    DEFAULT_PIECE_SET, DrainReport, Effect, EngineKindOverride, EngineProfile, EngineSession,
    EvalBarPlacement, EvalBarSide, FileIoEvent, FileIoRequest, FileIoWorker, Key, KeyChord, Keymap,
    LineHover, MenuCommand, Modifiers, MoveListView, MoveRowKind, PIECE_CODES, PathPickTarget,
    PieceSet, PointerMoveUpdate, PreferenceUpdate, Rgb, ScorePov, UciOptionValue, arrow_layer,
    eval_bar_view, find_board_themes, find_piece_sets, format_cli_args, format_engine_node_limit,
    format_loss, format_node_limit_input, format_progress, format_visit_share_percent,
    hover_is_valid, hovered_preview, infer_engine_name_from_path,
    option_invalidates_analysis_cache, outside_coordinate_labels, parse_cli_args,
    parse_engine_node_limit, parse_node_limit, piece_asset_code, piece_set_display_name,
    project_analysis_rows, project_menu_state, project_move_list, project_promotion_choices,
    project_shortcuts_overview, project_squares, promotion_role_from_index, resolve_board_theme,
    resolve_piece_set, step_hash_mb,
};
use luft_core::Square;
use luft_engine::{SearchLimit, SearchRequest};
use slint::platform::Key as SlintKey;
use slint::{ComponentHandle, Image, Model, ModelRc, SharedString, Timer, TimerMode, VecModel};

mod spike_draw;
mod spike_engine;

#[allow(clippy::unwrap_used, clippy::expect_used)]
mod ui {
    slint::include_modules!();
}

use ui::{
    AnalysisRow, ArrowHeadLabel, BoardArrow, BoardSquare, BoardThemeOption, BoardThemeRow,
    EngineMenuItem, EngineProfileItem, EvalBar, GamePickerItem, MainWindow, MenuChoice,
    MoveListRow, MoveToken, PieceSetOption, PieceSetRow, PreferencesWindow, PreviewSquare,
    PromotionChoice, PvMove, ShortcutItem,
};

const FILE_IO_POLL_INTERVAL: Duration = Duration::from_millis(60);
/// Engine output is drained and the analysis view refreshed at most this often.
const ENGINE_DRAIN_INTERVAL: Duration = Duration::from_millis(150);
/// Prefix of `menu-action` ids that select an engine profile (`engine:<id>`).
const ENGINE_MENU_PREFIX: &str = "engine:";
/// Most analysis lines shown in the panel (the rest are dropped; Lc0 reports every legal move).
const MAX_ANALYSIS_ROWS: usize = 12;
/// Moves of each principal variation shown in the panel.
const PV_MOVES: usize = 12;
/// Node-limit preset buttons shown in Preferences -> Analysis (0 = Unlimited).
const NODE_LIMIT_PRESETS: [Option<u64>; 5] = [
    None,
    Some(1_000_000),
    Some(5_000_000),
    Some(10_000_000),
    Some(25_000_000),
];
/// Step size for `arrow_good_loss` and `arrow_bad_loss` steppers in Preferences.
const LOSS_FINE_STEP: f64 = 0.005;
/// Step size for `arrow_max_loss` stepper in Preferences.
const LOSS_COARSE_STEP: f64 = 0.01;
/// Step size for `arrow_min_visit_share` stepper in Preferences (0.5%).
const VISIT_SHARE_STEP: f64 = 0.005;

/// Columns per row in the Preferences -> Piece set grid.
const PIECE_SET_GRID_COLS: usize = 4;
/// Columns per row in the Preferences -> More themes grid.
const MORE_THEME_GRID_COLS: usize = 4;
/// Columns per row in the Preferences -> Featured themes row.
const FEATURED_THEME_GRID_COLS: usize = 5;
/// Per-engine node-limit preset chips (`None` = inherit default, `Some(0)` = explicit unlimited).
const ENGINE_NODE_LIMIT_PRESETS: [Option<u64>; 5] = [
    None,
    Some(0),
    Some(1_000_000),
    Some(5_000_000),
    Some(10_000_000),
];
/// Lc0 backend preset chips in Preferences -> Engines (`None` = engine default).
const LC0_BACKEND_PRESETS: [Option<&str>; 6] = [
    None,
    Some("cuda-auto"),
    Some("cudnn-auto"),
    Some("blas"),
    Some("eigen"),
    Some("metal"),
];
/// Common UCI option shortcuts displayed directly in Preferences -> Engines (M5.4).
const COMMON_UCI_OPTION_NAMES: [&str; 6] = [
    "Threads",
    "Hash",
    "MultiPV",
    "SyzygyPath",
    "WeightsFile",
    "Backend",
];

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

impl AssetCatalog {
    fn discover(roots: &AssetRoots) -> Self {
        let piece_sets = find_piece_sets(roots)
            .into_iter()
            .map(|set| {
                let preview_light =
                    Image::load_from_path(&set.dir.join("wN.svg")).unwrap_or_default();
                let preview_dark =
                    Image::load_from_path(&set.dir.join("bQ.svg")).unwrap_or_default();
                PieceSetEntry {
                    set,
                    preview_light,
                    preview_dark,
                }
            })
            .collect();

        let (themes, _warnings) = find_board_themes(roots);
        let board_themes = themes
            .into_iter()
            .map(|theme| {
                let texture = theme
                    .texture
                    .as_deref()
                    .and_then(|path| Image::load_from_path(path).ok());
                BoardThemeEntry { theme, texture }
            })
            .collect();

        Self {
            piece_sets,
            board_themes,
        }
    }
}

/// Load the configured piece set, falling back to [`DEFAULT_PIECE_SET`] (with a warning) if it
/// is missing or fails to load.
fn load_configured_pieces(
    roots: &AssetRoots,
    wanted: &str,
    warnings: &mut Vec<String>,
) -> Result<PieceAtlas> {
    let (set, resolve_warnings) = resolve_piece_set(roots, wanted);
    warnings.extend(resolve_warnings);
    if let Some(set) = &set {
        match load_piece_images(&set.dir) {
            Ok(images) => return Ok(images),
            Err(err) if set.id != DEFAULT_PIECE_SET => {
                warnings.push(format!("{err:#}; using `{DEFAULT_PIECE_SET}`"));
            }
            Err(err) => return Err(err),
        }
    }
    let (fallback, _) = resolve_piece_set(roots, DEFAULT_PIECE_SET);
    let fallback = fallback.with_context(|| {
        format!("could not find the bundled `{DEFAULT_PIECE_SET}` piece set (assets/pieces/)")
    })?;
    load_piece_images(&fallback.dir)
}

fn slint_color(rgb: Rgb) -> slint::Color {
    slint::Color::from_rgb_u8(rgb.r, rgb.g, rgb.b)
}

/// Show `theme` on the board; returns the loaded texture image (if any) and a warning if its
/// configured texture failed to load (the theme's colours are used then).
fn apply_board_theme(
    window: &MainWindow,
    theme: &BoardTheme,
    preloaded_texture: Option<Image>,
) -> (Option<Image>, Option<String>) {
    window.set_light_square_color(slint_color(theme.light));
    window.set_dark_square_color(slint_color(theme.dark));
    let (image, warning) = if let Some(img) = preloaded_texture {
        (Some(img), None)
    } else {
        match theme.texture.as_deref() {
            Some(path) => match Image::load_from_path(path) {
                Ok(img) => (Some(img), None),
                Err(_) => (
                    None,
                    Some(format!(
                        "could not load board texture `{}`; using the theme's colours",
                        path.display()
                    )),
                ),
            },
            None => (None, None),
        }
    };
    window.set_board_textured(image.is_some());
    window.set_board_texture(image.clone().unwrap_or_default());
    (image, warning)
}

/// Log startup asset warnings and add them to the status banner (after any config warning).
fn show_startup_warnings(window: &MainWindow, warnings: &[String]) {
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
    UiController::set_status_banner(window, &text, true);
}

fn load_piece_images(dir: &Path) -> Result<PieceAtlas> {
    let mut images = HashMap::with_capacity(PIECE_CODES.len());
    for code in PIECE_CODES {
        let svg_path = dir.join(format!("{code}.svg"));
        let image = Image::load_from_path(&svg_path)
            .with_context(|| format!("failed to load piece SVG `{}`", svg_path.display()))?;
        images.insert(code, image);
    }
    Ok(images)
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

fn build_board_squares(
    state: &AppState,
    pointer: &BoardPointerController,
    preview: Option<&BoardPreview>,
    pieces: &PieceAtlas,
) -> Vec<BoardSquare> {
    project_squares(state, pointer, preview)
        .into_iter()
        .map(|sq| {
            let piece_image = sq
                .piece
                .and_then(|piece| pieces.get(piece_asset_code(piece)).cloned());
            BoardSquare {
                col: i32::from(sq.col),
                row: i32::from(sq.row),
                is_light: sq.is_light,
                is_last_move: sq.is_last_move,
                is_selected: sq.is_selected,
                is_check: sq.is_check,
                is_legal_target: sq.is_legal_target,
                is_drag_target: sq.is_drag_target,
                has_piece: piece_image.is_some(),
                hide_piece: sq.hide_piece,
                piece: piece_image.unwrap_or_default(),
                rank_label: sq
                    .rank_label
                    .map_or_else(SharedString::new, |ch| SharedString::from(ch.to_string())),
                file_label: sq
                    .file_label
                    .map_or_else(SharedString::new, |ch| SharedString::from(ch.to_string())),
            }
        })
        .collect()
}

fn build_move_list_rows(view: &MoveListView) -> Vec<MoveListRow> {
    let mut main_pair_idx = 0usize;
    view.rows
        .iter()
        .map(|row| match &row.kind {
            MoveRowKind::MainPair {
                move_number,
                white_text,
                white_node,
                white_active,
                black_text,
                black_node,
                black_active,
            } => {
                let zebra = main_pair_idx % 2 == 1;
                main_pair_idx += 1;
                MoveListRow {
                    is_variation: false,
                    y_px: row.y_px,
                    height_px: row.height_px,
                    zebra,
                    move_number: SharedString::from(move_number.as_str()),
                    white_text: SharedString::from(white_text.as_str()),
                    white_node_id: white_node
                        .and_then(|id| i32::try_from(id.raw()).ok())
                        .unwrap_or(-1),
                    white_active: *white_active,
                    black_text: SharedString::from(black_text.as_str()),
                    black_node_id: black_node
                        .and_then(|id| i32::try_from(id.raw()).ok())
                        .unwrap_or(-1),
                    black_active: *black_active,
                    indent_level: 0,
                    tokens: ModelRc::default(),
                }
            }
            MoveRowKind::VariationLine {
                indent_level,
                tokens,
            } => {
                let slint_tokens: Vec<MoveToken> = tokens
                    .iter()
                    .map(|tok| MoveToken {
                        node_id: tok.raw_id,
                        text: SharedString::from(tok.text.as_str()),
                        is_active: tok.is_active,
                    })
                    .collect();
                MoveListRow {
                    is_variation: true,
                    y_px: row.y_px,
                    height_px: row.height_px,
                    zebra: false,
                    move_number: SharedString::new(),
                    white_text: SharedString::new(),
                    white_node_id: -1,
                    white_active: false,
                    black_text: SharedString::new(),
                    black_node_id: -1,
                    black_active: false,
                    indent_level: i32::from(*indent_level),
                    tokens: ModelRc::from(Rc::new(VecModel::from(slint_tokens))),
                }
            }
        })
        .collect()
}

/// Clipboard read/write sink abstracted for deterministic headless testing.
trait ClipboardSink {
    fn set_text(&mut self, text: &str) -> Result<()>;
    fn get_text(&mut self) -> Result<Option<String>>;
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
}

/// Non-blocking file I/O driver abstracted for deterministic headless testing.
trait FileIoSink {
    fn submit(&mut self, request: FileIoRequest);
    fn drain_events(&mut self) -> Vec<FileIoEvent>;
}

impl FileIoSink for FileIoWorker {
    fn submit(&mut self, request: FileIoRequest) {
        FileIoWorker::submit(self, request);
    }

    fn drain_events(&mut self) -> Vec<FileIoEvent> {
        FileIoWorker::drain_events(self)
    }
}

/// Launches an engine profile (real process, or a scripted session in tests).
type EngineFactory = Box<dyn Fn(&EngineProfile) -> Result<EngineSession>>;

/// UI-thread controller owning `AppState`, persisted `ConfigStore`, drag state, `Keymap`,
/// clipboard handle, file I/O worker, engine session, analysis cache, and cached move-list lookup.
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
    move_list: MoveListView,
    clipboard: Box<dyn ClipboardSink>,
    file_io: Box<dyn FileIoSink>,
    engine_factory: EngineFactory,
    /// Launched lazily on the first `Space`.
    engine: Option<EngineSession>,
    analysis: AnalysisCache,
    /// Move (UCI) of each engine arrowhead square as last drawn, for one-click play.
    head_moves: Vec<(Square, String)>,
    /// Analysis panel rows as last shown (hover and clicks refer to them by position).
    analysis_rows: Vec<AnalysisRowView>,
    /// Slint model of `analysis_rows`, updated in place (see [`update_model_in_place`]).
    analysis_rows_model: Rc<VecModel<AnalysisRow>>,
    /// Move models of the panel rows by row position, likewise updated in place.
    pv_models: Vec<Rc<VecModel<PvMove>>>,
    /// Hovered part of the analysis panel.
    line_hover: Option<LineHover>,
    /// Line preview the board currently shows instead of the current position.
    preview: Option<BoardPreview>,
    /// Separate Preferences window (kept hidden until opened via `Ctrl+,` or Edit menu).
    preferences: Option<slint::Weak<PreferencesWindow>>,
    /// Profile id currently selected for editing in Preferences -> Engines.
    selected_engine_pref_id: Option<String>,
}

impl UiController {
    fn new(pieces: PieceAtlas, config: ConfigStore) -> Self {
        Self::with_sinks(
            pieces,
            config,
            Box::new(SystemClipboard::new()),
            Box::new(FileIoWorker::new()),
        )
    }

    fn with_sinks(
        pieces: PieceAtlas,
        config: ConfigStore,
        clipboard: Box<dyn ClipboardSink>,
        file_io: Box<dyn FileIoSink>,
    ) -> Self {
        let mut state = AppState::new();
        state.apply_config_defaults(config.config());
        let asset_roots = AssetRoots::discover(config.path());
        let (active_theme, _) = resolve_board_theme(&asset_roots, &config.config().board.theme);
        let move_list = project_move_list(&state);
        Self {
            state,
            config,
            pointer: BoardPointerController::new(),
            keymap: Keymap::default(),
            asset_roots,
            pieces,
            active_theme,
            active_theme_texture: None,
            asset_catalog: None,
            move_list,
            clipboard,
            file_io,
            engine_factory: Box::new(EngineSession::spawn),
            engine: None,
            analysis: AnalysisCache::new(),
            head_moves: Vec::new(),
            analysis_rows: Vec::new(),
            analysis_rows_model: Rc::new(VecModel::default()),
            pv_models: Vec::new(),
            line_hover: None,
            preview: None,
            preferences: None,
            selected_engine_pref_id: None,
        }
    }

    fn set_active_theme(&mut self, theme: BoardTheme, texture: Option<Image>) {
        self.active_theme = theme;
        self.active_theme_texture = texture;
    }

    fn ensure_asset_catalog(&mut self) -> &AssetCatalog {
        let roots = &self.asset_roots;
        self.asset_catalog
            .get_or_insert_with(|| AssetCatalog::discover(roots))
    }

    fn set_preferences_window(&mut self, pref: slint::Weak<PreferencesWindow>) {
        self.preferences = Some(pref);
    }

    #[cfg(test)]
    fn with_engine_factory(mut self, factory: EngineFactory) -> Self {
        self.engine_factory = factory;
        self
    }

    fn sync_all(&mut self, window: &MainWindow) {
        self.sync_board(window);
        self.sync_move_list(window);
        self.sync_menu(window);
        self.sync_game_picker(window);
        self.sync_window_title(window);
        self.sync_engine_menu(window);
        self.sync_analysis_view(window);
        if let Some(warning) = self.config.startup_warning() {
            eprintln!("luft: {warning}");
            Self::set_status_banner(window, warning, true);
        }
    }

    fn sync_window_title(&self, window: &MainWindow) {
        window.set_window_title(SharedString::from(self.state.window_title()));
        window.set_game_badge_label(SharedString::from(self.state.store().game_badge_label()));
    }

    fn sync_game_picker(&self, window: &MainWindow) {
        let store = self.state.store();
        let open = self.state.game_picker_open();
        window.set_game_picker_open(open);
        window.set_game_badge_label(SharedString::from(store.game_badge_label()));

        if !open {
            return;
        }

        let subtitle = match store
            .file_path()
            .and_then(Path::file_name)
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
        {
            Some(name) => format!("{name} · {} games", store.len()),
            None => format!("{} games", store.len()),
        };
        window.set_game_picker_subtitle(SharedString::from(subtitle));

        let items: Vec<GamePickerItem> = store
            .summaries()
            .into_iter()
            .map(|summary| GamePickerItem {
                index: i32::try_from(summary.index).unwrap_or(0),
                number_label: SharedString::from(summary.number_label),
                title: SharedString::from(summary.title),
                subtitle: SharedString::from(summary.subtitle),
                result: SharedString::from(summary.result),
                is_active: summary.is_active,
            })
            .collect();
        window.set_game_picker_items(ModelRc::from(Rc::new(VecModel::from(items))));
    }

    fn sync_menu(&self, window: &MainWindow) {
        let menu = project_menu_state(&self.state);
        window.set_menu_has_multiple_games(menu.has_multiple_games);
        window.set_menu_board_flipped(menu.board_flipped);
        window.set_menu_can_go_back(menu.can_go_back);
        window.set_menu_can_go_forward(menu.can_go_forward);
        window.set_menu_can_prev_variation(menu.can_prev_variation);
        window.set_menu_can_next_variation(menu.can_next_variation);
        window.set_menu_is_in_variation(menu.is_in_variation);
        window.set_menu_can_delete_from_here(menu.can_delete_from_here);
        window.set_menu_analysis_enabled(menu.analysis_enabled);
        window.set_menu_show_engine_stats(menu.show_engine_stats);
        window.set_menu_show_engine_arrows(menu.show_engine_arrows);
        window.set_menu_show_next_move_arrow(menu.show_next_move_arrow);
        // Rebuilt every time so a clicked radio item never keeps a stale check mark.
        let choices: Vec<MenuChoice> = ArrowLabel::ALL
            .into_iter()
            .map(|label| MenuChoice {
                id: SharedString::from(MenuCommand::ArrowLabel(label).as_id()),
                title: SharedString::from(label.title()),
                active: label == menu.arrow_label,
            })
            .collect();
        window.set_arrow_label_choices(ModelRc::new(VecModel::from(choices)));
        window.set_menu_show_eval_bar(menu.show_eval_bar);
        let sides: Vec<MenuChoice> = EvalBarSide::ALL
            .into_iter()
            .map(|side| MenuChoice {
                id: SharedString::from(MenuCommand::EvalBarSide(side).as_id()),
                title: SharedString::from(side.title()),
                active: side == menu.eval_bar_side,
            })
            .collect();
        window.set_eval_bar_side_choices(ModelRc::new(VecModel::from(sides)));
    }

    fn sync_engine_menu(&self, window: &MainWindow) {
        let config = self.config.config();
        let active = config.active_engine_profile().map(|p| p.id.as_str());
        let items: Vec<EngineMenuItem> = config
            .engines
            .iter()
            .map(|profile| EngineMenuItem {
                id: SharedString::from(profile.id.as_str()),
                title: SharedString::from(profile.display_name()),
                active: Some(profile.id.as_str()) == active,
            })
            .collect();
        window.set_engine_profiles(ModelRc::new(VecModel::from(items)));
    }

    /// Analysis panel: name, state, progress, and the ranked lines of the current node.
    fn sync_analysis_view(&mut self, window: &MainWindow) {
        let Some(session) = &self.engine else {
            window.set_engine_visible(false);
            self.analysis_rows.clear();
            update_model_in_place(&self.analysis_rows_model, []);
            self.sync_line_preview(window);
            return;
        };
        window.set_engine_visible(true);
        let mut status = format!("{} · {}", session.display_name(), session.state_label());
        let current = self.state.current_node_id();
        self.analysis_rows.clear();
        if let Some(analysis) = self.analysis.get(current) {
            let progress = format_progress(analysis);
            if !progress.is_empty() {
                status.push_str(" · ");
                status.push_str(&progress);
            }
            self.analysis_rows = project_analysis_rows(
                analysis,
                self.state.current_position(),
                MAX_ANALYSIS_ROWS,
                PV_MOVES,
                self.state.show_engine_stats(),
                self.state.display_score_color(),
            );
        }
        while self.pv_models.len() < self.analysis_rows.len() {
            self.pv_models.push(Rc::new(VecModel::default()));
        }
        let rows: Vec<AnalysisRow> = self
            .analysis_rows
            .iter()
            .zip(&self.pv_models)
            .map(|(row, moves)| {
                update_model_in_place(
                    moves,
                    row.moves.iter().map(|m| PvMove {
                        text: SharedString::from(m.text.as_str()),
                    }),
                );
                AnalysisRow {
                    uci: SharedString::from(row.uci.as_str()),
                    score: SharedString::from(row.score.as_str()),
                    stat: SharedString::from(row.stat.as_str()),
                    moves: ModelRc::from(Rc::clone(moves)),
                    stats: SharedString::from(row.stats.as_str()),
                }
            })
            .collect();
        update_model_in_place(&self.analysis_rows_model, rows);
        window.set_engine_status(SharedString::from(status));
        window.set_analysis_rows(ModelRc::from(Rc::clone(&self.analysis_rows_model)));
        self.sync_line_preview(window);
    }

    /// Hover over the analysis panel moved to `hover` (`None` = left it).
    fn set_line_hover(&mut self, hover: Option<LineHover>, window: &MainWindow) {
        self.line_hover = hover;
        self.sync_line_preview(window);
    }

    /// Recomputes the line preview from the hover and the shown rows; redraws the board on change.
    fn sync_line_preview(&mut self, window: &MainWindow) {
        self.line_hover = self
            .line_hover
            .filter(|&hover| hover_is_valid(&self.analysis_rows, hover));
        let preview = hovered_preview(
            &self.analysis_rows,
            self.line_hover,
            self.state.current_position(),
            self.state.tree().castling_mode(),
        );
        if preview != self.preview {
            self.preview = preview;
            self.sync_board(window);
        }
    }

    /// Plays the line of panel row `row` up to move `plies`.
    fn play_shown_line(&mut self, row: usize, plies: usize, window: &MainWindow) {
        if let Some(moves) = self
            .analysis_rows
            .get(row)
            .map(|r| r.uci_prefix(plies))
            .filter(|moves| !moves.is_empty())
        {
            self.dispatch(window, Action::PlayUciLine(moves));
        }
    }

    /// Plays the first move of the current node's analysis line of 0-based `rank`, if any.
    fn play_engine_line(&mut self, rank: usize, window: &MainWindow) {
        let first_move = self
            .analysis
            .get(self.state.current_node_id())
            .and_then(|analysis| {
                analysis
                    .ranked_lines()
                    .get(rank)
                    .map(|l| l.first_move.clone())
            });
        if let Some(uci) = first_move {
            self.dispatch(window, Action::PlayUciLine(vec![uci]));
        }
    }

    /// Engine arrows (outlines and head labels) of the current node's analysis.
    fn sync_engine_arrows(&mut self, window: &MainWindow) {
        // A line preview shows another position: the arrows of the current one would mislead.
        let layer = self
            .analysis
            .get(self.state.current_node_id())
            .filter(|_| self.state.show_engine_arrows() && self.preview.is_none())
            .map(|analysis| {
                let options = self
                    .config
                    .config()
                    .analysis
                    .arrow_options(self.state.next_move_for_arrows());
                arrow_layer(
                    analysis,
                    self.state.current_position(),
                    &options,
                    self.state.arrow_label(),
                    self.state.display_score_color(),
                    self.state.board_flipped(),
                )
            })
            .unwrap_or_default();
        let paths: Vec<BoardArrow> = layer
            .paths
            .into_iter()
            .map(|(commands, class)| BoardArrow {
                commands: SharedString::from(commands),
                fill: slint::Color::from_argb_encoded((u32::from(ARROW_ALPHA) << 24) | class.rgb()),
            })
            .collect();
        let labels: Vec<ArrowHeadLabel> = layer
            .labels
            .into_iter()
            .map(|label| ArrowHeadLabel {
                x: label.x,
                y: label.y,
                text: SharedString::from(label.text),
                fill: slint::Color::from_argb_encoded(0xff00_0000 | label.class.rgb()),
            })
            .collect();
        window.set_engine_arrows(ModelRc::new(VecModel::from(paths)));
        window.set_engine_arrow_labels(ModelRc::new(VecModel::from(labels)));
        self.head_moves = layer.head_moves;
    }

    /// Evaluation bar of the current node's analysis (neutral without one).
    fn sync_eval_bar(&self, window: &MainWindow) {
        let view = eval_bar_view(
            self.analysis.get(self.state.current_node_id()),
            self.state.board_flipped(),
        );
        window.set_eval_bar(EvalBar {
            visible: self.state.show_eval_bar(),
            left: self.state.eval_bar_side() == EvalBarSide::Left,
            bottom_share: view.bottom_share,
            bottom_is_white: view.bottom_is_white,
            text: SharedString::from(view.text),
            text_at_bottom: view.text_at_bottom,
        });
    }

    /// Makes the engine search follow `AppState` (analysis on/off, displayed node).
    fn sync_engine(&mut self, window: &MainWindow) {
        if self.state.analysis_enabled() && self.engine.is_none() {
            self.start_engine(window);
        }
        let request = if self.state.analysis_enabled() {
            self.search_request()
        } else {
            None
        };
        if let Some(session) = &mut self.engine {
            let report = session.set_desired(request, &mut self.analysis);
            self.handle_engine_report(&report, window);
        }
        self.sync_analysis_view(window);
        self.sync_engine_arrows(window);
        self.sync_eval_bar(window);
    }

    fn start_engine(&mut self, window: &MainWindow) {
        let started = match self.config.config().active_engine_profile() {
            None => Err(anyhow::anyhow!(
                "No engine configured: add an [[engines]] entry with a `path` to {}",
                self.config.path().display()
            )),
            Some(profile) => (self.engine_factory)(profile),
        };
        match started {
            Ok(session) => {
                self.analysis.clear();
                self.engine = Some(session);
            }
            Err(err) => {
                eprintln!("luft: {err:#}");
                Self::set_status_banner(window, &format!("{err:#}"), true);
                self.state.apply(Action::SetAnalysis(false));
                self.sync_menu(window);
            }
        }
    }

    /// Search for the displayed node with the session profile's effective node limit
    /// (`None` if game over).
    fn search_request(&self) -> Option<SearchRequest> {
        let session = self.engine.as_ref()?;
        let config = self.config.config();
        let node_limit = config
            .engine_by_id(session.profile_id())
            .and_then(|profile| config.effective_node_limit_for(profile));
        let tree = self.state.tree();
        SearchRequest::for_node(
            tree,
            self.state.current_node_id(),
            SearchLimit::from_node_limit(node_limit),
        )
        .unwrap_or_else(|err| {
            eprintln!("luft: cannot analyse this node: {err}");
            None
        })
    }

    /// Shows engine errors; a failed engine is shut down and analysis switched off.
    fn handle_engine_report(&mut self, report: &DrainReport, window: &MainWindow) {
        if let Some(error) = report.errors.last() {
            eprintln!("luft: {error}");
            Self::set_status_banner(window, error, true);
        }
        if self.engine.as_ref().is_some_and(|s| s.failure().is_some()) {
            if let Some(session) = self.engine.take() {
                session.shutdown_in_background();
            }
            self.state.apply(Action::SetAnalysis(false));
            self.sync_menu(window);
        }
    }

    fn poll_engine(&mut self, window: &MainWindow) {
        let Some(session) = &mut self.engine else {
            return;
        };
        let report = session.drain(&mut self.analysis);
        self.handle_engine_report(&report, window);
        if report.analysis_changed || report.status_changed || self.engine.is_none() {
            self.sync_analysis_view(window);
        }
        if report.analysis_changed || self.engine.is_none() {
            self.sync_engine_arrows(window);
            self.sync_eval_bar(window);
        }
    }

    fn build_preview_squares(&self) -> Vec<PreviewSquare> {
        let show_inside = self.state.board_coordinates() == BoardCoordinates::Inside;
        let last_move = self.state.highlight_last_move();
        let check = self.state.highlight_check();
        let legal = self.state.show_legal_moves();
        let ranks = ['4', '3', '2', '1'];
        let files = ['e', 'f', 'g', 'h'];

        let mut out = Vec::with_capacity(16);
        for row in 0..4_u8 {
            for col in 0..4_u8 {
                let is_light = (col + row).is_multiple_of(2);
                let piece_code: Option<&'static str> = match (col, row) {
                    (0, 0) => Some("wP"), // e4 (last move destination)
                    (2, 0) => Some("bK"), // g4 (in check)
                    (1, 1) => Some("wQ"), // f3 (selected)
                    (3, 1) => Some("bN"), // h3 (legal capture target)
                    (2, 3) => Some("wK"), // g1
                    (3, 3) => Some("wR"), // h1
                    _ => None,
                };
                let piece_img = piece_code.and_then(|code| self.pieces.get(code).cloned());
                let is_last_move = last_move && matches!((col, row), (0, 0) | (0, 2));
                let is_selected = (col, row) == (1, 1);
                let is_check = check && (col, row) == (2, 0);
                let is_legal_target = legal && matches!((col, row), (2, 1) | (1, 2) | (3, 1));
                let rank_label = if show_inside && col == 0 {
                    SharedString::from(ranks[usize::from(row)].to_string())
                } else {
                    SharedString::new()
                };
                let file_label = if show_inside && row == 3 {
                    SharedString::from(files[usize::from(col)].to_string())
                } else {
                    SharedString::new()
                };

                out.push(PreviewSquare {
                    col: i32::from(col),
                    row: i32::from(row),
                    is_light,
                    is_last_move,
                    is_selected,
                    is_check,
                    is_legal_target,
                    has_piece: piece_img.is_some(),
                    piece: piece_img.unwrap_or_default(),
                    rank_label,
                    file_label,
                });
            }
        }
        out
    }

    fn sync_board_preferences(&mut self, pref: &PreferencesWindow, load_catalog: bool) {
        let active_pieces_id = self.config.config().board.pieces.clone();
        let active_theme_id = self.config.config().board.theme.clone();
        let coords = self.config.config().board.coordinates;
        let coords_idx = BoardCoordinates::ALL
            .iter()
            .position(|&c| c == coords)
            .and_then(|i| i32::try_from(i).ok())
            .unwrap_or(0);

        pref.set_board_coordinates_index(coords_idx);
        pref.set_highlight_last_move(self.config.config().board.highlight_last_move);
        pref.set_highlight_check(self.config.config().board.highlight_check);
        pref.set_show_legal_moves(self.config.config().board.show_legal_moves);

        pref.set_current_pieces_name(SharedString::from(piece_set_display_name(
            &active_pieces_id,
        )));
        pref.set_current_theme_name(SharedString::from(self.active_theme.name.as_str()));
        pref.set_preview_light_color(slint_color(self.active_theme.light));
        pref.set_preview_dark_color(slint_color(self.active_theme.dark));
        pref.set_preview_textured(self.active_theme_texture.is_some());
        pref.set_preview_texture(self.active_theme_texture.clone().unwrap_or_default());
        pref.set_preview_squares(ModelRc::new(VecModel::from(self.build_preview_squares())));

        let hint = self
            .asset_roots
            .user
            .as_deref()
            .map(|dir| {
                format!(
                    "Custom sets/themes (*) can be placed in {} (pieces/ and boards/).",
                    dir.display()
                )
            })
            .unwrap_or_default();
        pref.set_user_assets_hint(SharedString::from(hint));

        if !load_catalog && self.asset_catalog.is_none() {
            return;
        }
        let catalog = self.ensure_asset_catalog();

        let piece_rows = chunk_piece_sets(&catalog.piece_sets, &active_pieces_id);
        pref.set_piece_set_rows(ModelRc::new(VecModel::from(piece_rows)));

        let featured: Vec<&BoardThemeEntry> = catalog
            .board_themes
            .iter()
            .filter(|entry| entry.theme.is_featured())
            .collect();
        let more: Vec<&BoardThemeEntry> = catalog
            .board_themes
            .iter()
            .filter(|entry| !entry.theme.is_featured())
            .collect();
        pref.set_featured_theme_rows(ModelRc::new(VecModel::from(chunk_board_themes(
            &featured,
            &active_theme_id,
            FEATURED_THEME_GRID_COLS,
        ))));
        pref.set_more_theme_rows(ModelRc::new(VecModel::from(chunk_board_themes(
            &more,
            &active_theme_id,
            MORE_THEME_GRID_COLS,
        ))));
    }

    fn selected_engine_profile(&self) -> Option<EngineProfile> {
        let cfg = self.config.config();
        self.selected_engine_pref_id
            .as_deref()
            .and_then(|id| cfg.engine_by_id(id))
            .or_else(|| cfg.active_engine_profile())
            .cloned()
    }

    fn sync_engine_preferences(&mut self, pref: &PreferencesWindow) {
        let cfg = self.config.config();
        let active_id = cfg.active_engine_profile().map(|p| p.id.clone());

        let selected_id = self
            .selected_engine_pref_id
            .as_deref()
            .filter(|id| cfg.engine_by_id(id).is_some())
            .map(str::to_owned)
            .or_else(|| active_id.clone());
        self.selected_engine_pref_id = selected_id.clone();

        let items: Vec<EngineProfileItem> = cfg
            .engines
            .iter()
            .map(|profile| {
                let missing_path = profile.path.as_os_str().is_empty();
                let path_display = if missing_path {
                    "No executable set — click Browse...".to_owned()
                } else {
                    profile.path.display().to_string()
                };
                EngineProfileItem {
                    id: SharedString::from(profile.id.as_str()),
                    name: SharedString::from(profile.display_name()),
                    path_display: SharedString::from(path_display),
                    missing_path,
                    kind_badge: SharedString::from(profile.kind.title()),
                    is_active: active_id.as_deref() == Some(profile.id.as_str()),
                    is_selected: selected_id.as_deref() == Some(profile.id.as_str()),
                }
            })
            .collect();
        pref.set_engine_profiles(ModelRc::new(VecModel::from(items)));

        let Some(profile) = selected_id
            .as_deref()
            .and_then(|id| cfg.engine_by_id(id))
            .cloned()
        else {
            pref.set_has_selected_engine(false);
            pref.set_selected_engine_id(SharedString::new());
            pref.set_selected_engine_is_active(false);
            return;
        };

        pref.set_has_selected_engine(true);
        pref.set_selected_engine_id(SharedString::from(profile.id.as_str()));
        pref.set_selected_engine_is_active(active_id.as_deref() == Some(profile.id.as_str()));
        pref.set_engine_name_text(SharedString::from(profile.name.as_str()));
        pref.set_engine_path_text(SharedString::from(profile.path.to_string_lossy().as_ref()));
        pref.set_engine_args_text(SharedString::from(format_cli_args(&profile.args)));
        pref.set_engine_args_error(SharedString::new());

        let kind_idx = EngineKindOverride::ALL
            .iter()
            .position(|&k| k == profile.kind)
            .and_then(|i| i32::try_from(i).ok())
            .unwrap_or(0);
        pref.set_engine_kind_index(kind_idx);
        pref.set_engine_nibbler_defaults(profile.nibbler_defaults);

        let global_default_text = match cfg.analysis.effective_default_node_limit() {
            Some(n) => format_node_limit_input(Some(n)),
            None => "Unlimited".to_owned(),
        };
        pref.set_engine_node_limit_placeholder(SharedString::from(format!(
            "Inherit default ({global_default_text})"
        )));
        pref.set_engine_node_limit_text(SharedString::from(format_engine_node_limit(
            profile.node_limit,
        )));
        let node_preset = ENGINE_NODE_LIMIT_PRESETS
            .iter()
            .position(|&p| p == profile.node_limit)
            .and_then(|i| i32::try_from(i).ok())
            .unwrap_or(-1);
        pref.set_engine_node_limit_preset(node_preset);
        pref.set_engine_node_limit_error(SharedString::new());

        pref.set_engine_show_ab_shortcuts(profile.kind != EngineKindOverride::Mcts);
        pref.set_engine_show_lc0_shortcuts(profile.kind != EngineKindOverride::AlphaBeta);

        let threads_text = uci_option_i64(&profile.uci_options, "Threads")
            .map_or_else(|| "Default".to_owned(), |n| n.to_string());
        pref.set_engine_threads_text(SharedString::from(threads_text));

        let hash_text = uci_option_i64(&profile.uci_options, "Hash")
            .map_or_else(|| "Default".to_owned(), |n| format!("{n} MB"));
        pref.set_engine_hash_text(SharedString::from(hash_text));

        let multipv_text = uci_option_i64(&profile.uci_options, "MultiPV")
            .map_or_else(|| "Default".to_owned(), |n| n.to_string());
        pref.set_engine_multipv_text(SharedString::from(multipv_text));

        let syzygy = uci_option_string(&profile.uci_options, "SyzygyPath").unwrap_or_default();
        pref.set_engine_syzygy_text(SharedString::from(syzygy));

        let weights = uci_option_string(&profile.uci_options, "WeightsFile").unwrap_or_default();
        pref.set_engine_weights_text(SharedString::from(weights));

        let backend = uci_option_string(&profile.uci_options, "Backend").unwrap_or_default();
        pref.set_engine_backend_text(SharedString::from(backend.as_str()));
        let backend_preset = if backend.is_empty() {
            0
        } else {
            LC0_BACKEND_PRESETS
                .iter()
                .position(|opt| {
                    opt.is_some_and(|preset| preset.eq_ignore_ascii_case(backend.as_str()))
                })
                .and_then(|i| i32::try_from(i).ok())
                .unwrap_or(-1)
        };
        pref.set_engine_backend_preset(backend_preset);

        let extra_count = profile
            .uci_options
            .keys()
            .filter(|k| {
                !COMMON_UCI_OPTION_NAMES
                    .iter()
                    .any(|common| common.eq_ignore_ascii_case(k))
            })
            .count();
        let extra_summary = if extra_count == 0 {
            "Full dynamic UCI option controls queried from the engine arrive in M5.5.".to_owned()
        } else if extra_count == 1 {
            "1 additional UCI option in config.toml. Dynamic UCI option controls arrive in M5.5."
                .to_owned()
        } else {
            format!(
                "{extra_count} additional UCI options in config.toml. Dynamic UCI option controls arrive in M5.5."
            )
        };
        pref.set_engine_extra_options_summary(SharedString::from(extra_summary));
    }

    fn sync_preferences(&mut self, pref: &PreferencesWindow, load_catalog: bool) {
        let cfg = self.config.config();
        let pov_idx = ScorePov::ALL
            .iter()
            .position(|&p| p == cfg.general.score_pov)
            .and_then(|i| i32::try_from(i).ok())
            .unwrap_or(0);
        pref.set_score_pov_index(pov_idx);

        let eval_bar_idx = EvalBarPlacement::ALL
            .iter()
            .position(|&p| p == cfg.general.eval_bar)
            .and_then(|i| i32::try_from(i).ok())
            .unwrap_or(0);
        pref.set_eval_bar_index(eval_bar_idx);
        pref.set_config_path(SharedString::from(self.config.path().display().to_string()));

        pref.set_show_arrows(cfg.analysis.show_arrows);
        let label_idx = ArrowLabel::ALL
            .iter()
            .position(|&l| l == cfg.analysis.arrow_label)
            .and_then(|i| i32::try_from(i).ok())
            .unwrap_or(0);
        pref.set_arrow_label_index(label_idx);
        pref.set_show_next_move_arrow(cfg.analysis.show_next_move_arrow);
        pref.set_show_lc0_stats(cfg.analysis.show_lc0_stats);
        pref.set_good_loss_text(SharedString::from(format_loss(
            cfg.analysis.arrow_good_loss,
        )));
        pref.set_bad_loss_text(SharedString::from(format_loss(cfg.analysis.arrow_bad_loss)));
        pref.set_max_loss_text(SharedString::from(format_loss(cfg.analysis.arrow_max_loss)));
        pref.set_min_visit_text(SharedString::from(format_visit_share_percent(
            cfg.analysis.arrow_min_visit_share,
        )));

        let limit = cfg.analysis.effective_default_node_limit();
        pref.set_node_limit_text(SharedString::from(format_node_limit_input(limit)));
        let preset_idx = NODE_LIMIT_PRESETS
            .iter()
            .position(|&p| p == limit)
            .and_then(|i| i32::try_from(i).ok())
            .unwrap_or(-1);
        pref.set_node_limit_preset(preset_idx);
        pref.set_node_limit_error(SharedString::new());

        let shortcuts: Vec<ShortcutItem> =
            project_shortcuts_overview(&self.keymap, cfg!(target_os = "macos"))
                .into_iter()
                .map(|row| ShortcutItem {
                    is_header: row.is_header,
                    label: SharedString::from(row.label),
                    shortcut: SharedString::from(row.shortcut),
                })
                .collect();
        pref.set_shortcuts(ModelRc::new(VecModel::from(shortcuts)));

        self.sync_board_preferences(pref, load_catalog);
        self.sync_engine_preferences(pref);
    }

    fn open_preferences(&mut self) {
        let Some(pref) = self.preferences.as_ref().and_then(slint::Weak::upgrade) else {
            return;
        };
        pref.set_save_error(SharedString::new());
        self.sync_preferences(&pref, true);
        if let Err(err) = pref.show() {
            eprintln!("luft: failed to open Preferences window: {err}");
        } else {
            pref.invoke_focus_window();
        }
    }

    fn persist_preference(&mut self, update: &PreferenceUpdate, window: &MainWindow) {
        let mut save_err: Option<String> = None;
        let result = match update {
            PreferenceUpdate::ScorePov(pov) => Some(self.config.set_score_pov(*pov)),
            PreferenceUpdate::EvalBar(placement) => Some(self.config.set_eval_bar(*placement)),
            PreferenceUpdate::BoardPieces(id) => {
                let dir = self
                    .asset_catalog
                    .as_ref()
                    .and_then(|c| c.piece_sets.iter().find(|e| e.set.id == *id))
                    .map(|e| e.set.dir.clone())
                    .or_else(|| {
                        let (set, _) = resolve_piece_set(&self.asset_roots, id);
                        set.filter(|s| s.id == *id).map(|s| s.dir)
                    });
                match dir {
                    Some(dir) => match load_piece_images(&dir) {
                        Ok(images) => {
                            self.pieces = images;
                            Some(self.config.set_board_pieces(id))
                        }
                        Err(err) => {
                            let msg = format!("Failed to load piece set `{id}`: {err:#}");
                            eprintln!("luft: {msg}");
                            Self::set_status_banner(window, &msg, true);
                            save_err = Some(msg);
                            None
                        }
                    },
                    None => {
                        let msg = format!("Piece set `{id}` not found");
                        eprintln!("luft: {msg}");
                        Self::set_status_banner(window, &msg, true);
                        save_err = Some(msg);
                        None
                    }
                }
            }
            PreferenceUpdate::BoardTheme(id) => {
                let cached = self
                    .asset_catalog
                    .as_ref()
                    .and_then(|c| c.board_themes.iter().find(|e| e.theme.id == *id))
                    .map(|e| (e.theme.clone(), e.texture.clone()));
                let (theme, preloaded) = match cached {
                    Some((theme, tex)) => (Some(theme), tex),
                    None => {
                        let (resolved, _) = resolve_board_theme(&self.asset_roots, id);
                        if resolved.id == *id {
                            (Some(resolved), None)
                        } else {
                            (None, None)
                        }
                    }
                };
                match theme {
                    Some(theme) => {
                        let (applied_tex, warning) = apply_board_theme(window, &theme, preloaded);
                        if let Some(warn) = warning {
                            eprintln!("luft: {warn}");
                            Self::set_status_banner(window, &warn, true);
                        }
                        self.set_active_theme(theme, applied_tex);
                        Some(self.config.set_board_theme(id))
                    }
                    None => {
                        let msg = format!("Board theme `{id}` not found");
                        eprintln!("luft: {msg}");
                        Self::set_status_banner(window, &msg, true);
                        save_err = Some(msg);
                        None
                    }
                }
            }
            PreferenceUpdate::BoardCoordinates(coords) => {
                Some(self.config.set_board_coordinates(*coords))
            }
            PreferenceUpdate::HighlightLastMove(show) => {
                Some(self.config.set_highlight_last_move(*show))
            }
            PreferenceUpdate::HighlightCheck(show) => Some(self.config.set_highlight_check(*show)),
            PreferenceUpdate::ShowLegalMoves(show) => Some(self.config.set_show_legal_moves(*show)),
            PreferenceUpdate::ShowArrows(show) => Some(self.config.set_show_arrows(*show)),
            PreferenceUpdate::ArrowLabel(label) => Some(self.config.set_arrow_label(*label)),
            PreferenceUpdate::ShowNextMoveArrow(show) => {
                Some(self.config.set_show_next_move_arrow(*show))
            }
            PreferenceUpdate::ShowLc0Stats(show) => Some(self.config.set_show_lc0_stats(*show)),
            PreferenceUpdate::ArrowGoodLoss(loss) => Some(self.config.set_arrow_good_loss(*loss)),
            PreferenceUpdate::ArrowBadLoss(loss) => Some(self.config.set_arrow_bad_loss(*loss)),
            PreferenceUpdate::ArrowMaxLoss(loss) => Some(self.config.set_arrow_max_loss(*loss)),
            PreferenceUpdate::ArrowMinVisitShare(share) => {
                Some(self.config.set_arrow_min_visit_share(*share))
            }
            PreferenceUpdate::DefaultNodeLimit(limit) => {
                Some(self.config.set_default_node_limit(*limit))
            }
            PreferenceUpdate::ResetAnalysisThresholds => Some(self.config.reset_arrow_thresholds()),
            PreferenceUpdate::AddEngineProfile => {
                let id = self.config.config().next_engine_id("engine");
                let profile = EngineProfile {
                    id: id.clone(),
                    name: "New Engine".to_owned(),
                    ..EngineProfile::default()
                };
                self.selected_engine_pref_id = Some(id);
                let res = self.config.upsert_engine_profile(profile);
                self.sync_engine_menu(window);
                Some(res)
            }
            PreferenceUpdate::RemoveEngineProfile(id) => {
                let was_running = self.engine.as_ref().is_some_and(|s| s.profile_id() == id);
                let res = self.config.remove_engine_profile(id);
                if self.selected_engine_pref_id.as_deref() == Some(id.as_str()) {
                    self.selected_engine_pref_id = self
                        .config
                        .config()
                        .active_engine_profile()
                        .map(|p| p.id.clone());
                }
                if was_running {
                    if let Some(session) = self.engine.take() {
                        session.shutdown_in_background();
                    }
                    self.analysis.clear();
                    if self.config.config().engines.is_empty() && self.state.analysis_enabled() {
                        self.state.apply(Action::SetAnalysis(false));
                        self.sync_menu(window);
                    }
                    self.sync_engine(window);
                }
                self.sync_engine_menu(window);
                Some(res)
            }
            PreferenceUpdate::UpdateEngineProfile(updated) => {
                let previous = self.config.config().engine_by_id(&updated.id).cloned();
                let res = self.config.upsert_engine_profile(updated.clone());
                self.sync_engine_menu(window);
                if self
                    .engine
                    .as_ref()
                    .is_some_and(|s| s.profile_id() == updated.id)
                {
                    let needs_restart = previous.as_ref().is_none_or(|old| {
                        old.path != updated.path
                            || old.args != updated.args
                            || old.kind != updated.kind
                            || old.nibbler_defaults != updated.nibbler_defaults
                    });
                    if needs_restart {
                        self.analysis.clear();
                        if let Some(session) = self.engine.take() {
                            session.shutdown_in_background();
                        }
                        self.sync_engine(window);
                    } else if previous
                        .as_ref()
                        .is_none_or(|old| old.node_limit != updated.node_limit)
                    {
                        self.sync_engine(window);
                    } else if previous.as_ref().is_none_or(|old| old.name != updated.name) {
                        if let Some(session) = &mut self.engine {
                            session.set_profile_name(updated.display_name().to_owned());
                        }
                        self.sync_analysis_view(window);
                    }
                }
                Some(res)
            }
            PreferenceUpdate::SetEngineUciOption {
                profile_id,
                name,
                value,
            } => {
                if let Some(mut profile) = self.config.config().engine_by_id(profile_id).cloned() {
                    let prev_val = find_uci_option(&profile.uci_options, name).cloned();
                    if prev_val == *value {
                        None
                    } else {
                        set_uci_option_case_insensitive(
                            &mut profile.uci_options,
                            name,
                            value.clone(),
                        );
                        let res = self.config.upsert_engine_profile(profile);
                        if self
                            .engine
                            .as_ref()
                            .is_some_and(|s| s.profile_id() == profile_id)
                        {
                            let invalidates = option_invalidates_analysis_cache(name);
                            if invalidates {
                                self.analysis.clear();
                            }
                            match value {
                                Some(val) => {
                                    let report = if let Some(session) = &mut self.engine {
                                        session.set_option(
                                            name,
                                            &val.to_uci_value(),
                                            &mut self.analysis,
                                        )
                                    } else {
                                        DrainReport::default()
                                    };
                                    self.handle_engine_report(&report, window);
                                    self.sync_analysis_view(window);
                                    self.sync_engine_arrows(window);
                                    self.sync_eval_bar(window);
                                }
                                None => {
                                    // Removing an override restarts the engine so it reverts to its
                                    // own (or Nibbler) default.
                                    if let Some(session) = self.engine.take() {
                                        session.shutdown_in_background();
                                    }
                                    self.sync_engine(window);
                                }
                            }
                        }
                        Some(res)
                    }
                } else {
                    None
                }
            }
        };
        if let Some(Err(err)) = result {
            let msg = format!("Failed to save config: {err:#}");
            eprintln!("luft: {msg}");
            Self::set_status_banner(window, &msg, true);
            save_err = Some(msg);
        }
        if let Some(pref) = self.preferences.as_ref().and_then(slint::Weak::upgrade) {
            self.sync_preferences(&pref, false);
            pref.set_save_error(save_err.map(SharedString::from).unwrap_or_default());
        }
    }

    fn switch_engine(&mut self, id: &str, window: &MainWindow) {
        if self.config.config().engine_by_id(id).is_none() {
            Self::set_status_banner(window, &format!("Unknown engine profile \"{id}\""), true);
            return;
        }
        if let Err(err) = self.config.set_active_engine(id) {
            eprintln!("luft: {err:#}");
            Self::set_status_banner(window, "Failed to save the engine choice to config", true);
        }
        if self.engine.as_ref().is_some_and(|s| s.profile_id() != id)
            && let Some(session) = self.engine.take()
        {
            session.shutdown_in_background();
            self.analysis.clear();
        }
        self.sync_engine_menu(window);
        self.sync_engine(window);
        if let Some(pref) = self.preferences.as_ref().and_then(slint::Weak::upgrade) {
            self.sync_preferences(&pref, false);
        }
    }

    fn set_status_banner(window: &MainWindow, message: &str, is_error: bool) {
        window.set_status_banner_text(SharedString::from(message));
        window.set_status_banner_is_error(is_error);
    }

    fn clear_status_banner(window: &MainWindow) {
        window.set_status_banner_text(SharedString::new());
        window.set_status_banner_is_error(false);
    }

    fn poll_file_io(&mut self, window: &MainWindow) {
        let events = self.file_io.drain_events();
        for event in events {
            match event {
                FileIoEvent::Opened { path, games } => {
                    self.dispatch(window, Action::PgnFileLoaded { path, games });
                }
                FileIoEvent::Saved { path, revision } => {
                    self.dispatch(window, Action::PgnFileSaved { path, revision });
                }
                FileIoEvent::PathPicked { target, path } => match target {
                    PathPickTarget::EngineBinary { profile_id } => {
                        if let Some(mut profile) =
                            self.config.config().engine_by_id(&profile_id).cloned()
                        {
                            profile.path = path.clone();
                            if (profile.name.trim().is_empty()
                                || profile.name.trim() == "New Engine")
                                && let Some(inferred) = infer_engine_name_from_path(&path)
                            {
                                profile.name = inferred;
                            }
                            self.dispatch(
                                window,
                                Action::UpdatePreference(PreferenceUpdate::UpdateEngineProfile(
                                    profile,
                                )),
                            );
                        }
                    }
                    PathPickTarget::EngineWeightsFile { profile_id } => {
                        self.dispatch(
                            window,
                            Action::UpdatePreference(PreferenceUpdate::SetEngineUciOption {
                                profile_id,
                                name: "WeightsFile".to_owned(),
                                value: Some(UciOptionValue::String(
                                    path.to_string_lossy().into_owned(),
                                )),
                            }),
                        );
                    }
                    PathPickTarget::EngineSyzygyPath { profile_id } => {
                        self.dispatch(
                            window,
                            Action::UpdatePreference(PreferenceUpdate::SetEngineUciOption {
                                profile_id,
                                name: "SyzygyPath".to_owned(),
                                value: Some(UciOptionValue::String(
                                    path.to_string_lossy().into_owned(),
                                )),
                            }),
                        );
                    }
                },
                FileIoEvent::Cancelled => {}
                FileIoEvent::Failed(msg) => {
                    self.dispatch(window, Action::FileIoFailed(msg));
                }
            }
        }
    }

    fn sync_drag_ghost(&self, window: &MainWindow) {
        if let Some(ghost) = self.pointer.drag_ghost() {
            if let Some(img) = self.pieces.get(piece_asset_code(ghost.piece)) {
                window.set_drag_piece(img.clone());
            }
            window.set_drag_x(ghost.x_norm);
            window.set_drag_y(ghost.y_norm);
            window.set_drag_active(true);
        } else {
            window.set_drag_active(false);
        }
    }

    fn sync_board(&mut self, window: &MainWindow) {
        let squares = build_board_squares(
            &self.state,
            &self.pointer,
            self.preview.as_ref(),
            &self.pieces,
        );
        window.set_squares(ModelRc::from(Rc::new(VecModel::from(squares))));
        let show_outside = self.state.board_coordinates() == BoardCoordinates::Outside;
        window.set_show_outside_coords(show_outside);
        if show_outside {
            let (ranks, files) = outside_coordinate_labels(self.state.board_flipped());
            let rank_items: Vec<SharedString> = ranks
                .into_iter()
                .map(|c| SharedString::from(c.to_string()))
                .collect();
            let file_items: Vec<SharedString> = files
                .into_iter()
                .map(|c| SharedString::from(c.to_string()))
                .collect();
            window.set_outside_rank_labels(ModelRc::new(VecModel::from(rank_items)));
            window.set_outside_file_labels(ModelRc::new(VecModel::from(file_items)));
        }
        self.sync_drag_ghost(window);
        self.sync_engine_arrows(window);
        self.sync_eval_bar(window);

        if let Some(pending) = self.state.pending_promotion() {
            let choices: Vec<PromotionChoice> =
                project_promotion_choices(pending, self.state.board_flipped())
                    .into_iter()
                    .enumerate()
                    .map(|(idx, choice)| PromotionChoice {
                        col: i32::from(choice.col),
                        row: i32::from(choice.row),
                        role_index: idx as i32,
                        piece: self
                            .pieces
                            .get(piece_asset_code(choice.piece))
                            .cloned()
                            .unwrap_or_default(),
                    })
                    .collect();
            window.set_promotion_choices(ModelRc::from(Rc::new(VecModel::from(choices))));
            window.set_promotion_active(true);
        } else {
            window.set_promotion_active(false);
        }
    }

    fn sync_move_list(&mut self, window: &MainWindow) {
        let view = project_move_list(&self.state);
        let rows = build_move_list_rows(&view);
        let (scroll_y, scroll_h) = view.active_scroll_target();

        window.set_move_rows(ModelRc::from(Rc::new(VecModel::from(rows))));
        window.set_move_list_content_height(view.total_height_px);
        window.set_move_status_title(SharedString::from(view.status_title.as_str()));
        window.set_move_status_subtitle(SharedString::from(view.status_subtitle.as_str()));
        window.set_move_is_at_root(view.is_at_root);
        window.set_move_can_go_back(view.can_go_back);
        window.set_move_can_go_forward(view.can_go_forward);
        window.invoke_ensure_move_visible(scroll_y, scroll_h);

        self.move_list = view;
    }

    fn apply_effects(&mut self, effects: &[Effect], window: &MainWindow) {
        let mut needs_board = false;
        let mut needs_move_list = false;
        let mut needs_game_picker = false;
        let mut needs_window_title = false;
        let mut status_update: Option<(&str, bool)> = None;
        let mut game_replaced = false;
        let mut needs_engine = false;
        let mut needs_analysis_view = false;
        let mut switch_engine: Option<&str> = None;
        let mut play_engine_line = None;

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
                Effect::SyncWindowTitle => {
                    needs_window_title = true;
                }
                Effect::PositionChanged(_) => {
                    // The board shows the new position, not a preview from the old one.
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
                Effect::SwitchEngine(id) => switch_engine = Some(id),
                Effect::SyncAnalysisView => needs_analysis_view = true,
                Effect::PlayEngineLine(rank) => play_engine_line = Some(*rank),
                Effect::OpenPreferences => self.open_preferences(),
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
                Effect::GameReplaced => {
                    self.line_hover = None;
                    self.preview = None;
                    game_replaced = true;
                    needs_engine = true;
                    needs_board = true;
                    needs_move_list = true;
                    needs_game_picker = true;
                    needs_window_title = true;
                }
                Effect::CopyToClipboard(text) => {
                    if let Err(err) = self.clipboard.set_text(text) {
                        eprintln!("luft: {err:#}");
                        status_update = Some(("Failed to copy to clipboard", true));
                    }
                }
                Effect::ReadClipboardForSmartPaste => match self.clipboard.get_text() {
                    Ok(Some(text)) => {
                        let paste_effects = self.state.apply(Action::ApplySmartPaste(text));
                        self.apply_effects(&paste_effects, window);
                    }
                    Ok(None) => {
                        status_update = Some(("Clipboard is empty or does not contain text", true));
                    }
                    Err(err) => {
                        eprintln!("luft: {err:#}");
                        status_update = Some(("Failed to read system clipboard", true));
                    }
                },
                Effect::OpenPgnDialog { initial_dir } => {
                    self.file_io.submit(FileIoRequest::OpenPgnDialog {
                        initial_dir: initial_dir.clone(),
                    });
                }
                Effect::SavePgnDialog {
                    initial_dir,
                    suggested_name,
                    contents,
                    revision,
                } => {
                    self.file_io.submit(FileIoRequest::SavePgnDialog {
                        initial_dir: initial_dir.clone(),
                        suggested_name: suggested_name.clone(),
                        contents: contents.clone(),
                        revision: *revision,
                    });
                }
                Effect::WritePgnFile {
                    path,
                    contents,
                    revision,
                } => {
                    self.file_io.submit(FileIoRequest::WritePgnFile {
                        path: path.clone(),
                        contents: contents.clone(),
                        revision: *revision,
                    });
                }
                Effect::ShowStatus(msg) => {
                    status_update = Some((msg.as_str(), false));
                }
                Effect::ShowError(msg) => {
                    eprintln!("luft: {msg}");
                    status_update = Some((msg.as_str(), true));
                }
            }
        }

        if let Some((msg, is_error)) = status_update {
            Self::set_status_banner(window, msg, is_error);
        } else if game_replaced {
            Self::clear_status_banner(window);
        }

        if needs_board {
            self.sync_board(window);
        }
        if needs_move_list {
            self.sync_move_list(window);
        }
        if needs_game_picker {
            self.sync_game_picker(window);
        }
        if needs_window_title {
            self.sync_window_title(window);
        }
        if needs_board || needs_move_list || needs_game_picker || needs_analysis_view {
            self.sync_menu(window);
        }
        if game_replaced {
            // `NodeId`s restart in a new tree: cached analysis no longer applies.
            self.analysis.clear();
            if let Some(session) = &mut self.engine {
                let report = session.new_game(&mut self.analysis);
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
    }

    fn dispatch(&mut self, window: &MainWindow, action: Action) {
        let reset_drag = self.pointer.reset();
        let effects = self.state.apply(action);
        if effects.is_empty() && reset_drag {
            self.sync_board(window);
        } else {
            self.apply_effects(&effects, window);
        }
    }
}

/// Translate Slint's `KeyEvent.text` into our platform-neutral [`Key`].
///
/// Checks special keys before printable chars and falls back to ASCII control-letter
/// decoding (`0x01`..=`0x1a`) when `ctrl_or_meta` is held (for X11/Wayland/Qt backends).
fn slint_text_to_key(text: &str, ctrl_or_meta: bool) -> Option<Key> {
    let mut chars = text.chars();
    let ch = chars.next()?;
    if chars.next().is_some() {
        return None;
    }

    if ch == char::from(SlintKey::LeftArrow) {
        Some(Key::Left)
    } else if ch == char::from(SlintKey::RightArrow) {
        Some(Key::Right)
    } else if ch == char::from(SlintKey::UpArrow) {
        Some(Key::Up)
    } else if ch == char::from(SlintKey::DownArrow) {
        Some(Key::Down)
    } else if ch == char::from(SlintKey::Home) {
        Some(Key::Home)
    } else if ch == char::from(SlintKey::End) {
        Some(Key::End)
    } else if ch == char::from(SlintKey::Backspace) {
        Some(Key::Backspace)
    } else if ch == char::from(SlintKey::Return) {
        Some(Key::Enter)
    } else if ch == char::from(SlintKey::Escape) {
        Some(Key::Escape)
    } else if ch == char::from(SlintKey::Space) || ch == ' ' {
        Some(Key::Space)
    } else if ch == char::from(SlintKey::F1) {
        Some(Key::F(1))
    } else if ch == char::from(SlintKey::F2) {
        Some(Key::F(2))
    } else if ch == char::from(SlintKey::F3) {
        Some(Key::F(3))
    } else if ch == char::from(SlintKey::F4) {
        Some(Key::F(4))
    } else if ch == char::from(SlintKey::F5) {
        Some(Key::F(5))
    } else if ch == char::from(SlintKey::F6) {
        Some(Key::F(6))
    } else if ch == char::from(SlintKey::F7) {
        Some(Key::F(7))
    } else if ch == char::from(SlintKey::F8) {
        Some(Key::F(8))
    } else if ch == char::from(SlintKey::F9) {
        Some(Key::F(9))
    } else if ch == char::from(SlintKey::F10) {
        Some(Key::F(10))
    } else if ch == char::from(SlintKey::F11) {
        Some(Key::F(11))
    } else if ch == char::from(SlintKey::F12) {
        Some(Key::F(12))
    } else if !ch.is_control() {
        Some(Key::char(ch))
    } else if ctrl_or_meta && (1..=26).contains(&(ch as u32)) {
        Some(Key::char((b'a' + (ch as u8) - 1) as char))
    } else {
        None
    }
}

fn wire_ui_callbacks(
    window: &MainWindow,
    controller: Rc<RefCell<UiController>>,
    wire_board_pointer: bool,
) {
    if wire_board_pointer {
        {
            let win_weak = window.as_weak();
            let controller = Rc::clone(&controller);
            window.on_board_left_down(move |nx, ny| {
                let Some(win) = win_weak.upgrade() else {
                    return;
                };
                let mut ctrl = controller.borrow_mut();
                let UiController {
                    ref mut state,
                    ref mut pointer,
                    ref head_moves,
                    ..
                } = *ctrl;
                let effects = pointer.on_left_down(nx, ny, state, head_moves);
                ctrl.apply_effects(&effects, &win);
            });
        }

        {
            let win_weak = window.as_weak();
            let controller = Rc::clone(&controller);
            window.on_board_pointer_move(move |nx, ny| {
                let Some(win) = win_weak.upgrade() else {
                    return;
                };
                let mut ctrl = controller.borrow_mut();
                let flipped = ctrl.state.board_flipped();
                match ctrl.pointer.on_pointer_move(nx, ny, flipped) {
                    PointerMoveUpdate::None => {}
                    PointerMoveUpdate::GhostOnly => ctrl.sync_drag_ghost(&win),
                    PointerMoveUpdate::BoardAndGhost => ctrl.sync_board(&win),
                }
            });
        }

        {
            let win_weak = window.as_weak();
            let controller = Rc::clone(&controller);
            window.on_board_left_up(move |nx, ny| {
                let Some(win) = win_weak.upgrade() else {
                    return;
                };
                let mut ctrl = controller.borrow_mut();
                let UiController {
                    ref mut state,
                    ref mut pointer,
                    ..
                } = *ctrl;
                let effects = pointer.on_left_up(nx, ny, state);
                ctrl.apply_effects(&effects, &win);
            });
        }

        {
            let win_weak = window.as_weak();
            let controller = Rc::clone(&controller);
            window.on_board_left_cancel(move || {
                let Some(win) = win_weak.upgrade() else {
                    return;
                };
                let mut ctrl = controller.borrow_mut();
                if ctrl.pointer.on_cancel() {
                    ctrl.sync_board(&win);
                }
            });
        }
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_promotion_chosen(move |role_index| {
            let Some(win) = win_weak.upgrade() else {
                return;
            };
            if let Some(role) = promotion_role_from_index(role_index) {
                controller
                    .borrow_mut()
                    .dispatch(&win, Action::ChoosePromotion(role));
            }
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_promotion_cancelled(move || {
            let Some(win) = win_weak.upgrade() else {
                return;
            };
            controller
                .borrow_mut()
                .dispatch(&win, Action::CancelInteraction);
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_move_selected(move |raw_id| {
            let Some(win) = win_weak.upgrade() else {
                return;
            };
            let mut ctrl = controller.borrow_mut();
            if let Some(node_id) = ctrl.move_list.resolve_raw_id(raw_id) {
                ctrl.dispatch(&win, Action::SelectNode(node_id));
            }
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_nav_first(move || {
            if let Some(win) = win_weak.upgrade() {
                controller.borrow_mut().dispatch(&win, Action::FirstMove);
            }
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_nav_prev(move || {
            if let Some(win) = win_weak.upgrade() {
                controller.borrow_mut().dispatch(&win, Action::PrevMove);
            }
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_nav_next(move || {
            if let Some(win) = win_weak.upgrade() {
                controller.borrow_mut().dispatch(&win, Action::NextMove);
            }
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_nav_last(move || {
            if let Some(win) = win_weak.upgrade() {
                controller.borrow_mut().dispatch(&win, Action::LastMove);
            }
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_nav_flip(move || {
            if let Some(win) = win_weak.upgrade() {
                controller.borrow_mut().dispatch(&win, Action::FlipBoard);
            }
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_menu_action(move |command_id| {
            let Some(win) = win_weak.upgrade() else {
                return;
            };
            if let Some(cmd) = MenuCommand::from_id(command_id.as_str()) {
                controller.borrow_mut().dispatch(&win, cmd.to_action());
            } else if let Some(id) = command_id.strip_prefix(ENGINE_MENU_PREFIX) {
                controller
                    .borrow_mut()
                    .dispatch(&win, Action::SelectEngine(id.to_owned()));
            }
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_analysis_line_hovered(move |row, plies| {
            let (Some(win), Ok(row), Ok(plies)) = (
                win_weak.upgrade(),
                usize::try_from(row),
                usize::try_from(plies),
            ) else {
                return;
            };
            controller
                .borrow_mut()
                .set_line_hover(Some(LineHover { row, plies }), &win);
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_analysis_line_unhovered(move |row, plies| {
            let (Some(win), Ok(row), Ok(plies)) = (
                win_weak.upgrade(),
                usize::try_from(row),
                usize::try_from(plies),
            ) else {
                return;
            };
            let mut ctrl = controller.borrow_mut();
            // Moving between moves may report the new hover before the old one ends.
            if ctrl.line_hover == Some(LineHover { row, plies }) {
                ctrl.set_line_hover(None, &win);
            }
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_analysis_line_clicked(move |row, plies| {
            let (Some(win), Ok(row), Ok(plies)) = (
                win_weak.upgrade(),
                usize::try_from(row),
                usize::try_from(plies),
            ) else {
                return;
            };
            let mut ctrl = controller.borrow_mut();
            if !ctrl.state.game_picker_open() {
                ctrl.play_shown_line(row, plies, &win);
            }
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_game_picker_requested(move || {
            if let Some(win) = win_weak.upgrade() {
                controller
                    .borrow_mut()
                    .dispatch(&win, Action::OpenGamePicker);
            }
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_game_picker_selected(move |index| {
            let Some(win) = win_weak.upgrade() else {
                return;
            };
            if let Ok(idx) = usize::try_from(index) {
                controller
                    .borrow_mut()
                    .dispatch(&win, Action::SelectGame(idx));
            }
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_game_picker_closed(move || {
            if let Some(win) = win_weak.upgrade() {
                controller
                    .borrow_mut()
                    .dispatch(&win, Action::CloseGamePicker);
            }
        });
    }

    {
        let win_weak = window.as_weak();
        window.on_status_banner_dismissed(move || {
            if let Some(win) = win_weak.upgrade() {
                UiController::clear_status_banner(&win);
            }
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_key_pressed_event(move |text, ctrl_mod, meta, alt, shift| {
            let Some(key) = slint_text_to_key(text.as_str(), ctrl_mod || meta) else {
                return false;
            };
            let chord = KeyChord::new(Modifiers::from_host_raw(ctrl_mod, meta, alt, shift), key);
            let mut ctrl = controller.borrow_mut();
            let Some(action) = ctrl.keymap.lookup(chord, false).cloned() else {
                return false;
            };
            if ctrl.state.game_picker_open() && action != Action::CancelInteraction {
                return true;
            }
            let Some(win) = win_weak.upgrade() else {
                return false;
            };

            ctrl.dispatch(&win, action);
            true
        });
    }
}

fn chunk_piece_sets(entries: &[PieceSetEntry], active_id: &str) -> Vec<PieceSetRow> {
    let mut rows = Vec::new();
    for chunk in entries.chunks(PIECE_SET_GRID_COLS) {
        let mut items: Vec<PieceSetOption> = chunk
            .iter()
            .map(|entry| PieceSetOption {
                empty: false,
                id: SharedString::from(entry.set.id.as_str()),
                name: SharedString::from(piece_set_display_name(&entry.set.id)),
                is_user: entry.set.source == AssetSource::User,
                active: entry.set.id == active_id,
                preview_light: entry.preview_light.clone(),
                preview_dark: entry.preview_dark.clone(),
            })
            .collect();
        while items.len() < PIECE_SET_GRID_COLS {
            items.push(PieceSetOption {
                empty: true,
                id: SharedString::new(),
                name: SharedString::new(),
                is_user: false,
                active: false,
                preview_light: Image::default(),
                preview_dark: Image::default(),
            });
        }
        rows.push(PieceSetRow {
            items: ModelRc::new(VecModel::from(items)),
        });
    }
    rows
}

fn chunk_board_themes(
    entries: &[&BoardThemeEntry],
    active_id: &str,
    cols: usize,
) -> Vec<BoardThemeRow> {
    let mut rows = Vec::new();
    for chunk in entries.chunks(cols) {
        let mut items: Vec<BoardThemeOption> = chunk
            .iter()
            .map(|entry| BoardThemeOption {
                empty: false,
                id: SharedString::from(entry.theme.id.as_str()),
                name: SharedString::from(entry.theme.name.as_str()),
                light: slint_color(entry.theme.light),
                dark: slint_color(entry.theme.dark),
                textured: entry.texture.is_some(),
                texture: entry.texture.clone().unwrap_or_default(),
                is_user: entry.theme.source == AssetSource::User,
                active: entry.theme.id == active_id,
            })
            .collect();
        while items.len() < cols {
            items.push(BoardThemeOption {
                empty: true,
                id: SharedString::new(),
                name: SharedString::new(),
                light: slint::Color::default(),
                dark: slint::Color::default(),
                textured: false,
                texture: Image::default(),
                is_user: false,
                active: false,
            });
        }
        rows.push(BoardThemeRow {
            items: ModelRc::new(VecModel::from(items)),
        });
    }
    rows
}

fn find_uci_option<'a>(
    options: &'a BTreeMap<String, UciOptionValue>,
    name: &str,
) -> Option<&'a UciOptionValue> {
    options
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v)
}

fn uci_option_i64(options: &BTreeMap<String, UciOptionValue>, name: &str) -> Option<i64> {
    match find_uci_option(options, name)? {
        UciOptionValue::Int(n) => Some(*n),
        UciOptionValue::String(s) => s.trim().parse::<i64>().ok(),
        UciOptionValue::Bool(_) => None,
    }
}

fn uci_option_string(options: &BTreeMap<String, UciOptionValue>, name: &str) -> Option<String> {
    find_uci_option(options, name).map(ToString::to_string)
}

fn set_uci_option_case_insensitive(
    options: &mut BTreeMap<String, UciOptionValue>,
    name: &str,
    value: Option<UciOptionValue>,
) {
    let existing_keys: Vec<String> = options
        .keys()
        .filter(|k| k.eq_ignore_ascii_case(name))
        .cloned()
        .collect();
    for key in existing_keys {
        options.remove(&key);
    }
    if let Some(val) = value {
        options.insert(name.to_owned(), val);
    }
}

fn initial_dir_for_path(path: &Path) -> Option<PathBuf> {
    if path.is_dir() {
        return Some(path.to_path_buf());
    }
    path.parent()
        .filter(|p| !p.as_os_str().is_empty() && p.is_dir())
        .map(Path::to_path_buf)
}

fn wire_preferences_callbacks(
    main_window: &MainWindow,
    pref_window: &PreferencesWindow,
    controller: Rc<RefCell<UiController>>,
) {
    controller
        .borrow_mut()
        .set_preferences_window(pref_window.as_weak());
    controller.borrow_mut().sync_preferences(pref_window, false);

    let dispatch_pref = |update: PreferenceUpdate,
                         main_weak: &slint::Weak<MainWindow>,
                         controller: &Rc<RefCell<UiController>>| {
        if let Some(win) = main_weak.upgrade() {
            controller
                .borrow_mut()
                .dispatch(&win, Action::UpdatePreference(update));
        }
    };

    {
        let main_weak = main_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_score_pov_selected(move |idx| {
            if let Some(&pov) = usize::try_from(idx).ok().and_then(|i| ScorePov::ALL.get(i)) {
                dispatch_pref(PreferenceUpdate::ScorePov(pov), &main_weak, &controller);
            }
        });
    }

    {
        let main_weak = main_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_eval_bar_selected(move |idx| {
            if let Some(&placement) = usize::try_from(idx)
                .ok()
                .and_then(|i| EvalBarPlacement::ALL.get(i))
            {
                dispatch_pref(
                    PreferenceUpdate::EvalBar(placement),
                    &main_weak,
                    &controller,
                );
            }
        });
    }

    {
        let main_weak = main_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_piece_set_selected(move |id| {
            dispatch_pref(
                PreferenceUpdate::BoardPieces(id.to_string()),
                &main_weak,
                &controller,
            );
        });
    }

    {
        let main_weak = main_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_board_theme_selected(move |id| {
            dispatch_pref(
                PreferenceUpdate::BoardTheme(id.to_string()),
                &main_weak,
                &controller,
            );
        });
    }

    {
        let main_weak = main_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_board_coordinates_selected(move |idx| {
            if let Some(&coords) = usize::try_from(idx)
                .ok()
                .and_then(|i| BoardCoordinates::ALL.get(i))
            {
                dispatch_pref(
                    PreferenceUpdate::BoardCoordinates(coords),
                    &main_weak,
                    &controller,
                );
            }
        });
    }

    {
        let main_weak = main_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_highlight_last_move_toggled(move |show| {
            dispatch_pref(
                PreferenceUpdate::HighlightLastMove(show),
                &main_weak,
                &controller,
            );
        });
    }

    {
        let main_weak = main_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_highlight_check_toggled(move |show| {
            dispatch_pref(
                PreferenceUpdate::HighlightCheck(show),
                &main_weak,
                &controller,
            );
        });
    }

    {
        let main_weak = main_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_show_legal_moves_toggled(move |show| {
            dispatch_pref(
                PreferenceUpdate::ShowLegalMoves(show),
                &main_weak,
                &controller,
            );
        });
    }

    // --- Engines tab (M5.4) ---
    {
        let main_weak = main_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_engine_add_requested(move || {
            dispatch_pref(PreferenceUpdate::AddEngineProfile, &main_weak, &controller);
        });
    }

    {
        let pref_weak = pref_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_engine_selected(move |id| {
            let mut ctrl = controller.borrow_mut();
            ctrl.selected_engine_pref_id = Some(id.to_string());
            if let Some(pref) = pref_weak.upgrade() {
                ctrl.sync_engine_preferences(&pref);
            }
        });
    }

    {
        let main_weak = main_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_engine_set_active_requested(move |id| {
            if let Some(win) = main_weak.upgrade() {
                controller
                    .borrow_mut()
                    .dispatch(&win, Action::SelectEngine(id.to_string()));
            }
        });
    }

    {
        let main_weak = main_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_engine_remove_requested(move |id| {
            dispatch_pref(
                PreferenceUpdate::RemoveEngineProfile(id.to_string()),
                &main_weak,
                &controller,
            );
        });
    }

    {
        let main_weak = main_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_engine_name_submitted(move |text| {
            let Some(mut profile) = controller.borrow().selected_engine_profile() else {
                return;
            };
            let trimmed = text.trim().to_owned();
            if profile.name == trimmed {
                return;
            }
            profile.name = trimmed;
            dispatch_pref(
                PreferenceUpdate::UpdateEngineProfile(profile),
                &main_weak,
                &controller,
            );
        });
    }

    {
        let main_weak = main_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_engine_path_submitted(move |text| {
            let Some(mut profile) = controller.borrow().selected_engine_profile() else {
                return;
            };
            let next_path = PathBuf::from(text.trim());
            if profile.path == next_path {
                return;
            }
            profile.path = next_path.clone();
            if (profile.name.trim().is_empty() || profile.name.trim() == "New Engine")
                && let Some(inferred) = infer_engine_name_from_path(&next_path)
            {
                profile.name = inferred;
            }
            dispatch_pref(
                PreferenceUpdate::UpdateEngineProfile(profile),
                &main_weak,
                &controller,
            );
        });
    }

    {
        let main_weak = main_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_engine_browse_binary_requested(move || {
            let Some(profile) = controller.borrow().selected_engine_profile() else {
                return;
            };
            let initial_dir = initial_dir_for_path(&profile.path);
            if let Some(win) = main_weak.upgrade() {
                controller.borrow_mut().dispatch(
                    &win,
                    Action::PickEnginePath {
                        target: PathPickTarget::EngineBinary {
                            profile_id: profile.id,
                        },
                        initial_dir,
                    },
                );
            }
        });
    }

    {
        let main_weak = main_window.as_weak();
        let pref_weak = pref_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_engine_args_submitted(move |text| {
            let Some(mut profile) = controller.borrow().selected_engine_profile() else {
                return;
            };
            match parse_cli_args(text.as_str()) {
                Ok(args) => {
                    if profile.args == args {
                        if let Some(pref) = pref_weak.upgrade() {
                            pref.set_engine_args_error(SharedString::new());
                        }
                        return;
                    }
                    profile.args = args;
                    dispatch_pref(
                        PreferenceUpdate::UpdateEngineProfile(profile),
                        &main_weak,
                        &controller,
                    );
                }
                Err(err) => {
                    if let Some(pref) = pref_weak.upgrade() {
                        pref.set_engine_args_error(SharedString::from(err));
                    }
                }
            }
        });
    }

    {
        let main_weak = main_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_engine_kind_selected(move |idx| {
            let Some(&kind) = usize::try_from(idx)
                .ok()
                .and_then(|i| EngineKindOverride::ALL.get(i))
            else {
                return;
            };
            let Some(mut profile) = controller.borrow().selected_engine_profile() else {
                return;
            };
            if profile.kind == kind {
                return;
            }
            profile.kind = kind;
            dispatch_pref(
                PreferenceUpdate::UpdateEngineProfile(profile),
                &main_weak,
                &controller,
            );
        });
    }

    {
        let main_weak = main_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_engine_nibbler_defaults_toggled(move |enabled| {
            let Some(mut profile) = controller.borrow().selected_engine_profile() else {
                return;
            };
            if profile.nibbler_defaults == enabled {
                return;
            }
            profile.nibbler_defaults = enabled;
            dispatch_pref(
                PreferenceUpdate::UpdateEngineProfile(profile),
                &main_weak,
                &controller,
            );
        });
    }

    {
        let main_weak = main_window.as_weak();
        let pref_weak = pref_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_engine_node_limit_submitted(move |text| {
            let Some(mut profile) = controller.borrow().selected_engine_profile() else {
                return;
            };
            match parse_engine_node_limit(text.as_str()) {
                Ok(limit) => {
                    if profile.node_limit == limit {
                        if let Some(pref) = pref_weak.upgrade() {
                            pref.set_engine_node_limit_error(SharedString::new());
                        }
                        return;
                    }
                    profile.node_limit = limit;
                    dispatch_pref(
                        PreferenceUpdate::UpdateEngineProfile(profile),
                        &main_weak,
                        &controller,
                    );
                }
                Err(err) => {
                    if let Some(pref) = pref_weak.upgrade() {
                        pref.set_engine_node_limit_error(SharedString::from(err));
                    }
                }
            }
        });
    }

    {
        let main_weak = main_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_engine_node_limit_preset_selected(move |idx| {
            let Some(&limit) = usize::try_from(idx)
                .ok()
                .and_then(|i| ENGINE_NODE_LIMIT_PRESETS.get(i))
            else {
                return;
            };
            let Some(mut profile) = controller.borrow().selected_engine_profile() else {
                return;
            };
            if profile.node_limit == limit {
                return;
            }
            profile.node_limit = limit;
            dispatch_pref(
                PreferenceUpdate::UpdateEngineProfile(profile),
                &main_weak,
                &controller,
            );
        });
    }

    {
        let main_weak = main_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_engine_step_threads(move |delta| {
            let Some(profile) = controller.borrow().selected_engine_profile() else {
                return;
            };
            let current = uci_option_i64(&profile.uci_options, "Threads").unwrap_or(0);
            let next = (current + i64::from(delta)).clamp(0, 512);
            let value = (next > 0).then_some(UciOptionValue::Int(next));
            dispatch_pref(
                PreferenceUpdate::SetEngineUciOption {
                    profile_id: profile.id,
                    name: "Threads".to_owned(),
                    value,
                },
                &main_weak,
                &controller,
            );
        });
    }

    {
        let main_weak = main_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_engine_step_hash(move |delta| {
            let Some(profile) = controller.borrow().selected_engine_profile() else {
                return;
            };
            let current = uci_option_i64(&profile.uci_options, "Hash");
            let value = step_hash_mb(current, delta).map(UciOptionValue::Int);
            dispatch_pref(
                PreferenceUpdate::SetEngineUciOption {
                    profile_id: profile.id,
                    name: "Hash".to_owned(),
                    value,
                },
                &main_weak,
                &controller,
            );
        });
    }

    {
        let main_weak = main_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_engine_step_multipv(move |delta| {
            let Some(profile) = controller.borrow().selected_engine_profile() else {
                return;
            };
            let current = uci_option_i64(&profile.uci_options, "MultiPV").unwrap_or(0);
            let next = (current + i64::from(delta)).clamp(0, 20);
            let value = (next > 0).then_some(UciOptionValue::Int(next));
            dispatch_pref(
                PreferenceUpdate::SetEngineUciOption {
                    profile_id: profile.id,
                    name: "MultiPV".to_owned(),
                    value,
                },
                &main_weak,
                &controller,
            );
        });
    }

    {
        let main_weak = main_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_engine_syzygy_submitted(move |text| {
            let Some(profile) = controller.borrow().selected_engine_profile() else {
                return;
            };
            let trimmed = text.trim();
            let value = (!trimmed.is_empty()).then(|| UciOptionValue::String(trimmed.to_owned()));
            dispatch_pref(
                PreferenceUpdate::SetEngineUciOption {
                    profile_id: profile.id,
                    name: "SyzygyPath".to_owned(),
                    value,
                },
                &main_weak,
                &controller,
            );
        });
    }

    {
        let main_weak = main_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_engine_browse_syzygy_requested(move || {
            let Some(profile) = controller.borrow().selected_engine_profile() else {
                return;
            };
            let initial_dir = uci_option_string(&profile.uci_options, "SyzygyPath")
                .as_deref()
                .and_then(|p| initial_dir_for_path(Path::new(p)));
            if let Some(win) = main_weak.upgrade() {
                controller.borrow_mut().dispatch(
                    &win,
                    Action::PickEnginePath {
                        target: PathPickTarget::EngineSyzygyPath {
                            profile_id: profile.id,
                        },
                        initial_dir,
                    },
                );
            }
        });
    }

    {
        let main_weak = main_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_engine_weights_submitted(move |text| {
            let Some(profile) = controller.borrow().selected_engine_profile() else {
                return;
            };
            let trimmed = text.trim();
            let value = (!trimmed.is_empty()).then(|| UciOptionValue::String(trimmed.to_owned()));
            dispatch_pref(
                PreferenceUpdate::SetEngineUciOption {
                    profile_id: profile.id,
                    name: "WeightsFile".to_owned(),
                    value,
                },
                &main_weak,
                &controller,
            );
        });
    }

    {
        let main_weak = main_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_engine_browse_weights_requested(move || {
            let Some(profile) = controller.borrow().selected_engine_profile() else {
                return;
            };
            let initial_dir = uci_option_string(&profile.uci_options, "WeightsFile")
                .as_deref()
                .and_then(|p| initial_dir_for_path(Path::new(p)))
                .or_else(|| initial_dir_for_path(&profile.path));
            if let Some(win) = main_weak.upgrade() {
                controller.borrow_mut().dispatch(
                    &win,
                    Action::PickEnginePath {
                        target: PathPickTarget::EngineWeightsFile {
                            profile_id: profile.id,
                        },
                        initial_dir,
                    },
                );
            }
        });
    }

    {
        let main_weak = main_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_engine_backend_submitted(move |text| {
            let Some(profile) = controller.borrow().selected_engine_profile() else {
                return;
            };
            let trimmed = text.trim();
            let value = (!trimmed.is_empty()).then(|| UciOptionValue::String(trimmed.to_owned()));
            dispatch_pref(
                PreferenceUpdate::SetEngineUciOption {
                    profile_id: profile.id,
                    name: "Backend".to_owned(),
                    value,
                },
                &main_weak,
                &controller,
            );
        });
    }

    {
        let main_weak = main_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_engine_backend_preset_selected(move |idx| {
            let Some(&preset) = usize::try_from(idx)
                .ok()
                .and_then(|i| LC0_BACKEND_PRESETS.get(i))
            else {
                return;
            };
            let Some(profile) = controller.borrow().selected_engine_profile() else {
                return;
            };
            let value = preset.map(|s| UciOptionValue::String(s.to_owned()));
            dispatch_pref(
                PreferenceUpdate::SetEngineUciOption {
                    profile_id: profile.id,
                    name: "Backend".to_owned(),
                    value,
                },
                &main_weak,
                &controller,
            );
        });
    }

    {
        let main_weak = main_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_show_arrows_toggled(move |show| {
            dispatch_pref(PreferenceUpdate::ShowArrows(show), &main_weak, &controller);
        });
    }

    {
        let main_weak = main_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_arrow_label_selected(move |idx| {
            if let Some(&label) = usize::try_from(idx)
                .ok()
                .and_then(|i| ArrowLabel::ALL.get(i))
            {
                dispatch_pref(PreferenceUpdate::ArrowLabel(label), &main_weak, &controller);
            }
        });
    }

    {
        let main_weak = main_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_show_next_move_arrow_toggled(move |show| {
            dispatch_pref(
                PreferenceUpdate::ShowNextMoveArrow(show),
                &main_weak,
                &controller,
            );
        });
    }

    {
        let main_weak = main_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_show_lc0_stats_toggled(move |show| {
            dispatch_pref(
                PreferenceUpdate::ShowLc0Stats(show),
                &main_weak,
                &controller,
            );
        });
    }

    {
        let main_weak = main_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_step_good_loss(move |delta| {
            let current = controller.borrow().config.config().analysis.arrow_good_loss;
            let next = (current + f64::from(delta) * LOSS_FINE_STEP).clamp(0.0, 1.0);
            dispatch_pref(
                PreferenceUpdate::ArrowGoodLoss(next),
                &main_weak,
                &controller,
            );
        });
    }

    {
        let main_weak = main_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_step_bad_loss(move |delta| {
            let current = controller.borrow().config.config().analysis.arrow_bad_loss;
            let next = (current + f64::from(delta) * LOSS_FINE_STEP).clamp(0.0, 1.0);
            dispatch_pref(
                PreferenceUpdate::ArrowBadLoss(next),
                &main_weak,
                &controller,
            );
        });
    }

    {
        let main_weak = main_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_step_max_loss(move |delta| {
            let current = controller.borrow().config.config().analysis.arrow_max_loss;
            let next = (current + f64::from(delta) * LOSS_COARSE_STEP).clamp(0.0, 1.0);
            dispatch_pref(
                PreferenceUpdate::ArrowMaxLoss(next),
                &main_weak,
                &controller,
            );
        });
    }

    {
        let main_weak = main_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_step_min_visit(move |delta| {
            let current = controller
                .borrow()
                .config
                .config()
                .analysis
                .arrow_min_visit_share;
            let next = (current + f64::from(delta) * VISIT_SHARE_STEP).clamp(0.0, 1.0);
            dispatch_pref(
                PreferenceUpdate::ArrowMinVisitShare(next),
                &main_weak,
                &controller,
            );
        });
    }

    {
        let main_weak = main_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_reset_arrow_thresholds(move || {
            dispatch_pref(
                PreferenceUpdate::ResetAnalysisThresholds,
                &main_weak,
                &controller,
            );
        });
    }

    {
        let main_weak = main_window.as_weak();
        let pref_weak = pref_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_node_limit_submitted(move |text| match parse_node_limit(text.as_str()) {
            Ok(limit) => {
                dispatch_pref(
                    PreferenceUpdate::DefaultNodeLimit(limit),
                    &main_weak,
                    &controller,
                );
            }
            Err(err) => {
                if let Some(pref) = pref_weak.upgrade() {
                    pref.set_node_limit_error(SharedString::from(err));
                }
            }
        });
    }

    {
        let main_weak = main_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_node_limit_preset_selected(move |idx| {
            if let Some(&limit) = usize::try_from(idx)
                .ok()
                .and_then(|i| NODE_LIMIT_PRESETS.get(i))
            {
                dispatch_pref(
                    PreferenceUpdate::DefaultNodeLimit(limit),
                    &main_weak,
                    &controller,
                );
            }
        });
    }

    {
        let pref_weak = pref_window.as_weak();
        pref_window.on_close_requested(move || {
            if let Some(pref) = pref_weak.upgrade() {
                let _ = pref.hide();
            }
        });
    }

    {
        let pref_weak = pref_window.as_weak();
        main_window.window().on_close_requested(move || {
            if let Some(pref) = pref_weak.upgrade() {
                let _ = pref.hide();
            }
            slint::CloseRequestResponse::HideWindow
        });
    }
}

fn main() -> Result<()> {
    let _core = luft_core::CRATE_NAME;
    let _engine_core = luft_engine::core_crate_name();

    let cli = spike_engine::parse_cli_args(std::env::args().skip(1))?;

    let config = ConfigStore::load();
    let roots = AssetRoots::discover(config.path());
    let board = config.config().board.clone();
    let mut asset_warnings = Vec::new();
    let pieces = load_configured_pieces(&roots, &board.pieces, &mut asset_warnings)?;
    let (theme, theme_warnings) = resolve_board_theme(&roots, &board.theme);
    asset_warnings.extend(theme_warnings);
    let controller = Rc::new(RefCell::new(UiController::new(pieces, config)));

    let window = MainWindow::new().context("failed to create Slint main window")?;
    let pref_window =
        PreferencesWindow::new().context("failed to create Slint Preferences window")?;
    controller.borrow_mut().sync_all(&window);
    let (theme_texture, theme_warn) = apply_board_theme(&window, &theme, None);
    asset_warnings.extend(theme_warn);
    controller
        .borrow_mut()
        .set_active_theme(theme, theme_texture);
    show_startup_warnings(&window, &asset_warnings);

    // Keep file I/O drain timer and temporary M0.3/M0.4 guards alive for the duration of `window.run()`.
    wire_ui_callbacks(&window, Rc::clone(&controller), !cli.spike_draw);
    wire_preferences_callbacks(&window, &pref_window, Rc::clone(&controller));
    let file_io_timer = Timer::default();
    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        file_io_timer.start(TimerMode::Repeated, FILE_IO_POLL_INTERVAL, move || {
            if let Some(win) = win_weak.upgrade() {
                controller.borrow_mut().poll_file_io(&win);
            }
        });
    }
    let engine_timer = Timer::default();
    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        engine_timer.start(TimerMode::Repeated, ENGINE_DRAIN_INTERVAL, move || {
            if let Some(win) = win_weak.upgrade() {
                controller.borrow_mut().poll_engine(&win);
            }
        });
    }
    let _spike_draw_timer = if cli.spike_draw {
        Some(spike_draw::attach(&window))
    } else {
        None
    };
    let _spike_engine_guard = if let Some(ref engine_cli) = cli.spike_engine {
        Some(spike_engine::attach(&window, engine_cli)?)
    } else {
        None
    };

    window.run().context("Slint event loop exited with error")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn locate_piece_set_dir(id: &str) -> Option<PathBuf> {
        let dir = luft::locate_bundled_assets()?.join("pieces").join(id);
        dir.is_dir().then_some(dir)
    }

    #[test]
    fn workspace_links() {
        assert_eq!(luft_core::CRATE_NAME, luft_engine::core_crate_name());
    }

    #[test]
    fn every_bundled_piece_set_and_board_texture_loads() {
        let roots = AssetRoots {
            bundled: luft::locate_bundled_assets(),
            user: None,
        };
        let sets = luft::find_piece_sets(&roots);
        assert!(sets.iter().any(|set| set.id == DEFAULT_PIECE_SET));
        for set in &sets {
            let images = load_piece_images(&set.dir)
                .unwrap_or_else(|err| panic!("piece set `{}`: {err:#}", set.id));
            assert_eq!(images.len(), 12);
            for image in images.values() {
                assert!(
                    image.size().width > 0,
                    "piece set `{}` has an empty SVG",
                    set.id
                );
            }
        }
        let (themes, warnings) = luft::find_board_themes(&roots);
        assert!(warnings.is_empty(), "{warnings:?}");
        for theme in &themes {
            let Some(path) = theme.texture.as_deref() else {
                continue;
            };
            let image = Image::load_from_path(path)
                .unwrap_or_else(|_| panic!("texture of `{}` must load", theme.id));
            assert!(
                image.size().width >= 512,
                "texture of `{}` too small",
                theme.id
            );
        }
    }

    #[test]
    fn unknown_piece_set_falls_back_to_default_with_warning() {
        let roots = AssetRoots {
            bundled: luft::locate_bundled_assets(),
            user: None,
        };
        let mut warnings = Vec::new();
        let images = load_configured_pieces(&roots, "no-such-set", &mut warnings)
            .expect("falls back to cburnett");
        assert_eq!(images.len(), 12);
        assert_eq!(warnings.len(), 1, "{warnings:?}");

        warnings.clear();
        assert!(load_configured_pieces(&AssetRoots::default(), "x", &mut warnings).is_err());
    }

    #[test]
    fn initial_board_has_64_squares_and_32_pieces() {
        let dir = locate_piece_set_dir(DEFAULT_PIECE_SET).expect("cburnett directory must exist");
        let images = load_piece_images(&dir).expect("all 12 cburnett SVGs must load");
        let state = AppState::new();
        let pointer = BoardPointerController::new();
        let squares = build_board_squares(&state, &pointer, None, &images);

        assert_eq!(squares.len(), 64);
        assert_eq!(squares.iter().filter(|sq| sq.has_piece).count(), 32);

        // a8 (col 0, row 0) is a light square with rank label "8"; h8 (col 7, row 0) is dark.
        assert!(squares[0].is_light);
        assert_eq!(squares[0].rank_label.as_str(), "8");
        assert!(!squares[7].is_light);
        // a1 (col 0, row 7) is dark with rank "1" and file "a"; h1 (col 7, row 7) is light with file "h".
        assert!(!squares[56].is_light);
        assert_eq!(squares[56].rank_label.as_str(), "1");
        assert_eq!(squares[56].file_label.as_str(), "a");
        assert!(squares[63].is_light);
        assert_eq!(squares[63].file_label.as_str(), "h");
    }

    #[test]
    fn slint_key_translation_maps_arrows_specials_chars_and_ctrl_codes() {
        assert_eq!(
            slint_text_to_key(&SharedString::from(SlintKey::LeftArrow), false),
            Some(Key::Left)
        );
        assert_eq!(
            slint_text_to_key(&SharedString::from(SlintKey::RightArrow), false),
            Some(Key::Right)
        );
        assert_eq!(
            slint_text_to_key(&SharedString::from(SlintKey::UpArrow), false),
            Some(Key::Up)
        );
        assert_eq!(
            slint_text_to_key(&SharedString::from(SlintKey::DownArrow), false),
            Some(Key::Down)
        );
        assert_eq!(
            slint_text_to_key(&SharedString::from(SlintKey::Home), false),
            Some(Key::Home)
        );
        assert_eq!(
            slint_text_to_key(&SharedString::from(SlintKey::End), false),
            Some(Key::End)
        );
        assert_eq!(
            slint_text_to_key(&SharedString::from(SlintKey::Backspace), true),
            Some(Key::Backspace)
        );
        assert_eq!(
            slint_text_to_key(&SharedString::from(SlintKey::Escape), false),
            Some(Key::Escape)
        );
        assert_eq!(slint_text_to_key(" ", false), Some(Key::Space));
        assert_eq!(
            slint_text_to_key(&SharedString::from(SlintKey::F2), false),
            Some(Key::F(2))
        );
        assert_eq!(slint_text_to_key("F", false), Some(Key::char('f')));
        assert_eq!(slint_text_to_key("r", true), Some(Key::char('r')));
        // ASCII control codes emitted for Ctrl+C (\x03), Ctrl+R (\x12), Ctrl+L (\x0c), Ctrl+N (\x0e) on some X11 setups.
        assert_eq!(slint_text_to_key("\u{0003}", true), Some(Key::char('c')));
        assert_eq!(slint_text_to_key("\u{0012}", true), Some(Key::char('r')));
        assert_eq!(slint_text_to_key("\u{000c}", true), Some(Key::char('l')));
        assert_eq!(slint_text_to_key("\u{000e}", true), Some(Key::char('n')));
        assert_eq!(slint_text_to_key("\u{0012}", false), None);
        assert_eq!(slint_text_to_key("", false), None);
    }

    struct HeadlessPlatform {
        window: Rc<slint::platform::software_renderer::MinimalSoftwareWindow>,
    }

    impl slint::platform::Platform for HeadlessPlatform {
        fn create_window_adapter(
            &self,
        ) -> std::result::Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError>
        {
            Ok(Rc::clone(&self.window) as Rc<dyn slint::platform::WindowAdapter>)
        }
    }

    struct RecordingClipboard {
        writes: Rc<RefCell<Vec<String>>>,
        next_read: Rc<RefCell<Option<String>>>,
        read_count: Rc<RefCell<usize>>,
    }

    impl ClipboardSink for RecordingClipboard {
        fn set_text(&mut self, text: &str) -> Result<()> {
            self.writes.borrow_mut().push(text.to_string());
            *self.next_read.borrow_mut() = Some(text.to_string());
            Ok(())
        }

        fn get_text(&mut self) -> Result<Option<String>> {
            *self.read_count.borrow_mut() += 1;
            Ok(self.next_read.borrow().clone())
        }
    }

    struct RecordingFileIo {
        requests: Rc<RefCell<Vec<FileIoRequest>>>,
        events: Rc<RefCell<Vec<FileIoEvent>>>,
    }

    impl FileIoSink for RecordingFileIo {
        fn submit(&mut self, request: FileIoRequest) {
            self.requests.borrow_mut().push(request);
        }

        fn drain_events(&mut self) -> Vec<FileIoEvent> {
            std::mem::take(&mut *self.events.borrow_mut())
        }
    }

    #[derive(Clone, Default)]
    struct RecordingLink(std::sync::Arc<std::sync::Mutex<Vec<String>>>);

    impl RecordingLink {
        fn take(&self) -> Vec<String> {
            self.0
                .lock()
                .map(|mut sent| std::mem::take(&mut *sent))
                .unwrap_or_default()
        }
    }

    impl luft::EngineLink for RecordingLink {
        fn send_line(&self, line: String) -> std::result::Result<(), luft_engine::EngineError> {
            self.0
                .lock()
                .map_err(|_| luft_engine::EngineError::WorkerGone)?
                .push(line);
            Ok(())
        }
    }

    #[test]
    fn space_launches_engine_lazily_follows_navigation_and_switches_profiles() {
        use std::sync::mpsc::{self, Sender};

        use luft_core::EngineKind;
        use luft_engine::{EngineEvent, EngineIdentity, parse_line};
        use slint::platform::WindowEvent;
        use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};

        let sw_window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        sw_window.set_size(slint::PhysicalSize::new(1020, 700));
        let _ = slint::platform::set_platform(Box::new(HeadlessPlatform {
            window: Rc::clone(&sw_window),
        }));

        let config_path =
            std::env::temp_dir().join(format!("luft_m36_engine_{}.toml", std::process::id()));
        let mut config = ConfigStore::in_memory(config_path.clone());
        config.config_mut().engines.push(EngineProfile {
            id: "sf".to_owned(),
            name: "Stockfish".to_owned(),
            path: "/opt/stockfish".into(),
            ..EngineProfile::default()
        });

        // Each launch records the profile and keeps the event sender for the test to script.
        let link = RecordingLink::default();
        type Launched = Vec<(String, Sender<EngineEvent>)>;
        let launched: Rc<RefCell<Launched>> = Rc::default();
        let factory: EngineFactory = {
            let link = link.clone();
            let launched = Rc::clone(&launched);
            Box::new(move |profile: &EngineProfile| {
                let (tx, rx) = mpsc::channel();
                launched.borrow_mut().push((profile.id.clone(), tx));
                Ok(EngineSession::with_link(
                    profile,
                    Box::new(link.clone()),
                    rx,
                ))
            })
        };
        let dir = locate_piece_set_dir(DEFAULT_PIECE_SET).expect("cburnett directory must exist");
        let controller = Rc::new(RefCell::new(
            UiController::with_sinks(
                load_piece_images(&dir).expect("cburnett SVGs must load"),
                ConfigStore::in_memory(config_path.clone()),
                Box::new(RecordingClipboard {
                    writes: Rc::default(),
                    next_read: Rc::default(),
                    read_count: Rc::default(),
                }),
                Box::new(RecordingFileIo {
                    requests: Rc::default(),
                    events: Rc::default(),
                }),
            )
            .with_engine_factory(factory),
        ));
        let window = MainWindow::new().expect("MainWindow must instantiate headlessly");
        controller.borrow_mut().sync_all(&window);
        wire_ui_callbacks(&window, Rc::clone(&controller), true);
        let press_space = || {
            sw_window.dispatch_event(WindowEvent::KeyPressed {
                text: SharedString::from(" "),
            });
            sw_window.dispatch_event(WindowEvent::KeyReleased {
                text: SharedString::from(" "),
            });
        };
        let send = |event: EngineEvent| {
            launched
                .borrow()
                .last()
                .expect("an engine was launched")
                .1
                .send(event)
                .expect("session alive");
            controller.borrow_mut().poll_engine(&window);
        };
        let line = |text: &str| EngineEvent::Line(parse_line(text));
        // Panel rows as `score|stat|pv[|stats]`.
        let rows = || -> Vec<String> {
            use slint::Model;
            window
                .get_analysis_rows()
                .iter()
                .map(|r| {
                    let pv: Vec<String> = r.moves.iter().map(|m| m.text.to_string()).collect();
                    let mut row = format!("{}|{}|{}", r.score, r.stat, pv.join(" "));
                    if !r.stats.is_empty() {
                        row.push('|');
                        row.push_str(&r.stats);
                    }
                    row
                })
                .collect()
        };

        // Without engine profiles, Space explains how to configure one and stays off.
        press_space();
        assert!(!window.get_menu_analysis_enabled());
        assert!(!window.get_engine_visible());
        assert!(window.get_status_banner_is_error());
        assert!(
            window
                .get_status_banner_text()
                .contains("No engine configured")
        );
        assert!(launched.borrow().is_empty());

        // With a profile, Space launches it exactly once; nothing is sent before the handshake.
        controller.borrow_mut().config = config;
        controller.borrow_mut().sync_engine_menu(&window);
        press_space();
        assert!(window.get_menu_analysis_enabled());
        assert_eq!(launched.borrow().len(), 1);
        assert!(window.get_engine_visible());
        assert_eq!(window.get_engine_status().as_str(), "Stockfish · starting");
        assert!(link.take().is_empty());

        let identity = EngineIdentity {
            pid: 42,
            name: Some("Stockfish 19".to_owned()),
            author: None,
            kind: EngineKind::AlphaBeta,
            options: Vec::new(),
            show_hidden: false,
            skipped_options: Vec::new(),
        };
        send(EngineEvent::Ready {
            identity,
            restarts: 0,
        });
        assert_eq!(link.take(), ["position startpos", "go infinite"]);
        assert!(rows().is_empty());
        send(line(
            "info depth 12 seldepth 18 multipv 1 score cp 25 nodes 9000 nps 1500000 pv e2e4 e7e5 g1f3",
        ));
        send(line(
            "info depth 12 seldepth 16 multipv 2 score cp 18 nodes 9000 pv d2d4 d7d5",
        ));
        assert_eq!(
            window.get_engine_status().as_str(),
            "Stockfish 19 · analysing · depth 12/18 · 1.5M n/s"
        );
        assert_eq!(
            rows(),
            ["+0.25|12/18|1. e4 e5 2. Nf3", "+0.18|12/16|1. d4 d5"]
        );
        // Alpha-beta lines have no Lc0 stats even when the stats row is on.
        window.invoke_menu_action(SharedString::from(MenuCommand::ShowEngineStats.as_id()));
        assert!(window.get_menu_show_engine_stats());
        assert_eq!(rows()[0], "+0.25|12/18|1. e4 e5 2. Nf3");
        window.invoke_menu_action(SharedString::from(MenuCommand::ShowEngineStats.as_id()));
        assert!(!window.get_menu_show_engine_stats());
        assert!(
            link.take().is_empty(),
            "display options never touch the engine"
        );

        // Arrows: one 70%-opaque outline each, labelled with the White-POV score in an opaque
        // pill of the arrow's colour.
        let arrow_fills = || -> Vec<u32> {
            use slint::Model;
            window
                .get_engine_arrows()
                .iter()
                .map(|a| a.fill.as_argb_encoded())
                .collect()
        };
        let labels = || -> Vec<String> {
            use slint::Model;
            window
                .get_engine_arrow_labels()
                .iter()
                .map(|l| l.text.to_string())
                .collect()
        };
        assert_eq!(
            arrow_fills(),
            [0xb366_aaaa, 0xb366_aa66],
            "best e4 and good d4"
        );
        assert_eq!(labels(), ["+0.3", "+0.2"]);
        {
            use slint::Model;
            let pills: Vec<u32> = window
                .get_engine_arrow_labels()
                .iter()
                .map(|l| l.fill.as_argb_encoded())
                .collect();
            assert_eq!(pills, [0xff66_aaaa, 0xff66_aa66]);
        }
        // `A` hides arrows and labels; the View menu shows them again.
        sw_window.dispatch_event(WindowEvent::KeyPressed {
            text: SharedString::from("a"),
        });
        assert!(!window.get_menu_show_engine_arrows());
        assert!(arrow_fills().is_empty() && labels().is_empty());
        window.invoke_menu_action(SharedString::from(MenuCommand::ShowEngineArrows.as_id()));
        assert!(window.get_menu_show_engine_arrows());
        assert_eq!(arrow_fills().len(), 2);
        // Label choice from the View menu; the radio items follow it.
        window.invoke_menu_action(SharedString::from(
            MenuCommand::ArrowLabel(ArrowLabel::Rank).as_id(),
        ));
        assert_eq!(labels(), ["1", "2"]);
        {
            use slint::Model;
            let active: Vec<_> = window
                .get_arrow_label_choices()
                .iter()
                .filter(|c| c.active)
                .map(|c| c.title.to_string())
                .collect();
            assert_eq!(active, ["Rank"]);
        }
        window.invoke_menu_action(SharedString::from(
            MenuCommand::ArrowLabel(ArrowLabel::Score).as_id(),
        ));

        // Eval bar: best line's White `E`, score at White's (bottom) end; flip, side, and `B`.
        let bar = || window.get_eval_bar();
        let e25 = luft_core::cp_to_expected_score(25);
        assert!(bar().visible && bar().left && bar().bottom_is_white);
        assert!((f64::from(bar().bottom_share) - e25).abs() < 1e-4);
        assert_eq!(bar().text.as_str(), "+0.3");
        assert!(bar().text_at_bottom);
        sw_window.dispatch_event(WindowEvent::KeyPressed {
            text: SharedString::from("f"),
        });
        assert!(!bar().bottom_is_white && !bar().text_at_bottom);
        assert!((f64::from(bar().bottom_share) - (1.0 - e25)).abs() < 1e-4);
        window.invoke_menu_action(SharedString::from(MenuCommand::FlipBoard.as_id()));
        window.invoke_menu_action(SharedString::from(
            MenuCommand::EvalBarSide(EvalBarSide::Right).as_id(),
        ));
        assert!(bar().visible && !bar().left);
        {
            use slint::Model;
            let active: Vec<_> = window
                .get_eval_bar_side_choices()
                .iter()
                .filter(|c| c.active)
                .map(|c| c.title.to_string())
                .collect();
            assert_eq!(active, ["Right"]);
        }
        sw_window.dispatch_event(WindowEvent::KeyPressed {
            text: SharedString::from("b"),
        });
        assert!(!bar().visible && !window.get_menu_show_eval_bar());
        window.invoke_menu_action(SharedString::from(MenuCommand::ShowEvalBar.as_id()));
        assert!(bar().visible && window.get_menu_show_eval_bar());
        window.invoke_menu_action(SharedString::from(
            MenuCommand::EvalBarSide(EvalBarSide::Left).as_id(),
        ));
        assert!(link.take().is_empty(), "bar options never touch the engine");

        // Hovering a line move previews the position after it on the board, arrows hidden;
        // the current node and the search are untouched.
        let square = |col: usize, row: usize| {
            window
                .get_squares()
                .row_data(row * 8 + col)
                .expect("square")
        };
        let root = controller.borrow().state.tree().root();
        let rows_model = window.get_analysis_rows();
        let first_moves = rows_model.row_data(0).expect("row").moves;
        window.invoke_analysis_line_hovered(0, 2);
        assert!(square(4, 4).has_piece && square(4, 3).has_piece && !square(4, 1).has_piece);
        assert!(square(4, 1).is_last_move && square(4, 3).is_last_move);
        assert!(arrow_fills().is_empty() && labels().is_empty());
        assert_eq!(controller.borrow().state.current_node_id(), root);
        // New output updates the panel models in place (hover survives) and the preview.
        send(line(
            "info depth 13 seldepth 18 multipv 1 score cp 27 nodes 9500 pv e2e4 c7c5 g1f3",
        ));
        assert_eq!(rows()[0], "+0.27|13/18|1. e4 c5 2. Nf3");
        assert!(window.get_analysis_rows() == rows_model);
        assert!(rows_model.row_data(0).expect("row").moves == first_moves);
        assert!(square(2, 3).has_piece && !square(4, 3).has_piece);
        // Hovering the score previews the whole line; a late exit of the old move is ignored.
        window.invoke_analysis_line_hovered(1, 0);
        window.invoke_analysis_line_unhovered(0, 2);
        assert!(square(3, 4).has_piece && square(3, 3).has_piece && square(3, 1).is_last_move);
        window.invoke_analysis_line_unhovered(1, 0);
        assert!(!square(3, 4).has_piece && square(3, 6).has_piece && square(4, 1).has_piece);
        assert_eq!(arrow_fills().len(), 2);
        assert!(link.take().is_empty(), "previews never touch the engine");

        // Clicking the e4 arrowhead plays 1. e4. Navigating stops the search once; stale output
        // is dropped; then the new node is searched.
        let e4 = (4.5 / 8.0, 4.5 / 8.0);
        window.invoke_board_left_down(e4.0, e4.1);
        window.invoke_board_left_up(e4.0, e4.1);
        assert_eq!(
            controller
                .borrow()
                .state
                .current_node()
                .incoming()
                .map(|m| m.san.clone()),
            Some("e4".to_owned())
        );
        assert_eq!(link.take(), ["stop"]);
        assert!(arrow_fills().is_empty(), "no analysis for the new node yet");
        assert!(rows().is_empty());
        assert_eq!(bar().text.as_str(), "", "neutral bar without analysis");
        assert!((bar().bottom_share - 0.5).abs() < 1e-6);
        send(line("info depth 13 score cp 99 pv d2d4"));
        send(line("bestmove e2e4"));
        assert_eq!(link.take(), ["position startpos moves e2e4", "go infinite"]);
        send(line("info depth 9 score cp -20 pv e7e5 g1f3"));
        // Black to move: -0.20 for Black is +0.20 for White.
        assert_eq!(rows(), ["+0.20|9|1... e5 2. Nf3"]);
        assert_eq!(bar().text.as_str(), "+0.2");

        // Space stops analysis; the cached line stays visible.
        press_space();
        assert!(!window.get_menu_analysis_enabled());
        assert_eq!(link.take(), ["stop"]);
        send(line("bestmove e7e5"));
        assert_eq!(
            window.get_engine_status().as_str(),
            "Stockfish 19 · idle · depth 9"
        );
        assert_eq!(rows(), ["+0.20|9|1... e5 2. Nf3"]);

        // Clicking a line move plays the line up to it; F1 replays the best move through
        // the existing tree; F2 without a second line does nothing. No engine traffic while off.
        let e4_node = controller.borrow().state.current_node_id();
        let san = || {
            controller
                .borrow()
                .state
                .current_node()
                .incoming()
                .map(|m| m.san.clone())
        };
        let press = |key: SlintKey| {
            sw_window.dispatch_event(WindowEvent::KeyPressed {
                text: SharedString::from(key),
            });
            sw_window.dispatch_event(WindowEvent::KeyReleased {
                text: SharedString::from(key),
            });
        };
        window.invoke_analysis_line_hovered(0, 2);
        window.invoke_analysis_line_clicked(0, 2);
        assert_eq!(san().as_deref(), Some("Nf3"));
        assert!(controller.borrow().preview.is_none() && !square(4, 3).is_last_move);
        assert!(square(5, 5).is_last_move && square(6, 7).is_last_move);
        let tree_len = controller.borrow().state.tree().len();
        controller
            .borrow_mut()
            .dispatch(&window, Action::SelectNode(e4_node));
        press(SlintKey::F1);
        assert_eq!(san().as_deref(), Some("e5"));
        assert_eq!(controller.borrow().state.tree().len(), tree_len);
        controller
            .borrow_mut()
            .dispatch(&window, Action::SelectNode(e4_node));
        press(SlintKey::F2);
        assert_eq!(controller.borrow().state.current_node_id(), e4_node);
        assert!(link.take().is_empty());

        // A new game sends `ucinewgame` and forgets cached analysis.
        controller.borrow_mut().dispatch(&window, Action::NewGame);
        assert_eq!(link.take(), ["ucinewgame"]);
        assert!(controller.borrow().analysis.is_empty());

        // Switching profile from the Engine menu persists it and relaunches on the next Space.
        controller
            .borrow_mut()
            .config
            .config_mut()
            .engines
            .push(EngineProfile {
                id: "lc0".to_owned(),
                name: "Lc0".to_owned(),
                path: "/opt/lc0".into(),
                node_limit: Some(10_000),
                ..EngineProfile::default()
            });
        controller.borrow_mut().sync_engine_menu(&window);
        window.invoke_menu_action(SharedString::from("engine:lc0"));
        assert_eq!(
            controller.borrow().config.config().active_engine.as_deref(),
            Some("lc0")
        );
        assert!(!window.get_engine_visible());
        {
            use slint::Model;
            let profiles = window.get_engine_profiles();
            let active: Vec<_> = profiles
                .iter()
                .map(|p| (p.id.to_string(), p.active))
                .collect();
            assert_eq!(active, [("sf".to_owned(), false), ("lc0".to_owned(), true)]);
        }
        let saved = std::fs::read_to_string(&config_path).expect("config saved");
        assert!(saved.contains("active_engine = \"lc0\""), "{saved}");
        press_space();
        assert_eq!(launched.borrow().len(), 2);
        assert_eq!(launched.borrow()[1].0, "lc0");
        let identity = EngineIdentity {
            pid: 43,
            name: Some("Lc0 v0.33.0".to_owned()),
            author: None,
            kind: EngineKind::Mcts,
            options: Vec::new(),
            show_hidden: true,
            skipped_options: Vec::new(),
        };
        send(EngineEvent::Ready {
            identity,
            restarts: 0,
        });
        assert_eq!(link.take(), ["position startpos", "go nodes 10000"]);

        // MCTS rows rank by visits and show the visit share; stats appear on request.
        send(line(
            "info depth 7 nodes 1000 score cp 3 wdl 170 646 184 multipv 1 pv e2e4 e7e5",
        ));
        send(line(
            "info depth 7 nodes 1000 score cp -2 multipv 2 pv d2d4 d7d5",
        ));
        send(line(
            "info string d2d4  (293 ) N:     600 (+ 1) (P: 30.0%) (WL: 0.05) (D: 0.552) \
             (M: 184.9) (Q: 0.05) (U: 0.2) (S: 0.01) (V: 0.04) ",
        ));
        send(line(
            "info string e2e4  (322 ) N:     400 (+ 1) (P: 40.0%) (WL: 0.06) (D: 0.552) \
             (M: 184.9) (Q: 0.06) (U: 0.2) (S: 0.01) (V: 0.04) ",
        ));
        assert_eq!(rows(), ["-0.02|60.0%|1. d4 d5", "+0.03|40.0%|1. e4 e5"]);
        assert_eq!(
            window.get_engine_status().as_str(),
            "Lc0 v0.33.0 · analysing · N 1.0k"
        );
        window.invoke_menu_action(SharedString::from(MenuCommand::ShowEngineStats.as_id()));
        assert_eq!(
            rows()[0],
            "-0.02|60.0%|1. d4 d5|N 600  P 30.0%  Q +0.050  D 0.552  M 185  U 0.200  S +0.010  V +0.040"
        );

        // A crash without restart shuts the session down and switches analysis off.
        send(EngineEvent::Crashed {
            exit_code: Some(134),
            restarting: false,
        });
        assert!(!window.get_menu_analysis_enabled());
        assert!(!window.get_engine_visible());
        assert_eq!(
            window.get_status_banner_text().as_str(),
            "Lc0 v0.33.0 crashed (exit 134)"
        );
        let _ = std::fs::remove_file(&config_path);
    }

    #[test]
    fn menubar_and_keyboard_shortcuts_dispatch_once_and_sync_menu_state() {
        use slint::Model;
        use slint::platform::WindowEvent;
        use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};

        let sw_window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        sw_window.set_size(slint::PhysicalSize::new(1020, 700));
        let _ = slint::platform::set_platform(Box::new(HeadlessPlatform {
            window: Rc::clone(&sw_window),
        }));

        let dir = locate_piece_set_dir(DEFAULT_PIECE_SET).expect("cburnett directory must exist");
        let pieces = load_piece_images(&dir).expect("cburnett SVGs must load");
        let copied = Rc::new(RefCell::new(Vec::new()));
        let clipboard_content = Rc::new(RefCell::new(None));
        let clipboard_reads = Rc::new(RefCell::new(0usize));
        let file_requests = Rc::new(RefCell::new(Vec::new()));
        let file_events = Rc::new(RefCell::new(Vec::new()));
        let controller = Rc::new(RefCell::new(UiController::with_sinks(
            pieces,
            ConfigStore::in_memory(PathBuf::from("test-config.toml")),
            Box::new(RecordingClipboard {
                writes: Rc::clone(&copied),
                next_read: Rc::clone(&clipboard_content),
                read_count: Rc::clone(&clipboard_reads),
            }),
            Box::new(RecordingFileIo {
                requests: Rc::clone(&file_requests),
                events: Rc::clone(&file_events),
            }),
        )));
        let window = MainWindow::new().expect("MainWindow must instantiate headlessly");
        controller.borrow_mut().sync_all(&window);
        wire_ui_callbacks(&window, Rc::clone(&controller), true);

        // Pressing Ctrl+C at root must copy the starting FEN EXACTLY ONCE (no double-fire with MenuBar shortcut).
        sw_window.dispatch_event(WindowEvent::KeyPressed {
            text: SharedString::from(SlintKey::Control),
        });
        sw_window.dispatch_event(WindowEvent::KeyPressed {
            text: SharedString::from("c"),
        });
        sw_window.dispatch_event(WindowEvent::KeyReleased {
            text: SharedString::from(SlintKey::Control),
        });
        assert_eq!(
            copied.borrow().as_slice(),
            ["rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1"],
            "Ctrl+C must copy the current FEN exactly once"
        );

        // Initial menu state at root.
        assert!(!window.get_menu_board_flipped());
        assert!(!window.get_menu_can_go_back());
        assert!(!window.get_menu_can_go_forward());
        assert!(!window.get_menu_is_in_variation());

        // Pressing 'f' must flip the board EXACTLY ONCE (no double-fire between MenuBar shortcut and FocusScope).
        sw_window.dispatch_event(WindowEvent::KeyPressed {
            text: SharedString::from("f"),
        });
        assert!(
            controller.borrow().state.board_flipped(),
            "pressing 'f' must flip the board once, not toggle twice"
        );
        assert!(window.get_menu_board_flipped());

        // Invoking the menu callback flips it back via the exact same UiController::dispatch path.
        window.invoke_menu_action(SharedString::from(MenuCommand::FlipBoard.as_id()));
        assert!(!controller.borrow().state.board_flipped());
        assert!(!window.get_menu_board_flipped());

        // Play 1. e4 e5 (1... c5 2. Nf3) (1... e6) to exercise Navigate and Variations menu items.
        {
            let mut ctrl = controller.borrow_mut();
            ctrl.dispatch(&window, Action::PlaySanMove("e4".to_string()));
            let e4 = ctrl.state.current_node_id();
            ctrl.dispatch(&window, Action::PlaySanMove("e5".to_string()));
            ctrl.dispatch(&window, Action::SelectNode(e4));
            ctrl.dispatch(&window, Action::PlaySanMove("c5".to_string()));
            ctrl.dispatch(&window, Action::PlaySanMove("Nf3".to_string()));
            ctrl.dispatch(&window, Action::SelectNode(e4));
            ctrl.dispatch(&window, Action::PlaySanMove("e6".to_string()));
            // Jump back to 2. Nf3 in the Sicilian variation.
            ctrl.dispatch(&window, Action::PrevVariation);
            ctrl.dispatch(&window, Action::NextMove);
        }
        assert!(window.get_menu_can_go_back());
        assert!(!window.get_menu_can_go_forward());
        assert!(window.get_menu_is_in_variation());
        assert!(window.get_menu_can_delete_from_here());

        // LeftArrow must step back ONCE (from 2. Nf3 to 1... c5), not twice!
        sw_window.dispatch_event(WindowEvent::KeyPressed {
            text: SharedString::from(SlintKey::LeftArrow),
        });
        assert_eq!(
            controller
                .borrow()
                .state
                .current_node()
                .incoming()
                .map(|m| m.san.as_str()),
            Some("c5"),
            "LeftArrow must move back exactly one ply, not double-fire"
        );
        assert!(window.get_menu_can_go_forward());
        assert!(window.get_menu_can_prev_variation());
        assert!(window.get_menu_can_next_variation());

        // DownArrow moves to 1... e6 (last variation); then Ctrl+Up promotes it ONE level (to middle, not main line!).
        sw_window.dispatch_event(WindowEvent::KeyPressed {
            text: SharedString::from(SlintKey::DownArrow),
        });
        assert_eq!(
            controller
                .borrow()
                .state
                .current_node()
                .incoming()
                .map(|m| m.san.as_str()),
            Some("e6")
        );
        assert!(window.get_menu_can_prev_variation());
        assert!(!window.get_menu_can_next_variation());

        sw_window.dispatch_event(WindowEvent::KeyPressed {
            text: SharedString::from(SlintKey::Control),
        });
        sw_window.dispatch_event(WindowEvent::KeyPressed {
            text: SharedString::from(SlintKey::UpArrow),
        });
        sw_window.dispatch_event(WindowEvent::KeyReleased {
            text: SharedString::from(SlintKey::Control),
        });
        // If Ctrl+Up double-fired, 1... e6 would have jumped two slots all the way to the main line!
        assert!(
            window.get_menu_is_in_variation(),
            "Ctrl+Up must promote exactly one slot (not double-fire to main line)"
        );
        assert!(window.get_menu_can_prev_variation());
        assert!(window.get_menu_can_next_variation());

        // Promote to Main Line via MenuBar callback.
        window.invoke_menu_action(SharedString::from(MenuCommand::PromoteToMainLine.as_id()));
        assert!(!window.get_menu_is_in_variation());
        assert!(!window.get_menu_can_prev_variation());
        assert!(window.get_menu_can_next_variation());

        // Copy FEN via Edit -> Copy FEN menu callback after 1. e4 e6.
        let expected_e6_fen = controller.borrow().state.current_position().to_fen();
        window.invoke_menu_action(SharedString::from(MenuCommand::CopyFen.as_id()));
        assert_eq!(copied.borrow().len(), 2);
        assert_eq!(
            copied.borrow().last().map(String::as_str),
            Some(expected_e6_fen.as_str())
        );
        assert_eq!(
            expected_e6_fen,
            "rnbqkbnr/pppp1ppp/4p3/8/4P3/8/PPPP1PPP/RNBQKBNR w KQkq - 0 2"
        );

        // Copy PGN via Ctrl+Shift+C must fire EXACTLY ONCE (no double-fire with MenuBar)
        // and serialize the full game tree including nested variations.
        let expected_pgn = controller.borrow().state.tree().to_pgn();
        assert_eq!(expected_pgn, "1. e4 e6 (1... e5) (1... c5 2. Nf3) *");
        sw_window.dispatch_event(WindowEvent::KeyPressed {
            text: SharedString::from(SlintKey::Control),
        });
        sw_window.dispatch_event(WindowEvent::KeyPressed {
            text: SharedString::from(SlintKey::Shift),
        });
        sw_window.dispatch_event(WindowEvent::KeyPressed {
            text: SharedString::from("C"),
        });
        sw_window.dispatch_event(WindowEvent::KeyReleased {
            text: SharedString::from(SlintKey::Shift),
        });
        sw_window.dispatch_event(WindowEvent::KeyReleased {
            text: SharedString::from(SlintKey::Control),
        });
        assert_eq!(
            copied.borrow().len(),
            3,
            "Ctrl+Shift+C must copy PGN exactly once, not double-fire"
        );
        assert_eq!(
            copied.borrow().last().map(String::as_str),
            Some(expected_pgn.as_str())
        );

        // Edit -> Copy PGN menu callback copies the identical PGN.
        window.invoke_menu_action(SharedString::from(MenuCommand::CopyPgn.as_id()));
        assert_eq!(copied.borrow().len(), 4);
        assert_eq!(
            copied.borrow().last().map(String::as_str),
            Some(expected_pgn.as_str())
        );

        // New Game via MenuBar callback resets tree and menu enabled states.
        window.invoke_menu_action(SharedString::from(MenuCommand::NewGame.as_id()));
        assert_eq!(controller.borrow().state.tree().len(), 1);
        assert!(!window.get_menu_can_go_back());
        assert!(!window.get_menu_can_go_forward());
        assert!(!window.get_menu_can_delete_from_here());
        assert!(!window.get_menu_has_multiple_games());
        assert_eq!(window.get_window_title().as_str(), "Luft");

        // Pressing Ctrl+O must request OpenPgnDialog EXACTLY ONCE (no double-fire with MenuBar).
        sw_window.dispatch_event(WindowEvent::KeyPressed {
            text: SharedString::from(SlintKey::Control),
        });
        sw_window.dispatch_event(WindowEvent::KeyPressed {
            text: SharedString::from("o"),
        });
        sw_window.dispatch_event(WindowEvent::KeyReleased {
            text: SharedString::from(SlintKey::Control),
        });
        assert_eq!(
            file_requests.borrow().as_slice(),
            &[FileIoRequest::OpenPgnDialog { initial_dir: None }],
            "Ctrl+O must submit OpenPgnDialog exactly once"
        );

        // Simulate background worker loading the 2-chapter lichess study fixture.
        let fixture_path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/lichess_study.pgn");
        let loaded_games =
            luft::read_and_parse_pgn_file(&fixture_path).expect("study fixture must parse");
        file_events.borrow_mut().push(FileIoEvent::Opened {
            path: fixture_path.clone(),
            games: loaded_games,
        });
        controller.borrow_mut().poll_file_io(&window);

        assert!(window.get_game_picker_open());
        assert!(window.get_menu_has_multiple_games());
        assert_eq!(window.get_game_badge_label().as_str(), "Game 1/2");
        assert_eq!(window.get_game_picker_items().row_count(), 2);
        assert_eq!(
            window.get_window_title().as_str(),
            "Luft — lichess_study.pgn [Game 1/2]"
        );
        assert_eq!(
            window.get_status_banner_text().as_str(),
            "Opened lichess_study.pgn (2 games)"
        );
        assert!(!window.get_status_banner_is_error());

        // While the game picker modal is open, board shortcuts like 'f' are blocked,
        // while Esc closes the modal cleanly.
        let flipped_before = controller.borrow().state.board_flipped();
        sw_window.dispatch_event(WindowEvent::KeyPressed {
            text: SharedString::from("f"),
        });
        assert_eq!(controller.borrow().state.board_flipped(), flipped_before);
        sw_window.dispatch_event(WindowEvent::KeyPressed {
            text: SharedString::from(SlintKey::Escape),
        });
        assert!(!window.get_game_picker_open());

        // Reopen picker via badge callback and select Chapter 2 (index 1).
        window.invoke_game_picker_requested();
        assert!(window.get_game_picker_open());
        window.invoke_game_picker_selected(1);
        assert!(!window.get_game_picker_open());
        assert_eq!(controller.borrow().state.active_game_index(), 1);
        assert_eq!(window.get_game_badge_label().as_str(), "Game 2/2");
        assert_eq!(
            window.get_window_title().as_str(),
            "Luft — lichess_study.pgn [Game 2/2]"
        );

        // Edit Chapter 2 -> title gains `*`, and Ctrl+S writes BOTH games once.
        controller.borrow_mut().dispatch(&window, Action::LastMove);
        controller
            .borrow_mut()
            .dispatch(&window, Action::PlaySanMove("Kc5".to_string()));
        assert_eq!(
            window.get_window_title().as_str(),
            "Luft — lichess_study.pgn [Game 2/2]*"
        );

        file_requests.borrow_mut().clear();
        sw_window.dispatch_event(WindowEvent::KeyPressed {
            text: SharedString::from(SlintKey::Control),
        });
        sw_window.dispatch_event(WindowEvent::KeyPressed {
            text: SharedString::from("s"),
        });
        sw_window.dispatch_event(WindowEvent::KeyReleased {
            text: SharedString::from(SlintKey::Control),
        });
        let saved_rev = match file_requests.borrow().as_slice() {
            [
                FileIoRequest::WritePgnFile {
                    path,
                    contents,
                    revision,
                },
            ] => {
                assert_eq!(path, &fixture_path);
                let reparsed =
                    luft_core::parse_pgn_games(contents).expect("saved multi-game must parse");
                assert_eq!(reparsed.len(), 2);
                *revision
            }
            other => panic!("Ctrl+S must submit WritePgnFile once, got {other:?}"),
        };

        // Completing the save clears `*` and shows confirmation banner; dismissing clears it.
        file_events.borrow_mut().push(FileIoEvent::Saved {
            path: fixture_path,
            revision: saved_rev,
        });
        controller.borrow_mut().poll_file_io(&window);
        assert_eq!(
            window.get_window_title().as_str(),
            "Luft — lichess_study.pgn [Game 2/2]"
        );
        assert_eq!(
            window.get_status_banner_text().as_str(),
            "Saved lichess_study.pgn"
        );
        window.invoke_status_banner_dismissed();
        assert_eq!(window.get_status_banner_text().as_str(), "");

        // Worker error shows error banner.
        file_events
            .borrow_mut()
            .push(FileIoEvent::Failed("disk full".to_string()));
        controller.borrow_mut().poll_file_io(&window);
        assert_eq!(window.get_status_banner_text().as_str(), "disk full");
        assert!(window.get_status_banner_is_error());

        // New Game clears multi-game store, badge, error banner, and title.
        window.invoke_menu_action(SharedString::from(MenuCommand::NewGame.as_id()));
        assert!(!window.get_menu_has_multiple_games());
        assert_eq!(window.get_game_badge_label().as_str(), "");
        assert_eq!(window.get_status_banner_text().as_str(), "");
        assert_eq!(window.get_window_title().as_str(), "Luft");

        // Smart Paste via Ctrl+V must read clipboard EXACTLY ONCE (no double-fire with MenuBar).
        let fen_to_paste = "r1bqkbnr/pppp1ppp/2n5/4p3/4P3/5N2/PPPP1PPP/RNBQKB1R w KQkq - 2 3";
        *clipboard_content.borrow_mut() = Some(fen_to_paste.to_string());
        *clipboard_reads.borrow_mut() = 0;
        sw_window.dispatch_event(WindowEvent::KeyPressed {
            text: SharedString::from(SlintKey::Control),
        });
        sw_window.dispatch_event(WindowEvent::KeyPressed {
            text: SharedString::from("v"),
        });
        sw_window.dispatch_event(WindowEvent::KeyReleased {
            text: SharedString::from(SlintKey::Control),
        });
        assert_eq!(
            *clipboard_reads.borrow(),
            1,
            "Ctrl+V must trigger Smart Paste exactly once"
        );
        assert_eq!(
            controller.borrow().state.current_position().to_fen(),
            fen_to_paste
        );
        assert_eq!(window.get_status_banner_text().as_str(), "Pasted FEN");
        assert!(!window.get_status_banner_is_error());

        // Smart Paste of a Lichess URL shows the helpful M8 info note without replacing the position.
        *clipboard_content.borrow_mut() = Some("https://lichess.org/AbCdEfGh1234".to_string());
        window.invoke_menu_action(SharedString::from(MenuCommand::SmartPaste.as_id()));
        assert_eq!(
            controller.borrow().state.current_position().to_fen(),
            fen_to_paste
        );
        assert!(
            window
                .get_status_banner_text()
                .as_str()
                .contains("URL import arrives in M8")
        );
        assert!(!window.get_status_banner_is_error());

        // Smart Paste of the Lichess annotated game fixture preserves moves, variations, comments,
        // NAGs, and [%clk]/[%eval] tags losslessly when copied back out via CopyPgn.
        let lichess_game_path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/lichess_game.pgn");
        let lichess_pgn =
            std::fs::read_to_string(&lichess_game_path).expect("lichess_game.pgn must read");
        let expected_tree =
            luft_core::parse_pgn(&lichess_pgn).expect("lichess_game.pgn must parse");
        *clipboard_content.borrow_mut() = Some(lichess_pgn);
        window.invoke_menu_action(SharedString::from(MenuCommand::SmartPaste.as_id()));
        assert_eq!(window.get_status_banner_text().as_str(), "Pasted PGN");
        assert!(!window.get_status_banner_is_error());
        assert_eq!(controller.borrow().state.tree(), &expected_tree);

        // Copy PGN back out -> re-parse matches original fixture tree identically.
        window.invoke_menu_action(SharedString::from(MenuCommand::CopyPgn.as_id()));
        let reparsed_after_copy = luft_core::parse_pgn(
            clipboard_content
                .borrow()
                .as_deref()
                .expect("CopyPgn must populate clipboard"),
        )
        .expect("copied PGN must re-parse");
        assert_eq!(reparsed_after_copy, expected_tree);

        // Smart Paste of a multi-game Chess.com fixture opens the game picker with both games.
        let chesscom_path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/chesscom_game.pgn");
        let chesscom_pgn =
            std::fs::read_to_string(&chesscom_path).expect("chesscom_game.pgn must read");
        *clipboard_content.borrow_mut() = Some(chesscom_pgn);
        window.invoke_menu_action(SharedString::from(MenuCommand::SmartPaste.as_id()));
        assert!(window.get_game_picker_open());
        assert_eq!(window.get_game_badge_label().as_str(), "Game 1/2");
        assert_eq!(
            window.get_status_banner_text().as_str(),
            "Pasted PGN (2 games)"
        );
        window.invoke_game_picker_closed();

        // Empty clipboard surfaces a clear error banner without crashing or mutating state.
        *clipboard_content.borrow_mut() = None;
        window.invoke_menu_action(SharedString::from(MenuCommand::SmartPaste.as_id()));
        assert!(window.get_status_banner_is_error());
        assert!(
            window
                .get_status_banner_text()
                .as_str()
                .contains("Clipboard is empty")
        );

        // Broken config file on startup falls back to defaults and surfaces a dismissible warning banner.
        let broken_path = std::env::temp_dir().join(format!(
            "luft_m31_headless_broken_{}.toml",
            std::process::id()
        ));
        std::fs::write(&broken_path, "version = \"not-a-number\"\n").expect("write broken config");
        let broken_cfg = ConfigStore::load_from_path(broken_path.clone());
        let mut broken_ctrl = UiController::with_sinks(
            load_piece_images(&dir).expect("cburnett SVGs must load"),
            broken_cfg,
            Box::new(RecordingClipboard {
                writes: Rc::new(RefCell::new(Vec::new())),
                next_read: Rc::new(RefCell::new(None)),
                read_count: Rc::new(RefCell::new(0)),
            }),
            Box::new(RecordingFileIo {
                requests: Rc::new(RefCell::new(Vec::new())),
                events: Rc::new(RefCell::new(Vec::new())),
            }),
        );
        broken_ctrl.sync_all(&window);
        assert!(window.get_status_banner_is_error());
        assert!(
            window
                .get_status_banner_text()
                .as_str()
                .contains("Invalid config")
        );
        let _ = std::fs::remove_file(&broken_path);
    }

    #[test]
    fn preferences_window_persists_general_and_analysis_settings_and_updates_live_views() {
        use std::sync::mpsc::{self, Sender};

        use luft_core::EngineKind;
        use luft_engine::{EngineEvent, EngineIdentity, parse_line};
        use slint::Model;
        use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};

        struct MultiWindowPlatform;
        impl slint::platform::Platform for MultiWindowPlatform {
            fn create_window_adapter(
                &self,
            ) -> std::result::Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError>
            {
                let win = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
                win.set_size(slint::PhysicalSize::new(1020, 700));
                Ok(win as Rc<dyn slint::platform::WindowAdapter>)
            }
        }
        let _ = slint::platform::set_platform(Box::new(MultiWindowPlatform));

        let config_path =
            std::env::temp_dir().join(format!("luft_m52_prefs_{}.toml", std::process::id()));
        std::fs::write(
            &config_path,
            "# user comment\nversion = 1\n\n[[engines]]\nid = \"sf\"\nname = \"Stockfish\"\npath = \"/opt/stockfish\"\n",
        )
        .expect("write initial config");

        let link = RecordingLink::default();
        let launched: Rc<RefCell<Vec<Sender<EngineEvent>>>> = Rc::default();
        let factory: EngineFactory = {
            let link = link.clone();
            let launched = Rc::clone(&launched);
            Box::new(move |profile: &EngineProfile| {
                let (tx, rx) = mpsc::channel();
                launched.borrow_mut().push(tx);
                Ok(EngineSession::with_link(
                    profile,
                    Box::new(link.clone()),
                    rx,
                ))
            })
        };

        let dir = locate_piece_set_dir(DEFAULT_PIECE_SET).expect("cburnett directory must exist");
        let config = ConfigStore::load_from_path(config_path.clone());
        let controller = Rc::new(RefCell::new(
            UiController::with_sinks(
                load_piece_images(&dir).expect("cburnett SVGs must load"),
                config,
                Box::new(RecordingClipboard {
                    writes: Rc::default(),
                    next_read: Rc::default(),
                    read_count: Rc::default(),
                }),
                Box::new(RecordingFileIo {
                    requests: Rc::default(),
                    events: Rc::default(),
                }),
            )
            .with_engine_factory(factory),
        ));

        let window = MainWindow::new().expect("MainWindow");
        let pref = PreferencesWindow::new().expect("PreferencesWindow");
        controller.borrow_mut().sync_all(&window);
        wire_ui_callbacks(&window, Rc::clone(&controller), true);
        wire_preferences_callbacks(&window, &pref, Rc::clone(&controller));

        // Shortcuts tab is populated read-only and includes Ctrl+,.
        assert!(
            pref.get_shortcuts()
                .iter()
                .any(|s| !s.is_header && s.label.as_str() == "Preferences")
        );

        // Move to 1. e4 (Black to move) and start analysis.
        controller
            .borrow_mut()
            .dispatch(&window, Action::PlaySanMove("e4".to_owned()));
        controller
            .borrow_mut()
            .dispatch(&window, Action::SetAnalysis(true));
        let send = |event: EngineEvent| {
            launched.borrow()[0].send(event).expect("send");
            controller.borrow_mut().poll_engine(&window);
        };
        send(EngineEvent::Ready {
            identity: EngineIdentity {
                pid: 9,
                name: Some("Stockfish 19".to_owned()),
                author: None,
                kind: EngineKind::AlphaBeta,
                options: Vec::new(),
                show_hidden: false,
                skipped_options: Vec::new(),
            },
            restarts: 0,
        });
        assert_eq!(link.take(), ["position startpos moves e2e4", "go infinite"]);
        // Black to move: UCI score cp -30 => White +0.30, Black -0.30.
        // Second line UCI score cp -200 => White +2.00 (loss ~0.15 > 0.10 => hidden at default 0.10).
        send(EngineEvent::Line(parse_line(
            "info depth 10 multipv 1 score cp -30 pv e7e5 g1f3",
        )));
        send(EngineEvent::Line(parse_line(
            "info depth 10 multipv 2 score cp -200 pv c7c5",
        )));
        let panel_score = || {
            window
                .get_analysis_rows()
                .row_data(0)
                .expect("row 0")
                .score
                .to_string()
        };
        let arrow_labels = || -> Vec<String> {
            window
                .get_engine_arrow_labels()
                .iter()
                .map(|l| l.text.to_string())
                .collect()
        };
        assert_eq!(panel_score(), "+0.30");
        assert_eq!(arrow_labels(), ["+0.3"]);
        assert_eq!(window.get_eval_bar().text.as_str(), "+0.3");

        // Switch Score POV to Side to move: panel & arrow flip to Black POV; eval bar stays White POV.
        pref.invoke_score_pov_selected(1);
        assert_eq!(pref.get_score_pov_index(), 1);
        assert_eq!(panel_score(), "-0.30");
        assert_eq!(arrow_labels(), ["-0.3"]);
        assert_eq!(window.get_eval_bar().text.as_str(), "+0.3");

        // Eval bar placement updates live (Right, then Hidden).
        pref.invoke_eval_bar_selected(1);
        assert!(window.get_eval_bar().visible && !window.get_eval_bar().left);
        pref.invoke_eval_bar_selected(2);
        assert!(!window.get_eval_bar().visible);

        // Raising alpha-beta hide threshold from 0.10 to 0.20 reveals the 2nd arrow live.
        for _ in 0..10 {
            pref.invoke_step_max_loss(1);
        }
        assert_eq!(pref.get_max_loss_text().as_str(), "0.20");
        assert_eq!(window.get_engine_arrows().row_count(), 2);
        pref.invoke_reset_arrow_thresholds();
        assert_eq!(pref.get_max_loss_text().as_str(), "0.10");
        assert_eq!(window.get_engine_arrows().row_count(), 1);

        // Invalid node limit reports an error without changing config; valid limit updates engine search.
        pref.invoke_node_limit_submitted(SharedString::from("not-a-number"));
        assert!(!pref.get_node_limit_error().is_empty());
        assert!(link.take().is_empty());

        pref.invoke_node_limit_submitted(SharedString::from("500k"));
        assert_eq!(pref.get_node_limit_error().as_str(), "");
        assert_eq!(pref.get_node_limit_text().as_str(), "500k");
        assert_eq!(link.take(), ["stop"]);
        send(EngineEvent::Line(parse_line("bestmove e7e5")));
        assert_eq!(
            link.take(),
            ["position startpos moves e2e4", "go nodes 500000"]
        );

        // Verify persisted TOML kept the original comment and wrote the updated keys.
        let on_disk = std::fs::read_to_string(&config_path).expect("read config");
        assert!(on_disk.contains("# user comment"), "{on_disk}");
        assert!(
            on_disk.contains("score_pov = \"side_to_move\""),
            "{on_disk}"
        );
        assert!(on_disk.contains("eval_bar = \"hidden\""), "{on_disk}");
        assert!(on_disk.contains("default_node_limit = 500000"), "{on_disk}");

        let _ = std::fs::remove_file(&config_path);
    }

    #[test]
    fn board_and_pieces_preferences_switch_live_and_persist_board_section() {
        use slint::Model;
        use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};

        struct MultiWindowPlatform;
        impl slint::platform::Platform for MultiWindowPlatform {
            fn create_window_adapter(
                &self,
            ) -> std::result::Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError>
            {
                let win = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
                win.set_size(slint::PhysicalSize::new(1020, 700));
                Ok(win as Rc<dyn slint::platform::WindowAdapter>)
            }
        }
        let _ = slint::platform::set_platform(Box::new(MultiWindowPlatform));

        let config_path =
            std::env::temp_dir().join(format!("luft_m53_board_prefs_{}.toml", std::process::id()));
        std::fs::write(
            &config_path,
            "# keep comment\nversion = 1\n\n[board]\npieces = \"cburnett\"\ntheme = \"brown\"\n",
        )
        .expect("write initial config");

        let dir = locate_piece_set_dir(DEFAULT_PIECE_SET).expect("cburnett directory must exist");
        let config = ConfigStore::load_from_path(config_path.clone());
        let controller = Rc::new(RefCell::new(UiController::with_sinks(
            load_piece_images(&dir).expect("cburnett SVGs must load"),
            config,
            Box::new(RecordingClipboard {
                writes: Rc::default(),
                next_read: Rc::default(),
                read_count: Rc::default(),
            }),
            Box::new(RecordingFileIo {
                requests: Rc::default(),
                events: Rc::default(),
            }),
        )));

        let window = MainWindow::new().expect("MainWindow");
        let pref = PreferencesWindow::new().expect("PreferencesWindow");
        controller.borrow_mut().sync_all(&window);
        wire_ui_callbacks(&window, Rc::clone(&controller), true);
        wire_preferences_callbacks(&window, &pref, Rc::clone(&controller));

        // Opening Preferences populates piece-set and board-theme swatch grids lazily.
        controller.borrow_mut().open_preferences();
        assert!(pref.get_piece_set_rows().row_count() >= 3);
        assert_eq!(pref.get_featured_theme_rows().row_count(), 1);
        assert!(pref.get_more_theme_rows().row_count() >= 4);
        assert_eq!(pref.get_preview_squares().row_count(), 16);

        // Select a different piece set (`merida`) and textured theme (`wood4`) live.
        pref.invoke_piece_set_selected(SharedString::from("merida"));
        assert_eq!(pref.get_current_pieces_name().as_str(), "Merida");
        assert_eq!(pref.get_save_error().as_str(), "");

        pref.invoke_board_theme_selected(SharedString::from("wood4"));
        assert_eq!(pref.get_current_theme_name().as_str(), "Wood 4");
        assert!(window.get_board_textured());
        assert!(pref.get_preview_textured());

        // Switching to a solid colour theme (`blue`) clears the texture flag live.
        pref.invoke_board_theme_selected(SharedString::from("blue"));
        assert_eq!(pref.get_current_theme_name().as_str(), "Blue");
        assert!(!window.get_board_textured());
        assert!(!pref.get_preview_textured());

        // Coordinates: Outside updates both MainWindow rim and Preferences preview.
        pref.invoke_board_coordinates_selected(1);
        assert_eq!(pref.get_board_coordinates_index(), 1);
        assert!(window.get_show_outside_coords());
        assert!(
            window
                .get_squares()
                .iter()
                .all(|sq| sq.rank_label.is_empty() && sq.file_label.is_empty())
        );
        let ranks: Vec<String> = window
            .get_outside_rank_labels()
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(ranks, ["8", "7", "6", "5", "4", "3", "2", "1"]);

        // Flipping the board flips outside coordinate labels live.
        controller.borrow_mut().dispatch(&window, Action::FlipBoard);
        let flipped_ranks: Vec<String> = window
            .get_outside_rank_labels()
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(flipped_ranks, ["1", "2", "3", "4", "5", "6", "7", "8"]);

        // Toggle highlights off and verify live reflection in preview and config.
        pref.invoke_highlight_last_move_toggled(false);
        pref.invoke_highlight_check_toggled(false);
        pref.invoke_show_legal_moves_toggled(false);
        assert!(
            pref.get_preview_squares()
                .iter()
                .all(|sq| { !sq.is_last_move && !sq.is_check && !sq.is_legal_target })
        );

        // Unknown piece set reports an error without overwriting the valid config.
        pref.invoke_piece_set_selected(SharedString::from("does-not-exist"));
        assert!(pref.get_save_error().as_str().contains("does-not-exist"));
        assert_eq!(controller.borrow().config.config().board.pieces, "merida");

        let on_disk = std::fs::read_to_string(&config_path).expect("read config");
        assert!(on_disk.contains("# keep comment"), "{on_disk}");
        assert!(on_disk.contains("pieces = \"merida\""), "{on_disk}");
        assert!(on_disk.contains("theme = \"blue\""), "{on_disk}");
        assert!(on_disk.contains("coordinates = \"outside\""), "{on_disk}");
        assert!(on_disk.contains("highlight_last_move = false"), "{on_disk}");
        assert!(on_disk.contains("highlight_check = false"), "{on_disk}");
        assert!(on_disk.contains("show_legal_moves = false"), "{on_disk}");

        let _ = std::fs::remove_file(&config_path);
    }

    #[test]
    fn engines_preferences_manage_profiles_send_live_options_and_invalidate_cache() {
        use std::sync::mpsc::{self, Sender};

        use luft_core::EngineKind;
        use luft_engine::{EngineEvent, EngineIdentity, UciOption, UciOptionKind, parse_line};
        use slint::Model;
        use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};

        struct MultiWindowPlatform;
        impl slint::platform::Platform for MultiWindowPlatform {
            fn create_window_adapter(
                &self,
            ) -> std::result::Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError>
            {
                let win = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
                win.set_size(slint::PhysicalSize::new(1020, 700));
                Ok(win as Rc<dyn slint::platform::WindowAdapter>)
            }
        }
        let _ = slint::platform::set_platform(Box::new(MultiWindowPlatform));

        let config_path =
            std::env::temp_dir().join(format!("luft_m54_engines_{}.toml", std::process::id()));
        std::fs::write(&config_path, "# engines comment\nversion = 1\n")
            .expect("write initial config");

        let link = RecordingLink::default();
        type LaunchedEngines = Rc<RefCell<Vec<(String, Sender<EngineEvent>)>>>;
        let launched: LaunchedEngines = Rc::default();
        let factory: EngineFactory = {
            let link = link.clone();
            let launched = Rc::clone(&launched);
            Box::new(move |profile: &EngineProfile| {
                let (tx, rx) = mpsc::channel();
                launched.borrow_mut().push((profile.id.clone(), tx));
                Ok(EngineSession::with_link(
                    profile,
                    Box::new(link.clone()),
                    rx,
                ))
            })
        };

        let file_requests: Rc<RefCell<Vec<FileIoRequest>>> = Rc::default();
        let file_events: Rc<RefCell<Vec<FileIoEvent>>> = Rc::default();

        let dir = locate_piece_set_dir(DEFAULT_PIECE_SET).expect("cburnett directory must exist");
        let config = ConfigStore::load_from_path(config_path.clone());
        let controller = Rc::new(RefCell::new(
            UiController::with_sinks(
                load_piece_images(&dir).expect("cburnett SVGs must load"),
                config,
                Box::new(RecordingClipboard {
                    writes: Rc::default(),
                    next_read: Rc::default(),
                    read_count: Rc::default(),
                }),
                Box::new(RecordingFileIo {
                    requests: Rc::clone(&file_requests),
                    events: Rc::clone(&file_events),
                }),
            )
            .with_engine_factory(factory),
        ));

        let window = MainWindow::new().expect("MainWindow");
        let pref = PreferencesWindow::new().expect("PreferencesWindow");
        controller.borrow_mut().sync_all(&window);
        wire_ui_callbacks(&window, Rc::clone(&controller), true);
        wire_preferences_callbacks(&window, &pref, Rc::clone(&controller));

        // Starts with zero engines.
        assert_eq!(pref.get_engine_profiles().row_count(), 0);
        assert!(!pref.get_has_selected_engine());

        // Add first engine and pick its binary via the non-blocking file picker.
        pref.invoke_engine_add_requested();
        assert_eq!(pref.get_engine_profiles().row_count(), 1);
        assert!(pref.get_has_selected_engine());
        let sf_id = pref.get_selected_engine_id().to_string();

        pref.invoke_engine_browse_binary_requested();
        assert_eq!(file_requests.borrow().len(), 1);
        file_events.borrow_mut().push(FileIoEvent::PathPicked {
            target: PathPickTarget::EngineBinary {
                profile_id: sf_id.clone(),
            },
            path: PathBuf::from("/usr/bin/stockfish"),
        });
        controller.borrow_mut().poll_file_io(&window);
        assert_eq!(pref.get_engine_name_text().as_str(), "Stockfish");
        assert_eq!(pref.get_engine_path_text().as_str(), "/usr/bin/stockfish");
        assert_eq!(window.get_engine_profiles().row_count(), 1);

        // Start analysis and feed an initial Stockfish evaluation so the cache is populated.
        controller
            .borrow_mut()
            .dispatch(&window, Action::SetAnalysis(true));
        assert_eq!(launched.borrow().len(), 1);

        let spin = |name: &str| UciOption {
            name: name.to_owned(),
            kind: UciOptionKind::Spin {
                default: Some(1),
                min: Some(1),
                max: Some(1024),
            },
        };
        let string_opt = |name: &str| UciOption {
            name: name.to_owned(),
            kind: UciOptionKind::String {
                default: String::new(),
            },
        };
        let send = |idx: usize, event: EngineEvent| {
            launched.borrow()[idx].1.send(event).expect("send");
            controller.borrow_mut().poll_engine(&window);
        };
        send(
            0,
            EngineEvent::Ready {
                identity: EngineIdentity {
                    pid: 10,
                    name: Some("Stockfish 19".to_owned()),
                    author: None,
                    kind: EngineKind::AlphaBeta,
                    options: vec![
                        spin("Threads"),
                        spin("Hash"),
                        spin("MultiPV"),
                        string_opt("SyzygyPath"),
                    ],
                    show_hidden: false,
                    skipped_options: Vec::new(),
                },
                restarts: 0,
            },
        );
        let _ = link.take();
        send(
            0,
            EngineEvent::Line(parse_line(
                "info depth 12 multipv 1 score cp 35 pv e2e4 e7e5",
            )),
        );
        let root_id = controller.borrow().state.current_node_id();
        assert!(controller.borrow().analysis.get(root_id).is_some());

        // Performance option (`Threads` -> 1): sends stop + deferred setoption, keeps cache intact.
        pref.invoke_engine_step_threads(1);
        assert_eq!(pref.get_engine_threads_text().as_str(), "1");
        assert!(
            controller.borrow().analysis.get(root_id).is_some(),
            "Threads change must not invalidate cached analysis"
        );
        assert_eq!(link.take(), ["stop"]);
        send(0, EngineEvent::Line(parse_line("bestmove e2e4")));
        assert_eq!(
            link.take(),
            [
                "setoption name Threads value 1",
                "position startpos",
                "go infinite"
            ]
        );

        // Eval-affecting option (`MultiPV` -> 1): clears cache and sends live setoption.
        pref.invoke_engine_step_multipv(1);
        assert_eq!(pref.get_engine_multipv_text().as_str(), "1");
        assert!(
            controller.borrow().analysis.get(root_id).is_none(),
            "MultiPV change must invalidate cached analysis"
        );
        assert_eq!(link.take(), ["stop"]);
        send(0, EngineEvent::Line(parse_line("bestmove e2e4")));
        assert_eq!(
            link.take(),
            [
                "setoption name MultiPV value 1",
                "position startpos",
                "go infinite"
            ]
        );

        // Toggling Nibbler defaults restarts the running engine cleanly.
        pref.invoke_engine_nibbler_defaults_toggled(false);
        assert!(!pref.get_engine_nibbler_defaults());
        assert_eq!(launched.borrow().len(), 2);

        // Add a second profile for Lc0 (MCTS), set WeightsFile & Backend preset, and switch active.
        pref.invoke_engine_add_requested();
        let lc0_id = pref.get_selected_engine_id().to_string();
        assert_ne!(lc0_id, sf_id);
        pref.invoke_engine_name_submitted(SharedString::from("Lc0 BT4"));
        pref.invoke_engine_path_submitted(SharedString::from("/usr/bin/lc0"));
        pref.invoke_engine_kind_selected(2); // MCTS
        assert!(!pref.get_engine_show_ab_shortcuts());
        assert!(pref.get_engine_show_lc0_shortcuts());
        pref.invoke_engine_weights_submitted(SharedString::from("/nets/bt4.pb.gz"));
        pref.invoke_engine_backend_preset_selected(1); // cuda-auto
        assert_eq!(pref.get_engine_backend_text().as_str(), "cuda-auto");
        pref.invoke_engine_node_limit_preset_selected(4); // 10M
        assert_eq!(pref.get_engine_node_limit_text().as_str(), "10M");

        // Switch active engine to Lc0, then remove it -> Stockfish becomes active again.
        pref.invoke_engine_set_active_requested(SharedString::from(lc0_id.as_str()));
        assert_eq!(
            controller.borrow().config.config().active_engine.as_deref(),
            Some(lc0_id.as_str())
        );
        pref.invoke_engine_remove_requested(SharedString::from(lc0_id.as_str()));
        assert_eq!(pref.get_engine_profiles().row_count(), 1);
        assert_eq!(
            controller.borrow().config.config().active_engine.as_deref(),
            Some(sf_id.as_str())
        );

        // Verify config.toml preserved top comments and saved Stockfish's options.
        let on_disk = std::fs::read_to_string(&config_path).expect("read config");
        assert!(on_disk.contains("# engines comment"), "{on_disk}");
        assert!(on_disk.contains("Threads = 1"), "{on_disk}");
        assert!(on_disk.contains("MultiPV = 1"), "{on_disk}");
        assert!(on_disk.contains("nibbler_defaults = false"), "{on_disk}");

        let _ = std::fs::remove_file(&config_path);
    }
}

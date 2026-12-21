//! Luft desktop chess analysis GUI.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(all(feature = "dev-mcp", not(debug_assertions)))]
compile_error!("The `dev-mcp` feature is debug-only and must not be enabled in release builds.");

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use luft::{
    APP_ID, ARROW_VIEWBOX_SIZE, Action, AnalysisCache, AnalysisContextCommand, AnalysisRowView,
    AnimationChange, AnimationPolicy, AnimationTick, AppState, ArrowLabel, ArrowStyle, AssetRoots,
    AssetSource, BatchAnnotationTracker, BatchLimitKind, BoardAnimationState, BoardCoordinates,
    BoardEditorState, BoardPointerController, BoardPreview, BoardTheme, ChessLink, ClosePrompt,
    ConfigStore, DEFAULT_PIECE_SET, DEPTH_PRESETS, DrainReport, ENGINE_REPAINT_INTERVAL,
    EditorTool, Effect, EngineIoLog, EngineKindOverride, EngineLogFilter, EngineProbeEvent,
    EngineProbeKey, EngineProbeWorker, EngineProfile, EngineSession, EvalBarPlacement, EvalBarSide,
    EvalGraphView, FileIoEvent, FileIoRequest, FileIoWorker, GameAnalysisForm, HeadLabel, Key,
    KeyChord, Keymap, KnightArrowStyle, LineHover, LinkImportEvent, LinkImportWorker,
    MAX_ANIMATED_PIECES, MAX_EVENTS_PER_DRAIN, MAX_VISIBLE_LOG_ROWS, MAX_WINDOW_HEIGHT,
    MAX_WINDOW_WIDTH, MIN_WINDOW_HEIGHT, MIN_WINDOW_WIDTH, MOVETIME_PRESETS, MenuCommand,
    Modifiers, MoveAnimation, MoveContextCommand, MoveListView, MoveRowKind, NODES_PRESETS,
    NodeAnalysis, OpeningNamePosition, PIECE_CODES, PathPickTarget, PieceSet, PointerMoveUpdate,
    PreferenceUpdate, RepaintThrottle, Rgb, ScorePov, SearchFocusBannerKind, ShortcutCategory,
    ShortcutScope, StyledArrowPath, UciOptionValue, VisionEvent, VisionImageSource, VisionRequest,
    VisionWorker, WindowConfig, arrow_layer_styled, direction_from_index, direction_to_index,
    effective_identity_for_profile, eval_bar_view, find_board_themes, find_piece_sets,
    format_batch_outcome_message, format_catch_up_progress, format_cli_args,
    format_engine_node_limit, format_error_tally, format_loss, format_node_limit_input,
    format_progress, format_uci_san, format_visit_share_percent, hover_is_valid, hovered_preview,
    infer_engine_name_from_path, inferred_engine_kind, nibbler_default_for_option,
    normalize_uci_option_override, option_invalidates_analysis_cache, outside_coordinate_labels,
    parse_chess_url, parse_cli_args, parse_engine_node_limit, parse_image_file_paste,
    parse_loss_input, parse_node_limit, parse_smart_paste, parse_spin_input,
    parse_visit_share_percent_input, piece_asset_code, piece_from_asset_code,
    piece_set_display_name, preview_arrow_layer, project_analysis_rows, project_eval_graph,
    project_menu_state, project_move_context_menu, project_move_list, project_promotion_choices,
    project_shortcut_cheat_sheet, project_shortcuts_overview, project_squares,
    project_uci_option_rows, project_user_drawings, promotion_role_from_index, resolve_board_theme,
    resolve_piece_set, sides_from_index, sides_to_index, square_to_grid, step_hash_mb_bounded,
    threat_arrow_path, threat_banner_label, threat_position,
};
use luft_core::{
    AutoAnnotateOptions, AutoAnnotateSummary, CastlingMode, Color, EngineKind, Nag, NodeId,
    OpeningIndex, Square,
};
use luft_engine::{
    BatchCoordinator, BatchEvent, BatchOutcome, BatchProgress, BatchRunner, EngineIdentity,
    EngineSpec, EngineWaker, SearchConfig, SearchLimit, SearchRequest, UciOptionKind, WakePriority,
};
use luft_vision::{BoardRect, PostprocessOptions, RecognitionResult, RgbaImage};
use slint::platform::Key as SlintKey;
use slint::{
    ComponentHandle, Image, Keys, Model, ModelRc, SharedString, Timer, TimerMode, VecModel,
};

#[allow(clippy::unwrap_used, clippy::expect_used)]
mod ui {
    slint::include_modules!();
}

use ui::{
    AnalysisRow, ArrowHeadLabel, BatchEngineChoice, BoardArrow, BoardEditorWindow, BoardSquare,
    BoardThemeOption, BoardThemeRow, EditorBoardSquare, EditorCastlingOption, EditorPaletteItem,
    EngineLogRow, EngineLogWindow, EngineMenuItem, EngineProfileItem, EvalBar, EvalGraph,
    EvalGraphMarkerItem, EvalGraphTickItem, GamePickerItem, MainWindow, MenuChoice, MenuShortcut,
    MenuShortcuts, MoveListRow, MoveToken, PieceSetOption, PieceSetRow, PreferencesWindow,
    PreviewSquare, PromotionChoice, PvMove, ShortcutHelpRow, ShortcutItem, UciOptionRow,
};

const FILE_IO_POLL_INTERVAL: Duration = Duration::from_millis(60);
/// On-demand board piece animation tick (~125 Hz); runs strictly while a 1-ply glide is active.
const BOARD_ANIMATION_TICK_INTERVAL: Duration = Duration::from_millis(8);
/// Delay after the last window resize before persisting `[window]` to `config.toml`.
const WINDOW_GEOMETRY_SAVE_DEBOUNCE: Duration = Duration::from_millis(800);
/// Logical-pixel threshold before smooth trackpad deltas step one move.
const SCROLL_WHEEL_THRESHOLD_PX: f32 = 20.0;
/// Idle gap after which accumulated partial trackpad scroll deltas reset.
const SCROLL_WHEEL_RESET_WINDOW: Duration = Duration::from_millis(250);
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

/// Maximum pixel side of board-theme texture swatches kept in [`AssetCatalog`] (~36 KiB each vs
/// ~3–4 MiB per full-resolution texture).
const BOARD_SWATCH_MAX_PX: u32 = 96;

/// Downsample a full-resolution board texture into a compact `Send`-safe pixel buffer via box
/// filtering so Preferences can decode textures off the UI thread and avoid holding dozens of MiB
/// of full-res textures in RAM.
#[allow(clippy::cast_possible_truncation)]
fn downsample_texture_swatch_buffer(
    image: &Image,
    max_side: u32,
) -> Option<slint::SharedPixelBuffer<slint::Rgba8Pixel>> {
    let src = image.to_rgba8()?;
    let sw = src.width();
    let sh = src.height();
    if sw == 0 || sh == 0 || (sw <= max_side && sh <= max_side) {
        return Some(src);
    }
    let (dw, dh) = if sw >= sh {
        (
            max_side,
            ((u64::from(sh) * u64::from(max_side)) / u64::from(sw)).max(1) as u32,
        )
    } else {
        (
            ((u64::from(sw) * u64::from(max_side)) / u64::from(sh)).max(1) as u32,
            max_side,
        )
    };
    let mut dst = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(dw, dh);
    let src_px = src.as_slice();
    let dst_px = dst.make_mut_slice();
    for y in 0..dh {
        let sy0 = (u64::from(y) * u64::from(sh) / u64::from(dh)) as u32;
        let sy1 = ((u64::from(y + 1) * u64::from(sh) / u64::from(dh)) as u32)
            .max(sy0 + 1)
            .min(sh);
        for x in 0..dw {
            let sx0 = (u64::from(x) * u64::from(sw) / u64::from(dw)) as u32;
            let sx1 = ((u64::from(x + 1) * u64::from(sw) / u64::from(dw)) as u32)
                .max(sx0 + 1)
                .min(sw);
            let mut r = 0u64;
            let mut g = 0u64;
            let mut b = 0u64;
            let mut a = 0u64;
            let mut count = 0u64;
            let step_y = ((sy1 - sy0) / 4).max(1);
            let step_x = ((sx1 - sx0) / 4).max(1);
            let mut sy = sy0;
            while sy < sy1 {
                let row = (sy * sw) as usize;
                let mut sx = sx0;
                while sx < sx1 {
                    let p = src_px[row + sx as usize];
                    r += u64::from(p.r);
                    g += u64::from(p.g);
                    b += u64::from(p.b);
                    a += u64::from(p.a);
                    count += 1;
                    sx += step_x;
                }
                sy += step_y;
            }
            let count = count.max(1);
            dst_px[(y * dw + x) as usize] = slint::Rgba8Pixel::new(
                (r / count) as u8,
                (g / count) as u8,
                (b / count) as u8,
                (a / count) as u8,
            );
        }
    }
    Some(dst)
}

#[cfg(test)]
fn downsample_texture_swatch(image: &Image, max_side: u32) -> Image {
    downsample_texture_swatch_buffer(image, max_side)
        .map_or_else(|| image.clone(), Image::from_rgba8)
}

/// Crop (optionally) and box-downsample a vision [`RgbaImage`] into a Slint [`Image`] bounded
/// by `max_side` on its longest edge so thumbnails and Adjust Crop previews stay fast and
/// memory-light even for 4K screenshots.
#[allow(clippy::cast_possible_truncation)]
fn rgba_image_region_to_slint(
    image: &RgbaImage,
    region: Option<BoardRect>,
    max_side: u32,
) -> Image {
    let img_w = image.width();
    let img_h = image.height();
    if img_w == 0 || img_h == 0 || max_side == 0 {
        return Image::default();
    }

    let (rx, ry, rw, rh) = match region {
        Some(rect) if rect.width > 0 && rect.height > 0 && rect.x < img_w && rect.y < img_h => {
            let rw = rect.width.min(img_w - rect.x);
            let rh = rect.height.min(img_h - rect.y);
            (rect.x, rect.y, rw, rh)
        }
        _ => (0, 0, img_w, img_h),
    };
    if rw == 0 || rh == 0 {
        return Image::default();
    }

    if rx == 0 && ry == 0 && rw == img_w && rh == img_h && rw <= max_side && rh <= max_side {
        let buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
            image.as_rgba(),
            rw,
            rh,
        );
        return Image::from_rgba8(buf);
    }

    let (dw, dh) = if rw <= max_side && rh <= max_side {
        (rw, rh)
    } else if rw >= rh {
        (
            max_side,
            ((u64::from(rh) * u64::from(max_side)) / u64::from(rw)).max(1) as u32,
        )
    } else {
        (
            ((u64::from(rw) * u64::from(max_side)) / u64::from(rh)).max(1) as u32,
            max_side,
        )
    };

    let src = image.as_rgba();
    let stride = img_w as usize;
    let mut dst = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(dw, dh);
    let dst_px = dst.make_mut_slice();

    for y in 0..dh {
        let sy0 = ry + (u64::from(y) * u64::from(rh) / u64::from(dh)) as u32;
        let sy1 = (ry + ((u64::from(y + 1) * u64::from(rh)) / u64::from(dh)) as u32)
            .max(sy0 + 1)
            .min(ry + rh);
        for x in 0..dw {
            let sx0 = rx + (u64::from(x) * u64::from(rw) / u64::from(dw)) as u32;
            let sx1 = (rx + ((u64::from(x + 1) * u64::from(rw)) / u64::from(dw)) as u32)
                .max(sx0 + 1)
                .min(rx + rw);
            let mut r = 0u64;
            let mut g = 0u64;
            let mut b = 0u64;
            let mut a = 0u64;
            let mut count = 0u64;
            let step_y = ((sy1 - sy0) / 4).max(1);
            let step_x = ((sx1 - sx0) / 4).max(1);
            let mut sy = sy0;
            while sy < sy1 {
                let row = sy as usize * stride;
                let mut sx = sx0;
                while sx < sx1 {
                    let base = (row + sx as usize) * 4;
                    r += u64::from(src[base]);
                    g += u64::from(src[base + 1]);
                    b += u64::from(src[base + 2]);
                    a += u64::from(src[base + 3]);
                    count += 1;
                    sx += step_x;
                }
                sy += step_y;
            }
            let count = count.max(1);
            dst_px[(y * dw + x) as usize] = slint::Rgba8Pixel::new(
                (r / count) as u8,
                (g / count) as u8,
                (b / count) as u8,
                (a / count) as u8,
            );
        }
    }

    Image::from_rgba8(dst)
}

struct LoadedAssetCatalog {
    piece_sets: Vec<PieceSet>,
    board_themes: Vec<(
        BoardTheme,
        Option<slint::SharedPixelBuffer<slint::Rgba8Pixel>>,
    )>,
}

impl AssetCatalog {
    fn discover_off_thread(roots: &AssetRoots) -> LoadedAssetCatalog {
        let piece_sets = find_piece_sets(roots);
        let (themes, _warnings) = find_board_themes(roots);
        let board_themes = themes
            .into_iter()
            .map(|theme| {
                let swatch = theme.texture.as_deref().and_then(|path| {
                    Image::load_from_path(path)
                        .ok()
                        .and_then(|img| downsample_texture_swatch_buffer(&img, BOARD_SWATCH_MAX_PX))
                });
                (theme, swatch)
            })
            .collect();
        LoadedAssetCatalog {
            piece_sets,
            board_themes,
        }
    }

    fn from_loaded(loaded: LoadedAssetCatalog) -> Self {
        let piece_sets = loaded
            .piece_sets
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
        let board_themes = loaded
            .board_themes
            .into_iter()
            .map(|(theme, swatch)| BoardThemeEntry {
                theme,
                texture: swatch.map(Image::from_rgba8),
            })
            .collect();
        Self {
            piece_sets,
            board_themes,
        }
    }

    #[cfg(test)]
    fn discover(roots: &AssetRoots) -> Self {
        Self::from_loaded(Self::discover_off_thread(roots))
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
    animation: Option<&BoardAnimationState>,
    pieces: &PieceAtlas,
) -> Vec<BoardSquare> {
    project_squares(state, pointer, preview, animation)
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

fn build_move_list_row(row: &luft::MoveListRowView, zebra: bool) -> MoveListRow {
    match &row.kind {
        MoveRowKind::MainPair {
            move_number,
            white_text,
            white_node,
            white_active,
            white_has_comment,
            black_text,
            black_node,
            black_active,
            black_has_comment,
        } => MoveListRow {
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
            white_has_comment: *white_has_comment,
            black_text: SharedString::from(black_text.as_str()),
            black_node_id: black_node
                .and_then(|id| i32::try_from(id.raw()).ok())
                .unwrap_or(-1),
            black_active: *black_active,
            black_has_comment: *black_has_comment,
            indent_level: 0,
            tokens: ModelRc::default(),
        },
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
                    has_comment: tok.has_comment,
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
                white_has_comment: false,
                black_text: SharedString::new(),
                black_node_id: -1,
                black_active: false,
                black_has_comment: false,
                indent_level: i32::from(*indent_level),
                tokens: ModelRc::from(Rc::new(VecModel::from(slint_tokens))),
            }
        }
    }
}

/// Clipboard read/write sink abstracted for deterministic headless testing.
trait ClipboardSink {
    fn set_text(&mut self, text: &str) -> Result<()>;
    fn get_text(&mut self) -> Result<Option<String>>;
    fn get_image(&mut self) -> Result<Option<RgbaImage>>;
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
}

/// Non-blocking file I/O driver abstracted for deterministic headless testing.
trait FileIoSink {
    fn submit(&mut self, request: FileIoRequest);
    fn drain_events(&mut self) -> Vec<FileIoEvent>;
    fn has_pending_work(&self) -> bool {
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
}

/// Non-blocking HTTP link-import driver abstracted for deterministic headless testing.
trait LinkImportSink {
    fn submit(&mut self, link: ChessLink) -> u64;
    fn drain_events(&mut self) -> Vec<LinkImportEvent>;
}

impl LinkImportSink for LinkImportWorker {
    fn submit(&mut self, link: ChessLink) -> u64 {
        LinkImportWorker::submit(self, link)
    }

    fn drain_events(&mut self) -> Vec<LinkImportEvent> {
        LinkImportWorker::drain_events(self)
    }
}

/// Live UI state for an in-flight background link import.
struct ActiveLinkImport {
    request_id: u64,
    status: String,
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

fn shutdown_batch_runner_in_background(runner: BatchRunner) {
    let spawned = std::thread::Builder::new()
        .name("luft-batch-shutdown".into())
        .spawn(move || runner.shutdown());
    if let Err(err) = spawned {
        eprintln!("luft: could not shut batch runner down in background: {err}");
    }
}

/// Optional quick action button offered inside the dismissible status/error banner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BannerAction {
    OpenEnginesPreferences,
    OpenEngineIoLog,
    CancelImageRecognition,
}

impl BannerAction {
    const fn label(self) -> &'static str {
        match self {
            Self::OpenEnginesPreferences => "Open Engines",
            Self::OpenEngineIoLog => "Engine Log",
            Self::CancelImageRecognition => "Cancel",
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

struct ActiveMultiPv {
    profile_id: String,
    current: i64,
    min: i64,
    max: i64,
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
    banner_action: Option<BannerAction>,
    analysis: AnalysisCache,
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
    user_drawings_model: Rc<VecModel<BoardArrow>>,
    engine_arrows_model: Rc<VecModel<BoardArrow>>,
    engine_arrow_labels_model: Rc<VecModel<ArrowHeadLabel>>,
    eval_graph_markers_model: Rc<VecModel<EvalGraphMarkerItem>>,
    eval_graph_ticks_model: Rc<VecModel<EvalGraphTickItem>>,
    eval_graph_initialized: bool,
    last_eval_bar: Option<EvalBar>,
    game_picker_items_model: Rc<VecModel<GamePickerItem>>,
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
    /// Background UCI option probe worker and per-`(path, args)` identity cache.
    engine_probes: Box<dyn EngineProbeSink>,
    probe_cache: HashMap<EngineProbeKey, EngineProbeState>,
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
    /// Pending resized `[window]` geometry waiting for [`WINDOW_GEOMETRY_SAVE_DEBOUNCE`] to elapse.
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
}

impl UiController {
    fn with_startup_assets(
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
        )
    }

    #[cfg(test)]
    fn with_sinks(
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
        )
    }

    fn with_sinks_and_assets(
        pieces: PieceAtlas,
        config: ConfigStore,
        asset_roots: AssetRoots,
        active_theme: BoardTheme,
        clipboard: Box<dyn ClipboardSink>,
        file_io: Box<dyn FileIoSink>,
    ) -> Self {
        let mut state = AppState::new();
        state.apply_config_defaults(config.config());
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
            banner_action: None,
            analysis: AnalysisCache::new(),
            last_analysis_engine_name: None,
            game_analysis_form: GameAnalysisForm::default(),
            active_batch: None,
            head_moves: Vec::new(),
            analysis_rows: Vec::new(),
            squares_model: Rc::new(VecModel::default()),
            move_rows_model: Rc::new(VecModel::default()),
            move_rows_initialized: false,
            user_drawings_model: Rc::new(VecModel::default()),
            engine_arrows_model: Rc::new(VecModel::default()),
            engine_arrow_labels_model: Rc::new(VecModel::default()),
            eval_graph_markers_model: Rc::new(VecModel::default()),
            eval_graph_ticks_model: Rc::new(VecModel::default()),
            eval_graph_initialized: false,
            last_eval_bar: None,
            game_picker_items_model: Rc::new(VecModel::default()),
            analysis_rows_model: Rc::new(VecModel::default()),
            pv_models: Vec::new(),
            line_hover: None,
            preview: None,
            preferences: None,
            selected_engine_pref_id: None,
            engine_probes: Box::new(EngineProbeWorker::new()),
            probe_cache: HashMap::new(),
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
        }
    }

    fn handle_board_wheel_scroll(&mut self, delta_y: f32, window: &MainWindow) {
        if !self.config.config().general.scroll_wheel_navigation
            || !delta_y.is_finite()
            || delta_y == 0.0
        {
            return;
        }
        let now = Instant::now();
        if self
            .wheel_scroll_last
            .is_some_and(|prev| now.duration_since(prev) > SCROLL_WHEEL_RESET_WINDOW)
            || (self.wheel_scroll_accum != 0.0
                && self.wheel_scroll_accum.signum() != delta_y.signum())
        {
            self.wheel_scroll_accum = 0.0;
        }
        self.wheel_scroll_last = Some(now);

        let step = if delta_y.abs() >= SCROLL_WHEEL_THRESHOLD_PX {
            self.wheel_scroll_accum = 0.0;
            Some(delta_y)
        } else {
            self.wheel_scroll_accum += delta_y;
            if self.wheel_scroll_accum.abs() >= SCROLL_WHEEL_THRESHOLD_PX {
                let total = self.wheel_scroll_accum;
                self.wheel_scroll_accum = 0.0;
                Some(total)
            } else {
                None
            }
        };

        if let Some(dir) = step {
            let action = if dir < 0.0 {
                Action::NextMove
            } else {
                Action::PrevMove
            };
            self.dispatch(window, action);
        }
    }

    fn read_window_geometry(&mut self, window: &MainWindow) -> Option<WindowConfig> {
        let slint_win = window.window();
        if slint_win.is_minimized() {
            return None;
        }
        let maximized = slint_win.is_maximized();
        let scale = slint_win.scale_factor();
        let scale = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        };
        let logical = slint_win.size().to_logical(scale);
        let raw_w = logical.width.round();
        let raw_h = logical.height.round();
        let valid_size = raw_w.is_finite()
            && raw_h.is_finite()
            && raw_w >= MIN_WINDOW_WIDTH as f32
            && raw_h >= MIN_WINDOW_HEIGHT as f32
            && raw_w <= MAX_WINDOW_WIDTH as f32
            && raw_h <= MAX_WINDOW_HEIGHT as f32;

        if !maximized {
            if !valid_size {
                return None;
            }
            let normal = (raw_w as u32, raw_h as u32);
            self.window_geometry_last_normal = Some(normal);
            return Some(WindowConfig {
                width: Some(normal.0),
                height: Some(normal.1),
                maximized: false,
            });
        }

        let (width, height) = self
            .window_geometry_last_normal
            .unwrap_or_else(|| self.config.config().window.effective_size());
        Some(WindowConfig {
            width: Some(width),
            height: Some(height),
            maximized: true,
        })
    }

    fn should_persist_window_geometry(&self, candidate: WindowConfig) -> bool {
        !self.config.broken_file_on_disk()
            && !candidate.effective_matches(&self.config.config().window)
    }

    fn note_window_geometry_changed(&mut self, window: &MainWindow) {
        let Some(current) = self.read_window_geometry(window) else {
            return;
        };
        if !self.should_persist_window_geometry(current) {
            self.window_geometry_pending = None;
            self.stop_window_geometry_timer();
            return;
        }
        self.window_geometry_pending = Some((current, Instant::now()));
        self.schedule_window_geometry_save();
    }

    fn flush_window_geometry_debounce(&mut self, window: &MainWindow) {
        if self.window_geometry_pending.is_none() {
            return;
        }
        self.save_window_geometry_now(window);
    }

    fn schedule_window_geometry_save(&mut self) {
        let Some(host) = self.ui_host.clone() else {
            return;
        };
        let win_weak = host.main_window;
        let ctrl_weak = host.controller;
        let timer = self
            .window_geometry_timer
            .get_or_insert_with(Timer::default);
        timer.start(
            TimerMode::SingleShot,
            WINDOW_GEOMETRY_SAVE_DEBOUNCE,
            move || {
                let Some(win) = win_weak.upgrade() else {
                    return;
                };
                let Some(ctrl_rc) = ctrl_weak.upgrade() else {
                    return;
                };
                if let Ok(mut ctrl) = ctrl_rc.try_borrow_mut() {
                    ctrl.flush_window_geometry_debounce(&win);
                }
            },
        );
    }

    fn stop_window_geometry_timer(&mut self) {
        if let Some(timer) = &self.window_geometry_timer {
            timer.stop();
        }
    }

    fn save_window_geometry_now(&mut self, window: &MainWindow) {
        self.window_geometry_pending = None;
        self.stop_window_geometry_timer();
        if let Some(current) = self.read_window_geometry(window)
            && self.should_persist_window_geometry(current)
        {
            let _ = self.config.set_window_geometry(current);
        }
    }

    fn set_active_theme(&mut self, theme: BoardTheme, texture: Option<Image>) {
        self.active_theme = theme;
        self.active_theme_texture = texture;
    }

    #[cfg(test)]
    fn ensure_asset_catalog(&mut self) -> &AssetCatalog {
        let roots = &self.asset_roots;
        self.asset_catalog
            .get_or_insert_with(|| AssetCatalog::discover(roots))
    }

    fn start_asset_catalog_load(&mut self) {
        if self.asset_catalog.is_some() || self.asset_catalog_rx.is_some() {
            return;
        }
        let roots = self.asset_roots.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        self.asset_catalog_rx = Some(rx);
        let spawn = std::thread::Builder::new()
            .name("luft-asset-catalog".to_owned())
            .spawn(move || {
                let loaded = AssetCatalog::discover_off_thread(&roots);
                let _ = tx.send(loaded);
            });
        if spawn.is_err() {
            self.asset_catalog_rx = None;
        } else {
            self.sync_background_poll_timer();
        }
    }

    fn poll_asset_catalog(&mut self) -> bool {
        let Some(rx) = &self.asset_catalog_rx else {
            return false;
        };
        match rx.try_recv() {
            Ok(loaded) => {
                self.asset_catalog_rx = None;
                self.asset_catalog = Some(AssetCatalog::from_loaded(loaded));
                self.board_catalog_synced_selection = None;
                if let Some(pref) = self.preferences.as_ref().and_then(slint::Weak::upgrade) {
                    self.sync_board_preferences(&pref, false);
                }
                true
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => false,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.asset_catalog_rx = None;
                false
            }
        }
    }

    fn set_preferences_window(&mut self, pref: slint::Weak<PreferencesWindow>) {
        self.preferences = Some(pref);
    }

    fn set_engine_log_window(&mut self, log_win: &EngineLogWindow) {
        log_win.set_rows(ModelRc::from(self.engine_log_rows_model.clone()));
        self.engine_log_window = Some(log_win.as_weak());
    }

    fn set_board_editor_window(&mut self, editor_win: &BoardEditorWindow) {
        editor_win.set_squares(ModelRc::from(Rc::clone(&self.board_editor_squares_model)));
        editor_win.set_top_palette(ModelRc::from(Rc::clone(
            &self.board_editor_top_palette_model,
        )));
        editor_win.set_bottom_palette(ModelRc::from(Rc::clone(
            &self.board_editor_bottom_palette_model,
        )));
        editor_win.set_white_castling(ModelRc::from(Rc::clone(
            &self.board_editor_white_castling_model,
        )));
        editor_win.set_black_castling(ModelRc::from(Rc::clone(
            &self.board_editor_black_castling_model,
        )));
        editor_win.set_ep_options(ModelRc::from(Rc::clone(
            &self.board_editor_ep_options_model,
        )));
        self.board_editor_window = Some(editor_win.as_weak());
    }

    fn spawn_engine_session(&self, profile: &EngineProfile) -> Result<EngineSession> {
        let io_logging = self.state.engine_io_logging();
        match &self.engine_factory {
            Some(factory) => {
                let session = factory(profile)?;
                session.set_io_logging(io_logging);
                Ok(session)
            }
            None => EngineSession::spawn_with(profile, io_logging, self.engine_waker.clone()),
        }
    }

    #[cfg(test)]
    fn with_engine_factory(mut self, factory: EngineFactory) -> Self {
        self.engine_factory = Some(factory);
        self
    }

    #[cfg(test)]
    fn with_engine_probes(mut self, probes: Box<dyn EngineProbeSink>) -> Self {
        self.engine_probes = probes;
        self
    }

    #[cfg(test)]
    fn with_link_import(mut self, link_import: Box<dyn LinkImportSink>) -> Self {
        self.link_import = link_import;
        self
    }

    #[cfg(test)]
    fn with_vision(mut self, vision: Box<dyn VisionSink>) -> Self {
        self.vision = vision;
        self
    }

    fn bind_persistent_models(&self, window: &MainWindow) {
        window.set_squares(ModelRc::from(Rc::clone(&self.squares_model)));
        window.set_move_rows(ModelRc::from(Rc::clone(&self.move_rows_model)));
        window.set_user_drawings(ModelRc::from(Rc::clone(&self.user_drawings_model)));
        window.set_engine_arrows(ModelRc::from(Rc::clone(&self.engine_arrows_model)));
        window.set_engine_arrow_labels(ModelRc::from(Rc::clone(&self.engine_arrow_labels_model)));
        window.set_eval_graph_markers(ModelRc::from(Rc::clone(&self.eval_graph_markers_model)));
        window.set_eval_graph_ticks(ModelRc::from(Rc::clone(&self.eval_graph_ticks_model)));
        window.set_game_picker_items(ModelRc::from(Rc::clone(&self.game_picker_items_model)));
        window.set_analysis_rows(ModelRc::from(Rc::clone(&self.analysis_rows_model)));
    }

    fn sync_all(&mut self, window: &MainWindow) {
        self.bind_persistent_models(window);
        window.set_scroll_wheel_navigation(self.config.config().general.scroll_wheel_navigation);
        self.last_board_node = self.state.current_node_id();
        self.last_board_flipped = self.state.board_flipped();
        self.cancel_board_animation(window, false);
        self.sync_board(window);
        self.sync_move_list(window);
        self.sync_menu(window);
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
        if let Some(warning) = self.config.startup_warning() {
            eprintln!("luft: {warning}");
            Self::set_status_banner(window, warning, true);
        }
    }

    fn sync_menu_shortcuts(&self, window: &MainWindow) {
        let bind = |action: Action| menu_shortcut_for(&self.keymap, &action);
        window.set_menu_shortcuts(MenuShortcuts {
            new_game: bind(Action::NewGame),
            setup_position: bind(Action::OpenBoardEditor),
            open_pgn: bind(Action::OpenPgn),
            import_link: bind(Action::OpenLinkImport),
            import_image: bind(Action::ImportImage),
            save_pgn: bind(Action::SavePgn),
            save_pgn_as: bind(Action::SavePgnAs),
            undo: bind(Action::Undo),
            redo: bind(Action::Redo),
            copy_fen: bind(Action::CopyFen),
            copy_pgn: bind(Action::CopyPgn),
            smart_paste: bind(Action::SmartPaste),
            preferences: bind(Action::OpenPreferences),
            flip_board: bind(Action::FlipBoard),
            clear_drawings: bind(Action::ClearDrawings),
            show_engine_arrows: bind(Action::ToggleArrows),
            show_eval_bar: bind(Action::ToggleEvalBar),
            toggle_analysis: bind(Action::ToggleAnalysis),
            whole_game_analysis: bind(Action::OpenGameAnalysis),
            remove_auto_annotations: bind(Action::RemoveAutoAnnotations),
            play_engine_line_1: bind(Action::PlayEngineLine(0)),
            play_engine_line_2: bind(Action::PlayEngineLine(1)),
            play_engine_line_3: bind(Action::PlayEngineLine(2)),
            play_engine_line_4: bind(Action::PlayEngineLine(3)),
            exclude_top_search_move: bind(Action::ExcludeTopSearchMove),
            clear_search_focus: bind(Action::ClearSearchFocus),
            show_threat: bind(Action::ToggleThreat),
            first_move: bind(Action::FirstMove),
            prev_move: bind(Action::PrevMove),
            next_move: bind(Action::NextMove),
            last_move: bind(Action::LastMove),
            prev_variation: bind(Action::PrevVariation),
            next_variation: bind(Action::NextVariation),
            variation_branch_point: bind(Action::VariationBranchPoint),
            return_to_main_line: bind(Action::ReturnToMainLine),
            promote_variation: bind(Action::PromoteVariation),
            promote_to_main_line: bind(Action::PromoteToMainLine),
            delete_from_here: bind(Action::DeleteFromHere),
            shortcut_help: bind(Action::ToggleShortcutHelp),
        });
    }

    fn sync_shortcut_help(&self, window: &MainWindow) {
        let is_macos = cfg!(target_os = "macos");
        let open = self.state.shortcut_help_open();
        window.set_shortcut_help_open(open);
        if !open {
            return;
        }

        let all_rows = project_shortcut_cheat_sheet(&self.keymap, is_macos);
        let mut left = Vec::new();
        let mut right = Vec::new();
        let mut in_right = false;
        for row in all_rows {
            if row.is_header
                && (row.label == ShortcutCategory::BoardAndView.title()
                    || row.label == ShortcutCategory::FileAndEdit.title()
                    || row.label == ShortcutCategory::Annotations.title())
            {
                in_right = true;
            }
            let item = ShortcutHelpRow {
                is_header: row.is_header,
                label: SharedString::from(row.label),
                shortcut: SharedString::from(row.shortcut),
            };
            if in_right {
                right.push(item);
            } else {
                left.push(item);
            }
        }
        window.set_shortcut_help_left(ModelRc::new(VecModel::from(left)));
        window.set_shortcut_help_right(ModelRc::new(VecModel::from(right)));

        let tip = match self.keymap.chord_for(&Action::ToggleShortcutHelp) {
            Some(chord) => format!("Press {} or Esc to close", chord.display_label(is_macos)),
            None => "Press Esc to close".to_owned(),
        };
        window.set_shortcut_help_tip(SharedString::from(tip));
    }

    fn sync_about(&self, window: &MainWindow) {
        let open = self.state.about_open();
        let was_open = window.get_about_open();
        window.set_about_open(open);
        if open && !was_open {
            window.set_about_notice(SharedString::new());
        }
        window.set_about_version(SharedString::from(env!("CARGO_PKG_VERSION")));
        window.set_about_license(SharedString::from(env!("CARGO_PKG_LICENSE")));
        window.set_about_repository(SharedString::from(env!("CARGO_PKG_REPOSITORY")));
        window.set_about_config_path(SharedString::from(
            self.config.path().to_string_lossy().as_ref(),
        ));
    }

    fn sync_close_prompt(&self, window: &MainWindow) {
        let Some(prompt) = self.state.close_prompt() else {
            window.set_close_prompt_open(false);
            return;
        };
        let replaced = self.state.unsaved_replaced_count();
        let file_name = self
            .state
            .store()
            .file_name()
            .map(|name| format!("“{name}”"));
        let (title, message, primary) = match prompt {
            ClosePrompt::UnsavedGame => {
                let mut message = format!(
                    "{} has unsaved changes.",
                    file_name.as_deref().unwrap_or("This game")
                );
                match replaced {
                    0 => {}
                    1 => message
                        .push_str(" So does a game you replaced earlier; Discard drops both."),
                    n => message.push_str(&format!(
                        " So do {n} games you replaced earlier; Discard drops them all."
                    )),
                }
                ("Save changes before closing?", message, "Save")
            }
            ClosePrompt::UnsavedReplacedGames => {
                let latest = self
                    .state
                    .latest_unsaved_replaced()
                    .and_then(|store| store.file_name());
                let message = match (replaced, latest) {
                    (0 | 1, Some(name)) => format!(
                        "“{name}” has unsaved changes from before you replaced it. Go back to save it?"
                    ),
                    (0 | 1, None) => {
                        "A game you replaced was never saved. Go back to save it?".to_owned()
                    }
                    (n, _) => format!(
                        "{n} games you replaced have unsaved changes. Go back to the latest one?"
                    ),
                };
                ("Close without saving a replaced game?", message, "Go Back")
            }
            ClosePrompt::Saving => (
                "Saving…",
                format!(
                    "Luft closes once {} is saved.",
                    file_name.as_deref().unwrap_or("this game")
                ),
                "",
            ),
        };
        window.set_close_prompt_title(SharedString::from(title));
        window.set_close_prompt_message(SharedString::from(message));
        window.set_close_prompt_primary_label(SharedString::from(primary));
        if !window.get_close_prompt_open() {
            window.set_close_prompt_open(true);
            // Take the focus from any text field, so Enter and Esc answer the prompt.
            window.invoke_focus_main_keys();
        }
    }

    /// Persist the window geometry and hide every window, which ends the event loop.
    fn close_main_window(&mut self, window: &MainWindow) {
        self.save_window_geometry_now(window);
        self.stop_all_timers();
        if let Some(secondary) = self
            .ui_host
            .as_ref()
            .and_then(|host| host.secondary_windows.as_ref())
            .and_then(Weak::upgrade)
        {
            secondary.borrow().hide_all();
        }
        if let Err(err) = window.hide() {
            eprintln!("luft: failed to close the main window: {err}");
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
            if self.game_picker_items_model.row_count() > 0 {
                self.game_picker_items_model.set_vec(Vec::new());
            }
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
        self.game_picker_items_model.set_vec(items);
    }

    fn sync_menu(&self, window: &MainWindow) {
        let menu = project_menu_state(&self.state);
        window.set_menu_has_multiple_games(menu.has_multiple_games);
        window.set_menu_board_flipped(menu.board_flipped);
        window.set_menu_can_undo(menu.can_undo);
        window.set_menu_can_redo(menu.can_redo);
        window.set_menu_has_drawings(menu.has_drawings);
        window.set_menu_has_auto_annotations(menu.has_auto_annotations);
        window.set_menu_can_go_back(menu.can_go_back);
        window.set_menu_can_go_forward(menu.can_go_forward);
        window.set_menu_can_prev_variation(menu.can_prev_variation);
        window.set_menu_can_next_variation(menu.can_next_variation);
        window.set_menu_is_in_variation(menu.is_in_variation);
        window.set_menu_can_delete_from_here(menu.can_delete_from_here);
        window.set_menu_analysis_enabled(menu.analysis_enabled);
        window.set_menu_has_search_focus(menu.has_search_focus);
        window.set_menu_show_threat(menu.show_threat);
        window.set_menu_engine_io_logging(menu.engine_io_logging);
        window.set_menu_show_engine_stats(menu.show_engine_stats);
        window.set_menu_show_engine_arrows(menu.show_engine_arrows);
        window.set_menu_show_next_move_arrow(menu.show_next_move_arrow);
        // Rebuilt every time so a clicked radio item never keeps a stale check mark.
        let style_choices: Vec<MenuChoice> = ArrowStyle::ALL
            .into_iter()
            .map(|style| MenuChoice {
                id: SharedString::from(MenuCommand::ArrowStyle(style).as_id()),
                title: SharedString::from(style.title()),
                active: style == menu.arrow_style,
            })
            .collect();
        window.set_arrow_style_choices(ModelRc::new(VecModel::from(style_choices)));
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
        window.set_menu_show_opening_name(menu.show_opening_name);
        let opening_positions: Vec<MenuChoice> = OpeningNamePosition::ALL
            .into_iter()
            .map(|pos| MenuChoice {
                id: SharedString::from(MenuCommand::OpeningNamePosition(pos).as_id()),
                title: SharedString::from(pos.title()),
                active: pos == menu.opening_name_position,
            })
            .collect();
        window.set_opening_name_position_choices(ModelRc::new(VecModel::from(opening_positions)));
    }

    fn sync_engine_menu(&self, window: &MainWindow) {
        let config = self.config.config();
        let active_profile = config.active_engine_profile();
        let active = active_profile.map(|p| p.id.as_str());
        let active_name = active_profile.map_or("", EngineProfile::display_name);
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
        window.set_active_engine_name(SharedString::from(active_name));
    }

    /// Live `MultiPV` state for the running alpha-beta engine when it advertises `MultiPV`.
    /// Returns `None` when idle, during handshake before options arrive, or for MCTS/Lc0 engines.
    fn active_multipv_state(&self) -> Option<ActiveMultiPv> {
        let session = self.engine.as_ref()?;
        let profile = self.config.config().engine_by_id(session.profile_id())?;
        let identity = self.discovered_identity_for_profile(profile)?;
        if identity.kind == EngineKind::Mcts || identity.option("MultiPV").is_none() {
            return None;
        }
        let (def, lo, hi) = self.spin_bounds_for(profile, "MultiPV", 1, 256);
        let nib = nibbler_default_for_option(&identity, profile, "MultiPV")
            .and_then(|s| s.parse::<i64>().ok());
        let current = uci_option_i64(&profile.uci_options, "MultiPV")
            .or(nib)
            .or(def)
            .unwrap_or(1)
            .clamp(lo, hi);
        Some(ActiveMultiPv {
            profile_id: profile.id.clone(),
            current,
            min: lo,
            max: hi,
        })
    }

    /// Adjust `MultiPV` by `delta` (`+1` / `-1`) on the active alpha-beta engine and persist it.
    fn step_active_multipv(&mut self, delta: i64, window: &MainWindow) {
        let Some(mpv) = self.active_multipv_state() else {
            return;
        };
        let next = mpv.current.saturating_add(delta).clamp(mpv.min, mpv.max);
        if next == mpv.current {
            return;
        }
        self.dispatch(
            window,
            Action::UpdatePreference(PreferenceUpdate::SetEngineUciOption {
                profile_id: mpv.profile_id,
                name: "MultiPV".to_owned(),
                value: Some(UciOptionValue::Int(next)),
            }),
        );
    }

    /// Active analysis entry to display for the current position (transient restricted slot while
    /// a `searchmoves` Focus/Exclude filter is active, normal cache slot otherwise).
    fn current_node_analysis(&self) -> Option<&NodeAnalysis> {
        let current = self.state.current_node_id();
        if self.state.search_focus().is_active() {
            if self.state.search_focus_all_excluded() {
                None
            } else {
                self.analysis.restricted(current)
            }
        } else {
            self.analysis.get(current)
        }
    }

    /// Analysis panel: name, state, progress, active filter pill, quick MultiPV stepper, and ranked lines.
    fn sync_analysis_view(&mut self, window: &MainWindow) {
        let position = self.state.current_position();
        let focus = self.state.search_focus();
        let focus_active = focus.is_active();
        let all_excluded = focus.all_legal_moves_excluded(position);
        let banner_kind = focus.banner_kind(position);
        let banner_label = focus.banner_label(position);
        let displayed_analysis = self.current_node_analysis().cloned();
        // The running search is still shallower than the displayed earlier analysis.
        let catching_up = self
            .analysis
            .catching_up(self.state.current_node_id())
            .filter(|_| !focus_active);
        let threat_active = self.state.show_threat();
        let threat_label = if threat_active {
            threat_banner_label(
                self.analysis.threat(self.state.current_node_id()),
                position,
                self.state.display_score_color(),
            )
        } else {
            String::new()
        };

        let header_status = if let Some(session) = &self.engine {
            let state_label = match session.state_label() {
                "analysing" if threat_active => "threat search",
                _ if all_excluded && !threat_active => "paused",
                "analysing" if catching_up.is_some() => "catching up",
                label => label,
            };
            Some(format!("{} · {state_label}", session.display_name()))
        } else if let Some(batch) = &self.active_batch {
            let state = if batch.cancelling {
                "cancelling"
            } else {
                "analysing game"
            };
            Some(format!("{} · {state}", batch.engine_name))
        } else if let Some(name) = self.last_analysis_engine_name.as_deref()
            && (displayed_analysis.is_some() || focus_active)
        {
            Some(format!("{name} · cached"))
        } else if focus_active {
            Some("Engine · filtered".to_owned())
        } else {
            None
        };

        let Some(mut status) = header_status else {
            window.set_engine_visible(false);
            window.set_threat_active(false);
            window.set_threat_label(SharedString::new());
            window.set_search_focus_active(false);
            window.set_search_focus_kind(SearchFocusBannerKind::None.code());
            window.set_search_focus_label(SharedString::new());
            window.set_analysis_empty_text(SharedString::from("No analysis for this position"));
            window.set_menu_can_exclude_top_move(false);
            window.set_engine_multipv_visible(false);
            window.set_engine_multipv_can_decrease(false);
            window.set_engine_multipv_can_increase(false);
            self.analysis_rows.clear();
            update_model_in_place(&self.analysis_rows_model, []);
            self.sync_line_preview(window);
            return;
        };
        window.set_engine_visible(true);
        window.set_threat_active(threat_active);
        window.set_threat_label(SharedString::from(threat_label));
        window.set_search_focus_active(focus_active);
        window.set_search_focus_kind(banner_kind.code());
        window.set_search_focus_label(SharedString::from(banner_label));
        let empty_text = if threat_active && !self.state.analysis_enabled() {
            "Showing the opponent's threat — press Space to analyse"
        } else if all_excluded {
            "All legal moves are excluded — click Clear to resume"
        } else if focus_active && !self.state.analysis_enabled() {
            "Move filter active — press Space to analyse"
        } else if self.state.analysis_enabled() {
            "Waiting for engine output…"
        } else {
            "No analysis for this position"
        };
        window.set_analysis_empty_text(SharedString::from(empty_text));

        let active_multipv = self.active_multipv_state();
        match &active_multipv {
            Some(mpv) => {
                window.set_engine_multipv_visible(true);
                window.set_engine_multipv_value(i32::try_from(mpv.current).unwrap_or(i32::MAX));
                window.set_engine_multipv_can_decrease(mpv.current > mpv.min);
                window.set_engine_multipv_can_increase(mpv.current < mpv.max);
            }
            None => {
                window.set_engine_multipv_visible(false);
                window.set_engine_multipv_can_decrease(false);
                window.set_engine_multipv_can_increase(false);
            }
        }
        let row_limit = active_multipv
            .as_ref()
            .and_then(|mpv| usize::try_from(mpv.current).ok())
            .map_or(MAX_ANALYSIS_ROWS, |n| MAX_ANALYSIS_ROWS.max(n));
        self.analysis_rows.clear();
        if let Some(analysis) = &displayed_analysis {
            // While the threat search runs, the threat pill carries the live progress instead.
            let progress = match catching_up {
                _ if threat_active => String::new(),
                Some(newer) => format_catch_up_progress(analysis, newer),
                None => format_progress(analysis),
            };
            if !progress.is_empty() {
                status.push_str(" · ");
                status.push_str(&progress);
            }
            self.analysis_rows = project_analysis_rows(
                analysis,
                position,
                row_limit,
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
                    is_focused: focus.is_sole_focus(position, &row.uci),
                }
            })
            .collect();
        window.set_menu_can_exclude_top_move(
            self.active_batch.is_none() && !self.analysis_rows.is_empty(),
        );
        update_model_in_place(&self.analysis_rows_model, rows);
        window.set_engine_status(SharedString::from(status));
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
            if self.preview.is_some() {
                self.cancel_board_animation(window, false);
            }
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

    /// Plays the first move of the current node's displayed analysis line of 0-based `rank`, if any.
    fn play_engine_line(&mut self, rank: usize, window: &MainWindow) {
        let first_move = self.current_node_analysis().and_then(|analysis| {
            analysis
                .ranked_lines()
                .get(rank)
                .map(|l| l.first_move.clone())
        });
        if let Some(uci) = first_move {
            self.dispatch(window, Action::PlayUciLine(vec![uci]));
        }
    }

    /// Excludes the top ranked move of the current node's displayed analysis, if any.
    fn exclude_top_search_move(&mut self, window: &MainWindow) {
        if self.active_batch.is_some() {
            return;
        }
        let top_move = self.current_node_analysis().and_then(|analysis| {
            analysis
                .ranked_lines()
                .first()
                .map(|l| l.first_move.clone())
        });
        if let Some(uci) = top_move {
            self.dispatch(window, Action::ExcludeSearchMove(uci));
        }
    }

    /// User-drawn arrows and circles on Layer 4 (beneath engine arrows), hidden during line preview.
    fn sync_user_drawings(&self, _window: &MainWindow) {
        let paths: Vec<BoardArrow> = if self.preview.is_some() {
            Vec::new()
        } else {
            project_user_drawings(
                &self.state.current_annotations().drawings,
                self.pointer.active_drawing_preview(),
                self.state.board_flipped(),
            )
            .into_iter()
            .map(|drawing| BoardArrow {
                fill: slint::Color::from_argb_encoded(drawing.argb()),
                commands: SharedString::from(drawing.commands),
                stroke: slint::Color::from_argb_encoded(0),
                stroke_width_ratio: 0.0,
            })
            .collect()
        };
        update_model_in_place(&self.user_drawings_model, paths);
    }

    fn styled_arrow_to_slint(path: StyledArrowPath) -> BoardArrow {
        BoardArrow {
            commands: SharedString::from(path.commands),
            fill: slint::Color::from_argb_encoded(path.fill_argb),
            stroke: slint::Color::from_argb_encoded(path.stroke_argb),
            stroke_width_ratio: path.stroke_width / ARROW_VIEWBOX_SIZE,
        }
    }

    fn head_label_to_slint(label: HeadLabel) -> ArrowHeadLabel {
        ArrowHeadLabel {
            x: label.x,
            y: label.y,
            text: SharedString::from(label.text),
            fill: slint::Color::from_argb_encoded(label.fill_argb),
            text_color: slint::Color::from_argb_encoded(label.text_argb),
            border_color: slint::Color::from_argb_encoded(label.border_argb),
            border_width: label.border_width,
            scale: label.scale,
            bare: label.bare,
        }
    }

    /// Engine arrows (outlines and head labels) of the current node's displayed analysis.
    fn sync_engine_arrows(&mut self, _window: &MainWindow) {
        let active_multipv = self
            .active_multipv_state()
            .and_then(|mpv| usize::try_from(mpv.current).ok());
        // A line preview shows another position: the arrows of the current one would mislead.
        let layer = self
            .current_node_analysis()
            .filter(|_| self.state.show_engine_arrows() && self.preview.is_none())
            .map(|analysis| {
                let mut options = self
                    .config
                    .config()
                    .analysis
                    .arrow_options(self.state.next_move_for_arrows());
                options.alpha_beta_max_arrows = active_multipv;
                arrow_layer_styled(
                    analysis,
                    self.state.current_position(),
                    &options,
                    self.state.arrow_label(),
                    self.state.arrow_style(),
                    self.state.knight_arrow_style(),
                    self.state.display_score_color(),
                    self.state.board_flipped(),
                )
            })
            .unwrap_or_default();
        let mut paths: Vec<BoardArrow> = layer
            .paths
            .into_iter()
            .map(Self::styled_arrow_to_slint)
            .collect();
        // The crimson threat arrow is drawn above the engine arrows, even when those are hidden.
        if let Some(threat) = self.current_threat_arrow() {
            paths.push(Self::styled_arrow_to_slint(threat));
        }
        let labels: Vec<ArrowHeadLabel> = layer
            .labels
            .into_iter()
            .map(Self::head_label_to_slint)
            .collect();
        update_model_in_place(&self.engine_arrows_model, paths);
        update_model_in_place(&self.engine_arrow_labels_model, labels);
        self.head_moves = layer.head_moves;
    }

    /// Crimson "Show Threat" arrow for the displayed position (none during a line preview).
    fn current_threat_arrow(&self) -> Option<StyledArrowPath> {
        if !self.state.show_threat() || self.preview.is_some() {
            return None;
        }
        let threat = self.analysis.threat(self.state.current_node_id())?;
        let null = threat_position(self.state.current_position())?;
        threat_arrow_path(
            threat,
            &null,
            self.state.arrow_style(),
            self.state.knight_arrow_style(),
            self.state.board_flipped(),
        )
    }

    /// Evaluation bar of the current node's displayed analysis (neutral without one).
    fn sync_eval_bar(&mut self, window: &MainWindow) {
        let view = eval_bar_view(self.current_node_analysis(), self.state.board_flipped());
        let bar = EvalBar {
            visible: self.state.show_eval_bar(),
            left: self.state.eval_bar_side() == EvalBarSide::Left,
            bottom_share: view.bottom_share,
            bottom_is_white: view.bottom_is_white,
            text: SharedString::from(view.text),
            text_at_bottom: view.text_at_bottom,
        };
        if self.last_eval_bar.as_ref() != Some(&bar) {
            window.set_eval_bar(bar.clone());
            self.last_eval_bar = Some(bar);
        }
    }

    /// Recomputes and pushes the main-line evaluation graph (`E` across the main line).
    fn sync_eval_graph(&mut self, window: &MainWindow) {
        let view = project_eval_graph(
            self.state.tree(),
            self.state.current_node_id(),
            &self.analysis,
        );
        if self.eval_graph_initialized && view == self.eval_graph {
            return;
        }
        if !view.visible
            || self
                .eval_graph_hover
                .is_some_and(|idx| idx >= view.points.len())
        {
            self.eval_graph_hover = None;
        }
        let markers: Vec<EvalGraphMarkerItem> = view
            .markers
            .iter()
            .map(|m| EvalGraphMarkerItem {
                x: m.x,
                y: m.y,
                kind: m.kind.code(),
            })
            .collect();
        let ticks: Vec<EvalGraphTickItem> = view
            .ticks
            .iter()
            .map(|t| EvalGraphTickItem {
                x: t.x,
                label: SharedString::from(t.label.as_str()),
            })
            .collect();
        self.eval_graph = view;
        self.eval_graph_initialized = true;
        update_model_in_place(&self.eval_graph_markers_model, markers);
        update_model_in_place(&self.eval_graph_ticks_model, ticks);
        self.push_eval_graph_struct(window);
    }

    /// Pushes scalar/path/readout fields of `self.eval_graph` (also used for O(1) hover updates).
    fn push_eval_graph_struct(&self, window: &MainWindow) {
        let readout = self.eval_graph.readout(self.eval_graph_hover);
        let hover_point = self
            .eval_graph_hover
            .and_then(|idx| self.eval_graph.points.get(idx));
        window.set_eval_graph(EvalGraph {
            visible: self.eval_graph.visible,
            white_area_commands: SharedString::from(self.eval_graph.white_area_commands.as_str()),
            black_area_commands: SharedString::from(self.eval_graph.black_area_commands.as_str()),
            line_commands: SharedString::from(self.eval_graph.line_commands.as_str()),
            midline_y: self.eval_graph.midline_y,
            guide_75_visible: self.eval_graph.guide_75_y.is_some(),
            guide_75_y: self.eval_graph.guide_75_y.unwrap_or(0.25),
            guide_25_visible: self.eval_graph.guide_25_y.is_some(),
            guide_25_y: self.eval_graph.guide_25_y.unwrap_or(0.75),
            cursor_x: self.eval_graph.cursor_x,
            cursor_has_y: self.eval_graph.cursor_y.is_some(),
            cursor_y: self
                .eval_graph
                .cursor_y
                .unwrap_or(self.eval_graph.midline_y),
            cursor_on_main_line: self.eval_graph.cursor_on_main_line,
            hover_active: hover_point.is_some(),
            hover_x: hover_point.map_or(0.0, |p| p.x),
            hover_has_y: hover_point.and_then(|p| p.y).is_some(),
            hover_y: hover_point
                .and_then(|p| p.y)
                .unwrap_or(self.eval_graph.midline_y),
            header_left: SharedString::from(readout.left),
            header_right: SharedString::from(readout.right),
        });
    }

    fn handle_eval_graph_click(&mut self, x_norm: f32, window: &MainWindow) {
        if let Some(node_id) = self.eval_graph.node_at_x(x_norm)
            && self.state.current_node_id() != node_id
        {
            self.dispatch(window, Action::SelectNode(node_id));
        }
    }

    fn handle_eval_graph_hover(&mut self, x_norm: f32, window: &MainWindow) {
        let idx = self.eval_graph.index_for_x(x_norm);
        if self.eval_graph_hover != idx {
            self.eval_graph_hover = idx;
            self.push_eval_graph_struct(window);
        }
    }

    fn handle_eval_graph_unhover(&mut self, window: &MainWindow) {
        if self.eval_graph_hover.take().is_some() {
            self.push_eval_graph_struct(window);
        }
    }

    /// Makes the engine search follow `AppState` (analysis on/off, displayed node).
    fn sync_engine(&mut self, window: &MainWindow) {
        if self.active_batch.is_some() {
            if self.state.show_threat() {
                self.state.apply(Action::ClearThreat);
                self.analysis.clear_threat();
                self.sync_menu(window);
                Self::set_status_banner(
                    window,
                    "Whole-game analysis is running — cancel it first to show threats.",
                    false,
                );
            }
            if self.state.analysis_enabled() {
                self.state.apply(Action::SetAnalysis(false));
                self.sync_menu(window);
                Self::set_status_banner(
                    window,
                    "Whole-game analysis is running — cancel it first to start interactive analysis.",
                    false,
                );
            }
            self.sync_analysis_view(window);
            self.sync_engine_arrows(window);
            self.sync_eval_bar(window);
            self.sync_eval_graph(window);
            return;
        }
        // "Show Threat" runs the engine on its own, even while continuous analysis is off.
        let wants_search = self.state.analysis_enabled() || self.state.show_threat();
        if wants_search && self.engine.is_none() {
            self.start_engine(window);
        }
        let request = if wants_search {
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
        self.sync_eval_graph(window);
    }

    fn start_engine(&mut self, window: &MainWindow) {
        let started = match self.config.config().active_engine_profile() {
            None => Err((
                "No engine configured — open Preferences → Engines to add Stockfish or Lc0."
                    .to_owned(),
                BannerAction::OpenEnginesPreferences,
            )),
            Some(profile) => self.spawn_engine_session(profile).map_err(|err| {
                let msg = format!("{err:#}");
                let action = if msg.contains("has no path")
                    || msg.contains("executable not found")
                    || msg.contains("permission denied")
                    || msg.contains("path points to a folder")
                {
                    BannerAction::OpenEnginesPreferences
                } else {
                    BannerAction::OpenEngineIoLog
                };
                (msg, action)
            }),
        };
        match started {
            Ok(session) => {
                self.analysis.clear();
                self.engine = Some(session);
                self.sync_engine_log_window(false);
            }
            Err((msg, action)) => {
                eprintln!("luft: {msg}");
                self.set_banner_with_action(window, &msg, true, action);
                self.state.apply(Action::SetAnalysis(false));
                self.sync_menu(window);
            }
        }
    }

    /// Search for the displayed node with the session profile's effective node limit: the
    /// transient null-move threat search while "Show Threat" is on, otherwise the normal search
    /// with the active `searchmoves` Focus/Exclude filter (`None` if game over, all legal moves
    /// are excluded, or the threat cannot be searched).
    fn search_request(&self) -> Option<SearchRequest> {
        let session = self.engine.as_ref()?;
        let config = self.config.config();
        let node_limit = config
            .engine_by_id(session.profile_id())
            .and_then(|profile| config.effective_node_limit_for(profile));
        let tree = self.state.tree();
        let node = self.state.current_node_id();
        let limit = SearchLimit::from_node_limit(node_limit);
        let result = if self.state.show_threat() {
            SearchRequest::for_threat(tree, node, limit)
        } else {
            match self
                .state
                .search_focus()
                .allowed_moves(self.state.current_position())
            {
                None => SearchRequest::for_node(tree, node, limit),
                Some(allowed) => {
                    SearchRequest::for_node_with_searchmoves(tree, node, limit, allowed)
                }
            }
        };
        result.unwrap_or_else(|err| {
            eprintln!("luft: cannot analyse this node: {err}");
            None
        })
    }

    /// Shows engine errors; a failed engine is shut down and analysis switched off.
    fn handle_engine_report(&mut self, report: &DrainReport, window: &MainWindow) {
        if !report.io_logs.is_empty() {
            let source = self
                .engine
                .as_ref()
                .map_or("Engine", EngineSession::display_name)
                .to_owned();
            if self
                .engine_io_log
                .extend(&source, report.io_logs.iter().cloned())
            {
                self.sync_engine_log_window(true);
            }
        }
        if let Some(error) = report.errors.last() {
            eprintln!("luft: {error}");
            let action = if error.contains("executable not found")
                || error.contains("permission denied")
                || error.contains("has no path")
                || error.contains("path points to a folder")
            {
                BannerAction::OpenEnginesPreferences
            } else {
                BannerAction::OpenEngineIoLog
            };
            self.set_banner_with_action(window, error, true, action);
        }
        if self.engine.as_ref().is_some_and(|s| s.failure().is_some()) {
            if let Some(session) = self.engine.take() {
                session.shutdown_in_background();
            }
            self.last_analysis_engine_name = None;
            self.state.apply(Action::SetAnalysis(false));
            self.sync_menu(window);
            self.sync_engine_log_window(false);
        }
        if self.engine.is_none() || self.active_batch.is_some() {
            self.engine_throttle.forget_first_result();
        } else if report.search_started {
            self.engine_throttle.expect_first_result();
            if let Some(waker) = &self.engine_waker {
                waker.unmute();
            }
        }
    }

    /// Handles a wakeup from an engine worker: reacts to its output at once (so the next search
    /// starts without delay) and repaints now or when the throttle allows.
    fn on_engine_output(&mut self, window: &MainWindow, now: Instant) {
        if let Some(waker) = &self.engine_waker {
            waker.begin_drain();
        }
        let drained = self.drain_engine(window);
        if drained.events_handled == 0 && self.engine_refresh.is_empty() {
            return;
        }
        let mut wait = ENGINE_REPAINT_INTERVAL;
        if !self.engine_refresh.is_empty() {
            let delay = self.engine_throttle.delay(now, drained.result_received);
            if delay.is_zero() || self.engine_refresh.urgent {
                self.paint_engine_output(window);
                self.engine_throttle.painted(now);
            } else if self.engine_throttle.is_awaiting_first_result()
                && !drained.search_started
                && self
                    .engine_repaint_timer
                    .as_ref()
                    .is_some_and(Timer::running)
            {
                // Output without a move must not keep pushing the fallback repaint back.
                return;
            } else {
                wait = delay;
            }
        }
        self.hold_back_engine_output(wait);
    }

    /// Paints what was held back; without any new output the engine is quiet and the timer rests.
    fn on_engine_repaint_due(&mut self, window: &MainWindow, now: Instant) {
        if let Some(waker) = &self.engine_waker {
            waker.begin_drain();
            waker.unmute();
        }
        let drained = self.drain_engine(window);
        if !self.engine_refresh.is_empty() {
            // Consumes a first result that is painted here.
            let _ = self.engine_throttle.delay(now, drained.result_received);
            self.paint_engine_output(window);
            self.engine_throttle.painted(now);
        }
        if drained.events_handled > 0 {
            self.hold_back_engine_output(ENGINE_REPAINT_INTERVAL);
        }
    }

    /// Schedules the next repaint in `delay` and mutes routine wakeups until then, unless the
    /// first result of a new search is still due.
    fn hold_back_engine_output(&mut self, delay: Duration) {
        if self.start_engine_repaint_timer(delay)
            && !self.engine_throttle.is_awaiting_first_result()
            && let Some(waker) = &self.engine_waker
        {
            waker.mute();
        }
    }

    /// Drains and paints engine output at once.
    #[cfg(test)]
    fn poll_engine(&mut self, window: &MainWindow) {
        self.drain_engine(window);
        self.paint_engine_output(window);
    }

    /// Handles all waiting engine and batch output, collecting stale UI parts in
    /// `engine_refresh`.
    fn drain_engine(&mut self, window: &MainWindow) -> EngineDrain {
        let mut drained = EngineDrain::default();
        let mut more_pending = false;
        let mut batch_events = Vec::new();

        if let Some(session) = &mut self.engine {
            let had_identity = session.identity().is_some();
            let mut report = session.drain(&mut self.analysis);
            batch_events.append(&mut report.batch_events);
            drained.events_handled += report.events_handled;
            drained.search_started = report.search_started;
            drained.result_received = report.result_received;
            more_pending |= report.more_pending;
            let newly_ready = if !had_identity {
                session
                    .identity()
                    .cloned()
                    .map(|id| (session.profile_id().to_owned(), id))
            } else {
                None
            };
            self.handle_engine_report(&report, window);
            if let Some((profile_id, identity)) = newly_ready {
                if let Some(profile) = self.config.config().engine_by_id(&profile_id) {
                    let key = EngineProbeKey::from_profile(profile);
                    self.probe_cache
                        .insert(key, EngineProbeState::Ready(identity.clone()));
                }
                if let Some(batch) = &mut self.active_batch
                    && matches!(batch.backend, BatchBackend::WarmSession)
                    && let Some(name) = identity.name.as_deref().filter(|s| !s.is_empty())
                {
                    batch.engine_name = name.to_owned();
                    self.last_analysis_engine_name = Some(name.to_owned());
                    self.sync_batch_progress(window);
                }
                if let Some(pref) = self.preferences.as_ref().and_then(slint::Weak::upgrade) {
                    self.sync_engine_preferences(&pref, false);
                }
                if self.state.game_analysis_open() {
                    self.sync_game_analysis_dialog(window, false);
                }
            }
            // A failed engine was just dropped: show that at once.
            let engine_lost = self.engine.is_none();
            let refresh = &mut self.engine_refresh;
            refresh.urgent |= engine_lost;
            refresh.engine_preferences |= report.status_changed || engine_lost;
            refresh.status |= report.status_changed;
            refresh.engine_log |= report.status_changed;
            refresh.analysis |= report.analysis_changed || engine_lost;
        }

        if let Some(batch) = &mut self.active_batch
            && let BatchBackend::Dedicated { events, .. } = &mut batch.backend
        {
            let mut batch_pending = true;
            for _ in 0..MAX_EVENTS_PER_DRAIN {
                match events.try_recv() {
                    Ok(ev) => {
                        batch_events.push(ev);
                        drained.events_handled += 1;
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => {
                        batch_pending = false;
                        break;
                    }
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        batch_pending = false;
                        let already_finished = batch_events
                            .iter()
                            .any(|e| matches!(e, BatchEvent::Finished(_)));
                        if !already_finished {
                            batch_events.push(BatchEvent::Finished(BatchOutcome::Failed {
                                error: "Batch analysis worker stopped unexpectedly".to_owned(),
                                completed: batch.progress.completed,
                                total: batch.progress.total,
                            }));
                        }
                        break;
                    }
                }
            }
            more_pending |= batch_pending;
        }

        if !batch_events.is_empty() {
            self.process_batch_events(batch_events, window);
        }
        if more_pending && let Some(waker) = &self.engine_waker {
            // Continue in the next event loop iteration, after pending user input.
            waker.wake(WakePriority::Urgent);
        }
        drained
    }

    fn poll_engine_probes(&mut self, window: &MainWindow) {
        let events = self.engine_probes.drain_events();
        if events.is_empty() {
            return;
        }
        for event in events {
            let state = match event.result {
                Ok(identity) => EngineProbeState::Ready(identity),
                Err(err) => EngineProbeState::Failed(err),
            };
            self.probe_cache.insert(event.key, state);
        }
        if let Some(pref) = self.preferences.as_ref().and_then(slint::Weak::upgrade) {
            self.sync_engine_preferences(&pref, false);
        }
        if self.state.game_analysis_open() {
            self.sync_game_analysis_dialog(window, false);
        }
    }

    fn known_kind_for_profile(&self, profile: &EngineProfile) -> Option<EngineKind> {
        let discovered = self.discovered_identity_for_profile(profile);
        inferred_engine_kind(profile, discovered.as_ref())
    }

    fn sync_game_analysis_dialog(&mut self, window: &MainWindow, trigger_probe: bool) {
        let open = self.state.game_analysis_open();
        window.set_game_analysis_open(open);
        if !open {
            return;
        }

        self.game_analysis_form
            .ensure_engine_selected(self.config.config());
        let selected_profile = self
            .config
            .config()
            .engine_by_id(&self.game_analysis_form.engine_id)
            .cloned();

        if trigger_probe
            && let Some(profile) = &selected_profile
            && !profile.path.as_os_str().is_empty()
            && self.discovered_identity_for_profile(profile).is_none()
        {
            let key = EngineProbeKey::from_profile(profile);
            if !self.probe_cache.contains_key(&key) {
                self.probe_cache
                    .insert(key.clone(), EngineProbeState::Probing);
                self.engine_probes.start_probe(key);
                self.sync_background_poll_timer();
            }
        }

        let known_kind = selected_profile
            .as_ref()
            .and_then(|p| self.known_kind_for_profile(p));
        self.game_analysis_form.clamp_limit_for_kind(known_kind);

        let engines: Vec<BatchEngineChoice> = self
            .config
            .config()
            .engines
            .iter()
            .map(|profile| {
                let missing_path = profile.path.as_os_str().is_empty();
                let badge = if profile.kind == EngineKindOverride::Auto {
                    match self.known_kind_for_profile(profile) {
                        Some(EngineKind::AlphaBeta) => "Auto · Alpha-Beta".to_owned(),
                        Some(EngineKind::Mcts) => "Auto · MCTS".to_owned(),
                        None => profile.kind.title().to_owned(),
                    }
                } else {
                    profile.kind.title().to_owned()
                };
                BatchEngineChoice {
                    id: SharedString::from(profile.id.as_str()),
                    title: SharedString::from(profile.display_name()),
                    badge: SharedString::from(badge),
                    selected: profile.id == self.game_analysis_form.engine_id,
                    missing_path,
                }
            })
            .collect();
        window.set_game_analysis_engines(ModelRc::new(VecModel::from(engines)));

        let preview = self.game_analysis_form.preview(
            self.state.tree(),
            selected_profile.as_ref(),
            known_kind,
            self.active_batch.is_some(),
        );

        let (limit_label, limit_placeholder, presets): (&str, &str, Vec<SharedString>) =
            match self.game_analysis_form.limit_kind {
                BatchLimitKind::MoveTime => (
                    "Seconds per move",
                    "e.g. 1, 0.5, 500ms",
                    MOVETIME_PRESETS
                        .iter()
                        .map(|(lbl, _)| SharedString::from(*lbl))
                        .collect(),
                ),
                BatchLimitKind::Depth => (
                    "Search depth (plies)",
                    "e.g. 16",
                    DEPTH_PRESETS
                        .iter()
                        .map(|(lbl, _)| SharedString::from(*lbl))
                        .collect(),
                ),
                BatchLimitKind::Nodes => (
                    "Nodes per position",
                    "e.g. 10k, 100k, 1M",
                    NODES_PRESETS
                        .iter()
                        .map(|(lbl, _)| SharedString::from(*lbl))
                        .collect(),
                ),
            };

        window.set_game_analysis_subtitle(SharedString::from(preview.subtitle));
        window.set_game_analysis_limit_kind(self.game_analysis_form.limit_kind.index());
        window.set_game_analysis_hide_depth(preview.hide_depth);
        window.set_game_analysis_limit_label(SharedString::from(limit_label));
        window.set_game_analysis_limit_placeholder(SharedString::from(limit_placeholder));
        let limit_text = self.game_analysis_form.active_limit_text();
        if window.get_game_analysis_limit_text().as_str() != limit_text {
            window.set_game_analysis_limit_text(SharedString::from(limit_text));
        }
        window.set_game_analysis_limit_presets(ModelRc::new(VecModel::from(presets)));
        window.set_game_analysis_limit_preset_index(self.game_analysis_form.active_preset_index());
        window.set_game_analysis_sides_index(sides_to_index(self.game_analysis_form.sides));
        window.set_game_analysis_full_game(self.game_analysis_form.full_game);
        if window.get_game_analysis_start_move().as_str()
            != self.game_analysis_form.start_move_text.as_str()
        {
            window.set_game_analysis_start_move(SharedString::from(
                self.game_analysis_form.start_move_text.as_str(),
            ));
        }
        if window.get_game_analysis_end_move().as_str()
            != self.game_analysis_form.end_move_text.as_str()
        {
            window.set_game_analysis_end_move(SharedString::from(
                self.game_analysis_form.end_move_text.as_str(),
            ));
        }
        window.set_game_analysis_start_placeholder(SharedString::from(
            preview.first_move.to_string(),
        ));
        window.set_game_analysis_end_placeholder(SharedString::from(preview.last_move.to_string()));
        window.set_game_analysis_direction_index(direction_to_index(
            self.game_analysis_form.direction,
        ));
        window.set_game_analysis_auto_dir_label(SharedString::from(preview.auto_direction_label));
        window.set_game_analysis_follow_board(self.game_analysis_form.follow_board);
        window.set_game_analysis_emit_eval(self.game_analysis_form.emit_eval);
        window.set_game_analysis_emit_nags(self.game_analysis_form.emit_nags);
        window.set_game_analysis_emit_notes(self.game_analysis_form.emit_notes);
        window.set_game_analysis_emit_variations(self.game_analysis_form.emit_variations);
        window.set_game_analysis_summary(SharedString::from(preview.summary_text));
        window.set_game_analysis_error(SharedString::from(preview.error_text));
        window.set_game_analysis_can_start(preview.can_start);
    }

    fn sync_batch_progress(&self, window: &MainWindow) {
        let Some(batch) = &self.active_batch else {
            window.set_batch_running(false);
            window.set_batch_cancelling(false);
            window.set_batch_title(SharedString::new());
            window.set_batch_progress(0.0);
            window.set_batch_detail(SharedString::new());
            window.set_batch_tally(SharedString::new());
            return;
        };
        window.set_batch_running(true);
        window.set_batch_cancelling(batch.cancelling);
        let title = if batch.cancelling {
            format!("Cancelling · {}", batch.engine_name)
        } else {
            format!("Analysing game · {}", batch.engine_name)
        };
        #[allow(clippy::cast_possible_truncation)]
        let progress = if batch.tracker.is_none() {
            0.0_f32
        } else {
            batch.progress.fraction() as f32
        };
        let detail = if batch.tracker.is_none() {
            "Starting engine…".to_owned()
        } else {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let pct = (batch.progress.fraction() * 100.0).round() as u32;
            format!(
                "{} / {} positions ({pct}%)",
                batch.progress.completed, batch.progress.total
            )
        };
        window.set_batch_title(SharedString::from(title));
        window.set_batch_progress(progress);
        window.set_batch_detail(SharedString::from(detail));
        window.set_batch_tally(SharedString::from(format_error_tally(&batch.summary)));
        window.set_batch_follow_board(batch.follow_board);
    }

    fn start_game_analysis(&mut self, window: &MainWindow) {
        if self.active_batch.is_some() {
            self.sync_game_analysis_dialog(window, false);
            return;
        }
        self.game_analysis_form
            .ensure_engine_selected(self.config.config());
        let Some(profile) = self
            .config
            .config()
            .engine_by_id(&self.game_analysis_form.engine_id)
            .cloned()
        else {
            self.sync_game_analysis_dialog(window, false);
            return;
        };
        let known_kind = self.known_kind_for_profile(&profile);
        let preview =
            self.game_analysis_form
                .preview(self.state.tree(), Some(&profile), known_kind, false);
        if !preview.can_start {
            self.sync_game_analysis_dialog(window, false);
            return;
        }
        let (batch_options, annotate_options) =
            match self.game_analysis_form.build_options(known_kind) {
                Ok(pair) => pair,
                Err(_) => {
                    self.sync_game_analysis_dialog(window, false);
                    return;
                }
            };

        // Close dialog and pause any active interactive analysis / move filters.
        self.state.apply(Action::CloseGameAnalysis);
        self.state.apply(Action::ClearSearchFocus);
        self.state.apply(Action::ClearThreat);
        self.analysis.clear_restricted();
        self.analysis.clear_threat();
        self.sync_game_analysis_dialog(window, false);
        if self.state.analysis_enabled() {
            self.state.apply(Action::SetAnalysis(false));
        }

        let use_warm_session = self
            .engine
            .as_ref()
            .is_some_and(|s| s.profile_id() == profile.id && s.failure().is_none())
            || (self.engine.is_none()
                && self
                    .config
                    .config()
                    .active_engine_profile()
                    .is_some_and(|p| p.id == profile.id));

        if use_warm_session {
            if self.engine.is_none() {
                match self.spawn_engine_session(&profile) {
                    Ok(session) => {
                        self.analysis.clear();
                        self.engine = Some(session);
                    }
                    Err(err) => {
                        let msg = format!("Failed to start engine for game analysis: {err:#}");
                        eprintln!("luft: {msg}");
                        self.set_banner_with_action(
                            window,
                            &msg,
                            true,
                            BannerAction::OpenEnginesPreferences,
                        );
                        self.sync_menu(window);
                        return;
                    }
                }
            }
            let coordinator =
                match BatchCoordinator::for_main_line(self.state.tree(), batch_options) {
                    Ok(coord) => coord,
                    Err(err) => {
                        Self::set_status_banner(window, &err.to_string(), true);
                        self.sync_menu(window);
                        return;
                    }
                };
            let Some(session) = &mut self.engine else {
                return;
            };
            let engine_name = session.display_name().to_owned();
            let mut report = session.start_batch(coordinator, &mut self.analysis);
            let initial_events = std::mem::take(&mut report.batch_events);
            self.last_analysis_engine_name = Some(engine_name.clone());
            self.state.begin_batch_run();
            self.active_batch = Some(ActiveBatch {
                engine_name,
                backend: BatchBackend::WarmSession,
                annotate_options,
                tracker: None,
                progress: BatchProgress::default(),
                summary: AutoAnnotateSummary::default(),
                follow_board: self.game_analysis_form.follow_board,
                cancelling: false,
            });
            self.handle_engine_report(&report, window);
            self.process_batch_events(initial_events, window);
            self.paint_engine_output(window);
        } else {
            // Pause the active interactive session so two engines never compete for CPU/GPU.
            if let Some(session) = &mut self.engine {
                let report = session.set_desired(None, &mut self.analysis);
                self.handle_engine_report(&report, window);
            }
            let mut spec = EngineSpec::new(profile.path.clone(), profile.args.clone());
            spec.options = profile
                .uci_options
                .iter()
                .map(|(name, value)| (name.clone(), value.to_uci_value()))
                .collect();
            spec.kind_override = profile.kind.forced_kind();
            spec.io_logging = self.state.engine_io_logging();
            let search_config = SearchConfig {
                analysis_defaults: profile.nibbler_defaults,
                profile_option_names: profile.uci_options.keys().cloned().collect(),
                ..SearchConfig::default()
            };
            let (runner, events) = match BatchRunner::spawn(
                spec,
                search_config,
                self.state.tree(),
                batch_options,
                self.engine_waker.clone(),
            ) {
                Ok(pair) => pair,
                Err(err) => {
                    let msg = format!("Failed to start game analysis: {err}");
                    eprintln!("luft: {msg}");
                    Self::set_status_banner(window, &msg, true);
                    self.sync_menu(window);
                    return;
                }
            };
            self.analysis.clear();
            let engine_name = profile.display_name().to_owned();
            self.last_analysis_engine_name = Some(engine_name.clone());
            self.state.begin_batch_run();
            self.active_batch = Some(ActiveBatch {
                engine_name,
                backend: BatchBackend::Dedicated { runner, events },
                annotate_options,
                tracker: None,
                progress: BatchProgress::default(),
                summary: AutoAnnotateSummary::default(),
                follow_board: self.game_analysis_form.follow_board,
                cancelling: false,
            });
        }

        // Batch output always follows the normal repaint pace.
        self.engine_throttle.forget_first_result();
        Self::clear_status_banner(window);
        self.sync_batch_progress(window);
        self.sync_menu(window);
        self.sync_analysis_view(window);
        self.sync_engine_arrows(window);
        self.sync_eval_bar(window);
        self.sync_eval_graph(window);
    }

    fn cancel_game_analysis(&mut self, window: &MainWindow) {
        let Some(batch) = &mut self.active_batch else {
            return;
        };
        if batch.cancelling {
            return;
        }
        batch.cancelling = true;
        match &batch.backend {
            BatchBackend::WarmSession => {
                if let Some(session) = &mut self.engine {
                    let mut report = session.cancel_batch(&mut self.analysis);
                    let events = std::mem::take(&mut report.batch_events);
                    self.handle_engine_report(&report, window);
                    self.process_batch_events(events, window);
                    self.paint_engine_output(window);
                }
            }
            BatchBackend::Dedicated { runner, .. } => {
                runner.cancel();
            }
        }
        self.sync_batch_progress(window);
        self.sync_analysis_view(window);
    }

    fn abort_active_batch_for_game_change(&mut self, window: &MainWindow) {
        let Some(batch) = self.active_batch.take() else {
            return;
        };
        // Its `NodeId`s belong to the old game.
        self.engine_refresh.follow_node = None;
        self.state.end_batch_run();
        match batch.backend {
            BatchBackend::WarmSession => {
                if let Some(session) = &mut self.engine {
                    let report = session.cancel_batch(&mut self.analysis);
                    self.handle_engine_report(&report, window);
                }
            }
            BatchBackend::Dedicated { runner, .. } => {
                runner.cancel();
                shutdown_batch_runner_in_background(runner);
            }
        }
        self.sync_batch_progress(window);
    }

    fn process_batch_events(&mut self, events: Vec<BatchEvent>, window: &MainWindow) {
        let mut refresh = std::mem::take(&mut self.engine_refresh);
        let mut finished_banner: Option<(String, bool)> = None;

        for event in events {
            match event {
                BatchEvent::IoLog(entry) => {
                    let source = self
                        .active_batch
                        .as_ref()
                        .map_or("Batch", |b| b.engine_name.as_str())
                        .to_owned();
                    self.engine_io_log.push(&source, entry);
                    refresh.engine_log = true;
                    refresh.engine_log_rows = true;
                }
                BatchEvent::Search(action) => {
                    if self.analysis.apply(&action).is_some() {
                        refresh.analysis = true;
                    }
                }
                BatchEvent::Started { plan, progress } => {
                    self.analysis.set_kind(plan.kind);
                    if let Some(batch) = &mut self.active_batch {
                        batch.tracker = Some(BatchAnnotationTracker::new(
                            plan,
                            batch.annotate_options.clone(),
                        ));
                        batch.progress = progress;
                        refresh.batch_progress = true;
                        refresh.follow_node = progress.current_node.or(refresh.follow_node);
                    }
                }
                BatchEvent::Progress(progress) => {
                    if let Some(batch) = &mut self.active_batch {
                        batch.progress = progress;
                        refresh.batch_progress = true;
                        refresh.follow_node = progress.current_node.or(refresh.follow_node);
                    }
                }
                BatchEvent::PositionCompleted(result) => {
                    if let Some(batch) = &mut self.active_batch
                        && let Some(tracker) = &mut batch.tracker
                    {
                        let prev_current = self.state.current_node_id();
                        let update = self.state.apply_batch_position(tracker, &result);
                        batch.summary = update.summary;
                        if self.state.current_node_id() != prev_current {
                            // The displayed node was removed.
                            refresh.snap_board = true;
                            refresh.board = true;
                            refresh.urgent = true;
                        }
                        if update.tree_changed {
                            refresh.move_list = true;
                            refresh.window_title = true;
                            refresh.menu = true;
                        }
                    }
                    refresh.batch_progress = true;
                    refresh.analysis = true;
                }
                BatchEvent::Finished(outcome) => {
                    // Last chance to follow: the batch (and its follow setting) ends here.
                    self.follow_batch(&mut refresh);
                    refresh.urgent = true;
                    if let Some(batch) = self.active_batch.take() {
                        self.state.end_batch_run();
                        if let BatchBackend::Dedicated { runner, .. } = batch.backend {
                            shutdown_batch_runner_in_background(runner);
                        }
                        finished_banner =
                            Some(format_batch_outcome_message(&outcome, &batch.summary));
                    }
                    refresh.batch_progress = true;
                    refresh.analysis = true;
                    refresh.board = true;
                    refresh.move_list = true;
                    refresh.menu = true;
                }
            }
        }

        if let Some((msg, is_error)) = finished_banner {
            if is_error {
                self.set_banner_with_action(window, &msg, true, BannerAction::OpenEngineIoLog);
            } else {
                self.set_banner(window, &msg, false);
            }
        }
        refresh.game_analysis_dialog = true;
        self.engine_refresh = refresh;
    }

    /// Moves the displayed position to the node the running batch is at, unless the user has
    /// stopped following it.
    fn follow_batch(&mut self, refresh: &mut EngineRefresh) {
        let Some(node) = refresh.follow_node.take() else {
            return;
        };
        if self.active_batch.as_ref().is_some_and(|b| b.follow_board)
            && self.state.follow_batch_node(node)
        {
            refresh.snap_board |= self.preview.is_some();
            self.line_hover = None;
            self.preview = None;
            refresh.board = true;
            refresh.move_list = true;
            refresh.analysis = true;
            refresh.menu = true;
        }
    }

    /// Repaints every UI part that drained engine output has made stale.
    fn paint_engine_output(&mut self, window: &MainWindow) {
        let mut refresh = std::mem::take(&mut self.engine_refresh);
        self.follow_batch(&mut refresh);
        if refresh.engine_preferences
            && let Some(pref) = self.preferences.as_ref().and_then(slint::Weak::upgrade)
        {
            self.sync_engine_preferences(&pref, false);
        }
        if refresh.batch_progress {
            self.sync_batch_progress(window);
        }
        if refresh.board {
            let policy = if refresh.snap_board {
                AnimationPolicy::Snap
            } else {
                AnimationPolicy::AnimateSinglePly
            };
            self.reconcile_board_animation(window, policy, Instant::now());
            if refresh.analysis {
                self.sync_board_only(window);
            } else {
                self.sync_board(window);
            }
        }
        if refresh.move_list {
            if refresh.analysis {
                self.sync_move_list_only(window);
            } else {
                self.sync_move_list(window);
            }
        }
        if refresh.window_title {
            self.sync_window_title(window);
        }
        if refresh.menu {
            self.sync_menu(window);
        }
        if refresh.analysis || refresh.status {
            self.sync_analysis_view(window);
        }
        if refresh.analysis {
            self.sync_engine_arrows(window);
            self.sync_eval_bar(window);
            self.sync_eval_graph(window);
        }
        if refresh.engine_log {
            self.sync_engine_log_window(refresh.engine_log_rows);
        }
        if refresh.game_analysis_dialog && self.state.game_analysis_open() {
            self.sync_game_analysis_dialog(window, false);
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

    fn build_arrow_preview_squares(&self) -> Vec<PreviewSquare> {
        let mut out = Vec::with_capacity(16);
        for row in 0..4_u8 {
            for col in 0..4_u8 {
                let is_light = (col + row).is_multiple_of(2);
                let piece_code: Option<&'static str> = match (col, row) {
                    (0, 2) => Some("wP"), // e2
                    (0, 3) => Some("wK"), // e1
                    (1, 3) => Some("wB"), // f1
                    (2, 3) => Some("wN"), // g1
                    (3, 3) => Some("wR"), // h1
                    _ => None,
                };
                let piece_img = piece_code.and_then(|code| self.pieces.get(code).cloned());
                out.push(PreviewSquare {
                    col: i32::from(col),
                    row: i32::from(row),
                    is_light,
                    is_last_move: false,
                    is_selected: false,
                    is_check: false,
                    is_legal_target: false,
                    has_piece: piece_img.is_some(),
                    piece: piece_img.unwrap_or_default(),
                    rank_label: SharedString::new(),
                    file_label: SharedString::new(),
                });
            }
        }
        out
    }

    fn sync_arrow_preview(&self, pref: &PreferencesWindow) {
        let cfg = self.config.config();
        let layer = preview_arrow_layer(
            cfg.analysis.arrow_style,
            cfg.analysis.knight_arrows,
            cfg.analysis.arrow_label,
            cfg.general.score_pov.display_color(luft_core::Color::White),
        );
        let paths: Vec<BoardArrow> = layer
            .paths
            .into_iter()
            .map(Self::styled_arrow_to_slint)
            .collect();
        let labels: Vec<ArrowHeadLabel> = layer
            .labels
            .into_iter()
            .map(Self::head_label_to_slint)
            .collect();
        pref.set_arrow_preview_squares(ModelRc::new(VecModel::from(
            self.build_arrow_preview_squares(),
        )));
        pref.set_arrow_preview_paths(ModelRc::new(VecModel::from(paths)));
        pref.set_arrow_preview_labels(ModelRc::new(VecModel::from(labels)));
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
        let anim = self.config.config().board.move_animation;
        let anim_idx = MoveAnimation::ALL
            .iter()
            .position(|&a| a == anim)
            .and_then(|i| i32::try_from(i).ok())
            .unwrap_or(2);
        pref.set_move_animation_index(anim_idx);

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

        if self.asset_catalog.is_none() {
            if load_catalog {
                self.start_asset_catalog_load();
            }
            return;
        }
        let selection = (active_pieces_id.clone(), active_theme_id.clone());
        if self.board_catalog_synced_selection.as_ref() == Some(&selection) {
            return;
        }
        let Some(catalog) = self.asset_catalog.as_ref() else {
            return;
        };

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
        self.board_catalog_synced_selection = Some(selection);
    }

    fn selected_engine_profile(&self) -> Option<EngineProfile> {
        let cfg = self.config.config();
        self.selected_engine_pref_id
            .as_deref()
            .and_then(|id| cfg.engine_by_id(id))
            .or_else(|| cfg.active_engine_profile())
            .cloned()
    }

    fn discovered_identity_for_profile(&self, profile: &EngineProfile) -> Option<EngineIdentity> {
        if let Some(session) = &self.engine
            && session.profile_id() == profile.id
            && let Some(identity) = session.identity()
        {
            return Some(effective_identity_for_profile(identity, profile));
        }
        let key = EngineProbeKey::from_profile(profile);
        match self.probe_cache.get(&key) {
            Some(EngineProbeState::Ready(identity)) => {
                Some(effective_identity_for_profile(identity, profile))
            }
            _ => None,
        }
    }

    fn spin_bounds_for(
        &self,
        profile: &EngineProfile,
        name: &str,
        fallback_min: i64,
        fallback_max: i64,
    ) -> (Option<i64>, i64, i64) {
        if let Some(identity) = self.discovered_identity_for_profile(profile)
            && let Some(opt) = identity.option(name)
            && let UciOptionKind::Spin { default, min, max } = opt.kind
        {
            let lo = min.unwrap_or(fallback_min);
            let hi = max.unwrap_or(fallback_max).max(lo);
            return (default, lo, hi);
        }
        (None, fallback_min, fallback_max)
    }

    fn sync_uci_options_list(
        &mut self,
        pref: &PreferencesWindow,
        profile: &EngineProfile,
        bump_sync_gen: bool,
    ) {
        if bump_sync_gen {
            self.uci_option_sync_gen = self.uci_option_sync_gen.wrapping_add(1);
            pref.set_engine_uci_sync_gen(self.uci_option_sync_gen);
        }
        pref.set_engine_uci_filter_text(SharedString::from(self.uci_option_filter.as_str()));
        pref.set_engine_uci_modified_only(self.uci_option_modified_only);

        if profile.path.as_os_str().is_empty() {
            pref.set_engine_uci_probe_status(0);
            pref.set_engine_uci_probe_error(SharedString::new());
            pref.set_engine_uci_identity_label(SharedString::new());
            pref.set_engine_uci_total_count(0);
            pref.set_engine_uci_modified_count(0);
            update_model_in_place(&self.uci_option_rows_model, []);
            pref.set_engine_uci_options(ModelRc::from(Rc::clone(&self.uci_option_rows_model)));
            return;
        }

        let button_enabled = self
            .engine
            .as_ref()
            .is_some_and(|s| s.profile_id() == profile.id && s.is_ready());

        if let Some(identity) = self.discovered_identity_for_profile(profile) {
            let projection = project_uci_option_rows(
                &identity,
                profile,
                &self.uci_option_filter,
                self.uci_option_modified_only,
                button_enabled,
            );
            let kind_str = match identity.kind {
                EngineKind::AlphaBeta => "Alpha-Beta",
                EngineKind::Mcts => "MCTS",
            };
            let id_name = identity
                .name
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| profile.display_name());
            pref.set_engine_uci_probe_status(2);
            pref.set_engine_uci_probe_error(SharedString::new());
            pref.set_engine_uci_identity_label(SharedString::from(format!(
                "{id_name} · {kind_str} · {} options",
                projection.total_visible
            )));
            pref.set_engine_uci_total_count(
                i32::try_from(projection.total_visible).unwrap_or(i32::MAX),
            );
            pref.set_engine_uci_modified_count(
                i32::try_from(projection.modified_count).unwrap_or(i32::MAX),
            );

            let rows: Vec<UciOptionRow> = projection
                .rows
                .into_iter()
                .map(|row| {
                    let combo_vars = if row.combo_vars.is_empty() {
                        ModelRc::default()
                    } else {
                        let items: Vec<SharedString> =
                            row.combo_vars.into_iter().map(SharedString::from).collect();
                        ModelRc::new(VecModel::from(items))
                    };
                    UciOptionRow {
                        name: SharedString::from(row.name),
                        kind: row.kind as i32,
                        meta: SharedString::from(row.meta),
                        modified: row.modified,
                        bool_value: row.bool_value,
                        text_value: SharedString::from(row.text_value),
                        placeholder: SharedString::from(row.placeholder),
                        combo_vars,
                        combo_index: i32::try_from(row.combo_index).unwrap_or(0),
                        button_enabled: row.button_enabled,
                    }
                })
                .collect();
            update_model_in_place(&self.uci_option_rows_model, rows);
            pref.set_engine_uci_options(ModelRc::from(Rc::clone(&self.uci_option_rows_model)));
            return;
        }

        let key = EngineProbeKey::from_profile(profile);
        match self.probe_cache.get(&key) {
            Some(EngineProbeState::Probing) => {
                pref.set_engine_uci_probe_status(1);
                pref.set_engine_uci_probe_error(SharedString::new());
                pref.set_engine_uci_identity_label(SharedString::new());
            }
            Some(EngineProbeState::Failed(err)) => {
                pref.set_engine_uci_probe_status(3);
                pref.set_engine_uci_probe_error(SharedString::from(format!(
                    "Could not query UCI options: {err}"
                )));
                pref.set_engine_uci_identity_label(SharedString::new());
            }
            _ => {
                pref.set_engine_uci_probe_status(0);
                pref.set_engine_uci_probe_error(SharedString::new());
                pref.set_engine_uci_identity_label(SharedString::new());
            }
        }
        pref.set_engine_uci_total_count(0);
        pref.set_engine_uci_modified_count(0);
        update_model_in_place(&self.uci_option_rows_model, []);
        pref.set_engine_uci_options(ModelRc::from(Rc::clone(&self.uci_option_rows_model)));
    }

    fn sync_engine_preferences(&mut self, pref: &PreferencesWindow, trigger_probe: bool) {
        let active_id = self
            .config
            .config()
            .active_engine_profile()
            .map(|p| p.id.clone());

        let selected_id = self
            .selected_engine_pref_id
            .as_deref()
            .filter(|id| self.config.config().engine_by_id(id).is_some())
            .map(str::to_owned)
            .or_else(|| active_id.clone());
        self.selected_engine_pref_id = selected_id.clone();

        // Cache live session identity if ready, so probing is skipped for the running engine.
        if let Some(session) = &self.engine
            && let Some(identity) = session.identity()
            && let Some(running_profile) = self.config.config().engine_by_id(session.profile_id())
        {
            let key = EngineProbeKey::from_profile(running_profile);
            self.probe_cache
                .insert(key, EngineProbeState::Ready(identity.clone()));
        }

        let selected_profile = selected_id
            .as_deref()
            .and_then(|id| self.config.config().engine_by_id(id))
            .cloned();

        if trigger_probe
            && let Some(profile) = &selected_profile
            && !profile.path.as_os_str().is_empty()
        {
            let key = EngineProbeKey::from_profile(profile);
            if !self.probe_cache.contains_key(&key) {
                self.probe_cache
                    .insert(key.clone(), EngineProbeState::Probing);
                self.engine_probes.start_probe(key);
                self.sync_background_poll_timer();
            }
        }

        let cfg = self.config.config();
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
                let kind_badge = if profile.kind == EngineKindOverride::Auto {
                    match self.discovered_identity_for_profile(profile) {
                        Some(id) => match id.kind {
                            EngineKind::AlphaBeta => "Auto · Alpha-Beta".to_owned(),
                            EngineKind::Mcts => "Auto · MCTS".to_owned(),
                        },
                        None => profile.kind.title().to_owned(),
                    }
                } else {
                    profile.kind.title().to_owned()
                };
                EngineProfileItem {
                    id: SharedString::from(profile.id.as_str()),
                    name: SharedString::from(profile.display_name()),
                    path_display: SharedString::from(path_display),
                    missing_path,
                    kind_badge: SharedString::from(kind_badge),
                    is_active: active_id.as_deref() == Some(profile.id.as_str()),
                    is_selected: selected_id.as_deref() == Some(profile.id.as_str()),
                }
            })
            .collect();
        pref.set_engine_profiles(ModelRc::new(VecModel::from(items)));

        let Some(profile) = selected_profile else {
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

        let discovered = self.discovered_identity_for_profile(&profile);
        let (show_threads, show_hash, show_multipv, show_syzygy, show_lc0) = match &discovered {
            Some(id) => (
                id.option("Threads").is_some(),
                id.option("Hash").is_some(),
                id.option("MultiPV").is_some() && id.kind != EngineKind::Mcts,
                id.option("SyzygyPath").is_some(),
                id.option("WeightsFile").is_some() || id.option("Backend").is_some(),
            ),
            None => (
                true,
                profile.kind != EngineKindOverride::Mcts,
                profile.kind != EngineKindOverride::Mcts,
                true,
                profile.kind != EngineKindOverride::AlphaBeta,
            ),
        };
        pref.set_engine_show_threads_shortcut(show_threads);
        pref.set_engine_show_hash_shortcut(show_hash);
        pref.set_engine_show_multipv_shortcut(show_multipv);
        pref.set_engine_show_syzygy_shortcut(show_syzygy);
        pref.set_engine_show_lc0_shortcuts(show_lc0);

        let (threads_def, threads_min, threads_max) =
            self.spin_bounds_for(&profile, "Threads", 1, 512);
        let threads_text = uci_option_i64(&profile.uci_options, "Threads")
            .map_or_else(String::new, |n| n.to_string());
        pref.set_engine_threads_text(SharedString::from(threads_text));
        pref.set_engine_threads_placeholder(SharedString::from(
            threads_def.map_or_else(|| "Default".to_owned(), |d| d.to_string()),
        ));
        pref.set_engine_threads_subtitle(SharedString::from(match threads_def {
            Some(d) => {
                format!("CPU worker threads · Default: {d} · Range: {threads_min}–{threads_max}")
            }
            None => "CPU worker threads (blank for engine default)".to_owned(),
        }));

        let (hash_def, hash_min, hash_max) = self.spin_bounds_for(&profile, "Hash", 1, 65536);
        let hash_text = uci_option_i64(&profile.uci_options, "Hash")
            .map_or_else(String::new, |n| n.to_string());
        pref.set_engine_hash_text(SharedString::from(hash_text));
        pref.set_engine_hash_placeholder(SharedString::from(
            hash_def.map_or_else(|| "Default".to_owned(), |d| d.to_string()),
        ));
        pref.set_engine_hash_subtitle(SharedString::from(match hash_def {
            Some(d) => {
                format!("Transposition table · Default: {d} MB · Range: {hash_min}–{hash_max}")
            }
            None => "Transposition table size in MB (alpha-beta)".to_owned(),
        }));

        let (multipv_def, multipv_min, multipv_max) =
            self.spin_bounds_for(&profile, "MultiPV", 1, 256);
        let multipv_nib = discovered
            .as_ref()
            .and_then(|id| nibbler_default_for_option(id, &profile, "MultiPV"));
        let multipv_text = uci_option_i64(&profile.uci_options, "MultiPV")
            .map_or_else(String::new, |n| n.to_string());
        pref.set_engine_multipv_text(SharedString::from(multipv_text));
        let multipv_placeholder = multipv_nib
            .clone()
            .or_else(|| multipv_def.map(|d| d.to_string()))
            .unwrap_or_else(|| "Default".to_owned());
        pref.set_engine_multipv_placeholder(SharedString::from(multipv_placeholder));
        pref.set_engine_multipv_subtitle(SharedString::from(match multipv_def {
            Some(d) => {
                format!("Candidate lines · Default: {d} · Range: {multipv_min}–{multipv_max}")
            }
            None => "Number of candidate lines (default is 3 for alpha-beta)".to_owned(),
        }));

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

        self.sync_uci_options_list(pref, &profile, false);
    }

    fn sync_preferences(
        &mut self,
        pref: &PreferencesWindow,
        load_catalog: bool,
        trigger_probe: bool,
    ) {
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
        let opening_idx = if !cfg.general.show_opening_name {
            2
        } else {
            match cfg.general.opening_name_position {
                OpeningNamePosition::AboveMoves => 0,
                OpeningNamePosition::BelowMoves => 1,
            }
        };
        pref.set_opening_name_index(opening_idx);
        pref.set_scroll_wheel_navigation(cfg.general.scroll_wheel_navigation);
        pref.set_fast_image_paste(cfg.general.fast_image_paste);
        pref.set_config_path(SharedString::from(self.config.path().display().to_string()));

        pref.set_show_arrows(cfg.analysis.show_arrows);
        let style_idx = ArrowStyle::ALL
            .iter()
            .position(|&s| s == cfg.analysis.arrow_style)
            .and_then(|i| i32::try_from(i).ok())
            .unwrap_or(0);
        pref.set_arrow_style_index(style_idx);
        pref.set_arrow_style_description(SharedString::from(
            cfg.analysis.arrow_style.description(),
        ));
        let knight_idx = KnightArrowStyle::ALL
            .iter()
            .position(|&k| k == cfg.analysis.knight_arrows)
            .and_then(|i| i32::try_from(i).ok())
            .unwrap_or(0);
        pref.set_knight_arrows_index(knight_idx);
        let label_idx = ArrowLabel::ALL
            .iter()
            .position(|&l| l == cfg.analysis.arrow_label)
            .and_then(|i| i32::try_from(i).ok())
            .unwrap_or(0);
        pref.set_arrow_label_index(label_idx);
        self.sync_arrow_preview(pref);
        pref.set_show_next_move_arrow(cfg.analysis.show_next_move_arrow);
        pref.set_show_lc0_stats(cfg.analysis.show_lc0_stats);
        pref.set_good_loss_text(SharedString::from(format_loss(
            cfg.analysis.arrow_good_loss,
        )));
        pref.set_bad_loss_text(SharedString::from(format_loss(cfg.analysis.arrow_bad_loss)));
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

        self.sync_shortcuts_preferences(pref);

        self.sync_board_preferences(pref, load_catalog);
        self.sync_engine_preferences(pref, trigger_probe);
    }

    fn sync_shortcuts_preferences(&self, pref: &PreferencesWindow) {
        let shortcuts: Vec<ShortcutItem> = project_shortcuts_overview(
            &self.keymap,
            cfg!(target_os = "macos"),
            self.shortcut_recording_id.as_deref(),
        )
        .into_iter()
        .map(|row| ShortcutItem {
            is_header: row.is_header,
            action_id: SharedString::from(row.action_id),
            label: SharedString::from(row.label),
            shortcut: SharedString::from(row.shortcut),
            editable: row.editable,
            modified: row.modified,
            unbound: row.unbound,
            recording: row.recording,
        })
        .collect();
        pref.set_shortcuts(ModelRc::new(VecModel::from(shortcuts)));
        pref.set_shortcuts_has_overrides(self.keymap.has_overrides());
        pref.set_shortcut_recording_id(
            self.shortcut_recording_id
                .as_deref()
                .map(SharedString::from)
                .unwrap_or_default(),
        );
        match &self.shortcut_notice {
            Some((msg, is_error)) => {
                pref.set_shortcut_notice(SharedString::from(msg.as_str()));
                pref.set_shortcut_notice_is_error(*is_error);
            }
            None => {
                pref.set_shortcut_notice(SharedString::new());
                pref.set_shortcut_notice_is_error(false);
            }
        }
    }

    fn ensure_preferences_window(&mut self) -> Option<PreferencesWindow> {
        if let Some(pref) = self.preferences.as_ref().and_then(slint::Weak::upgrade) {
            return Some(pref);
        }
        let host = self.ui_host.as_ref()?;
        let main_win = host.main_window.upgrade()?;
        let ctrl_rc = host.controller.upgrade()?;
        let secondary_rc = host.secondary_windows.as_ref()?.upgrade()?;
        let pref = match PreferencesWindow::new() {
            Ok(win) => win,
            Err(err) => {
                eprintln!("luft: failed to create Preferences window: {err}");
                return None;
            }
        };
        wire_preferences_callbacks_borrowed(&main_win, &pref, self, ctrl_rc);
        secondary_rc.borrow_mut().preferences = Some(pref.clone_strong());
        Some(pref)
    }

    fn open_preferences_on_tab(&mut self, tab: Option<i32>) {
        let Some(pref) = self.ensure_preferences_window() else {
            return;
        };
        self.shortcut_recording_id = None;
        self.shortcut_notice = None;
        pref.set_save_error(SharedString::new());
        if let Some(tab_index) = tab {
            pref.set_active_tab(tab_index);
        }
        self.sync_preferences(&pref, false, true);
        if let Err(err) = pref.show() {
            eprintln!("luft: failed to open Preferences window: {err}");
        } else {
            pref.invoke_focus_window();
        }
        self.start_asset_catalog_load();
    }

    fn open_preferences(&mut self) {
        self.open_preferences_on_tab(None);
    }

    fn persist_preference(&mut self, update: &PreferenceUpdate, window: &MainWindow) {
        let mut save_err: Option<String> = None;
        let result = match update {
            PreferenceUpdate::ScorePov(pov) => Some(self.config.set_score_pov(*pov)),
            PreferenceUpdate::EvalBar(placement) => Some(self.config.set_eval_bar(*placement)),
            PreferenceUpdate::OpeningName { show, position } => {
                Some(self.config.set_opening_name_display(*show, *position))
            }
            PreferenceUpdate::ScrollWheelNavigation(enabled) => {
                self.wheel_scroll_accum = 0.0;
                window.set_scroll_wheel_navigation(*enabled);
                Some(self.config.set_scroll_wheel_navigation(*enabled))
            }
            PreferenceUpdate::FastImagePaste(enabled) => {
                Some(self.config.set_fast_image_paste(*enabled))
            }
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
                            self.cancel_board_animation(window, true);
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
                // `AssetCatalog` stores downsampled swatch thumbnails; load the full-resolution
                // texture on demand for the active board via `apply_board_theme(..., None)`.
                let theme = self
                    .asset_catalog
                    .as_ref()
                    .and_then(|c| c.board_themes.iter().find(|e| e.theme.id == *id))
                    .map(|e| e.theme.clone())
                    .or_else(|| {
                        let (resolved, _) = resolve_board_theme(&self.asset_roots, id);
                        (resolved.id == *id).then_some(resolved)
                    });
                match theme {
                    Some(theme) => {
                        let (applied_tex, warning) = apply_board_theme(window, &theme, None);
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
            PreferenceUpdate::MoveAnimation(anim) => Some(self.config.set_move_animation(*anim)),
            PreferenceUpdate::ShowArrows(show) => Some(self.config.set_show_arrows(*show)),
            PreferenceUpdate::ArrowStyle(style) => Some(self.config.set_arrow_style(*style)),
            PreferenceUpdate::KnightArrows(knight) => Some(self.config.set_knight_arrows(*knight)),
            PreferenceUpdate::ArrowLabel(label) => Some(self.config.set_arrow_label(*label)),
            PreferenceUpdate::ShowNextMoveArrow(show) => {
                Some(self.config.set_show_next_move_arrow(*show))
            }
            PreferenceUpdate::ShowLc0Stats(show) => Some(self.config.set_show_lc0_stats(*show)),
            PreferenceUpdate::ArrowGoodLoss(loss) => Some(self.config.set_arrow_good_loss(*loss)),
            PreferenceUpdate::ArrowBadLoss(loss) => Some(self.config.set_arrow_bad_loss(*loss)),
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
                                    self.sync_eval_graph(window);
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
            PreferenceUpdate::ResetEngineUciOptions(profile_id) => {
                if let Some(mut profile) = self.config.config().engine_by_id(profile_id).cloned()
                    && !profile.uci_options.is_empty()
                {
                    profile.uci_options.clear();
                    let res = self.config.upsert_engine_profile(profile);
                    if self
                        .engine
                        .as_ref()
                        .is_some_and(|s| s.profile_id() == profile_id)
                    {
                        self.analysis.clear();
                        if let Some(session) = self.engine.take() {
                            session.shutdown_in_background();
                        }
                        self.sync_engine(window);
                    }
                    Some(res)
                } else {
                    None
                }
            }
            PreferenceUpdate::SetShortcut { action_id, chord } => {
                self.shortcut_recording_id = None;
                let is_macos = cfg!(target_os = "macos");
                match self.keymap.set_action_chord(action_id, *chord) {
                    Ok(outcome) => {
                        let notice = match (chord, outcome.displaced_action_label) {
                            (Some(c), Some(displaced)) => format!(
                                "Bound \"{}\" to {} (unbound \"{}\").",
                                outcome.action_label,
                                c.display_label(is_macos),
                                displaced
                            ),
                            (Some(c), None) => format!(
                                "Bound \"{}\" to {}.",
                                outcome.action_label,
                                c.display_label(is_macos)
                            ),
                            (None, _) => format!("Unbound \"{}\".", outcome.action_label),
                        };
                        self.shortcut_notice = Some((notice, false));
                        let res = self
                            .config
                            .set_shortcut_overrides(self.keymap.to_overrides());
                        self.sync_menu_shortcuts(window);
                        self.sync_shortcut_help(window);
                        Some(res)
                    }
                    Err(err) => {
                        self.shortcut_notice = Some((err, true));
                        None
                    }
                }
            }
            PreferenceUpdate::ResetShortcut(action_id) => {
                self.shortcut_recording_id = None;
                match self.keymap.reset_action(action_id) {
                    Ok(outcome) => {
                        let notice = match outcome.displaced_action_label {
                            Some(displaced) => format!(
                                "Reset \"{}\" to default (unbound \"{}\").",
                                outcome.action_label, displaced
                            ),
                            None => format!("Reset \"{}\" to default.", outcome.action_label),
                        };
                        self.shortcut_notice = Some((notice, false));
                        let res = self
                            .config
                            .set_shortcut_overrides(self.keymap.to_overrides());
                        self.sync_menu_shortcuts(window);
                        self.sync_shortcut_help(window);
                        Some(res)
                    }
                    Err(err) => {
                        self.shortcut_notice = Some((err, true));
                        None
                    }
                }
            }
            PreferenceUpdate::ResetAllShortcuts => {
                self.shortcut_recording_id = None;
                self.keymap.reset_all();
                self.shortcut_notice = Some(("Reset all shortcuts to defaults.".to_owned(), false));
                let res = self
                    .config
                    .set_shortcut_overrides(self.keymap.to_overrides());
                self.sync_menu_shortcuts(window);
                self.sync_shortcut_help(window);
                Some(res)
            }
        };
        let trigger_probe = matches!(update, PreferenceUpdate::UpdateEngineProfile(_));
        if let Some(Err(err)) = result {
            let msg = format!("Failed to save config: {err:#}");
            eprintln!("luft: {msg}");
            Self::set_status_banner(window, &msg, true);
            save_err = Some(msg);
        }
        if let Some(pref) = self.preferences.as_ref().and_then(slint::Weak::upgrade) {
            self.sync_preferences(&pref, false, trigger_probe);
            pref.set_save_error(save_err.map(SharedString::from).unwrap_or_default());
        }
        if self.state.game_analysis_open() {
            self.sync_game_analysis_dialog(window, false);
        }
        if matches!(
            update,
            PreferenceUpdate::BoardPieces(_)
                | PreferenceUpdate::BoardTheme(_)
                | PreferenceUpdate::BoardCoordinates(_)
        ) {
            self.sync_board_editor_if_visible();
        }
    }

    fn switch_engine(&mut self, id: &str, window: &MainWindow) {
        if self.active_batch.is_some() {
            Self::set_status_banner(
                window,
                "Whole-game analysis is running — cancel it first to switch engines.",
                false,
            );
            self.sync_engine_menu(window);
            return;
        }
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
            self.sync_preferences(&pref, false, false);
        }
    }

    fn set_status_banner(window: &MainWindow, message: &str, is_error: bool) {
        window.set_status_banner_text(SharedString::from(message));
        window.set_status_banner_is_error(is_error);
        window.set_status_banner_action_label(SharedString::new());
    }

    fn set_banner(&mut self, window: &MainWindow, message: &str, is_error: bool) {
        self.banner_action = None;
        Self::set_status_banner(window, message, is_error);
    }

    fn set_banner_with_action(
        &mut self,
        window: &MainWindow,
        message: &str,
        is_error: bool,
        action: BannerAction,
    ) {
        self.banner_action = Some(action);
        window.set_status_banner_text(SharedString::from(message));
        window.set_status_banner_is_error(is_error);
        window.set_status_banner_action_label(SharedString::from(action.label()));
    }

    fn clear_status_banner(window: &MainWindow) {
        window.set_status_banner_text(SharedString::new());
        window.set_status_banner_is_error(false);
        window.set_status_banner_action_label(SharedString::new());
    }

    fn clear_banner(&mut self, window: &MainWindow) {
        self.banner_action = None;
        Self::clear_status_banner(window);
    }

    fn handle_banner_action(&mut self, window: &MainWindow) {
        let Some(action) = self.banner_action else {
            return;
        };
        match action {
            BannerAction::OpenEnginesPreferences => {
                self.open_preferences_on_tab(Some(2));
            }
            BannerAction::OpenEngineIoLog => {
                self.dispatch(window, Action::OpenEngineIoLog);
            }
            BannerAction::CancelImageRecognition => {
                self.dispatch(window, Action::CancelImageRecognition);
            }
        }
    }

    fn sync_engine_io_logging(&mut self, window: &MainWindow) {
        let enabled = self.state.engine_io_logging();
        if let Some(session) = &self.engine {
            session.set_io_logging(enabled);
        }
        if let Some(batch) = &self.active_batch
            && let BatchBackend::Dedicated { runner, .. } = &batch.backend
        {
            runner.set_io_logging(enabled);
        }
        self.sync_menu(window);
        self.sync_engine_log_window(false);
    }

    fn ensure_engine_log_window(&mut self) -> Option<EngineLogWindow> {
        if let Some(log_win) = self
            .engine_log_window
            .as_ref()
            .and_then(slint::Weak::upgrade)
        {
            return Some(log_win);
        }
        let host = self.ui_host.as_ref()?;
        let main_win = host.main_window.upgrade()?;
        let ctrl_rc = host.controller.upgrade()?;
        let secondary_rc = host.secondary_windows.as_ref()?.upgrade()?;
        let log_win = match EngineLogWindow::new() {
            Ok(win) => win,
            Err(err) => {
                eprintln!("luft: failed to create Engine I/O Log window: {err}");
                return None;
            }
        };
        wire_engine_log_callbacks_borrowed(&main_win, &log_win, self, ctrl_rc);
        secondary_rc.borrow_mut().engine_log = Some(log_win.clone_strong());
        Some(log_win)
    }

    fn open_engine_log_window(&mut self, window: &MainWindow) {
        // First time the user opens an empty log viewer, turn capture on automatically so live
        // UCI traffic appears immediately without an extra click.
        if !self.state.engine_io_logging() && self.engine_io_log.is_empty() {
            let _ = self.state.apply(Action::SetEngineIoLog(true));
            self.sync_engine_io_logging(window);
        }
        self.engine_log_visible = true;
        if let Some(log_win) = self.ensure_engine_log_window() {
            log_win.set_copy_notice(SharedString::new());
            self.populate_engine_log_window(&log_win, true, true);
            if let Err(err) = log_win.show() {
                eprintln!("luft: failed to open Engine I/O Log window: {err}");
            } else {
                log_win.invoke_focus_window();
            }
        }
    }

    fn sync_engine_log_window(&mut self, scroll_on_new_rows: bool) {
        if !self.engine_log_visible {
            return;
        }
        let Some(log_win) = self
            .engine_log_window
            .as_ref()
            .and_then(slint::Weak::upgrade)
        else {
            return;
        };
        self.populate_engine_log_window(&log_win, scroll_on_new_rows, false);
    }

    fn ensure_board_editor_window(&mut self) -> Option<BoardEditorWindow> {
        if let Some(editor_win) = self
            .board_editor_window
            .as_ref()
            .and_then(slint::Weak::upgrade)
        {
            return Some(editor_win);
        }
        let host = self.ui_host.as_ref()?;
        let main_win = host.main_window.upgrade()?;
        let ctrl_rc = host.controller.upgrade()?;
        let secondary_rc = host.secondary_windows.as_ref()?.upgrade()?;
        let editor_win = match BoardEditorWindow::new() {
            Ok(win) => win,
            Err(err) => {
                eprintln!("luft: failed to create Board Editor window: {err}");
                return None;
            }
        };
        wire_board_editor_callbacks_borrowed(&main_win, &editor_win, self, ctrl_rc);
        secondary_rc.borrow_mut().board_editor = Some(editor_win.clone_strong());
        Some(editor_win)
    }

    fn open_board_editor(&mut self) {
        if !self.board_editor_visible {
            self.board_editor_state = BoardEditorState::from_position(
                self.state.current_position(),
                self.state.board_flipped(),
            );
            self.board_editor_vision_image_gen = 0;
            self.board_editor_vision_thumbnail = Image::default();
            self.board_editor_crop_image = Image::default();
        }
        self.board_editor_visible = true;
        if let Some(editor_win) = self.ensure_board_editor_window() {
            self.sync_board_editor(&editor_win);
            if let Err(err) = editor_win.show() {
                eprintln!("luft: failed to open Board Editor window: {err}");
            } else {
                editor_win.invoke_focus_window();
            }
        }
    }

    fn open_recognized_position(
        &mut self,
        source: &VisionImageSource,
        image: &Arc<RgbaImage>,
        result: &RecognitionResult,
    ) {
        if !self.board_editor_visible {
            self.board_editor_state =
                BoardEditorState::from_recognition(source.clone(), Arc::clone(image), result);
            self.board_editor_vision_image_gen = 0;
        } else {
            self.board_editor_state
                .apply_recognition(source.clone(), Arc::clone(image), result);
        }
        self.refresh_board_editor_vision_images();
        self.board_editor_visible = true;
        if let Some(editor_win) = self.ensure_board_editor_window() {
            self.sync_board_editor(&editor_win);
            if let Err(err) = editor_win.show() {
                eprintln!("luft: failed to open Board Editor window: {err}");
            } else {
                editor_win.invoke_focus_window();
            }
        }
    }

    fn open_board_editor_for_crop(
        &mut self,
        source: &VisionImageSource,
        image: &Arc<RgbaImage>,
        error: &str,
    ) {
        if !self.board_editor_visible {
            self.board_editor_state = BoardEditorState::from_board_not_found(
                source.clone(),
                Arc::clone(image),
                error.to_owned(),
            );
            self.board_editor_vision_image_gen = 0;
        } else {
            self.board_editor_state.apply_board_not_found(
                source.clone(),
                Arc::clone(image),
                error.to_owned(),
            );
        }
        self.refresh_board_editor_vision_images();
        self.board_editor_visible = true;
        if let Some(editor_win) = self.ensure_board_editor_window() {
            self.sync_board_editor(&editor_win);
            if let Err(err) = editor_win.show() {
                eprintln!("luft: failed to open Board Editor window: {err}");
            } else {
                editor_win.invoke_focus_window();
            }
        }
    }

    fn refresh_board_editor_vision_images(&mut self) {
        let generation = self.board_editor_state.vision_image_generation();
        if generation == self.board_editor_vision_image_gen {
            return;
        }
        self.board_editor_vision_image_gen = generation;
        if let Some((img, rect)) = self.board_editor_state.vision_source_image() {
            self.board_editor_vision_thumbnail = rgba_image_region_to_slint(img, rect, 160);
            self.board_editor_crop_image = rgba_image_region_to_slint(img, None, 1280);
        } else {
            self.board_editor_vision_thumbnail = Image::default();
            self.board_editor_crop_image = Image::default();
        }
    }

    fn sync_board_editor_if_visible(&self) {
        if !self.board_editor_visible {
            return;
        }
        if let Some(editor_win) = self
            .board_editor_window
            .as_ref()
            .and_then(slint::Weak::upgrade)
        {
            self.sync_board_editor(&editor_win);
        }
    }

    fn sync_board_editor(&self, editor_win: &BoardEditorWindow) {
        self.sync_board_editor_theme(editor_win);
        self.sync_board_editor_board(editor_win);
        self.sync_board_editor_tools(editor_win);
        self.sync_board_editor_drag(editor_win);
        self.sync_board_editor_metadata(editor_win);
        self.sync_board_editor_vision(editor_win);
    }

    fn sync_board_editor_theme(&self, editor_win: &BoardEditorWindow) {
        editor_win.set_light_square_color(slint_color(self.active_theme.light));
        editor_win.set_dark_square_color(slint_color(self.active_theme.dark));
        editor_win.set_board_textured(self.active_theme_texture.is_some());
        editor_win.set_board_texture(self.active_theme_texture.clone().unwrap_or_default());
    }

    fn sync_board_editor_board(&self, editor_win: &BoardEditorWindow) {
        let coords = self.state.board_coordinates();
        let projected = self.board_editor_state.project_squares(coords);
        let squares: Vec<EditorBoardSquare> = projected
            .into_iter()
            .map(|sq| {
                let piece_img = sq
                    .piece
                    .and_then(|p| self.pieces.get(piece_asset_code(p)).cloned())
                    .unwrap_or_default();
                EditorBoardSquare {
                    col: i32::from(sq.col),
                    row: i32::from(sq.row),
                    is_light: sq.is_light,
                    is_drag_target: sq.is_drag_target,
                    is_low_confidence: sq.is_low_confidence,
                    is_repaired: sq.is_repaired,
                    has_piece: sq.piece.is_some(),
                    hide_piece: sq.hide_piece,
                    piece: piece_img,
                    rank_label: sq
                        .rank_label
                        .map(|c| SharedString::from(c.to_string()))
                        .unwrap_or_default(),
                    file_label: sq
                        .file_label
                        .map(|c| SharedString::from(c.to_string()))
                        .unwrap_or_default(),
                }
            })
            .collect();
        update_model_in_place(&self.board_editor_squares_model, squares);

        let show_outside = coords == BoardCoordinates::Outside;
        if editor_win.get_show_outside_coords() != show_outside {
            editor_win.set_show_outside_coords(show_outside);
        }
        if show_outside {
            let (ranks, files) = outside_coordinate_labels(self.board_editor_state.flipped());
            let rank_items: Vec<SharedString> = ranks
                .into_iter()
                .map(|c| SharedString::from(c.to_string()))
                .collect();
            let file_items: Vec<SharedString> = files
                .into_iter()
                .map(|c| SharedString::from(c.to_string()))
                .collect();
            editor_win.set_outside_rank_labels(ModelRc::new(VecModel::from(rank_items)));
            editor_win.set_outside_file_labels(ModelRc::new(VecModel::from(file_items)));
        }
    }

    fn sync_board_editor_tools(&self, editor_win: &BoardEditorWindow) {
        let (top_color, bottom_color) = if self.board_editor_state.flipped() {
            (Color::White, Color::Black)
        } else {
            (Color::Black, Color::White)
        };
        let to_palette = |color: Color| -> Vec<EditorPaletteItem> {
            self.board_editor_state
                .project_palette(color)
                .into_iter()
                .map(|item| EditorPaletteItem {
                    code: SharedString::from(item.code),
                    piece: self.pieces.get(item.code).cloned().unwrap_or_default(),
                    is_selected: item.is_selected,
                })
                .collect()
        };
        update_model_in_place(&self.board_editor_top_palette_model, to_palette(top_color));
        update_model_in_place(
            &self.board_editor_bottom_palette_model,
            to_palette(bottom_color),
        );

        let tool_kind = match self.board_editor_state.tool() {
            EditorTool::Pointer => 0,
            EditorTool::Trash => 1,
            EditorTool::Piece(_) => 2,
        };
        editor_win.set_active_tool_kind(tool_kind);
        editor_win.set_active_tool_label(SharedString::from(
            self.board_editor_state.active_tool_label(),
        ));
    }

    fn sync_board_editor_drag(&self, editor_win: &BoardEditorWindow) {
        let ghost = self.board_editor_state.drag_ghost();
        editor_win.set_drag_active(ghost.active);
        editor_win.set_drag_x(ghost.x);
        editor_win.set_drag_y(ghost.y);
        if let Some(piece) = ghost.piece {
            if let Some(img) = self.pieces.get(piece_asset_code(piece)) {
                editor_win.set_drag_piece(img.clone());
            }
        } else {
            editor_win.set_drag_piece(Image::default());
        }
    }

    fn sync_board_editor_metadata(&self, editor_win: &BoardEditorWindow) {
        let meta = self.board_editor_state.project_metadata();
        editor_win.set_turn_is_white(meta.turn_is_white);
        editor_win.set_is_chess960(meta.is_chess960);
        if editor_win.get_sp_text().as_str() != meta.sp_text {
            editor_win.set_sp_text(SharedString::from(meta.sp_text));
        }
        editor_win.set_sp_error(SharedString::from(meta.sp_error));

        let white_castling: Vec<EditorCastlingOption> = meta
            .white_castling
            .into_iter()
            .map(|opt| EditorCastlingOption {
                is_white: opt.is_white,
                rook_square: SharedString::from(opt.rook_square),
                label: SharedString::from(opt.label),
                available: opt.available,
                enabled: opt.enabled,
            })
            .collect();
        let black_castling: Vec<EditorCastlingOption> = meta
            .black_castling
            .into_iter()
            .map(|opt| EditorCastlingOption {
                is_white: opt.is_white,
                rook_square: SharedString::from(opt.rook_square),
                label: SharedString::from(opt.label),
                available: opt.available,
                enabled: opt.enabled,
            })
            .collect();
        update_model_in_place(&self.board_editor_white_castling_model, white_castling);
        update_model_in_place(&self.board_editor_black_castling_model, black_castling);

        let ep_items: Vec<SharedString> = meta
            .ep_options
            .into_iter()
            .map(SharedString::from)
            .collect();
        update_model_in_place(&self.board_editor_ep_options_model, ep_items);
        editor_win.set_ep_current_index(i32::try_from(meta.ep_current_index).unwrap_or(0));
        editor_win.set_ep_current_label(SharedString::from(meta.ep_current_label));

        if editor_win.get_halfmove_text().as_str() != meta.halfmove_text {
            editor_win.set_halfmove_text(SharedString::from(meta.halfmove_text));
        }
        if editor_win.get_fullmove_text().as_str() != meta.fullmove_text {
            editor_win.set_fullmove_text(SharedString::from(meta.fullmove_text));
        }
        if editor_win.get_fen_text().as_str() != meta.fen_text {
            editor_win.set_fen_text(SharedString::from(meta.fen_text));
        }
        editor_win.set_fen_has_error(meta.fen_has_error);
        editor_win.set_position_valid(meta.validation.is_valid);
        editor_win.set_validation_is_error(meta.validation.is_error);
        editor_win.set_validation_is_notice(meta.validation.is_notice);
        editor_win.set_validation_message(SharedString::from(meta.validation.message));
    }

    fn sync_board_editor_vision(&self, editor_win: &BoardEditorWindow) {
        let review = self.board_editor_state.project_vision_review();
        editor_win.set_vision_review_active(review.active);
        editor_win.set_vision_source_label(SharedString::from(review.source_label));
        editor_win.set_vision_board_not_found(review.board_not_found);
        editor_win.set_vision_orientation_label(SharedString::from(review.orientation_label));
        editor_win.set_vision_orientation_ambiguous(review.orientation_ambiguous);
        editor_win.set_vision_summary_line(SharedString::from(review.summary_line));
        editor_win.set_vision_detail_line(SharedString::from(review.detail_line));
        editor_win.set_vision_low_confidence_count(
            i32::try_from(review.low_confidence_count).unwrap_or(i32::MAX),
        );
        editor_win
            .set_vision_repaired_count(i32::try_from(review.repaired_count).unwrap_or(i32::MAX));
        editor_win.set_vision_can_rotate(review.can_rotate);
        editor_win.set_vision_can_adjust_crop(review.can_adjust_crop);
        editor_win.set_vision_busy(review.busy);
        editor_win.set_vision_busy_message(SharedString::from(review.busy_message));
        editor_win.set_vision_thumbnail(self.board_editor_vision_thumbnail.clone());

        let crop = self.board_editor_state.project_crop_overlay();
        editor_win.set_crop_overlay_open(crop.active);
        editor_win.set_crop_source_label(SharedString::from(crop.source_label));
        editor_win.set_crop_source_image(self.board_editor_crop_image.clone());
        editor_win.set_crop_image_width(crop.image_width.max(1) as f32);
        editor_win.set_crop_image_height(crop.image_height.max(1) as f32);
        editor_win.set_crop_has_selection(crop.has_selection);
        editor_win.set_crop_x(crop.x);
        editor_win.set_crop_y(crop.y);
        editor_win.set_crop_w(crop.width);
        editor_win.set_crop_h(crop.height);
        editor_win.set_crop_can_recognize(crop.can_recognize);
        editor_win.set_crop_status_text(SharedString::from(crop.status_text));
        editor_win.set_crop_status_warning(crop.is_warning);
    }

    fn copy_board_editor_fen(&mut self, editor_win: &BoardEditorWindow) {
        let fen = self.board_editor_state.fen_for_copy();
        match self.clipboard.set_text(&fen) {
            Ok(()) => self
                .board_editor_state
                .set_notice("Copied FEN to clipboard", false),
            Err(err) => {
                eprintln!("luft: {err:#}");
                self.board_editor_state
                    .set_notice("Failed to copy FEN to clipboard", true);
            }
        }
        self.sync_board_editor_metadata(editor_win);
    }

    fn paste_board_editor_clipboard(
        &mut self,
        main_win: &MainWindow,
        editor_win: &BoardEditorWindow,
    ) {
        match self.clipboard.get_text() {
            Ok(Some(text)) => {
                // Priority 1: local image path / `file://` URI.
                if let Some(path) = parse_image_file_paste(&text) {
                    self.start_vision_recognition(
                        VisionRequest::RecognizeFile { path },
                        main_win,
                        true,
                    );
                    self.sync_board_editor_vision(editor_win);
                    return;
                }
                // Priority 2: FEN text.
                if self.board_editor_state.paste_fen(&text).is_ok() {
                    self.refresh_board_editor_vision_images();
                    self.sync_board_editor_board(editor_win);
                    self.sync_board_editor_drag(editor_win);
                    self.sync_board_editor_metadata(editor_win);
                    self.sync_board_editor_vision(editor_win);
                    return;
                }
                // Priority 3: browser "Copy Image" places alt-text/URL alongside an RGBA bitmap.
                if let Ok(Some(image)) = self.clipboard.get_image() {
                    self.start_vision_recognition(
                        VisionRequest::RecognizeImage {
                            source: VisionImageSource::Clipboard,
                            image: Arc::new(image),
                        },
                        main_win,
                        true,
                    );
                    self.sync_board_editor_vision(editor_win);
                    return;
                }
                self.sync_board_editor_metadata(editor_win);
            }
            Ok(None) => match self.clipboard.get_image() {
                Ok(Some(image)) => {
                    self.start_vision_recognition(
                        VisionRequest::RecognizeImage {
                            source: VisionImageSource::Clipboard,
                            image: Arc::new(image),
                        },
                        main_win,
                        true,
                    );
                    self.sync_board_editor_vision(editor_win);
                }
                Ok(None) => {
                    self.board_editor_state.set_notice(
                        "Clipboard is empty or does not contain a FEN or image",
                        true,
                    );
                    self.sync_board_editor_metadata(editor_win);
                }
                Err(err) => {
                    eprintln!("luft: {err:#}");
                    self.board_editor_state
                        .set_notice("Failed to read image from system clipboard", true);
                    self.sync_board_editor_metadata(editor_win);
                }
            },
            Err(text_err) => {
                if let Ok(Some(image)) = self.clipboard.get_image() {
                    self.start_vision_recognition(
                        VisionRequest::RecognizeImage {
                            source: VisionImageSource::Clipboard,
                            image: Arc::new(image),
                        },
                        main_win,
                        true,
                    );
                    self.sync_board_editor_vision(editor_win);
                } else {
                    eprintln!("luft: {text_err:#}");
                    self.board_editor_state
                        .set_notice("Failed to read system clipboard", true);
                    self.sync_board_editor_metadata(editor_win);
                }
            }
        }
    }

    fn submit_board_editor_crop(&mut self, main_win: &MainWindow, editor_win: &BoardEditorWindow) {
        let Some(VisionRequest::RecognizeCrop {
            source,
            image,
            rect,
            ..
        }) = self.board_editor_state.build_crop_request()
        else {
            return;
        };
        self.board_editor_state.close_crop_overlay();
        self.board_editor_state
            .set_vision_busy(Some("Recognizing cropped chessboard...".to_owned()));
        self.sync_board_editor_vision(editor_win);
        self.dispatch(
            main_win,
            Action::RecognizeImageCrop {
                source,
                image,
                rect,
            },
        );
    }

    fn close_board_editor(&mut self, editor_win: &BoardEditorWindow) {
        self.board_editor_visible = false;
        let _ = self.board_editor_state.pointer_cancel();
        let _ = self.board_editor_state.crop_pointer_cancel();
        self.board_editor_state.close_crop_overlay();
        self.board_editor_state.set_vision_busy(None);
        if self.active_vision.as_ref().is_some_and(|v| v.from_editor) {
            self.active_vision = None;
            self.vision.cancel();
            self.sync_background_poll_timer();
        }
        let _ = editor_win.hide();
    }

    fn commit_board_editor(
        &mut self,
        main_win: &MainWindow,
        editor_win: &BoardEditorWindow,
        analyze: bool,
    ) {
        let flipped = self.board_editor_state.flipped();
        match self.board_editor_state.validate_for_load() {
            Ok(position) => {
                self.close_board_editor(editor_win);
                self.dispatch(
                    main_win,
                    Action::LoadSetupPosition {
                        position,
                        analyze,
                        flipped,
                    },
                );
            }
            Err(_) => {
                self.sync_board_editor_metadata(editor_win);
            }
        }
    }

    fn handle_board_editor_key(
        &mut self,
        main_win: &MainWindow,
        editor_win: &BoardEditorWindow,
        text: &str,
        mods: Modifiers,
        ctrl_or_meta: bool,
        text_focused: bool,
    ) -> bool {
        let Some(key) = slint_text_to_key(text, ctrl_or_meta) else {
            return false;
        };

        if self.board_editor_state.is_crop_overlay_open() {
            if key == Key::Escape {
                let _ = self.board_editor_state.crop_pointer_cancel();
                self.board_editor_state.close_crop_overlay();
                self.sync_board_editor_vision(editor_win);
                return true;
            }
            if key == Key::Enter && !ctrl_or_meta && !mods.alt {
                if self.board_editor_state.project_crop_overlay().can_recognize {
                    self.submit_board_editor_crop(main_win, editor_win);
                }
                return true;
            }
            if key == Key::Char('v') && mods.primary && !mods.alt && !mods.shift {
                self.paste_board_editor_clipboard(main_win, editor_win);
                return true;
            }
            return false;
        }

        if key == Key::Escape && !text_focused {
            if self.board_editor_state.is_dragging() {
                let update = self.board_editor_state.pointer_cancel();
                if update.board_changed {
                    self.sync_board_editor_board(editor_win);
                }
                if update.ghost_changed {
                    self.sync_board_editor_drag(editor_win);
                }
            } else {
                self.close_board_editor(editor_win);
            }
            return true;
        }

        if text_focused {
            return false;
        }

        if key == Key::Char('f') && !ctrl_or_meta && !mods.alt {
            self.board_editor_state.flip();
            self.sync_board_editor_board(editor_win);
            self.sync_board_editor_tools(editor_win);
            self.sync_board_editor_drag(editor_win);
            return true;
        }

        if key == Key::Char('c') && mods.primary && !mods.alt && !mods.shift {
            self.copy_board_editor_fen(editor_win);
            return true;
        }

        if key == Key::Char('v') && mods.primary && !mods.alt && !mods.shift {
            self.paste_board_editor_clipboard(main_win, editor_win);
            return true;
        }

        false
    }

    fn populate_engine_log_window(
        &mut self,
        log_win: &EngineLogWindow,
        scroll_on_new_rows: bool,
        force_scroll: bool,
    ) {
        log_win.set_capture_enabled(self.state.engine_io_logging());
        let status = if let Some(session) = &self.engine {
            format!("{} · {}", session.display_name(), session.state_label())
        } else if let Some(batch) = &self.active_batch {
            format!("{} · whole-game analysis", batch.engine_name)
        } else if let Some(profile) = self.config.config().active_engine_profile() {
            format!("{} · idle (not launched)", profile.display_name())
        } else {
            "No engine configured".to_owned()
        };
        log_win.set_engine_status_text(SharedString::from(status));
        log_win.set_filter_index(self.engine_io_log.filter.to_index());
        log_win.set_hide_info(self.engine_io_log.hide_info);
        log_win.set_auto_scroll(self.engine_io_log.auto_scroll);

        let cur_seq = self.engine_io_log.latest_seq();
        let cur_gen = self.engine_io_log.generation();
        let cur_filter = self.engine_io_log.filter;
        let cur_hide_info = self.engine_io_log.hide_info;

        let full_rebuild = !self.engine_log_model_initialized
            || cur_gen != self.engine_log_synced_gen
            || cur_filter != self.engine_log_synced_filter
            || cur_hide_info != self.engine_log_synced_hide_info
            || cur_seq < self.engine_log_synced_seq;

        let mut rows_changed = false;
        if full_rebuild {
            let projected = self.engine_io_log.project_rows(MAX_VISIBLE_LOG_ROWS);
            let rows: Vec<EngineLogRow> = projected
                .into_iter()
                .map(|row| EngineLogRow {
                    timestamp: SharedString::from(row.timestamp),
                    source: SharedString::from(row.source),
                    badge: SharedString::from(row.badge),
                    direction_code: row.direction_code,
                    text: SharedString::from(row.text),
                })
                .collect();
            self.engine_log_rows_model.set_vec(rows);
            log_win.set_selected_index(-1);
            log_win.set_selected_line_text(SharedString::new());
            rows_changed = true;
        } else if cur_seq > self.engine_log_synced_seq {
            let delta = self
                .engine_io_log
                .project_rows_after(self.engine_log_synced_seq, MAX_VISIBLE_LOG_ROWS);
            if !delta.is_empty() {
                let current_len = self.engine_log_rows_model.row_count();
                let new_rows = delta.into_iter().map(|row| EngineLogRow {
                    timestamp: SharedString::from(row.timestamp),
                    source: SharedString::from(row.source),
                    badge: SharedString::from(row.badge),
                    direction_code: row.direction_code,
                    text: SharedString::from(row.text),
                });
                if current_len + new_rows.len() <= MAX_VISIBLE_LOG_ROWS {
                    for row in new_rows {
                        self.engine_log_rows_model.push(row);
                    }
                } else {
                    let drop_count = (current_len + new_rows.len()) - MAX_VISIBLE_LOG_ROWS;
                    let mut combined =
                        Vec::with_capacity(MAX_VISIBLE_LOG_ROWS.min(current_len + new_rows.len()));
                    for idx in drop_count..current_len {
                        if let Some(existing) = self.engine_log_rows_model.row_data(idx) {
                            combined.push(existing);
                        }
                    }
                    combined.extend(new_rows);
                    self.engine_log_rows_model.set_vec(combined);
                    // Keep any selected-line inspector text readable, but clear stale row index.
                    let sel = log_win.get_selected_index();
                    if sel >= 0 {
                        let shifted = sel - drop_count as i32;
                        log_win.set_selected_index(if shifted >= 0 { shifted } else { -1 });
                    }
                }
                rows_changed = true;
            }
        }

        self.engine_log_synced_seq = cur_seq;
        self.engine_log_synced_gen = cur_gen;
        self.engine_log_synced_filter = cur_filter;
        self.engine_log_synced_hide_info = cur_hide_info;
        self.engine_log_model_initialized = true;

        let visible_count = self.engine_log_rows_model.row_count();
        log_win.set_summary_text(SharedString::from(
            self.engine_io_log.summary_text(visible_count),
        ));
        if self.engine_io_log.auto_scroll && (force_scroll || (scroll_on_new_rows && rows_changed))
        {
            log_win.invoke_scroll_to_bottom();
        }
    }

    fn sync_link_import_dialog(&mut self, window: &MainWindow, opened_or_closed: bool) {
        let open = self.state.link_import_open();
        let was_open = window.get_link_import_open();
        if open && !was_open {
            self.link_import_url_text.clear();
            self.link_import_error.clear();
        }
        window.set_link_import_open(open);
        self.sync_link_import_dialog_fields(window);
        if opened_or_closed && was_open && !open {
            window.invoke_focus_main_keys();
        }
    }

    fn sync_link_import_dialog_fields(&self, window: &MainWindow) {
        if window.get_link_import_url().as_str() != self.link_import_url_text.as_str() {
            window.set_link_import_url(SharedString::from(self.link_import_url_text.as_str()));
        }
        let parsed = parse_chess_url(&self.link_import_url_text).ok();
        let hint = parsed
            .as_ref()
            .map(|link| format!("Will import {link}"))
            .unwrap_or_default();
        window.set_link_import_hint(SharedString::from(hint));
        window.set_link_import_error(SharedString::from(self.link_import_error.as_str()));
        window.set_link_import_can_submit(parsed.is_some());
    }

    fn sync_link_import_progress(&self, window: &MainWindow) {
        if let Some(active) = &self.active_link_import {
            window.set_link_import_running(true);
            window.set_link_import_status(SharedString::from(active.status.as_str()));
        } else {
            window.set_link_import_running(false);
            window.set_link_import_status(SharedString::new());
        }
    }

    fn start_link_import(&mut self, link: ChessLink, window: &MainWindow) {
        let initial_status = format!("Fetching {link}...");
        let request_id = self.link_import.submit(link);
        self.active_link_import = Some(ActiveLinkImport {
            request_id,
            status: initial_status,
        });
        Self::clear_status_banner(window);
        self.sync_link_import_progress(window);
        self.sync_background_poll_timer();
    }

    fn cancel_link_import(&mut self, window: &MainWindow) {
        if self.active_link_import.take().is_some() {
            self.sync_link_import_progress(window);
            Self::set_status_banner(window, "Link import cancelled", false);
            self.sync_background_poll_timer();
        }
    }

    fn poll_link_import(&mut self, window: &MainWindow) {
        let events = self.link_import.drain_events();
        for event in events {
            match event {
                LinkImportEvent::Progress {
                    request_id,
                    message,
                } => {
                    if let Some(active) = &mut self.active_link_import
                        && active.request_id == request_id
                    {
                        active.status = message;
                        self.sync_link_import_progress(window);
                    }
                }
                LinkImportEvent::Loaded { request_id, result } => {
                    if self
                        .active_link_import
                        .as_ref()
                        .is_some_and(|active| active.request_id == request_id)
                    {
                        self.active_link_import = None;
                        self.sync_link_import_progress(window);
                        self.dispatch(window, Action::LinkImported(result));
                    }
                }
                LinkImportEvent::Failed {
                    request_id, error, ..
                } => {
                    if self
                        .active_link_import
                        .as_ref()
                        .is_some_and(|active| active.request_id == request_id)
                    {
                        self.active_link_import = None;
                        self.sync_link_import_progress(window);
                        self.dispatch(window, Action::LinkImportFailed(error));
                    }
                }
            }
        }
    }

    fn start_vision_recognition(
        &mut self,
        request: VisionRequest,
        window: &MainWindow,
        from_editor: bool,
    ) {
        let initial_status = request.initial_status();
        let request_id = self.vision.submit(request);
        self.active_vision = Some(ActiveVision {
            request_id,
            from_editor,
        });
        if self.board_editor_visible {
            self.board_editor_state
                .set_vision_busy(Some(initial_status.clone()));
            if let Some(editor_win) = self
                .board_editor_window
                .as_ref()
                .and_then(slint::Weak::upgrade)
            {
                self.sync_board_editor_vision(&editor_win);
            }
        }
        self.set_banner_with_action(
            window,
            &initial_status,
            false,
            BannerAction::CancelImageRecognition,
        );
        self.sync_background_poll_timer();
    }

    fn cancel_vision_recognition(&mut self, window: &MainWindow) {
        if self.active_vision.take().is_some() {
            self.vision.cancel();
            self.board_editor_state.set_vision_busy(None);
            if self.board_editor_visible
                && let Some(editor_win) = self
                    .board_editor_window
                    .as_ref()
                    .and_then(slint::Weak::upgrade)
            {
                self.sync_board_editor_vision(&editor_win);
            }
            self.set_banner(window, "Image recognition cancelled", false);
            self.sync_background_poll_timer();
        }
    }

    fn poll_vision(&mut self, window: &MainWindow) {
        let events = self.vision.drain_events();
        for event in events {
            match event {
                VisionEvent::Progress {
                    request_id,
                    message,
                } => {
                    if self
                        .active_vision
                        .as_ref()
                        .is_some_and(|active| active.request_id == request_id)
                    {
                        if self.board_editor_visible {
                            self.board_editor_state
                                .set_vision_busy(Some(message.clone()));
                            if let Some(editor_win) = self
                                .board_editor_window
                                .as_ref()
                                .and_then(slint::Weak::upgrade)
                            {
                                self.sync_board_editor_vision(&editor_win);
                            }
                        }
                        self.set_banner_with_action(
                            window,
                            &message,
                            false,
                            BannerAction::CancelImageRecognition,
                        );
                    }
                }
                VisionEvent::Recognized {
                    request_id,
                    source,
                    image,
                    result,
                } => {
                    if let Some(from_editor) = self
                        .active_vision
                        .as_ref()
                        .filter(|active| active.request_id == request_id)
                        .map(|active| active.from_editor)
                    {
                        self.active_vision = None;
                        self.board_editor_state.set_vision_busy(None);
                        self.dispatch(
                            window,
                            Action::ImageRecognitionCompleted {
                                source,
                                image,
                                result,
                                allow_fast_paste: !from_editor,
                            },
                        );
                    }
                }
                VisionEvent::Failed {
                    request_id,
                    source,
                    image,
                    board_not_found,
                    error,
                } => {
                    if self
                        .active_vision
                        .as_ref()
                        .is_some_and(|active| active.request_id == request_id)
                    {
                        self.active_vision = None;
                        self.board_editor_state.set_vision_busy(None);
                        if board_not_found && let Some(decoded) = image {
                            self.dispatch(
                                window,
                                Action::ImageBoardNotFound {
                                    source,
                                    image: decoded,
                                    error,
                                },
                            );
                        } else {
                            if self.board_editor_visible {
                                self.board_editor_state.set_notice(error.clone(), true);
                                if let Some(editor_win) = self
                                    .board_editor_window
                                    .as_ref()
                                    .and_then(slint::Weak::upgrade)
                                {
                                    self.sync_board_editor_metadata(&editor_win);
                                    self.sync_board_editor_vision(&editor_win);
                                }
                            }
                            self.dispatch(window, Action::ImageRecognitionFailed(error));
                        }
                    }
                }
            }
        }
    }

    fn handle_smart_paste_from_clipboard(&mut self, window: &MainWindow) {
        match self.clipboard.get_text() {
            Ok(Some(text)) => {
                // Priority 1: text FEN / PGN / game URL / local image path or `file://` URI.
                if parse_smart_paste(&text).is_ok() {
                    let paste_effects = self.state.apply(Action::ApplySmartPaste(text));
                    self.apply_effects(&paste_effects, window);
                    return;
                }
                // Priority 2: if text was empty/unrecognized/non-chess URL (e.g. browser
                // "Copy Image" placing alt-text or image URL alongside an RGBA bitmap),
                // prefer the clipboard bitmap when present.
                if let Ok(Some(image)) = self.clipboard.get_image() {
                    let paste_effects = self
                        .state
                        .apply(Action::RecognizeClipboardImage(Arc::new(image)));
                    self.apply_effects(&paste_effects, window);
                    return;
                }
                // Otherwise surface the specific text Smart Paste diagnostic.
                let paste_effects = self.state.apply(Action::ApplySmartPaste(text));
                self.apply_effects(&paste_effects, window);
            }
            Ok(None) => match self.clipboard.get_image() {
                Ok(Some(image)) => {
                    let paste_effects = self
                        .state
                        .apply(Action::RecognizeClipboardImage(Arc::new(image)));
                    self.apply_effects(&paste_effects, window);
                }
                Ok(None) => {
                    self.set_banner(
                        window,
                        "Clipboard is empty or does not contain text or an image",
                        true,
                    );
                }
                Err(err) => {
                    eprintln!("luft: {err:#}");
                    self.set_banner(window, "Failed to read image from system clipboard", true);
                }
            },
            Err(text_err) => {
                // Some X11/Wayland clipboards return an error for text when only image MIME
                // types are offered; try reading an RGBA bitmap before failing.
                if let Ok(Some(image)) = self.clipboard.get_image() {
                    let paste_effects = self
                        .state
                        .apply(Action::RecognizeClipboardImage(Arc::new(image)));
                    self.apply_effects(&paste_effects, window);
                } else {
                    eprintln!("luft: {text_err:#}");
                    self.set_banner(window, "Failed to read system clipboard", true);
                }
            }
        }
    }

    fn poll_file_io(&mut self, window: &MainWindow) {
        let events = self.file_io.drain_events();
        for event in events {
            match event {
                FileIoEvent::Opened { path, games } => {
                    self.dispatch(window, Action::PgnFileLoaded { path, games });
                }
                FileIoEvent::ImagePathPicked { path } => {
                    self.dispatch(window, Action::RecognizeImageFile(path));
                }
                FileIoEvent::Saved { path, token } => {
                    self.dispatch(window, Action::PgnFileSaved { path, token });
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
                FileIoEvent::Cancelled => {
                    self.dispatch(window, Action::FileDialogCancelled);
                }
                FileIoEvent::Failed(msg) => {
                    self.dispatch(window, Action::FileIoFailed(msg));
                }
            }
        }
    }

    fn attach_ui_host(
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
    fn attach_engine_waker(&mut self, main_window: slint::Weak<MainWindow>) {
        self.engine_waker = Some(EngineWaker::new(move || {
            // Fails only once the event loop is gone, when nobody needs the output any more.
            let _ = main_window.upgrade_in_event_loop(|win| win.invoke_engine_output_ready());
        }));
    }

    fn attach_secondary_windows(&mut self, secondary_windows: Weak<RefCell<SecondaryWindows>>) {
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
            || self
                .probe_cache
                .values()
                .any(|state| matches!(state, EngineProbeState::Probing))
    }

    fn sync_background_poll_timer(&mut self) {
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

    fn poll_background(&mut self, window: &MainWindow) {
        self.poll_file_io(window);
        self.poll_link_import(window);
        self.poll_vision(window);
        self.poll_engine_probes(window);
        self.poll_asset_catalog();
        self.poll_opening_index(window);
        self.sync_background_poll_timer();
    }

    /// (Re)starts the one-shot repaint timer; `false` if there is no UI to run it.
    fn start_engine_repaint_timer(&mut self, delay: Duration) -> bool {
        let Some(host) = self.ui_host.clone() else {
            return false;
        };
        let timer = self.engine_repaint_timer.get_or_insert_with(Timer::default);
        timer.start(TimerMode::SingleShot, delay, move || {
            let Some(win) = host.main_window.upgrade() else {
                return;
            };
            let Some(ctrl_rc) = host.controller.upgrade() else {
                return;
            };
            if let Ok(mut ctrl) = ctrl_rc.try_borrow_mut() {
                ctrl.on_engine_repaint_due(&win, Instant::now());
            } else {
                // Controller busy: hand over to the handler, which retries.
                win.invoke_engine_output_ready();
            }
        });
        true
    }

    fn stop_all_timers(&mut self) {
        self.stop_board_animation_timer();
        self.stop_window_geometry_timer();
        if let Some(timer) = &self.background_poll_timer {
            timer.stop();
        }
        if let Some(timer) = &self.engine_repaint_timer {
            timer.stop();
        }
    }

    fn ensure_board_animation_timer_running(&mut self) {
        if !self.board_anim.is_active() {
            return;
        }
        if self.board_anim_timer.as_ref().is_some_and(Timer::running) {
            return;
        }
        let Some(host) = self.ui_host.clone() else {
            return;
        };
        let win_weak = host.main_window;
        let ctrl_weak = host.controller;
        let timer = self.board_anim_timer.get_or_insert_with(Timer::default);
        timer.start(
            TimerMode::Repeated,
            BOARD_ANIMATION_TICK_INTERVAL,
            move || {
                let Some(win) = win_weak.upgrade() else {
                    return;
                };
                let Some(ctrl_rc) = ctrl_weak.upgrade() else {
                    return;
                };
                if let Ok(mut ctrl) = ctrl_rc.try_borrow_mut() {
                    ctrl.tick_board_animation(&win, Instant::now());
                }
            },
        );
    }

    fn stop_board_animation_timer(&mut self) {
        if let Some(timer) = &self.board_anim_timer {
            timer.stop();
        }
    }

    #[cfg(test)]
    fn is_board_animation_timer_running(&self) -> bool {
        self.board_anim_timer.as_ref().is_some_and(Timer::running)
    }

    #[cfg(test)]
    fn is_background_poll_timer_running(&self) -> bool {
        self.background_poll_timer
            .as_ref()
            .is_some_and(Timer::running)
    }

    #[cfg(test)]
    fn is_engine_repaint_timer_running(&self) -> bool {
        self.engine_repaint_timer
            .as_ref()
            .is_some_and(Timer::running)
    }

    #[cfg(test)]
    fn is_window_geometry_timer_running(&self) -> bool {
        self.window_geometry_timer
            .as_ref()
            .is_some_and(Timer::running)
    }

    fn sync_board_animation_sprites(&self, window: &MainWindow, update_images: bool) {
        let sprites = self.board_anim.sprites(self.state.board_flipped());

        match sprites[0] {
            Some(s0) => {
                if update_images {
                    let img = self
                        .pieces
                        .get(piece_asset_code(s0.piece))
                        .cloned()
                        .unwrap_or_default();
                    window.set_anim_0_piece(img);
                }
                window.set_anim_0_col(s0.col);
                window.set_anim_0_row(s0.row);
                if !window.get_anim_0_active() {
                    window.set_anim_0_active(true);
                }
            }
            None => {
                if window.get_anim_0_active() {
                    window.set_anim_0_active(false);
                }
            }
        }

        match sprites[1] {
            Some(s1) => {
                if update_images {
                    let img = self
                        .pieces
                        .get(piece_asset_code(s1.piece))
                        .cloned()
                        .unwrap_or_default();
                    window.set_anim_1_piece(img);
                }
                window.set_anim_1_col(s1.col);
                window.set_anim_1_row(s1.row);
                if !window.get_anim_1_active() {
                    window.set_anim_1_active(true);
                }
            }
            None => {
                if window.get_anim_1_active() {
                    window.set_anim_1_active(false);
                }
            }
        }
    }

    /// Unhide only the 1–2 landing squares in `squares_model` in place without rebuilding all 64.
    fn unhide_animated_squares(&mut self) {
        let flipped = self.state.board_flipped();
        let drag_origin = self.pointer.dragging_from();
        let hidden = std::mem::replace(&mut self.board_anim_hidden, [None; MAX_ANIMATED_PIECES]);
        for sq in hidden.into_iter().flatten() {
            if drag_origin == Some(sq) {
                continue;
            }
            let (col, row) = square_to_grid(sq, flipped);
            let idx = usize::from(row) * 8 + usize::from(col);
            if let Some(mut cell) = self.squares_model.row_data(idx)
                && cell.hide_piece
            {
                cell.hide_piece = false;
                self.squares_model.set_row_data(idx, cell);
            }
        }
    }

    fn cancel_board_animation(&mut self, window: &MainWindow, unhide_squares: bool) {
        let was_active = self.board_anim.cancel();
        self.stop_board_animation_timer();
        if unhide_squares {
            self.unhide_animated_squares();
        } else {
            self.board_anim_hidden = [None; MAX_ANIMATED_PIECES];
        }
        if was_active || window.get_anim_0_active() || window.get_anim_1_active() {
            self.sync_board_animation_sprites(window, false);
        }
    }

    fn tick_board_animation(&mut self, window: &MainWindow, now: Instant) -> AnimationTick {
        let tick = self.board_anim.advance(now);
        match tick {
            AnimationTick::Idle => {
                self.stop_board_animation_timer();
                if window.get_anim_0_active() || window.get_anim_1_active() {
                    self.sync_board_animation_sprites(window, false);
                }
            }
            AnimationTick::InFlight => {
                self.sync_board_animation_sprites(window, false);
            }
            AnimationTick::Finished => {
                self.stop_board_animation_timer();
                self.unhide_animated_squares();
                self.sync_board_animation_sprites(window, false);
            }
        }
        tick
    }

    fn reconcile_board_animation(
        &mut self,
        window: &MainWindow,
        policy: AnimationPolicy,
        now: Instant,
    ) {
        let prev_node = self.last_board_node;
        let next_node = self.state.current_node_id();
        let flipped = self.state.board_flipped();
        let flipped_changed = flipped != self.last_board_flipped;
        self.last_board_node = next_node;
        self.last_board_flipped = flipped;

        let must_snap = policy == AnimationPolicy::Snap
            || flipped_changed
            || self.preview.is_some()
            || self.state.pending_promotion().is_some()
            || self.pointer.dragging_from().is_some();

        let effective_policy = if must_snap {
            AnimationPolicy::Snap
        } else {
            AnimationPolicy::AnimateSinglePly
        };

        let duration = self.state.move_animation().duration();
        let change = self.board_anim.sync_transition(
            self.state.tree(),
            prev_node,
            next_node,
            effective_policy,
            duration,
            now,
        );
        match change {
            AnimationChange::Started => {
                self.board_anim_hidden = self.board_anim.hidden_squares();
                self.sync_board_animation_sprites(window, true);
                self.ensure_board_animation_timer_running();
            }
            AnimationChange::Cancelled => {
                self.stop_board_animation_timer();
                self.board_anim_hidden = [None; MAX_ANIMATED_PIECES];
                self.sync_board_animation_sprites(window, false);
            }
            AnimationChange::Unchanged => {
                self.board_anim_hidden = self.board_anim.hidden_squares();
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

    fn sync_board_only(&mut self, window: &MainWindow) {
        let squares = build_board_squares(
            &self.state,
            &self.pointer,
            self.preview.as_ref(),
            Some(&self.board_anim),
            &self.pieces,
        );
        update_model_in_place(&self.squares_model, squares);
        let show_outside = self.state.board_coordinates() == BoardCoordinates::Outside;
        if window.get_show_outside_coords() != show_outside {
            window.set_show_outside_coords(show_outside);
        }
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
        self.sync_user_drawings(window);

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
        } else if window.get_promotion_active() {
            window.set_promotion_active(false);
        }
    }

    fn sync_board(&mut self, window: &MainWindow) {
        self.sync_board_only(window);
        self.sync_engine_arrows(window);
        self.sync_eval_bar(window);
    }

    fn sync_move_list_only(&mut self, window: &MainWindow) {
        let view = project_move_list(&self.state);
        let (scroll_y, scroll_h) = view.active_scroll_target();
        let current_node = self.state.current_node_id();
        let root_raw_id = i32::try_from(self.state.tree().root().raw()).unwrap_or(0);

        let mut new_main_pair_idx = 0usize;
        let mut old_main_pair_idx = 0usize;
        for (i, row) in view.rows.iter().enumerate() {
            let is_main = matches!(row.kind, MoveRowKind::MainPair { .. });
            let new_zebra = is_main && new_main_pair_idx % 2 == 1;
            if is_main {
                new_main_pair_idx += 1;
            }
            let old_row = if self.move_rows_initialized {
                self.move_list.rows.get(i)
            } else {
                None
            };
            let old_is_main =
                old_row.is_some_and(|r| matches!(r.kind, MoveRowKind::MainPair { .. }));
            let old_zebra = old_is_main && old_main_pair_idx % 2 == 1;
            if old_is_main {
                old_main_pair_idx += 1;
            }

            if old_row == Some(row)
                && new_zebra == old_zebra
                && i < self.move_rows_model.row_count()
            {
                continue;
            }
            let slint_row = build_move_list_row(row, new_zebra);
            if i < self.move_rows_model.row_count() {
                self.move_rows_model.set_row_data(i, slint_row);
            } else {
                self.move_rows_model.push(slint_row);
            }
        }
        while self.move_rows_model.row_count() > view.rows.len() {
            self.move_rows_model
                .remove(self.move_rows_model.row_count() - 1);
        }
        self.move_rows_initialized = true;

        window.set_move_list_content_height(view.total_height_px);
        window.set_move_status_title(SharedString::from(view.status_title.as_str()));
        window.set_move_status_subtitle(SharedString::from(view.status_subtitle.as_str()));
        window.set_move_is_at_root(view.is_at_root);
        window.set_move_root_node_id(root_raw_id);
        window.set_move_can_go_back(view.can_go_back);
        window.set_move_can_go_forward(view.can_go_forward);
        window.set_current_move_nag(view.current_move_nag.map_or(0, |nag| i32::from(nag.0)));

        let switched_node = self.last_comment_node != Some(current_node);
        if switched_node || window.get_comment_text().as_str() != view.current_comment.as_str() {
            if window.get_comment_text().as_str() != view.current_comment.as_str() {
                window.set_comment_text(SharedString::from(view.current_comment.as_str()));
            }
            if switched_node {
                window.invoke_reset_comment_scroll();
            }
        }
        self.last_comment_node = Some(current_node);

        window.invoke_ensure_move_visible(scroll_y, scroll_h);

        self.move_list = view;
        self.sync_opening_strip(window);
    }

    fn start_opening_index_load(&mut self) {
        if self.opening_index.is_some() || self.opening_index_rx.is_some() {
            return;
        }
        let Some(dir) = self.asset_roots.openings_dir() else {
            eprintln!("luft: bundled ECO openings directory not found");
            self.opening_index = Some(None);
            return;
        };
        let (tx, rx) = std::sync::mpsc::channel();
        self.opening_index_rx = Some(rx);
        let spawn = std::thread::Builder::new()
            .name("luft-openings-load".to_owned())
            .spawn(move || {
                let loaded = match OpeningIndex::load_from_dir(&dir) {
                    Ok((index, stats)) => {
                        if stats.skipped > 0 {
                            eprintln!(
                                "luft: loaded {} ECO openings from {} ({} malformed rows skipped)",
                                stats.loaded,
                                dir.display(),
                                stats.skipped
                            );
                        }
                        Some(index)
                    }
                    Err(err) => {
                        eprintln!(
                            "luft: failed to load ECO openings from {}: {err}",
                            dir.display()
                        );
                        None
                    }
                };
                let _ = tx.send(loaded);
            });
        if spawn.is_err() {
            self.opening_index_rx = None;
            self.opening_index = Some(None);
        } else {
            self.sync_background_poll_timer();
        }
    }

    fn poll_opening_index(&mut self, window: &MainWindow) -> bool {
        let Some(rx) = &self.opening_index_rx else {
            return false;
        };
        match rx.try_recv() {
            Ok(loaded) => {
                self.opening_index_rx = None;
                self.opening_index = Some(loaded);
                self.sync_opening_strip(window);
                true
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => false,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.opening_index_rx = None;
                self.opening_index = Some(None);
                false
            }
        }
    }

    fn sync_opening_strip(&mut self, window: &MainWindow) {
        window.set_opening_below_moves(
            self.state.opening_name_position() == OpeningNamePosition::BelowMoves,
        );

        let clear = |w: &MainWindow| {
            if !w.get_opening_eco().is_empty() {
                w.set_opening_eco(SharedString::new());
            }
            if !w.get_opening_name().is_empty() {
                w.set_opening_name(SharedString::new());
            }
        };

        if !self.state.show_opening_name() {
            clear(window);
            return;
        }

        let tree = self.state.tree();
        let node = self.state.current_node_id();
        // Fast exit before lazy disk load: Chess960 games and the unplayed standard start
        // position never match an ECO entry, keeping startup I/O at zero.
        if tree.castling_mode() != CastlingMode::Standard
            || (node == tree.root() && tree.root_fen().is_none())
        {
            clear(window);
            return;
        }

        if self.opening_index.is_none() {
            self.start_opening_index_load();
            clear(window);
            return;
        }

        let matched = self
            .opening_index
            .as_ref()
            .and_then(Option::as_ref)
            .and_then(|index| index.lookup_tree(self.state.tree(), node))
            .map(|info| (info.eco.clone(), info.name.clone()));

        match matched {
            Some((eco, name)) => {
                if window.get_opening_eco().as_str() != eco.as_str() {
                    window.set_opening_eco(SharedString::from(eco));
                }
                if window.get_opening_name().as_str() != name.as_str() {
                    window.set_opening_name(SharedString::from(name));
                }
            }
            None => clear(window),
        }
    }

    fn sync_move_list(&mut self, window: &MainWindow) {
        self.sync_move_list_only(window);
        self.sync_eval_graph(window);
    }

    fn prepare_move_context_menu(&self, raw_id: i32, window: &MainWindow) {
        if let Some(node_id) = self.move_list.resolve_raw_id(raw_id)
            && let Some(ctx) = project_move_context_menu(self.state.tree(), node_id)
        {
            window.set_context_menu_node_id(raw_id);
            window.set_context_menu_can_promote(ctx.can_promote);
            window.set_context_menu_can_delete(ctx.can_delete);
            window.set_context_menu_can_set_nag(ctx.can_set_nag);
            window.set_context_menu_nag(ctx.move_nag.map_or(0, |nag| i32::from(nag.0)));
        } else {
            window.set_context_menu_node_id(-1);
            window.set_context_menu_can_promote(false);
            window.set_context_menu_can_delete(false);
            window.set_context_menu_can_set_nag(false);
            window.set_context_menu_nag(0);
        }
    }

    fn handle_move_context_action(&mut self, raw_id: i32, command_id: &str, window: &MainWindow) {
        let Some(node_id) = self.move_list.resolve_raw_id(raw_id) else {
            return;
        };
        let Some(cmd) = MoveContextCommand::from_id(command_id) else {
            return;
        };
        if self.state.current_node_id() != node_id {
            self.dispatch(window, Action::SelectNode(node_id));
        }
        match cmd {
            MoveContextCommand::EditComment => {
                window.invoke_focus_comment_editor();
            }
            other => {
                if let Some(action) = other.to_action() {
                    self.dispatch(window, action);
                }
            }
        }
    }

    fn prepare_analysis_context_menu(&self, row: usize, window: &MainWindow) {
        if self.active_batch.is_none()
            && let Some(entry) = self.analysis_rows.get(row)
            && !entry.uci.is_empty()
        {
            let position = self.state.current_position();
            let focus = self.state.search_focus();
            let san = format_uci_san(position, &entry.uci);
            window.set_analysis_context_uci(SharedString::from(entry.uci.as_str()));
            window.set_analysis_context_san(SharedString::from(san));
            window.set_analysis_context_can_focus(!focus.is_sole_focus(position, &entry.uci));
            window.set_analysis_context_can_exclude(true);
            window.set_analysis_context_has_filter(focus.is_active());
        } else {
            window.set_analysis_context_uci(SharedString::new());
            window.set_analysis_context_san(SharedString::new());
            window.set_analysis_context_can_focus(false);
            window.set_analysis_context_can_exclude(false);
            window.set_analysis_context_has_filter(self.state.search_focus().is_active());
        }
    }

    fn handle_analysis_context_action(&mut self, uci: &str, command_id: &str, window: &MainWindow) {
        if self.active_batch.is_some() {
            return;
        }
        let Some(cmd) = AnalysisContextCommand::from_id(command_id) else {
            return;
        };
        if uci.is_empty() && !matches!(cmd, AnalysisContextCommand::ClearFilter) {
            return;
        }
        self.dispatch(window, cmd.to_action(uci.to_owned()));
    }

    fn handle_analysis_row_focus_click(&mut self, row: usize, window: &MainWindow) {
        if self.active_batch.is_some() {
            return;
        }
        let Some(uci) = self.analysis_rows.get(row).map(|r| r.uci.clone()) else {
            return;
        };
        if self
            .state
            .search_focus()
            .is_sole_focus(self.state.current_position(), &uci)
        {
            self.dispatch(window, Action::ClearSearchFocus);
        } else {
            self.dispatch(window, Action::FocusSearchMove(uci));
        }
    }

    fn handle_analysis_row_exclude_click(&mut self, row: usize, window: &MainWindow) {
        if self.active_batch.is_some() {
            return;
        }
        let Some(uci) = self.analysis_rows.get(row).map(|r| r.uci.clone()) else {
            return;
        };
        self.dispatch(window, Action::ExcludeSearchMove(uci));
    }

    fn apply_effects(&mut self, effects: &[Effect], window: &MainWindow) {
        self.apply_effects_with_policy(effects, window, AnimationPolicy::AnimateSinglePly);
    }

    fn apply_effects_with_policy(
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
        let mut game_replaced = false;
        let mut needs_engine = false;
        let mut needs_analysis_view = false;
        let mut switch_engine: Option<&str> = None;
        let mut play_engine_line = None;
        let mut exclude_top_move = false;
        let mut step_multipv: Option<i64> = None;
        let mut cancel_batch = false;
        let mut fetch_link: Option<ChessLink> = None;
        let mut cancel_link_import = false;
        let mut link_import_error: Option<&str> = None;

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
                Effect::StepMultiPv(delta) => step_multipv = Some(*delta),
                Effect::OpenPreferences => self.open_preferences(),
                Effect::SyncShortcutHelp => self.sync_shortcut_help(window),
                Effect::SyncAbout => self.sync_about(window),
                Effect::SyncClosePrompt => self.sync_close_prompt(window),
                Effect::CloseWindow => close_window = true,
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
                    let triggered_name = if let Some(session) = &mut self.engine
                        && session.profile_id() == profile_id
                        && session.is_ready()
                    {
                        let engine_name = session.display_name().to_owned();
                        let report = session.set_option(name, "", &mut self.analysis);
                        self.handle_engine_report(&report, window);
                        needs_analysis_view = true;
                        Some(engine_name)
                    } else {
                        None
                    };
                    if let Some(engine_name) = triggered_name {
                        Self::set_status_banner(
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
                } => {
                    self.open_recognized_position(source, image, result);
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
                    contents,
                    token,
                } => {
                    self.file_io.submit(FileIoRequest::SavePgnDialog {
                        initial_dir: initial_dir.clone(),
                        suggested_name: suggested_name.clone(),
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
            }
        }

        if let Some((msg, is_error)) = status_update {
            self.set_banner(window, msg, is_error);
        } else if game_replaced {
            self.clear_banner(window);
        }

        let will_sync_engine = needs_engine && switch_engine.is_none();
        if needs_board || game_replaced {
            let effective_policy = if game_replaced {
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
            self.start_link_import(link, window);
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
        if exclude_top_move {
            self.exclude_top_search_move(window);
        }
        if let Some(delta) = step_multipv {
            self.step_active_multipv(delta, window);
        }
        self.sync_background_poll_timer();
        if close_window {
            self.close_main_window(window);
        }
    }

    fn dispatch(&mut self, window: &MainWindow, action: Action) {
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
    } else if ch == char::from(SlintKey::PageUp) {
        Some(Key::PageUp)
    } else if ch == char::from(SlintKey::PageDown) {
        Some(Key::PageDown)
    } else if ch == char::from(SlintKey::Backspace) {
        Some(Key::Backspace)
    } else if ch == char::from(SlintKey::Delete) {
        Some(Key::Delete)
    } else if ch == char::from(SlintKey::Tab) || ch == char::from(SlintKey::Backtab) {
        Some(Key::Tab)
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
    } else if !ch.is_control() && !('\u{E000}'..='\u{F8FF}').contains(&ch) {
        Some(Key::char(ch))
    } else if ctrl_or_meta && (1..=26).contains(&(ch as u32)) {
        Some(Key::char((b'a' + (ch as u8) - 1) as char))
    } else {
        None
    }
}

fn key_chord_to_slint_keys(chord: Option<KeyChord>) -> Keys {
    let Some(chord) = chord else {
        return Keys::default();
    };
    let mut parts: Vec<String> = Vec::with_capacity(4);
    if chord.modifiers.primary {
        parts.push(if cfg!(target_os = "macos") {
            "Meta".to_owned()
        } else {
            "Control".to_owned()
        });
    }
    if chord.modifiers.alt {
        parts.push("Alt".to_owned());
    }
    if chord.modifiers.shift {
        parts.push("Shift".to_owned());
    }
    let key_part = match chord.key {
        Key::Left => "LeftArrow".to_owned(),
        Key::Right => "RightArrow".to_owned(),
        Key::Up => "UpArrow".to_owned(),
        Key::Down => "DownArrow".to_owned(),
        Key::Home => "Home".to_owned(),
        Key::End => "End".to_owned(),
        Key::PageUp => "PageUp".to_owned(),
        Key::PageDown => "PageDown".to_owned(),
        Key::Backspace => "Backspace".to_owned(),
        Key::Delete => "Delete".to_owned(),
        Key::Tab => "Tab".to_owned(),
        Key::Enter => "Return".to_owned(),
        Key::Escape => "Escape".to_owned(),
        Key::Space => "Space".to_owned(),
        Key::F(n) => format!("F{n}"),
        Key::Char(ch) if ch.is_ascii_alphabetic() => ch.to_ascii_uppercase().to_string(),
        Key::Char(ch) => ch.to_lowercase().to_string(),
    };
    parts.push(key_part);
    Keys::from_parts(parts.iter().map(String::as_str)).unwrap_or_default()
}

fn menu_shortcut_for(keymap: &Keymap, action: &Action) -> MenuShortcut {
    match keymap.binding_for(action) {
        Some(binding) => MenuShortcut {
            keys: key_chord_to_slint_keys(Some(binding.chord)),
            no_text_input: binding.scope == ShortcutScope::NoTextInput,
        },
        None => MenuShortcut {
            keys: Keys::default(),
            no_text_input: false,
        },
    }
}

fn wire_ui_callbacks(window: &MainWindow, controller: Rc<RefCell<UiController>>) {
    controller
        .borrow_mut()
        .attach_ui_host(window.as_weak(), Rc::downgrade(&controller));
    controller
        .borrow_mut()
        .attach_engine_waker(window.as_weak());

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_engine_output_ready(move || {
            let Some(win) = win_weak.upgrade() else {
                return;
            };
            if let Ok(mut ctrl) = controller.try_borrow_mut() {
                ctrl.on_engine_output(&win, Instant::now());
                return;
            }
            // Re-entrant call: the waker stays silent until this wakeup is handled, so retry.
            let win_weak = win_weak.clone();
            Timer::single_shot(ENGINE_REPAINT_INTERVAL, move || {
                if let Some(win) = win_weak.upgrade() {
                    win.invoke_engine_output_ready();
                }
            });
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_board_left_down(move |nx, ny, plain_click| {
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
            let effects = pointer.on_left_down(nx, ny, plain_click, state, head_moves);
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
                PointerMoveUpdate::BoardAndGhost => {
                    if ctrl.pointer.dragging_from().is_some() {
                        ctrl.cancel_board_animation(&win, false);
                    }
                    ctrl.sync_board(&win);
                }
                PointerMoveUpdate::DrawingsOnly => ctrl.sync_user_drawings(&win),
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
            let was_dragging = ctrl.pointer.dragging_from().is_some();
            let UiController {
                ref mut state,
                ref mut pointer,
                ..
            } = *ctrl;
            let effects = pointer.on_left_up(nx, ny, state);
            let policy = if was_dragging {
                AnimationPolicy::Snap
            } else {
                AnimationPolicy::AnimateSinglePly
            };
            ctrl.apply_effects_with_policy(&effects, &win, policy);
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

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_board_wheel_scrolled(move |delta_y| {
            if let Some(win) = win_weak.upgrade() {
                controller
                    .borrow_mut()
                    .handle_board_wheel_scroll(delta_y, &win);
            }
        });
    }

    {
        let controller = Rc::clone(&controller);
        window.on_engine_configure_requested(move || {
            controller.borrow_mut().open_preferences_on_tab(Some(2));
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_board_right_down(move |nx, ny, ctrl_mod, meta, alt, shift| {
            let Some(win) = win_weak.upgrade() else {
                return;
            };
            let mut ctrl = controller.borrow_mut();
            let UiController {
                ref state,
                ref mut pointer,
                ..
            } = *ctrl;
            if pointer.on_right_down(nx, ny, ctrl_mod, meta, alt, shift, state) {
                ctrl.sync_user_drawings(&win);
            }
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_board_right_up(move |nx, ny| {
            let Some(win) = win_weak.upgrade() else {
                return;
            };
            let mut ctrl = controller.borrow_mut();
            let UiController {
                ref mut state,
                ref mut pointer,
                ..
            } = *ctrl;
            let effects = pointer.on_right_up(nx, ny, state);
            ctrl.apply_effects(&effects, &win);
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_board_right_cancel(move || {
            let Some(win) = win_weak.upgrade() else {
                return;
            };
            let mut ctrl = controller.borrow_mut();
            if ctrl.pointer.on_right_cancel() {
                ctrl.sync_user_drawings(&win);
            }
        });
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
        window.on_eval_graph_clicked(move |x_norm| {
            if let Some(win) = win_weak.upgrade() {
                controller
                    .borrow_mut()
                    .handle_eval_graph_click(x_norm, &win);
            }
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_eval_graph_hovered(move |x_norm| {
            if let Some(win) = win_weak.upgrade() {
                controller
                    .borrow_mut()
                    .handle_eval_graph_hover(x_norm, &win);
            }
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_eval_graph_unhovered(move || {
            if let Some(win) = win_weak.upgrade() {
                controller.borrow_mut().handle_eval_graph_unhover(&win);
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
                let mut ctrl = controller.borrow_mut();
                ctrl.dispatch(&win, cmd.to_action());
                if cmd == MenuCommand::ShowThreat {
                    // A refused toggle (in check, game over) only shows a status note: undo the
                    // checkable item's local check mark.
                    ctrl.sync_menu(&win);
                }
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
        window.on_engine_multipv_stepped(move |delta| {
            let Some(win) = win_weak.upgrade() else {
                return;
            };
            let action = if delta >= 0 {
                Action::IncreaseMultiPv
            } else {
                Action::DecreaseMultiPv
            };
            controller.borrow_mut().dispatch(&win, action);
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
            if !ctrl.state.modal_open() {
                ctrl.play_shown_line(row, plies, &win);
            }
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_analysis_row_focus_clicked(move |row| {
            let (Some(win), Ok(row)) = (win_weak.upgrade(), usize::try_from(row)) else {
                return;
            };
            let mut ctrl = controller.borrow_mut();
            if !ctrl.state.modal_open() {
                ctrl.handle_analysis_row_focus_click(row, &win);
            }
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_analysis_row_exclude_clicked(move |row| {
            let (Some(win), Ok(row)) = (win_weak.upgrade(), usize::try_from(row)) else {
                return;
            };
            let mut ctrl = controller.borrow_mut();
            if !ctrl.state.modal_open() {
                ctrl.handle_analysis_row_exclude_click(row, &win);
            }
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_analysis_context_menu_prepare(move |row| {
            let (Some(win), Ok(row)) = (win_weak.upgrade(), usize::try_from(row)) else {
                return;
            };
            controller.borrow().prepare_analysis_context_menu(row, &win);
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_analysis_context_action(move |uci, command_id| {
            let Some(win) = win_weak.upgrade() else {
                return;
            };
            let mut ctrl = controller.borrow_mut();
            if !ctrl.state.modal_open() {
                ctrl.handle_analysis_context_action(uci.as_str(), command_id.as_str(), &win);
            }
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_search_focus_clear_clicked(move || {
            let Some(win) = win_weak.upgrade() else {
                return;
            };
            let mut ctrl = controller.borrow_mut();
            if !ctrl.state.modal_open() {
                ctrl.dispatch(&win, Action::ClearSearchFocus);
            }
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_threat_clear_clicked(move || {
            let Some(win) = win_weak.upgrade() else {
                return;
            };
            let mut ctrl = controller.borrow_mut();
            if !ctrl.state.modal_open() {
                ctrl.dispatch(&win, Action::ClearThreat);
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

    // --- Import from Link dialog & non-blocking progress callbacks (M8.3) ---
    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_link_import_url_changed(move |text| {
            let Some(win) = win_weak.upgrade() else {
                return;
            };
            let mut ctrl = controller.borrow_mut();
            ctrl.link_import_url_text = text.to_string();
            ctrl.link_import_error.clear();
            ctrl.sync_link_import_dialog_fields(&win);
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_link_import_paste_requested(move || {
            let Some(win) = win_weak.upgrade() else {
                return;
            };
            let mut ctrl = controller.borrow_mut();
            match ctrl.clipboard.get_text() {
                Ok(Some(text)) => {
                    ctrl.link_import_url_text = text.trim().to_string();
                    ctrl.link_import_error.clear();
                }
                Ok(None) => {
                    ctrl.link_import_error =
                        "Clipboard is empty or does not contain text".to_owned();
                }
                Err(err) => {
                    eprintln!("luft: {err:#}");
                    ctrl.link_import_error = "Failed to read system clipboard".to_owned();
                }
            }
            ctrl.sync_link_import_dialog_fields(&win);
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_link_import_submitted(move || {
            let Some(win) = win_weak.upgrade() else {
                return;
            };
            let raw = controller.borrow().link_import_url_text.clone();
            controller
                .borrow_mut()
                .dispatch(&win, Action::ImportLink(raw));
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_link_import_closed(move || {
            if let Some(win) = win_weak.upgrade() {
                controller
                    .borrow_mut()
                    .dispatch(&win, Action::CloseLinkImport);
            }
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_link_import_cancelled(move || {
            if let Some(win) = win_weak.upgrade() {
                controller
                    .borrow_mut()
                    .dispatch(&win, Action::CancelLinkImport);
            }
        });
    }

    // --- Whole-Game Analysis dialog & batch progress callbacks (M7.3) ---
    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_game_analysis_closed(move || {
            if let Some(win) = win_weak.upgrade() {
                controller
                    .borrow_mut()
                    .dispatch(&win, Action::CloseGameAnalysis);
            }
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_game_analysis_engine_selected(move |id| {
            let Some(win) = win_weak.upgrade() else {
                return;
            };
            let mut ctrl = controller.borrow_mut();
            let known_kind = ctrl
                .config
                .config()
                .engine_by_id(id.as_str())
                .cloned()
                .and_then(|p| ctrl.known_kind_for_profile(&p));
            ctrl.game_analysis_form
                .select_engine(id.to_string(), known_kind);
            ctrl.sync_game_analysis_dialog(&win, true);
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_game_analysis_limit_kind_selected(move |idx| {
            let Some(kind) = BatchLimitKind::from_index(idx) else {
                return;
            };
            let Some(win) = win_weak.upgrade() else {
                return;
            };
            let mut ctrl = controller.borrow_mut();
            ctrl.game_analysis_form.limit_kind = kind;
            ctrl.sync_game_analysis_dialog(&win, false);
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_game_analysis_limit_text_changed(move |text| {
            let Some(win) = win_weak.upgrade() else {
                return;
            };
            let mut ctrl = controller.borrow_mut();
            ctrl.game_analysis_form
                .set_active_limit_text(text.to_string());
            ctrl.sync_game_analysis_dialog(&win, false);
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_game_analysis_limit_preset_selected(move |idx| {
            let (Some(win), Ok(idx)) = (win_weak.upgrade(), usize::try_from(idx)) else {
                return;
            };
            let mut ctrl = controller.borrow_mut();
            ctrl.game_analysis_form.select_limit_preset(idx);
            ctrl.sync_game_analysis_dialog(&win, false);
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_game_analysis_sides_selected(move |idx| {
            let (Some(win), Some(sides)) = (win_weak.upgrade(), sides_from_index(idx)) else {
                return;
            };
            let mut ctrl = controller.borrow_mut();
            ctrl.game_analysis_form.sides = sides;
            ctrl.sync_game_analysis_dialog(&win, false);
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_game_analysis_full_game_changed(move |full| {
            let Some(win) = win_weak.upgrade() else {
                return;
            };
            let mut ctrl = controller.borrow_mut();
            ctrl.game_analysis_form.full_game = full;
            ctrl.sync_game_analysis_dialog(&win, false);
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_game_analysis_start_move_changed(move |text| {
            let Some(win) = win_weak.upgrade() else {
                return;
            };
            let mut ctrl = controller.borrow_mut();
            ctrl.game_analysis_form.start_move_text = text.to_string();
            ctrl.sync_game_analysis_dialog(&win, false);
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_game_analysis_end_move_changed(move |text| {
            let Some(win) = win_weak.upgrade() else {
                return;
            };
            let mut ctrl = controller.borrow_mut();
            ctrl.game_analysis_form.end_move_text = text.to_string();
            ctrl.sync_game_analysis_dialog(&win, false);
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_game_analysis_direction_selected(move |idx| {
            let (Some(win), Some(dir)) = (win_weak.upgrade(), direction_from_index(idx)) else {
                return;
            };
            let mut ctrl = controller.borrow_mut();
            ctrl.game_analysis_form.direction = dir;
            ctrl.sync_game_analysis_dialog(&win, false);
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_game_analysis_follow_toggled(move |follow| {
            let Some(win) = win_weak.upgrade() else {
                return;
            };
            let mut ctrl = controller.borrow_mut();
            ctrl.game_analysis_form.follow_board = follow;
            ctrl.sync_game_analysis_dialog(&win, false);
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_game_analysis_emit_eval_toggled(move |emit| {
            let Some(win) = win_weak.upgrade() else {
                return;
            };
            let mut ctrl = controller.borrow_mut();
            ctrl.game_analysis_form.emit_eval = emit;
            ctrl.sync_game_analysis_dialog(&win, false);
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_game_analysis_emit_nags_toggled(move |emit| {
            let Some(win) = win_weak.upgrade() else {
                return;
            };
            let mut ctrl = controller.borrow_mut();
            ctrl.game_analysis_form.emit_nags = emit;
            ctrl.sync_game_analysis_dialog(&win, false);
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_game_analysis_emit_notes_toggled(move |emit| {
            let Some(win) = win_weak.upgrade() else {
                return;
            };
            let mut ctrl = controller.borrow_mut();
            ctrl.game_analysis_form.emit_notes = emit;
            ctrl.sync_game_analysis_dialog(&win, false);
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_game_analysis_emit_variations_toggled(move |emit| {
            let Some(win) = win_weak.upgrade() else {
                return;
            };
            let mut ctrl = controller.borrow_mut();
            ctrl.game_analysis_form.emit_variations = emit;
            ctrl.sync_game_analysis_dialog(&win, false);
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_game_analysis_open_preferences(move || {
            if let Some(win) = win_weak.upgrade() {
                let mut ctrl = controller.borrow_mut();
                ctrl.dispatch(&win, Action::CloseGameAnalysis);
                ctrl.dispatch(&win, Action::OpenPreferences);
            }
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_game_analysis_start_requested(move || {
            if let Some(win) = win_weak.upgrade() {
                controller.borrow_mut().start_game_analysis(&win);
            }
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_batch_cancel_requested(move || {
            if let Some(win) = win_weak.upgrade() {
                controller
                    .borrow_mut()
                    .dispatch(&win, Action::CancelGameAnalysis);
            }
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_batch_follow_toggled(move || {
            let Some(win) = win_weak.upgrade() else {
                return;
            };
            let mut ctrl = controller.borrow_mut();
            let follow_node = if let Some(batch) = &mut ctrl.active_batch {
                batch.follow_board = !batch.follow_board;
                batch
                    .follow_board
                    .then_some(batch.progress.current_node)
                    .flatten()
            } else {
                None
            };
            if let Some(node) = follow_node
                && ctrl.state.follow_batch_node(node)
            {
                let had_preview = ctrl.preview.is_some();
                ctrl.line_hover = None;
                ctrl.preview = None;
                let policy = if had_preview {
                    AnimationPolicy::Snap
                } else {
                    AnimationPolicy::AnimateSinglePly
                };
                ctrl.reconcile_board_animation(&win, policy, Instant::now());
                ctrl.sync_board(&win);
                ctrl.sync_move_list(&win);
                ctrl.sync_menu(&win);
                ctrl.sync_analysis_view(&win);
                ctrl.sync_engine_arrows(&win);
                ctrl.sync_eval_bar(&win);
            }
            ctrl.sync_batch_progress(&win);
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_status_banner_dismissed(move || {
            if let Some(win) = win_weak.upgrade() {
                controller.borrow_mut().clear_banner(&win);
            }
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_status_banner_action_clicked(move || {
            if let Some(win) = win_weak.upgrade() {
                controller.borrow_mut().handle_banner_action(&win);
            }
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_comment_edited(move |text| {
            let Some(win) = win_weak.upgrade() else {
                return;
            };
            controller
                .borrow_mut()
                .dispatch(&win, Action::SetComment(text.into()));
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_move_nag_toggled(move |code| {
            let Some(win) = win_weak.upgrade() else {
                return;
            };
            if let Ok(raw) = u8::try_from(code) {
                let nag = Nag(raw);
                if nag.is_move_assessment() {
                    controller
                        .borrow_mut()
                        .dispatch(&win, Action::SetMoveNag(Some(nag)));
                }
            }
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_move_context_menu_prepare(move |raw_id| {
            if let Some(win) = win_weak.upgrade() {
                controller.borrow().prepare_move_context_menu(raw_id, &win);
            }
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_move_context_action(move |raw_id, command_id| {
            if let Some(win) = win_weak.upgrade() {
                controller.borrow_mut().handle_move_context_action(
                    raw_id,
                    command_id.as_str(),
                    &win,
                );
            }
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_shortcut_help_closed(move || {
            if let Some(win) = win_weak.upgrade() {
                let mut ctrl = controller.borrow_mut();
                if ctrl.state.shortcut_help_open() {
                    ctrl.dispatch(&win, Action::CancelInteraction);
                }
            }
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_shortcut_help_open_preferences(move || {
            if let Some(win) = win_weak.upgrade() {
                let mut ctrl = controller.borrow_mut();
                if ctrl.state.shortcut_help_open() {
                    ctrl.dispatch(&win, Action::CancelInteraction);
                }
                ctrl.open_preferences_on_tab(Some(4));
            }
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_about_closed(move || {
            if let Some(win) = win_weak.upgrade() {
                controller.borrow_mut().dispatch(&win, Action::CloseAbout);
            }
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_close_prompt_primary(move || {
            if let Some(win) = win_weak.upgrade() {
                let mut ctrl = controller.borrow_mut();
                let action = match ctrl.state.close_prompt() {
                    Some(ClosePrompt::UnsavedGame) => Action::SaveAndClose,
                    Some(ClosePrompt::UnsavedReplacedGames) => Action::ReturnToUnsavedGame,
                    Some(ClosePrompt::Saving) | None => return,
                };
                ctrl.dispatch(&win, action);
            }
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_close_prompt_discarded(move || {
            if let Some(win) = win_weak.upgrade() {
                controller
                    .borrow_mut()
                    .dispatch(&win, Action::DiscardAndClose);
            }
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_close_prompt_cancelled(move || {
            if let Some(win) = win_weak.upgrade() {
                controller.borrow_mut().dispatch(&win, Action::CancelClose);
            }
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_about_copy_repository(move || {
            let Some(win) = win_weak.upgrade() else {
                return;
            };
            let mut ctrl = controller.borrow_mut();
            match ctrl.clipboard.set_text(env!("CARGO_PKG_REPOSITORY")) {
                Ok(()) => win.set_about_notice(SharedString::from("Copied repository URL")),
                Err(err) => {
                    eprintln!("luft: {err:#}");
                    win.set_about_notice(SharedString::from("Failed to copy to clipboard"));
                }
            }
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_about_copy_config_path(move || {
            let Some(win) = win_weak.upgrade() else {
                return;
            };
            let mut ctrl = controller.borrow_mut();
            let path = ctrl.config.path().to_string_lossy().into_owned();
            match ctrl.clipboard.set_text(&path) {
                Ok(()) => win.set_about_notice(SharedString::from("Copied config file path")),
                Err(err) => {
                    eprintln!("luft: {err:#}");
                    win.set_about_notice(SharedString::from("Failed to copy to clipboard"));
                }
            }
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_window_geometry_changed(move || {
            if let Some(win) = win_weak.upgrade() {
                controller.borrow_mut().note_window_geometry_changed(&win);
            }
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_key_pressed_event(
            move |text, ctrl_mod, meta, alt, shift, text_input_focused| {
                let Some(key) = slint_text_to_key(text.as_str(), ctrl_mod || meta) else {
                    return false;
                };
                let chord =
                    KeyChord::new(Modifiers::from_host_raw(ctrl_mod, meta, alt, shift), key);
                let mut ctrl = controller.borrow_mut();
                let Some(action) = ctrl.keymap.lookup(chord, text_input_focused).cloned() else {
                    return false;
                };
                let allowed_in_modal = action == Action::CancelInteraction
                    || (ctrl.state.shortcut_help_open() && action == Action::ToggleShortcutHelp);
                if ctrl.state.modal_open() && !allowed_in_modal {
                    return true;
                }
                let Some(win) = win_weak.upgrade() else {
                    return false;
                };

                ctrl.dispatch(&win, action);
                true
            },
        );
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

#[cfg(test)]
fn wire_preferences_callbacks(
    main_window: &MainWindow,
    pref_window: &PreferencesWindow,
    controller: Rc<RefCell<UiController>>,
) {
    let mut ctrl = controller.borrow_mut();
    wire_preferences_callbacks_borrowed(
        main_window,
        pref_window,
        &mut ctrl,
        Rc::clone(&controller),
    );
}

fn wire_preferences_callbacks_borrowed(
    main_window: &MainWindow,
    pref_window: &PreferencesWindow,
    ctrl: &mut UiController,
    controller: Rc<RefCell<UiController>>,
) {
    ctrl.set_preferences_window(pref_window.as_weak());
    ctrl.sync_preferences(pref_window, false, false);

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
        pref_window.on_opening_name_selected(move |idx| {
            let update = match idx {
                0 => Some(PreferenceUpdate::OpeningName {
                    show: true,
                    position: Some(OpeningNamePosition::AboveMoves),
                }),
                1 => Some(PreferenceUpdate::OpeningName {
                    show: true,
                    position: Some(OpeningNamePosition::BelowMoves),
                }),
                2 => Some(PreferenceUpdate::OpeningName {
                    show: false,
                    position: None,
                }),
                _ => None,
            };
            if let Some(update) = update {
                dispatch_pref(update, &main_weak, &controller);
            }
        });
    }

    {
        let main_weak = main_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_scroll_wheel_navigation_toggled(move |enabled| {
            dispatch_pref(
                PreferenceUpdate::ScrollWheelNavigation(enabled),
                &main_weak,
                &controller,
            );
        });
    }

    {
        let main_weak = main_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_fast_image_paste_toggled(move |enabled| {
            dispatch_pref(
                PreferenceUpdate::FastImagePaste(enabled),
                &main_weak,
                &controller,
            );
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

    {
        let main_weak = main_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_move_animation_selected(move |idx| {
            if let Some(&anim) = usize::try_from(idx)
                .ok()
                .and_then(|i| MoveAnimation::ALL.get(i))
            {
                dispatch_pref(
                    PreferenceUpdate::MoveAnimation(anim),
                    &main_weak,
                    &controller,
                );
            }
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
            let changed = ctrl.selected_engine_pref_id.as_deref() != Some(id.as_str());
            ctrl.selected_engine_pref_id = Some(id.to_string());
            if changed {
                ctrl.uci_option_filter.clear();
                ctrl.uci_option_modified_only = false;
            }
            if let Some(pref) = pref_weak.upgrade() {
                ctrl.sync_engine_preferences(&pref, true);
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
            let (profile, default_val, lo, hi) = {
                let ctrl = controller.borrow();
                let Some(profile) = ctrl.selected_engine_profile() else {
                    return;
                };
                let (def, lo, hi) = ctrl.spin_bounds_for(&profile, "Threads", 1, 512);
                (profile, def, lo, hi)
            };
            let current = uci_option_i64(&profile.uci_options, "Threads");
            let value = match current {
                Some(n) => {
                    let next = n.saturating_add(i64::from(delta));
                    if next < lo {
                        None
                    } else {
                        Some(UciOptionValue::Int(next.clamp(lo, hi)))
                    }
                }
                None => {
                    if delta > 0 {
                        let base = default_val.unwrap_or(lo);
                        let next = if default_val.is_some() {
                            base.saturating_add(1).clamp(lo, hi)
                        } else {
                            lo
                        };
                        Some(UciOptionValue::Int(next))
                    } else if let Some(def) = default_val
                        && def > lo
                    {
                        Some(UciOptionValue::Int(def - 1))
                    } else {
                        None
                    }
                }
            };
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
        let pref_weak = pref_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_engine_threads_submitted(move |text| {
            let (profile, lo, hi) = {
                let ctrl = controller.borrow();
                let Some(profile) = ctrl.selected_engine_profile() else {
                    return;
                };
                let (_, lo, hi) = ctrl.spin_bounds_for(&profile, "Threads", 1, 512);
                (profile, lo, hi)
            };
            match parse_spin_input(text.as_str(), Some(lo), Some(hi), false) {
                Ok(parsed) => {
                    let value = parsed.map(UciOptionValue::Int);
                    let prev = find_uci_option(&profile.uci_options, "Threads").cloned();
                    if prev != value {
                        dispatch_pref(
                            PreferenceUpdate::SetEngineUciOption {
                                profile_id: profile.id,
                                name: "Threads".to_owned(),
                                value,
                            },
                            &main_weak,
                            &controller,
                        );
                    } else if let Some(pref) = pref_weak.upgrade() {
                        controller
                            .borrow_mut()
                            .sync_engine_preferences(&pref, false);
                    }
                }
                Err(_) => {
                    if let Some(pref) = pref_weak.upgrade() {
                        controller
                            .borrow_mut()
                            .sync_engine_preferences(&pref, false);
                    }
                }
            }
        });
    }

    {
        let main_weak = main_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_engine_step_hash(move |delta| {
            let (profile, lo, hi) = {
                let ctrl = controller.borrow();
                let Some(profile) = ctrl.selected_engine_profile() else {
                    return;
                };
                let (_, lo, hi) = ctrl.spin_bounds_for(&profile, "Hash", 1, 65536);
                (profile, lo, hi)
            };
            let current = uci_option_i64(&profile.uci_options, "Hash");
            let value =
                step_hash_mb_bounded(current, delta, Some(lo), Some(hi)).map(UciOptionValue::Int);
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
        let pref_weak = pref_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_engine_hash_submitted(move |text| {
            let (profile, lo, hi) = {
                let ctrl = controller.borrow();
                let Some(profile) = ctrl.selected_engine_profile() else {
                    return;
                };
                let (_, lo, hi) = ctrl.spin_bounds_for(&profile, "Hash", 1, 65536);
                (profile, lo, hi)
            };
            match parse_spin_input(text.as_str(), Some(lo), Some(hi), true) {
                Ok(parsed) => {
                    let value = parsed.map(UciOptionValue::Int);
                    let prev = find_uci_option(&profile.uci_options, "Hash").cloned();
                    if prev != value {
                        dispatch_pref(
                            PreferenceUpdate::SetEngineUciOption {
                                profile_id: profile.id,
                                name: "Hash".to_owned(),
                                value,
                            },
                            &main_weak,
                            &controller,
                        );
                    } else if let Some(pref) = pref_weak.upgrade() {
                        controller
                            .borrow_mut()
                            .sync_engine_preferences(&pref, false);
                    }
                }
                Err(_) => {
                    if let Some(pref) = pref_weak.upgrade() {
                        controller
                            .borrow_mut()
                            .sync_engine_preferences(&pref, false);
                    }
                }
            }
        });
    }

    {
        let main_weak = main_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_engine_step_multipv(move |delta| {
            let (profile, default_val, lo, hi) = {
                let ctrl = controller.borrow();
                let Some(profile) = ctrl.selected_engine_profile() else {
                    return;
                };
                let (def, lo, hi) = ctrl.spin_bounds_for(&profile, "MultiPV", 1, 256);
                let nib = ctrl
                    .discovered_identity_for_profile(&profile)
                    .and_then(|id| nibbler_default_for_option(&id, &profile, "MultiPV"))
                    .and_then(|s| s.parse::<i64>().ok());
                (profile, nib.or(def), lo, hi)
            };
            let current = uci_option_i64(&profile.uci_options, "MultiPV");
            let value = match current {
                Some(n) => {
                    let next = n.saturating_add(i64::from(delta));
                    if next < lo {
                        None
                    } else {
                        Some(UciOptionValue::Int(next.clamp(lo, hi)))
                    }
                }
                None => {
                    if delta > 0 {
                        let base = default_val.unwrap_or(0);
                        Some(UciOptionValue::Int(base.saturating_add(1).clamp(lo, hi)))
                    } else if let Some(def) = default_val
                        && def > lo
                    {
                        Some(UciOptionValue::Int(def - 1))
                    } else {
                        None
                    }
                }
            };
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
        let pref_weak = pref_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_engine_multipv_submitted(move |text| {
            let (profile, lo, hi) = {
                let ctrl = controller.borrow();
                let Some(profile) = ctrl.selected_engine_profile() else {
                    return;
                };
                let (_, lo, hi) = ctrl.spin_bounds_for(&profile, "MultiPV", 1, 256);
                (profile, lo, hi)
            };
            match parse_spin_input(text.as_str(), Some(lo), Some(hi), false) {
                Ok(parsed) => {
                    let value = parsed.map(UciOptionValue::Int);
                    let prev = find_uci_option(&profile.uci_options, "MultiPV").cloned();
                    if prev != value {
                        dispatch_pref(
                            PreferenceUpdate::SetEngineUciOption {
                                profile_id: profile.id,
                                name: "MultiPV".to_owned(),
                                value,
                            },
                            &main_weak,
                            &controller,
                        );
                    } else if let Some(pref) = pref_weak.upgrade() {
                        controller
                            .borrow_mut()
                            .sync_engine_preferences(&pref, false);
                    }
                }
                Err(_) => {
                    if let Some(pref) = pref_weak.upgrade() {
                        controller
                            .borrow_mut()
                            .sync_engine_preferences(&pref, false);
                    }
                }
            }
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

    // --- Dynamic UCI options callbacks (M5.5) ---
    {
        let pref_weak = pref_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_engine_uci_requery_requested(move || {
            let mut ctrl = controller.borrow_mut();
            if let Some(profile) = ctrl.selected_engine_profile() {
                let key = EngineProbeKey::from_profile(&profile);
                ctrl.probe_cache.remove(&key);
                if let Some(pref) = pref_weak.upgrade() {
                    ctrl.sync_engine_preferences(&pref, true);
                }
            }
        });
    }

    {
        let pref_weak = pref_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_engine_uci_filter_changed(move |text| {
            let mut ctrl = controller.borrow_mut();
            ctrl.uci_option_filter = text.to_string();
            if let Some(profile) = ctrl.selected_engine_profile()
                && let Some(pref) = pref_weak.upgrade()
            {
                ctrl.sync_uci_options_list(&pref, &profile, false);
            }
        });
    }

    {
        let pref_weak = pref_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_engine_uci_modified_only_toggled(move |only| {
            let mut ctrl = controller.borrow_mut();
            ctrl.uci_option_modified_only = only;
            if let Some(profile) = ctrl.selected_engine_profile()
                && let Some(pref) = pref_weak.upgrade()
            {
                ctrl.sync_uci_options_list(&pref, &profile, false);
            }
        });
    }

    {
        let main_weak = main_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_engine_uci_reset_all_requested(move || {
            let Some(profile) = controller.borrow().selected_engine_profile() else {
                return;
            };
            dispatch_pref(
                PreferenceUpdate::ResetEngineUciOptions(profile.id),
                &main_weak,
                &controller,
            );
        });
    }

    {
        let main_weak = main_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_engine_uci_check_toggled(move |name, checked| {
            let (profile, normalized) = {
                let ctrl = controller.borrow();
                let Some(profile) = ctrl.selected_engine_profile() else {
                    return;
                };
                let value = match ctrl
                    .discovered_identity_for_profile(&profile)
                    .and_then(|id| {
                        let nib = nibbler_default_for_option(&id, &profile, name.as_str());
                        id.option(name.as_str()).cloned().map(|opt| (opt, nib))
                    }) {
                    Some((opt, nib)) => normalize_uci_option_override(
                        &opt,
                        nib.as_deref(),
                        Some(UciOptionValue::Bool(checked)),
                    ),
                    None => Some(UciOptionValue::Bool(checked)),
                };
                (profile, value)
            };
            dispatch_pref(
                PreferenceUpdate::SetEngineUciOption {
                    profile_id: profile.id,
                    name: name.to_string(),
                    value: normalized,
                },
                &main_weak,
                &controller,
            );
        });
    }

    {
        let main_weak = main_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_engine_uci_spin_stepped(move |name, delta| {
            let (profile, normalized) = {
                let ctrl = controller.borrow();
                let Some(profile) = ctrl.selected_engine_profile() else {
                    return;
                };
                let identity = ctrl.discovered_identity_for_profile(&profile);
                let opt = identity
                    .as_ref()
                    .and_then(|id| id.option(name.as_str()))
                    .cloned();
                let nib = identity
                    .as_ref()
                    .and_then(|id| nibbler_default_for_option(id, &profile, name.as_str()));
                let (default_val, min, max) = match opt.as_ref().map(|o| &o.kind) {
                    Some(UciOptionKind::Spin { default, min, max }) => (*default, *min, *max),
                    _ => (None, None, None),
                };
                let nib_int = nib.as_deref().and_then(|s| s.parse::<i64>().ok());
                let current = uci_option_i64(&profile.uci_options, name.as_str())
                    .or(nib_int)
                    .or(default_val)
                    .or(min)
                    .unwrap_or(0);
                let mut next = current.saturating_add(i64::from(delta));
                if let Some(lo) = min {
                    next = next.max(lo);
                }
                if let Some(hi) = max {
                    next = next.min(hi);
                }
                let candidate = Some(UciOptionValue::Int(next));
                let normalized = match opt {
                    Some(opt) => normalize_uci_option_override(&opt, nib.as_deref(), candidate),
                    None => candidate,
                };
                (profile, normalized)
            };
            dispatch_pref(
                PreferenceUpdate::SetEngineUciOption {
                    profile_id: profile.id,
                    name: name.to_string(),
                    value: normalized,
                },
                &main_weak,
                &controller,
            );
        });
    }

    {
        let main_weak = main_window.as_weak();
        let pref_weak = pref_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_engine_uci_spin_submitted(move |name, text| {
            let (profile, opt, nib) = {
                let ctrl = controller.borrow();
                let Some(profile) = ctrl.selected_engine_profile() else {
                    return;
                };
                let identity = ctrl.discovered_identity_for_profile(&profile);
                let opt = identity
                    .as_ref()
                    .and_then(|id| id.option(name.as_str()))
                    .cloned();
                let nib = identity
                    .as_ref()
                    .and_then(|id| nibbler_default_for_option(id, &profile, name.as_str()));
                (profile, opt, nib)
            };
            let (min, max) = match opt.as_ref().map(|o| &o.kind) {
                Some(UciOptionKind::Spin { min, max, .. }) => (*min, *max),
                _ => (None, None),
            };
            let allow_mb = name.as_str().eq_ignore_ascii_case("Hash");
            match parse_spin_input(text.as_str(), min, max, allow_mb) {
                Ok(parsed) => {
                    let candidate = parsed.map(UciOptionValue::Int);
                    let normalized = match opt {
                        Some(opt) => normalize_uci_option_override(&opt, nib.as_deref(), candidate),
                        None => candidate,
                    };
                    let prev = find_uci_option(&profile.uci_options, name.as_str()).cloned();
                    if prev != normalized {
                        dispatch_pref(
                            PreferenceUpdate::SetEngineUciOption {
                                profile_id: profile.id,
                                name: name.to_string(),
                                value: normalized,
                            },
                            &main_weak,
                            &controller,
                        );
                    }
                    if let Some(pref) = pref_weak.upgrade() {
                        let mut ctrl = controller.borrow_mut();
                        if let Some(latest) = ctrl.selected_engine_profile() {
                            ctrl.sync_uci_options_list(&pref, &latest, true);
                        }
                    }
                }
                Err(_) => {
                    if let Some(pref) = pref_weak.upgrade() {
                        let mut ctrl = controller.borrow_mut();
                        if let Some(latest) = ctrl.selected_engine_profile() {
                            ctrl.sync_uci_options_list(&pref, &latest, true);
                        }
                    }
                }
            }
        });
    }

    {
        let main_weak = main_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_engine_uci_combo_selected(move |name, val| {
            let (profile, normalized) = {
                let ctrl = controller.borrow();
                let Some(profile) = ctrl.selected_engine_profile() else {
                    return;
                };
                let identity = ctrl.discovered_identity_for_profile(&profile);
                let opt = identity
                    .as_ref()
                    .and_then(|id| id.option(name.as_str()))
                    .cloned();
                let nib = identity
                    .as_ref()
                    .and_then(|id| nibbler_default_for_option(id, &profile, name.as_str()));
                let candidate = Some(UciOptionValue::String(val.to_string()));
                let normalized = match opt {
                    Some(opt) => normalize_uci_option_override(&opt, nib.as_deref(), candidate),
                    None => candidate,
                };
                (profile, normalized)
            };
            dispatch_pref(
                PreferenceUpdate::SetEngineUciOption {
                    profile_id: profile.id,
                    name: name.to_string(),
                    value: normalized,
                },
                &main_weak,
                &controller,
            );
        });
    }

    {
        let main_weak = main_window.as_weak();
        let pref_weak = pref_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_engine_uci_string_submitted(move |name, text| {
            let (profile, normalized) = {
                let ctrl = controller.borrow();
                let Some(profile) = ctrl.selected_engine_profile() else {
                    return;
                };
                let identity = ctrl.discovered_identity_for_profile(&profile);
                let opt = identity
                    .as_ref()
                    .and_then(|id| id.option(name.as_str()))
                    .cloned();
                let nib = identity
                    .as_ref()
                    .and_then(|id| nibbler_default_for_option(id, &profile, name.as_str()));
                let trimmed = text.trim();
                let candidate =
                    (!trimmed.is_empty()).then(|| UciOptionValue::String(trimmed.to_owned()));
                let normalized = match opt {
                    Some(opt) => normalize_uci_option_override(&opt, nib.as_deref(), candidate),
                    None => candidate,
                };
                (profile, normalized)
            };
            let prev = find_uci_option(&profile.uci_options, name.as_str()).cloned();
            if prev != normalized {
                dispatch_pref(
                    PreferenceUpdate::SetEngineUciOption {
                        profile_id: profile.id,
                        name: name.to_string(),
                        value: normalized,
                    },
                    &main_weak,
                    &controller,
                );
            }
            if let Some(pref) = pref_weak.upgrade() {
                let mut ctrl = controller.borrow_mut();
                if let Some(latest) = ctrl.selected_engine_profile() {
                    ctrl.sync_uci_options_list(&pref, &latest, true);
                }
            }
        });
    }

    {
        let main_weak = main_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_engine_uci_button_pressed(move |name| {
            let Some(profile) = controller.borrow().selected_engine_profile() else {
                return;
            };
            if let Some(win) = main_weak.upgrade() {
                controller.borrow_mut().dispatch(
                    &win,
                    Action::PressEngineButton {
                        profile_id: profile.id,
                        name: name.to_string(),
                    },
                );
            }
        });
    }

    {
        let main_weak = main_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_engine_uci_option_reset(move |name| {
            let Some(profile) = controller.borrow().selected_engine_profile() else {
                return;
            };
            dispatch_pref(
                PreferenceUpdate::SetEngineUciOption {
                    profile_id: profile.id,
                    name: name.to_string(),
                    value: None,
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
        pref_window.on_arrow_style_selected(move |idx| {
            if let Some(&style) = usize::try_from(idx)
                .ok()
                .and_then(|i| ArrowStyle::ALL.get(i))
            {
                dispatch_pref(PreferenceUpdate::ArrowStyle(style), &main_weak, &controller);
            }
        });
    }

    {
        let main_weak = main_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_knight_arrows_selected(move |idx| {
            if let Some(&knight) = usize::try_from(idx)
                .ok()
                .and_then(|i| KnightArrowStyle::ALL.get(i))
            {
                dispatch_pref(
                    PreferenceUpdate::KnightArrows(knight),
                    &main_weak,
                    &controller,
                );
            }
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
        let pref_weak = pref_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_good_loss_submitted(move |text| {
            if let Some(val) = parse_loss_input(text.as_str()) {
                let current = controller.borrow().config.config().analysis.arrow_good_loss;
                if (current - val).abs() > 1e-6 {
                    dispatch_pref(
                        PreferenceUpdate::ArrowGoodLoss(val),
                        &main_weak,
                        &controller,
                    );
                    return;
                }
            }
            if let Some(pref) = pref_weak.upgrade() {
                controller
                    .borrow_mut()
                    .sync_preferences(&pref, false, false);
            }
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
        let pref_weak = pref_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_bad_loss_submitted(move |text| {
            if let Some(val) = parse_loss_input(text.as_str()) {
                let current = controller.borrow().config.config().analysis.arrow_bad_loss;
                if (current - val).abs() > 1e-6 {
                    dispatch_pref(PreferenceUpdate::ArrowBadLoss(val), &main_weak, &controller);
                    return;
                }
            }
            if let Some(pref) = pref_weak.upgrade() {
                controller
                    .borrow_mut()
                    .sync_preferences(&pref, false, false);
            }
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
        let pref_weak = pref_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_min_visit_submitted(move |text| {
            if let Some(val) = parse_visit_share_percent_input(text.as_str()) {
                let current = controller
                    .borrow()
                    .config
                    .config()
                    .analysis
                    .arrow_min_visit_share;
                if (current - val).abs() > 1e-6 {
                    dispatch_pref(
                        PreferenceUpdate::ArrowMinVisitShare(val),
                        &main_weak,
                        &controller,
                    );
                    return;
                }
            }
            if let Some(pref) = pref_weak.upgrade() {
                controller
                    .borrow_mut()
                    .sync_preferences(&pref, false, false);
            }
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
        let controller = Rc::clone(&controller);
        pref_window.on_shortcut_record_toggled(move |action_id| {
            let mut ctrl = controller.borrow_mut();
            let id = action_id.to_string();
            if ctrl.shortcut_recording_id.as_deref() == Some(id.as_str()) {
                ctrl.shortcut_recording_id = None;
            } else {
                ctrl.shortcut_recording_id = Some(id);
                ctrl.shortcut_notice = None;
            }
            if let Some(pref) = pref_weak.upgrade() {
                ctrl.sync_shortcuts_preferences(&pref);
            }
        });
    }

    {
        let pref_weak = pref_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_shortcut_record_cancelled(move || {
            let mut ctrl = controller.borrow_mut();
            ctrl.shortcut_recording_id = None;
            if let Some(pref) = pref_weak.upgrade() {
                ctrl.sync_shortcuts_preferences(&pref);
            }
        });
    }

    {
        let main_weak = main_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_shortcut_key_recorded(move |action_id, text, ctrl_mod, meta, alt, shift| {
            let Some(key) = slint_text_to_key(text.as_str(), ctrl_mod || meta) else {
                return;
            };
            let chord = KeyChord::new(Modifiers::from_host_raw(ctrl_mod, meta, alt, shift), key);
            dispatch_pref(
                PreferenceUpdate::SetShortcut {
                    action_id: action_id.to_string(),
                    chord: Some(chord),
                },
                &main_weak,
                &controller,
            );
        });
    }

    {
        let main_weak = main_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_shortcut_cleared(move |action_id| {
            dispatch_pref(
                PreferenceUpdate::SetShortcut {
                    action_id: action_id.to_string(),
                    chord: None,
                },
                &main_weak,
                &controller,
            );
        });
    }

    {
        let main_weak = main_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_shortcut_reset(move |action_id| {
            dispatch_pref(
                PreferenceUpdate::ResetShortcut(action_id.to_string()),
                &main_weak,
                &controller,
            );
        });
    }

    {
        let main_weak = main_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_shortcuts_reset_all(move || {
            dispatch_pref(PreferenceUpdate::ResetAllShortcuts, &main_weak, &controller);
        });
    }

    {
        let pref_weak = pref_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_close_requested(move || {
            let mut ctrl = controller.borrow_mut();
            ctrl.shortcut_recording_id = None;
            if let Some(pref) = pref_weak.upgrade() {
                ctrl.sync_shortcuts_preferences(&pref);
                let _ = pref.hide();
            }
        });
    }

    {
        let pref_weak = pref_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.window().on_close_requested(move || {
            let mut ctrl = controller.borrow_mut();
            ctrl.shortcut_recording_id = None;
            if let Some(pref) = pref_weak.upgrade() {
                ctrl.sync_shortcuts_preferences(&pref);
            }
            slint::CloseRequestResponse::HideWindow
        });
    }
}

#[cfg(test)]
fn wire_engine_log_callbacks(
    main_window: &MainWindow,
    log_window: &EngineLogWindow,
    controller: Rc<RefCell<UiController>>,
) {
    let mut ctrl = controller.borrow_mut();
    wire_engine_log_callbacks_borrowed(main_window, log_window, &mut ctrl, Rc::clone(&controller));
}

fn wire_engine_log_callbacks_borrowed(
    main_window: &MainWindow,
    log_window: &EngineLogWindow,
    ctrl: &mut UiController,
    controller: Rc<RefCell<UiController>>,
) {
    ctrl.set_engine_log_window(log_window);

    {
        let main_weak = main_window.as_weak();
        let controller = Rc::clone(&controller);
        log_window.on_capture_toggled(move || {
            if let Some(main_win) = main_weak.upgrade() {
                controller
                    .borrow_mut()
                    .dispatch(&main_win, Action::ToggleEngineIoLog);
            }
        });
    }

    {
        let log_weak = log_window.as_weak();
        let controller = Rc::clone(&controller);
        log_window.on_filter_selected(move |index| {
            let Some(filter) = EngineLogFilter::from_index(index) else {
                return;
            };
            let mut ctrl = controller.borrow_mut();
            ctrl.engine_io_log.filter = filter;
            if let Some(log_win) = log_weak.upgrade() {
                log_win.set_copy_notice(SharedString::new());
                ctrl.populate_engine_log_window(&log_win, false, false);
            }
        });
    }

    {
        let log_weak = log_window.as_weak();
        let controller = Rc::clone(&controller);
        log_window.on_hide_info_toggled(move || {
            let mut ctrl = controller.borrow_mut();
            ctrl.engine_io_log.hide_info = !ctrl.engine_io_log.hide_info;
            if let Some(log_win) = log_weak.upgrade() {
                log_win.set_copy_notice(SharedString::new());
                ctrl.populate_engine_log_window(&log_win, false, false);
            }
        });
    }

    {
        let log_weak = log_window.as_weak();
        let controller = Rc::clone(&controller);
        log_window.on_auto_scroll_toggled(move || {
            let mut ctrl = controller.borrow_mut();
            let auto_scroll = !ctrl.engine_io_log.auto_scroll;
            ctrl.engine_io_log.auto_scroll = auto_scroll;
            if let Some(log_win) = log_weak.upgrade() {
                ctrl.populate_engine_log_window(&log_win, false, auto_scroll);
            }
        });
    }

    {
        let log_weak = log_window.as_weak();
        let controller = Rc::clone(&controller);
        log_window.on_copy_requested(move || {
            let Some(log_win) = log_weak.upgrade() else {
                return;
            };
            let mut ctrl = controller.borrow_mut();
            let text = ctrl.engine_io_log.export_filtered_text();
            let count = ctrl.engine_io_log.filtered_entries().count();
            if count == 0 {
                log_win.set_copy_notice(SharedString::from("Nothing to copy"));
                return;
            }
            match ctrl.clipboard.set_text(&text) {
                Ok(()) => {
                    log_win.set_copy_notice(SharedString::from(format!("Copied {count} lines")));
                }
                Err(err) => {
                    eprintln!("luft: {err:#}");
                    log_win.set_copy_notice(SharedString::from("Failed to copy to clipboard"));
                }
            }
        });
    }

    {
        let log_weak = log_window.as_weak();
        let controller = Rc::clone(&controller);
        log_window.on_copy_line_requested(move |line| {
            let Some(log_win) = log_weak.upgrade() else {
                return;
            };
            let mut ctrl = controller.borrow_mut();
            match ctrl.clipboard.set_text(line.as_str()) {
                Ok(()) => {
                    log_win.set_copy_notice(SharedString::from("Copied line"));
                }
                Err(err) => {
                    eprintln!("luft: {err:#}");
                    log_win.set_copy_notice(SharedString::from("Failed to copy to clipboard"));
                }
            }
        });
    }

    {
        let log_weak = log_window.as_weak();
        let controller = Rc::clone(&controller);
        log_window.on_clear_requested(move || {
            let mut ctrl = controller.borrow_mut();
            ctrl.engine_io_log.clear();
            if let Some(log_win) = log_weak.upgrade() {
                log_win.set_copy_notice(SharedString::new());
                ctrl.populate_engine_log_window(&log_win, false, false);
            }
        });
    }

    {
        let log_weak = log_window.as_weak();
        let controller = Rc::clone(&controller);
        log_window.on_close_requested(move || {
            controller.borrow_mut().engine_log_visible = false;
            if let Some(log_win) = log_weak.upgrade() {
                let _ = log_win.hide();
            }
        });
    }

    {
        let controller = Rc::clone(&controller);
        log_window.window().on_close_requested(move || {
            controller.borrow_mut().engine_log_visible = false;
            slint::CloseRequestResponse::HideWindow
        });
    }
}

fn apply_saved_window_geometry(window: &MainWindow, geometry: WindowConfig) {
    let (width, height) = geometry.effective_size();
    window.set_initial_width(width as f32);
    window.set_initial_height(height as f32);
    window
        .window()
        .set_size(slint::LogicalSize::new(width as f32, height as f32));
    if geometry.maximized {
        window.window().set_maximized(true);
    }
}

#[cfg(test)]
fn wire_board_editor_callbacks(
    main_window: &MainWindow,
    editor_window: &BoardEditorWindow,
    controller: Rc<RefCell<UiController>>,
) {
    let mut ctrl = controller.borrow_mut();
    wire_board_editor_callbacks_borrowed(
        main_window,
        editor_window,
        &mut ctrl,
        Rc::clone(&controller),
    );
}

fn wire_board_editor_callbacks_borrowed(
    main_window: &MainWindow,
    editor_window: &BoardEditorWindow,
    ctrl: &mut UiController,
    controller: Rc<RefCell<UiController>>,
) {
    ctrl.set_board_editor_window(editor_window);

    {
        let editor_weak = editor_window.as_weak();
        let controller = Rc::clone(&controller);
        editor_window.on_palette_pointer_down(move |code, nx, ny| {
            let Some(piece) = piece_from_asset_code(code.as_str()) else {
                return;
            };
            let mut ctrl = controller.borrow_mut();
            ctrl.board_editor_state.palette_pointer_down(piece, nx, ny);
            if let Some(win) = editor_weak.upgrade() {
                ctrl.sync_board_editor_tools(&win);
            }
        });
    }

    {
        let editor_weak = editor_window.as_weak();
        let controller = Rc::clone(&controller);
        editor_window.on_board_left_down(move |nx, ny| {
            let mut ctrl = controller.borrow_mut();
            let changed = ctrl.board_editor_state.board_left_down(nx, ny);
            if changed && let Some(win) = editor_weak.upgrade() {
                ctrl.sync_board_editor_board(&win);
                ctrl.sync_board_editor_metadata(&win);
                ctrl.sync_board_editor_vision(&win);
            }
        });
    }

    {
        let editor_weak = editor_window.as_weak();
        let controller = Rc::clone(&controller);
        editor_window.on_board_right_down(move |nx, ny| {
            let mut ctrl = controller.borrow_mut();
            let update = ctrl.board_editor_state.board_right_down(nx, ny);
            if let Some(win) = editor_weak.upgrade() {
                if update.board_changed {
                    ctrl.sync_board_editor_board(&win);
                }
                if update.ghost_changed {
                    ctrl.sync_board_editor_drag(&win);
                }
                if update.metadata_changed {
                    ctrl.sync_board_editor_metadata(&win);
                    ctrl.sync_board_editor_vision(&win);
                }
            }
        });
    }

    {
        let editor_weak = editor_window.as_weak();
        let controller = Rc::clone(&controller);
        editor_window.on_pointer_move(move |nx, ny| {
            let mut ctrl = controller.borrow_mut();
            let update = ctrl.board_editor_state.pointer_move(nx, ny);
            if let Some(win) = editor_weak.upgrade() {
                if update.board_changed {
                    ctrl.sync_board_editor_board(&win);
                }
                if update.ghost_changed {
                    ctrl.sync_board_editor_drag(&win);
                }
            }
        });
    }

    {
        let editor_weak = editor_window.as_weak();
        let controller = Rc::clone(&controller);
        editor_window.on_pointer_up(move |nx, ny| {
            let mut ctrl = controller.borrow_mut();
            let update = ctrl.board_editor_state.pointer_up(nx, ny);
            if let Some(win) = editor_weak.upgrade() {
                if update.board_changed {
                    ctrl.sync_board_editor_board(&win);
                }
                if update.ghost_changed {
                    ctrl.sync_board_editor_drag(&win);
                }
                if update.metadata_changed {
                    ctrl.sync_board_editor_metadata(&win);
                    ctrl.sync_board_editor_vision(&win);
                }
            }
        });
    }

    {
        let editor_weak = editor_window.as_weak();
        let controller = Rc::clone(&controller);
        editor_window.on_pointer_cancel(move || {
            let mut ctrl = controller.borrow_mut();
            let update = ctrl.board_editor_state.pointer_cancel();
            if let Some(win) = editor_weak.upgrade() {
                if update.board_changed {
                    ctrl.sync_board_editor_board(&win);
                }
                if update.ghost_changed {
                    ctrl.sync_board_editor_drag(&win);
                }
            }
        });
    }

    {
        let editor_weak = editor_window.as_weak();
        let controller = Rc::clone(&controller);
        editor_window.on_select_pointer_tool(move || {
            let mut ctrl = controller.borrow_mut();
            ctrl.board_editor_state.select_tool(EditorTool::Pointer);
            if let Some(win) = editor_weak.upgrade() {
                ctrl.sync_board_editor_tools(&win);
                ctrl.sync_board_editor_drag(&win);
            }
        });
    }

    {
        let editor_weak = editor_window.as_weak();
        let controller = Rc::clone(&controller);
        editor_window.on_select_trash_tool(move || {
            let mut ctrl = controller.borrow_mut();
            ctrl.board_editor_state.select_tool(EditorTool::Trash);
            if let Some(win) = editor_weak.upgrade() {
                ctrl.sync_board_editor_tools(&win);
                ctrl.sync_board_editor_drag(&win);
            }
        });
    }

    {
        let editor_weak = editor_window.as_weak();
        let controller = Rc::clone(&controller);
        editor_window.on_start_position_requested(move || {
            let mut ctrl = controller.borrow_mut();
            ctrl.board_editor_state.reset_startpos();
            ctrl.refresh_board_editor_vision_images();
            if let Some(win) = editor_weak.upgrade() {
                ctrl.sync_board_editor_board(&win);
                ctrl.sync_board_editor_drag(&win);
                ctrl.sync_board_editor_metadata(&win);
                ctrl.sync_board_editor_vision(&win);
            }
        });
    }

    {
        let editor_weak = editor_window.as_weak();
        let controller = Rc::clone(&controller);
        editor_window.on_clear_board_requested(move || {
            let mut ctrl = controller.borrow_mut();
            ctrl.board_editor_state.clear_board();
            ctrl.refresh_board_editor_vision_images();
            if let Some(win) = editor_weak.upgrade() {
                ctrl.sync_board_editor_board(&win);
                ctrl.sync_board_editor_drag(&win);
                ctrl.sync_board_editor_metadata(&win);
                ctrl.sync_board_editor_vision(&win);
            }
        });
    }

    {
        let editor_weak = editor_window.as_weak();
        let controller = Rc::clone(&controller);
        editor_window.on_current_board_requested(move || {
            let mut ctrl = controller.borrow_mut();
            let current = ctrl.state.current_position().clone();
            ctrl.board_editor_state.load_position(&current);
            ctrl.refresh_board_editor_vision_images();
            if let Some(win) = editor_weak.upgrade() {
                ctrl.sync_board_editor_board(&win);
                ctrl.sync_board_editor_drag(&win);
                ctrl.sync_board_editor_metadata(&win);
                ctrl.sync_board_editor_vision(&win);
            }
        });
    }

    {
        let editor_weak = editor_window.as_weak();
        let controller = Rc::clone(&controller);
        editor_window.on_flip_requested(move || {
            let mut ctrl = controller.borrow_mut();
            ctrl.board_editor_state.flip();
            if let Some(win) = editor_weak.upgrade() {
                ctrl.sync_board_editor_board(&win);
                ctrl.sync_board_editor_tools(&win);
                ctrl.sync_board_editor_drag(&win);
            }
        });
    }

    {
        let editor_weak = editor_window.as_weak();
        let controller = Rc::clone(&controller);
        editor_window.on_turn_changed(move |is_white| {
            let mut ctrl = controller.borrow_mut();
            let turn = if is_white { Color::White } else { Color::Black };
            ctrl.board_editor_state.set_turn(turn);
            if let Some(win) = editor_weak.upgrade() {
                ctrl.sync_board_editor_metadata(&win);
            }
        });
    }

    {
        let editor_weak = editor_window.as_weak();
        let controller = Rc::clone(&controller);
        editor_window.on_castling_mode_changed(move |is_chess960| {
            let mut ctrl = controller.borrow_mut();
            let mode = if is_chess960 {
                CastlingMode::Chess960
            } else {
                CastlingMode::Standard
            };
            ctrl.board_editor_state.set_castling_mode(mode);
            if let Some(win) = editor_weak.upgrade() {
                ctrl.sync_board_editor_metadata(&win);
            }
        });
    }

    {
        let editor_weak = editor_window.as_weak();
        let controller = Rc::clone(&controller);
        editor_window.on_random_chess960_requested(move || {
            let mut ctrl = controller.borrow_mut();
            ctrl.board_editor_state.load_random_chess960();
            ctrl.refresh_board_editor_vision_images();
            if let Some(win) = editor_weak.upgrade() {
                ctrl.sync_board_editor_board(&win);
                ctrl.sync_board_editor_drag(&win);
                ctrl.sync_board_editor_metadata(&win);
                ctrl.sync_board_editor_vision(&win);
            }
        });
    }

    {
        let editor_weak = editor_window.as_weak();
        let controller = Rc::clone(&controller);
        editor_window.on_sp_edited(move |text| {
            let mut ctrl = controller.borrow_mut();
            let board_changed = ctrl.board_editor_state.set_chess960_sp_input(text.as_str());
            if board_changed {
                ctrl.refresh_board_editor_vision_images();
            }
            if let Some(win) = editor_weak.upgrade() {
                if board_changed {
                    ctrl.sync_board_editor_board(&win);
                    ctrl.sync_board_editor_drag(&win);
                    ctrl.sync_board_editor_vision(&win);
                }
                ctrl.sync_board_editor_metadata(&win);
            }
        });
    }

    {
        let editor_weak = editor_window.as_weak();
        let controller = Rc::clone(&controller);
        editor_window.on_sp_committed(move || {
            let mut ctrl = controller.borrow_mut();
            ctrl.board_editor_state.commit_chess960_sp_input();
            if let Some(win) = editor_weak.upgrade() {
                ctrl.sync_board_editor_metadata(&win);
            }
        });
    }

    {
        let editor_weak = editor_window.as_weak();
        let controller = Rc::clone(&controller);
        editor_window.on_castling_toggled(move |is_white, rook_square, enabled| {
            let mut ctrl = controller.borrow_mut();
            ctrl.board_editor_state.set_castling_right_by_name(
                is_white,
                rook_square.as_str(),
                enabled,
            );
            if let Some(win) = editor_weak.upgrade() {
                ctrl.sync_board_editor_metadata(&win);
            }
        });
    }

    {
        let editor_weak = editor_window.as_weak();
        let controller = Rc::clone(&controller);
        editor_window.on_ep_selected(move |choice| {
            let mut ctrl = controller.borrow_mut();
            ctrl.board_editor_state.set_ep_choice(choice.as_str());
            if let Some(win) = editor_weak.upgrade() {
                ctrl.sync_board_editor_metadata(&win);
            }
        });
    }

    {
        let editor_weak = editor_window.as_weak();
        let controller = Rc::clone(&controller);
        editor_window.on_halfmoves_stepped(move |delta| {
            let mut ctrl = controller.borrow_mut();
            ctrl.board_editor_state.step_halfmoves(delta);
            if let Some(win) = editor_weak.upgrade() {
                ctrl.sync_board_editor_metadata(&win);
            }
        });
    }

    {
        let editor_weak = editor_window.as_weak();
        let controller = Rc::clone(&controller);
        editor_window.on_halfmoves_edited(move |text| {
            let mut ctrl = controller.borrow_mut();
            ctrl.board_editor_state.set_halfmoves_input(text.as_str());
            if let Some(win) = editor_weak.upgrade() {
                ctrl.sync_board_editor_metadata(&win);
            }
        });
    }

    {
        let editor_weak = editor_window.as_weak();
        let controller = Rc::clone(&controller);
        editor_window.on_halfmoves_committed(move || {
            let mut ctrl = controller.borrow_mut();
            ctrl.board_editor_state.commit_halfmoves_input();
            if let Some(win) = editor_weak.upgrade() {
                ctrl.sync_board_editor_metadata(&win);
            }
        });
    }

    {
        let editor_weak = editor_window.as_weak();
        let controller = Rc::clone(&controller);
        editor_window.on_fullmoves_stepped(move |delta| {
            let mut ctrl = controller.borrow_mut();
            ctrl.board_editor_state.step_fullmoves(delta);
            if let Some(win) = editor_weak.upgrade() {
                ctrl.sync_board_editor_metadata(&win);
            }
        });
    }

    {
        let editor_weak = editor_window.as_weak();
        let controller = Rc::clone(&controller);
        editor_window.on_fullmoves_edited(move |text| {
            let mut ctrl = controller.borrow_mut();
            ctrl.board_editor_state.set_fullmoves_input(text.as_str());
            if let Some(win) = editor_weak.upgrade() {
                ctrl.sync_board_editor_metadata(&win);
            }
        });
    }

    {
        let editor_weak = editor_window.as_weak();
        let controller = Rc::clone(&controller);
        editor_window.on_fullmoves_committed(move || {
            let mut ctrl = controller.borrow_mut();
            ctrl.board_editor_state.commit_fullmoves_input();
            if let Some(win) = editor_weak.upgrade() {
                ctrl.sync_board_editor_metadata(&win);
            }
        });
    }

    {
        let editor_weak = editor_window.as_weak();
        let controller = Rc::clone(&controller);
        editor_window.on_fen_edited(move |text| {
            let mut ctrl = controller.borrow_mut();
            let board_changed = ctrl.board_editor_state.set_fen_input(text.as_str());
            if board_changed {
                ctrl.refresh_board_editor_vision_images();
            }
            if let Some(win) = editor_weak.upgrade() {
                if board_changed {
                    ctrl.sync_board_editor_board(&win);
                    ctrl.sync_board_editor_drag(&win);
                    ctrl.sync_board_editor_vision(&win);
                }
                ctrl.sync_board_editor_metadata(&win);
            }
        });
    }

    {
        let editor_weak = editor_window.as_weak();
        let controller = Rc::clone(&controller);
        editor_window.on_fen_committed(move || {
            let mut ctrl = controller.borrow_mut();
            ctrl.board_editor_state.commit_fen_input();
            if let Some(win) = editor_weak.upgrade() {
                ctrl.sync_board_editor_metadata(&win);
            }
        });
    }

    {
        let editor_weak = editor_window.as_weak();
        let controller = Rc::clone(&controller);
        editor_window.on_copy_fen_requested(move || {
            if let Some(win) = editor_weak.upgrade() {
                controller.borrow_mut().copy_board_editor_fen(&win);
            }
        });
    }

    {
        let main_weak = main_window.as_weak();
        let editor_weak = editor_window.as_weak();
        let controller = Rc::clone(&controller);
        editor_window.on_load_position_requested(move || {
            if let (Some(main_win), Some(editor_win)) = (main_weak.upgrade(), editor_weak.upgrade())
            {
                controller
                    .borrow_mut()
                    .commit_board_editor(&main_win, &editor_win, false);
            }
        });
    }

    {
        let main_weak = main_window.as_weak();
        let editor_weak = editor_window.as_weak();
        let controller = Rc::clone(&controller);
        editor_window.on_load_and_analyze_requested(move || {
            if let (Some(main_win), Some(editor_win)) = (main_weak.upgrade(), editor_weak.upgrade())
            {
                controller
                    .borrow_mut()
                    .commit_board_editor(&main_win, &editor_win, true);
            }
        });
    }

    {
        let editor_weak = editor_window.as_weak();
        let controller = Rc::clone(&controller);
        editor_window.on_rotate_180_requested(move || {
            let mut ctrl = controller.borrow_mut();
            ctrl.board_editor_state.rotate_180();
            if let Some(win) = editor_weak.upgrade() {
                ctrl.sync_board_editor_board(&win);
                ctrl.sync_board_editor_tools(&win);
                ctrl.sync_board_editor_drag(&win);
                ctrl.sync_board_editor_metadata(&win);
                ctrl.sync_board_editor_vision(&win);
            }
        });
    }

    {
        let editor_weak = editor_window.as_weak();
        let controller = Rc::clone(&controller);
        editor_window.on_adjust_crop_requested(move || {
            let mut ctrl = controller.borrow_mut();
            if ctrl.board_editor_state.open_crop_overlay() {
                ctrl.refresh_board_editor_vision_images();
                if let Some(win) = editor_weak.upgrade() {
                    ctrl.sync_board_editor_drag(&win);
                    ctrl.sync_board_editor_vision(&win);
                }
            }
        });
    }

    {
        let editor_weak = editor_window.as_weak();
        let controller = Rc::clone(&controller);
        editor_window.on_crop_pointer_down(move |nx, ny| {
            let mut ctrl = controller.borrow_mut();
            if ctrl.board_editor_state.crop_pointer_down(nx, ny)
                && let Some(win) = editor_weak.upgrade()
            {
                ctrl.sync_board_editor_vision(&win);
            }
        });
    }

    {
        let editor_weak = editor_window.as_weak();
        let controller = Rc::clone(&controller);
        editor_window.on_crop_pointer_move(move |nx, ny| {
            let mut ctrl = controller.borrow_mut();
            if ctrl.board_editor_state.crop_pointer_move(nx, ny)
                && let Some(win) = editor_weak.upgrade()
            {
                ctrl.sync_board_editor_vision(&win);
            }
        });
    }

    {
        let editor_weak = editor_window.as_weak();
        let controller = Rc::clone(&controller);
        editor_window.on_crop_pointer_up(move |nx, ny| {
            let mut ctrl = controller.borrow_mut();
            if ctrl.board_editor_state.crop_pointer_up(nx, ny)
                && let Some(win) = editor_weak.upgrade()
            {
                ctrl.sync_board_editor_vision(&win);
            }
        });
    }

    {
        let editor_weak = editor_window.as_weak();
        let controller = Rc::clone(&controller);
        editor_window.on_crop_pointer_cancel(move || {
            let mut ctrl = controller.borrow_mut();
            if ctrl.board_editor_state.crop_pointer_cancel()
                && let Some(win) = editor_weak.upgrade()
            {
                ctrl.sync_board_editor_vision(&win);
            }
        });
    }

    {
        let main_weak = main_window.as_weak();
        let editor_weak = editor_window.as_weak();
        let controller = Rc::clone(&controller);
        editor_window.on_crop_recognize_requested(move || {
            if let (Some(main_win), Some(editor_win)) = (main_weak.upgrade(), editor_weak.upgrade())
            {
                controller
                    .borrow_mut()
                    .submit_board_editor_crop(&main_win, &editor_win);
            }
        });
    }

    {
        let editor_weak = editor_window.as_weak();
        let controller = Rc::clone(&controller);
        editor_window.on_crop_cancel_requested(move || {
            let mut ctrl = controller.borrow_mut();
            let _ = ctrl.board_editor_state.crop_pointer_cancel();
            ctrl.board_editor_state.close_crop_overlay();
            if let Some(win) = editor_weak.upgrade() {
                ctrl.sync_board_editor_vision(&win);
            }
        });
    }

    {
        let main_weak = main_window.as_weak();
        let editor_weak = editor_window.as_weak();
        let controller = Rc::clone(&controller);
        editor_window.on_editor_key_pressed(
            move |text, control, meta, alt, shift, text_focused| {
                let (Some(main_win), Some(editor_win)) =
                    (main_weak.upgrade(), editor_weak.upgrade())
                else {
                    return false;
                };
                let primary = if cfg!(target_os = "macos") {
                    meta && !control
                } else {
                    control && !meta
                };
                let mods = Modifiers {
                    primary,
                    alt,
                    shift,
                };
                controller.borrow_mut().handle_board_editor_key(
                    &main_win,
                    &editor_win,
                    text.as_str(),
                    mods,
                    control || meta,
                    text_focused,
                )
            },
        );
    }

    {
        let editor_weak = editor_window.as_weak();
        let controller = Rc::clone(&controller);
        editor_window.on_close_requested(move || {
            if let Some(win) = editor_weak.upgrade() {
                controller.borrow_mut().close_board_editor(&win);
            }
        });
    }

    {
        let controller = Rc::clone(&controller);
        editor_window.window().on_close_requested(move || {
            let mut ctrl = controller.borrow_mut();
            ctrl.board_editor_visible = false;
            let _ = ctrl.board_editor_state.pointer_cancel();
            let _ = ctrl.board_editor_state.crop_pointer_cancel();
            ctrl.board_editor_state.close_crop_overlay();
            ctrl.board_editor_state.set_vision_busy(None);
            if ctrl.active_vision.as_ref().is_some_and(|v| v.from_editor) {
                ctrl.active_vision = None;
                ctrl.vision.cancel();
                ctrl.sync_background_poll_timer();
            }
            slint::CloseRequestResponse::HideWindow
        });
    }
}

/// Route closing the main window through [`Action::RequestClose`], which asks about unsaved changes.
fn wire_main_window_close(main_window: &MainWindow, controller: Rc<RefCell<UiController>>) {
    let main_weak = main_window.as_weak();
    main_window.window().on_close_requested(move || {
        let Some(main_win) = main_weak.upgrade() else {
            return slint::CloseRequestResponse::HideWindow;
        };
        // Hides the window itself (`Effect::CloseWindow`) as soon as nothing unsaved is at stake.
        controller
            .borrow_mut()
            .dispatch(&main_win, Action::RequestClose);
        slint::CloseRequestResponse::KeepWindowShown
    });
}

fn main() -> Result<()> {
    let _core = luft_core::CRATE_NAME;
    let _engine_core = luft_engine::core_crate_name();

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
    show_startup_warnings(&window, &asset_warnings);

    // All background, engine, window-resize, and animation timers are started strictly on demand
    // and stopped when idle for true zero-idle wakeups.
    wire_ui_callbacks(&window, Rc::clone(&controller));
    wire_main_window_close(&window, Rc::clone(&controller));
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

#[cfg(test)]
mod tests {
    use super::*;
    use luft::ArrowClass;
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
        let squares = build_board_squares(&state, &pointer, None, None, &images);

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

    #[derive(Default)]
    struct RecordingClipboard {
        writes: Rc<RefCell<Vec<String>>>,
        next_read: Rc<RefCell<Option<String>>>,
        read_count: Rc<RefCell<usize>>,
        next_image: Rc<RefCell<Option<RgbaImage>>>,
        image_read_count: Rc<RefCell<usize>>,
    }

    impl ClipboardSink for RecordingClipboard {
        fn set_text(&mut self, text: &str) -> Result<()> {
            self.writes.borrow_mut().push(text.to_string());
            *self.next_read.borrow_mut() = Some(text.to_string());
            *self.next_image.borrow_mut() = None;
            Ok(())
        }

        fn get_text(&mut self) -> Result<Option<String>> {
            *self.read_count.borrow_mut() += 1;
            Ok(self.next_read.borrow().clone())
        }

        fn get_image(&mut self) -> Result<Option<RgbaImage>> {
            *self.image_read_count.borrow_mut() += 1;
            Ok(self.next_image.borrow().clone())
        }
    }

    struct RecordingVision {
        next_id: u64,
        requests: Rc<RefCell<Vec<(u64, VisionRequest)>>>,
        events: Rc<RefCell<Vec<VisionEvent>>>,
        cancel_count: Rc<RefCell<usize>>,
    }

    impl RecordingVision {
        fn new(
            requests: Rc<RefCell<Vec<(u64, VisionRequest)>>>,
            events: Rc<RefCell<Vec<VisionEvent>>>,
            cancel_count: Rc<RefCell<usize>>,
        ) -> Self {
            Self {
                next_id: 1,
                requests,
                events,
                cancel_count,
            }
        }
    }

    impl VisionSink for RecordingVision {
        fn submit(&mut self, request: VisionRequest) -> u64 {
            let id = self.next_id;
            self.next_id += 1;
            self.requests.borrow_mut().push((id, request));
            id
        }

        fn cancel(&mut self) {
            *self.cancel_count.borrow_mut() += 1;
        }

        fn drain_events(&mut self) -> Vec<VisionEvent> {
            std::mem::take(&mut *self.events.borrow_mut())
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

    struct RecordingLinkImport {
        next_id: u64,
        requests: Rc<RefCell<Vec<(u64, ChessLink)>>>,
        events: Rc<RefCell<Vec<LinkImportEvent>>>,
    }

    impl RecordingLinkImport {
        fn new(
            requests: Rc<RefCell<Vec<(u64, ChessLink)>>>,
            events: Rc<RefCell<Vec<LinkImportEvent>>>,
        ) -> Self {
            Self {
                next_id: 1,
                requests,
                events,
            }
        }
    }

    impl LinkImportSink for RecordingLinkImport {
        fn submit(&mut self, link: ChessLink) -> u64 {
            let id = self.next_id;
            self.next_id += 1;
            self.requests.borrow_mut().push((id, link));
            id
        }

        fn drain_events(&mut self) -> Vec<LinkImportEvent> {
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
                    ..RecordingClipboard::default()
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
        wire_ui_callbacks(&window, Rc::clone(&controller));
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
            [
                ArrowStyle::Minimal.fill_argb(ArrowClass::Best),
                ArrowStyle::Minimal.fill_argb(ArrowClass::Good),
            ],
            "default Minimal best e4 and good d4"
        );
        assert_eq!(labels(), ["+0.3", "+0.2"]);
        {
            use slint::Model;
            let label_borders: Vec<u32> = window
                .get_engine_arrow_labels()
                .iter()
                .map(|l| l.border_color.as_argb_encoded())
                .collect();
            assert_eq!(
                label_borders,
                [
                    0xee00_0000 | ArrowStyle::Minimal.class_rgb(ArrowClass::Best),
                    0xee00_0000 | ArrowStyle::Minimal.class_rgb(ArrowClass::Good),
                ]
            );
        }
        // Switching to Classic via View -> Arrow Style restores original Nibbler fills & solid pills.
        window.invoke_menu_action(SharedString::from(
            MenuCommand::ArrowStyle(ArrowStyle::Classic).as_id(),
        ));
        assert_eq!(
            arrow_fills(),
            [0xb366_aaaa, 0xb366_aa66],
            "classic best e4 and good d4"
        );
        {
            use slint::Model;
            let pills: Vec<u32> = window
                .get_engine_arrow_labels()
                .iter()
                .map(|l| l.fill.as_argb_encoded())
                .collect();
            assert_eq!(pills, [0xff66_aaaa, 0xff66_aa66]);
            let active_styles: Vec<_> = window
                .get_arrow_style_choices()
                .iter()
                .filter(|c| c.active)
                .map(|c| c.title.to_string())
                .collect();
            assert_eq!(active_styles, ["Classic"]);
        }
        window.invoke_menu_action(SharedString::from(
            MenuCommand::ArrowStyle(ArrowStyle::Minimal).as_id(),
        ));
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
        window.invoke_board_left_down(e4.0, e4.1, true);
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
        let link_requests = Rc::new(RefCell::new(Vec::new()));
        let link_events = Rc::new(RefCell::new(Vec::new()));
        let controller = Rc::new(RefCell::new(
            UiController::with_sinks(
                pieces,
                ConfigStore::in_memory(PathBuf::from("test-config.toml")),
                Box::new(RecordingClipboard {
                    writes: Rc::clone(&copied),
                    next_read: Rc::clone(&clipboard_content),
                    read_count: Rc::clone(&clipboard_reads),
                    ..RecordingClipboard::default()
                }),
                Box::new(RecordingFileIo {
                    requests: Rc::clone(&file_requests),
                    events: Rc::clone(&file_events),
                }),
            )
            .with_link_import(Box::new(RecordingLinkImport::new(
                Rc::clone(&link_requests),
                Rc::clone(&link_events),
            ))),
        ));
        let window = MainWindow::new().expect("MainWindow must instantiate headlessly");
        controller.borrow_mut().sync_all(&window);
        wire_ui_callbacks(&window, Rc::clone(&controller));
        let primary_key = if cfg!(target_os = "macos") {
            SlintKey::Meta
        } else {
            SlintKey::Control
        };

        // Pressing Ctrl+C (Cmd+C on macOS) at root must copy the starting FEN EXACTLY ONCE
        // (no double-fire with MenuBar shortcut).
        sw_window.dispatch_event(WindowEvent::KeyPressed {
            text: SharedString::from(primary_key),
        });
        sw_window.dispatch_event(WindowEvent::KeyPressed {
            text: SharedString::from("c"),
        });
        sw_window.dispatch_event(WindowEvent::KeyReleased {
            text: SharedString::from(primary_key),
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
            text: SharedString::from(primary_key),
        });
        sw_window.dispatch_event(WindowEvent::KeyPressed {
            text: SharedString::from(SlintKey::UpArrow),
        });
        sw_window.dispatch_event(WindowEvent::KeyReleased {
            text: SharedString::from(primary_key),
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
            text: SharedString::from(primary_key),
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
            text: SharedString::from(primary_key),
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

        // Pressing Ctrl+O (Cmd+O on macOS) must request OpenPgnDialog EXACTLY ONCE
        // (no double-fire with MenuBar).
        sw_window.dispatch_event(WindowEvent::KeyPressed {
            text: SharedString::from(primary_key),
        });
        sw_window.dispatch_event(WindowEvent::KeyPressed {
            text: SharedString::from("o"),
        });
        sw_window.dispatch_event(WindowEvent::KeyReleased {
            text: SharedString::from(primary_key),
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
            text: SharedString::from(primary_key),
        });
        sw_window.dispatch_event(WindowEvent::KeyPressed {
            text: SharedString::from("s"),
        });
        sw_window.dispatch_event(WindowEvent::KeyReleased {
            text: SharedString::from(primary_key),
        });
        let saved_token = match file_requests.borrow().as_slice() {
            [
                FileIoRequest::WritePgnFile {
                    path,
                    contents,
                    token,
                },
            ] => {
                assert_eq!(path, &fixture_path);
                let reparsed =
                    luft_core::parse_pgn_games(contents).expect("saved multi-game must parse");
                assert_eq!(reparsed.len(), 2);
                *token
            }
            other => panic!("Ctrl+S must submit WritePgnFile once, got {other:?}"),
        };

        // Completing the save clears `*` and shows confirmation banner; dismissing clears it.
        file_events.borrow_mut().push(FileIoEvent::Saved {
            path: fixture_path,
            token: saved_token,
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

        // Ctrl+Shift+S opens the Save As dialog exactly once and does not also trigger Ctrl+S.
        file_requests.borrow_mut().clear();
        let shift = SharedString::from(SlintKey::Shift);
        for text in [primary_key.into(), shift.clone(), SharedString::from("S")] {
            sw_window.dispatch_event(WindowEvent::KeyPressed { text });
        }
        for text in [SharedString::from("S"), shift, primary_key.into()] {
            sw_window.dispatch_event(WindowEvent::KeyReleased { text });
        }
        assert!(
            matches!(
                file_requests.borrow().as_slice(),
                [FileIoRequest::SavePgnDialog { suggested_name, .. }]
                    if suggested_name == "lichess_study.pgn"
            ),
            "Ctrl+Shift+S must submit SavePgnDialog once, got {:?}",
            file_requests.borrow()
        );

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
            text: SharedString::from(primary_key),
        });
        sw_window.dispatch_event(WindowEvent::KeyPressed {
            text: SharedString::from("v"),
        });
        sw_window.dispatch_event(WindowEvent::KeyReleased {
            text: SharedString::from(primary_key),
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

        // Smart Paste of a Lichess URL starts a non-blocking import without replacing the position yet.
        *clipboard_content.borrow_mut() = Some("https://lichess.org/AbCdEfGh1234".to_string());
        window.invoke_menu_action(SharedString::from(MenuCommand::SmartPaste.as_id()));
        assert_eq!(
            controller.borrow().state.current_position().to_fen(),
            fen_to_paste
        );
        assert!(window.get_link_import_running());
        assert!(
            window
                .get_link_import_status()
                .as_str()
                .contains("AbCdEfGh")
        );
        assert_eq!(
            link_requests.borrow().as_slice(),
            [(
                1,
                ChessLink::LichessGame {
                    id: "AbCdEfGh".to_string()
                }
            )]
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
                ..RecordingClipboard::default()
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
                    ..RecordingClipboard::default()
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
        wire_ui_callbacks(&window, Rc::clone(&controller));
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
        // Second line UCI score cp -200 => White +2.00 (loss ~0.15): alpha-beta still shows all
        // MultiPV arrows instead of hiding big-loss lines.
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
        assert_eq!(window.get_engine_arrows().row_count(), 2);
        assert_eq!(arrow_labels(), ["+0.3", "+2.0"]);
        assert_eq!(window.get_eval_bar().text.as_str(), "+0.3");

        // Switch Score POV to Side to move: panel & arrows flip to Black POV; eval bar stays White POV.
        pref.invoke_score_pov_selected(1);
        assert_eq!(pref.get_score_pov_index(), 1);
        assert_eq!(panel_score(), "-0.30");
        assert_eq!(arrow_labels(), ["-0.3", "-2.0"]);
        assert_eq!(window.get_eval_bar().text.as_str(), "+0.3");

        // Eval bar placement updates live (Right, then Hidden).
        pref.invoke_eval_bar_selected(1);
        assert!(window.get_eval_bar().visible && !window.get_eval_bar().left);
        pref.invoke_eval_bar_selected(2);
        assert!(!window.get_eval_bar().visible);

        // Adjusting and resetting arrow colour thresholds persists live.
        pref.invoke_step_bad_loss(2);
        assert_eq!(pref.get_bad_loss_text().as_str(), "0.05");
        pref.invoke_reset_arrow_thresholds();
        assert_eq!(pref.get_bad_loss_text().as_str(), "0.04");
        assert_eq!(window.get_engine_arrows().row_count(), 2);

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

        // Arrow style & knight routing selectors update the live 4x4 preview, board, and TOML.
        assert_eq!(pref.get_arrow_preview_squares().row_count(), 16);
        assert_eq!(pref.get_arrow_preview_paths().row_count(), 4);
        assert_eq!(pref.get_arrow_preview_labels().row_count(), 4);
        assert_eq!(pref.get_arrow_style_index(), 0);
        assert_eq!(pref.get_knight_arrows_index(), 0);
        pref.invoke_arrow_style_selected(1); // Nibbler Pins
        assert_eq!(pref.get_arrow_style_index(), 1);
        assert!(
            pref.get_arrow_preview_labels()
                .iter()
                .all(|label| label.bare)
        );
        assert!(
            window
                .get_engine_arrow_labels()
                .iter()
                .all(|label| label.bare)
        );
        pref.invoke_knight_arrows_selected(1); // L-Elbow
        assert_eq!(pref.get_knight_arrows_index(), 1);

        // Verify persisted TOML kept the original comment and wrote the updated keys.
        let on_disk = std::fs::read_to_string(&config_path).expect("read config");
        assert!(on_disk.contains("# user comment"), "{on_disk}");
        assert!(on_disk.contains("arrow_style = \"nibbler\""), "{on_disk}");
        assert!(on_disk.contains("knight_arrows = \"elbow\""), "{on_disk}");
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
                ..RecordingClipboard::default()
            }),
            Box::new(RecordingFileIo {
                requests: Rc::default(),
                events: Rc::default(),
            }),
        )));

        let window = MainWindow::new().expect("MainWindow");
        let pref = PreferencesWindow::new().expect("PreferencesWindow");
        controller.borrow_mut().sync_all(&window);
        wire_ui_callbacks(&window, Rc::clone(&controller));
        wire_preferences_callbacks(&window, &pref, Rc::clone(&controller));

        // Opening Preferences shows immediately without blocking on board texture decoding;
        // the background asset catalog worker finishes off-thread and populates swatch grids.
        controller.borrow_mut().open_preferences();
        // Generous upper bound: debug-build texture decoding on small shared CI runners (running
        // all tests in parallel) can exceed 10 s; the loop exits as soon as the catalog arrives.
        let deadline = Instant::now() + Duration::from_secs(60);
        while controller.borrow().asset_catalog.is_none() {
            controller.borrow_mut().poll_asset_catalog();
            assert!(
                Instant::now() < deadline,
                "background asset catalog load timed out"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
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

        // Move animation preset defaults to Normal (index 2), applies live, and persists.
        assert_eq!(pref.get_move_animation_index(), 2);
        assert_eq!(
            controller.borrow().state.move_animation(),
            MoveAnimation::Normal
        );
        // Off (0): 1-ply moves snap immediately with zero animation/timer activity.
        pref.invoke_move_animation_selected(0);
        assert_eq!(pref.get_move_animation_index(), 0);
        controller
            .borrow_mut()
            .dispatch(&window, Action::PlaySanMove("e4".to_owned()));
        assert!(!window.get_anim_0_active());
        assert!(!controller.borrow().is_board_animation_timer_running());

        // Fast (1 = 70 ms): 1-ply step finishes by +85 ms.
        pref.invoke_move_animation_selected(1);
        assert_eq!(pref.get_move_animation_index(), 1);
        window.invoke_nav_prev();
        assert!(window.get_anim_0_active());
        assert_eq!(
            controller
                .borrow_mut()
                .tick_board_animation(&window, Instant::now() + Duration::from_millis(85)),
            AnimationTick::Finished
        );

        // Smooth (3 = 150 ms): 1-ply step is still in flight at +110 ms and finishes by +180 ms.
        pref.invoke_move_animation_selected(3);
        assert_eq!(pref.get_move_animation_index(), 3);
        window.invoke_nav_next();
        assert!(window.get_anim_0_active());
        assert_eq!(
            controller
                .borrow_mut()
                .tick_board_animation(&window, Instant::now() + Duration::from_millis(110)),
            AnimationTick::InFlight
        );
        assert_eq!(
            controller
                .borrow_mut()
                .tick_board_animation(&window, Instant::now() + Duration::from_millis(180)),
            AnimationTick::Finished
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
        assert!(on_disk.contains("move_animation = \"smooth\""), "{on_disk}");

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
        let probe_requests: Rc<RefCell<Vec<EngineProbeKey>>> = Rc::default();
        let probe_events: Rc<RefCell<Vec<EngineProbeEvent>>> = Rc::default();

        struct RecordingProbes {
            requests: Rc<RefCell<Vec<EngineProbeKey>>>,
            events: Rc<RefCell<Vec<EngineProbeEvent>>>,
        }
        impl EngineProbeSink for RecordingProbes {
            fn start_probe(&mut self, key: EngineProbeKey) {
                self.requests.borrow_mut().push(key);
            }
            fn drain_events(&mut self) -> Vec<EngineProbeEvent> {
                std::mem::take(&mut *self.events.borrow_mut())
            }
        }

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
                    ..RecordingClipboard::default()
                }),
                Box::new(RecordingFileIo {
                    requests: Rc::clone(&file_requests),
                    events: Rc::clone(&file_events),
                }),
            )
            .with_engine_factory(factory)
            .with_engine_probes(Box::new(RecordingProbes {
                requests: Rc::clone(&probe_requests),
                events: Rc::clone(&probe_events),
            })),
        ));

        let window = MainWindow::new().expect("MainWindow");
        let pref = PreferencesWindow::new().expect("PreferencesWindow");
        controller.borrow_mut().sync_all(&window);
        wire_ui_callbacks(&window, Rc::clone(&controller));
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

        // Performance option (`Threads` default 1 -> stepped to 2): sends stop + deferred setoption, keeps cache intact.
        pref.invoke_engine_step_threads(1);
        assert_eq!(pref.get_engine_threads_text().as_str(), "2");
        assert!(
            controller.borrow().analysis.get(root_id).is_some(),
            "Threads change must not invalidate cached analysis"
        );
        assert_eq!(link.take(), ["stop"]);
        send(0, EngineEvent::Line(parse_line("bestmove e2e4")));
        assert_eq!(
            link.take(),
            [
                "setoption name Threads value 2",
                "position startpos",
                "go infinite"
            ]
        );

        // Eval-affecting option (`MultiPV` Nibbler default 3 -> stepped to 4): clears cache and sends live setoption.
        pref.invoke_engine_step_multipv(1);
        assert_eq!(pref.get_engine_multipv_text().as_str(), "4");
        assert!(
            controller.borrow().analysis.get(root_id).is_none(),
            "MultiPV change must invalidate cached analysis"
        );
        assert_eq!(link.take(), ["stop"]);
        send(0, EngineEvent::Line(parse_line("bestmove e2e4")));
        assert_eq!(
            link.take(),
            [
                "setoption name MultiPV value 4",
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
        assert!(!pref.get_engine_show_hash_shortcut());
        assert!(!pref.get_engine_show_multipv_shortcut());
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
        assert!(on_disk.contains("Threads = 2"), "{on_disk}");
        assert!(on_disk.contains("MultiPV = 4"), "{on_disk}");
        assert!(on_disk.contains("nibbler_defaults = false"), "{on_disk}");

        let _ = std::fs::remove_file(&config_path);
    }

    #[test]
    fn dynamic_uci_options_probe_widgets_filter_reset_and_direct_keyboard_entry() {
        use std::sync::mpsc::{self, Sender};

        use luft_engine::{EngineEvent, EngineIdentity, EngineLine, parse_line};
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

        struct RecordingProbes {
            requests: Rc<RefCell<Vec<EngineProbeKey>>>,
            events: Rc<RefCell<Vec<EngineProbeEvent>>>,
        }
        impl EngineProbeSink for RecordingProbes {
            fn start_probe(&mut self, key: EngineProbeKey) {
                self.requests.borrow_mut().push(key);
            }
            fn drain_events(&mut self) -> Vec<EngineProbeEvent> {
                std::mem::take(&mut *self.events.borrow_mut())
            }
        }

        let parse_identity = |fixture: &str, kind: EngineKind| {
            let mut identity = EngineIdentity {
                pid: 42,
                name: None,
                author: None,
                kind,
                options: Vec::new(),
                show_hidden: kind == EngineKind::Mcts,
                skipped_options: Vec::new(),
            };
            for line in fixture.lines() {
                match parse_line(line) {
                    EngineLine::IdName(name) => identity.name = Some(name),
                    EngineLine::Option(opt) => identity.options.push(opt),
                    EngineLine::UciOk => break,
                    _ => {}
                }
            }
            identity
        };

        let sf_identity = parse_identity(
            include_str!("../../../tests/fixtures/uci/stockfish19_multipv.txt"),
            EngineKind::AlphaBeta,
        );
        let lc0_identity = parse_identity(
            include_str!("../../../tests/fixtures/uci/lc0_v033_verbose.txt"),
            EngineKind::Mcts,
        );

        let config_path =
            std::env::temp_dir().join(format!("luft_m55_uci_opts_{}.toml", std::process::id()));
        std::fs::write(
            &config_path,
            "# m55 test\nversion = 1\nactive_engine = \"sf\"\n\n[[engines]]\nid = \"sf\"\nname = \"Stockfish\"\npath = \"/opt/sf\"\n\n[[engines]]\nid = \"lc0\"\nname = \"Lc0\"\npath = \"/opt/lc0\"\n",
        )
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

        let probe_requests: Rc<RefCell<Vec<EngineProbeKey>>> = Rc::default();
        let probe_events: Rc<RefCell<Vec<EngineProbeEvent>>> = Rc::default();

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
                    ..RecordingClipboard::default()
                }),
                Box::new(RecordingFileIo {
                    requests: Rc::default(),
                    events: Rc::default(),
                }),
            )
            .with_engine_factory(factory)
            .with_engine_probes(Box::new(RecordingProbes {
                requests: Rc::clone(&probe_requests),
                events: Rc::clone(&probe_events),
            })),
        ));

        let window = MainWindow::new().expect("MainWindow");
        let pref = PreferencesWindow::new().expect("PreferencesWindow");
        controller.borrow_mut().sync_all(&window);
        wire_ui_callbacks(&window, Rc::clone(&controller));
        wire_preferences_callbacks(&window, &pref, Rc::clone(&controller));

        // Startup must not probe engines until Preferences is opened.
        assert!(probe_requests.borrow().is_empty());

        // Opening Preferences triggers a background probe for the selected engine (Stockfish).
        controller
            .borrow_mut()
            .dispatch(&window, Action::OpenPreferences);
        assert_eq!(probe_requests.borrow().len(), 1);
        assert_eq!(pref.get_engine_uci_probe_status(), 1); // Probing

        // Complete the Stockfish probe.
        let sf_key = probe_requests.borrow()[0].clone();
        probe_events.borrow_mut().push(EngineProbeEvent {
            key: sf_key,
            result: Ok(sf_identity.clone()),
        });
        controller.borrow_mut().poll_engine_probes(&window);
        assert_eq!(pref.get_engine_uci_probe_status(), 2); // Ready
        assert!(pref.get_engine_show_hash_shortcut());
        assert!(pref.get_engine_show_multipv_shortcut());
        assert!(!pref.get_engine_show_lc0_shortcuts());
        assert_eq!(pref.get_engine_uci_total_count(), 15); // 19 total - 4 UCI_*
        for row in pref.get_engine_uci_options().iter() {
            assert!(
                !row.name.as_str().to_ascii_lowercase().starts_with("uci_"),
                "UCI_* option leaked: {}",
                row.name
            );
        }

        // Direct keyboard entry on pinned shortcuts (with suffix and bounds clamping).
        pref.invoke_engine_threads_submitted(SharedString::from("9999"));
        assert_eq!(pref.get_engine_threads_text().as_str(), "1024");
        pref.invoke_engine_hash_submitted(SharedString::from("512 MB"));
        assert_eq!(pref.get_engine_hash_text().as_str(), "512");
        pref.invoke_engine_multipv_submitted(SharedString::from("5"));
        assert_eq!(pref.get_engine_multipv_text().as_str(), "5");
        // Invalid input snaps back to the current valid value.
        pref.invoke_engine_threads_submitted(SharedString::from("nope"));
        assert_eq!(pref.get_engine_threads_text().as_str(), "1024");

        // Dynamic typed widgets: check, spin (direct typing), string.
        pref.invoke_engine_uci_check_toggled(SharedString::from("Ponder"), true);
        pref.invoke_engine_uci_spin_submitted(
            SharedString::from("Skill Level"),
            SharedString::from("15"),
        );
        pref.invoke_engine_uci_string_submitted(
            SharedString::from("NumaPolicy"),
            SharedString::from("none"),
        );
        assert_eq!(pref.get_engine_uci_modified_count(), 6);

        // Filter and Modified-only toggle.
        pref.invoke_engine_uci_filter_changed(SharedString::from("skill"));
        assert_eq!(pref.get_engine_uci_options().row_count(), 1);
        assert_eq!(
            pref.get_engine_uci_options()
                .row_data(0)
                .expect("row")
                .name
                .as_str(),
            "Skill Level"
        );
        pref.invoke_engine_uci_filter_changed(SharedString::new());
        pref.invoke_engine_uci_modified_only_toggled(true);
        assert_eq!(pref.get_engine_uci_options().row_count(), 6);

        // Per-option Reset and Reset All.
        pref.invoke_engine_uci_option_reset(SharedString::from("Ponder"));
        assert_eq!(pref.get_engine_uci_modified_count(), 5);
        pref.invoke_engine_uci_reset_all_requested();
        assert_eq!(pref.get_engine_uci_modified_count(), 0);
        pref.invoke_engine_uci_modified_only_toggled(false);

        // Start Stockfish and press the `Clear Hash` button option: sends setoption without saving to TOML.
        controller
            .borrow_mut()
            .dispatch(&window, Action::SetAnalysis(true));
        launched.borrow()[0]
            .1
            .send(EngineEvent::Ready {
                identity: sf_identity,
                restarts: 0,
            })
            .expect("send ready");
        controller.borrow_mut().poll_engine(&window);
        let _ = link.take();
        pref.invoke_engine_uci_button_pressed(SharedString::from("Clear Hash"));
        assert_eq!(link.take(), ["stop"]);
        launched.borrow()[0]
            .1
            .send(EngineEvent::Line(parse_line("bestmove e2e4")))
            .expect("send bestmove");
        controller.borrow_mut().poll_engine(&window);
        assert_eq!(
            link.take(),
            [
                "setoption name Clear Hash",
                "position startpos",
                "go infinite"
            ]
        );
        assert!(
            controller
                .borrow()
                .config
                .config()
                .engine_by_id("sf")
                .expect("sf")
                .uci_options
                .is_empty(),
            "button press must not be persisted into uci_options"
        );

        // Switch selection to Lc0: triggers probe, shows combo widget, hides Hash/MultiPV shortcuts.
        pref.invoke_engine_selected(SharedString::from("lc0"));
        assert_eq!(probe_requests.borrow().len(), 2);
        let lc0_key = probe_requests.borrow()[1].clone();
        probe_events.borrow_mut().push(EngineProbeEvent {
            key: lc0_key,
            result: Ok(lc0_identity),
        });
        controller.borrow_mut().poll_engine_probes(&window);
        assert!(!pref.get_engine_show_hash_shortcut());
        assert!(!pref.get_engine_show_multipv_shortcut());
        assert!(pref.get_engine_show_lc0_shortcuts());
        pref.invoke_engine_uci_combo_selected(
            SharedString::from("ScoreType"),
            SharedString::from("centipawn"),
        );
        assert_eq!(
            controller
                .borrow()
                .config
                .config()
                .engine_by_id("lc0")
                .expect("lc0")
                .uci_options
                .get("ScoreType"),
            Some(&UciOptionValue::String("centipawn".to_owned()))
        );

        // Direct keyboard entry on Analysis thresholds with clamping & snap-back.
        pref.invoke_good_loss_submitted(SharedString::from("0.015"));
        assert_eq!(pref.get_good_loss_text().as_str(), "0.015");
        pref.invoke_bad_loss_submitted(SharedString::from("0.05"));
        assert_eq!(pref.get_bad_loss_text().as_str(), "0.05");
        pref.invoke_min_visit_submitted(SharedString::from("2.5%"));
        assert_eq!(pref.get_min_visit_text().as_str(), "2.5%");
        pref.invoke_min_visit_submitted(SharedString::from("bad"));
        assert_eq!(pref.get_min_visit_text().as_str(), "2.5%");

        let _ = std::fs::remove_file(&config_path);
    }

    #[test]
    fn headless_user_board_drawings_follow_right_drag_flip_navigation_and_clear() {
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

        let config_path = std::env::temp_dir().join(format!(
            "luft_m61_user_drawings_{}.toml",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&config_path);

        let window = MainWindow::new().expect("create MainWindow");
        let controller = Rc::new(RefCell::new(UiController::with_sinks(
            HashMap::new(),
            ConfigStore::in_memory(config_path.clone()),
            Box::new(RecordingClipboard {
                writes: Rc::new(RefCell::new(Vec::new())),
                next_read: Rc::new(RefCell::new(None)),
                read_count: Rc::new(RefCell::new(0)),
                ..RecordingClipboard::default()
            }),
            Box::new(RecordingFileIo {
                requests: Rc::new(RefCell::new(Vec::new())),
                events: Rc::new(RefCell::new(Vec::new())),
            }),
        )));
        wire_ui_callbacks(&window, Rc::clone(&controller));
        controller.borrow_mut().sync_all(&window);

        let drawing_argbs = || -> Vec<u32> {
            let model = window.get_user_drawings();
            (0..model.row_count())
                .map(|i| {
                    let c = model.row_data(i).expect("drawing").fill;
                    (u32::from(c.alpha()) << 24)
                        | (u32::from(c.red()) << 16)
                        | (u32::from(c.green()) << 8)
                        | u32::from(c.blue())
                })
                .collect()
        };

        let sq_center = |sq: Square, flipped: bool| {
            let (col, row) = luft::square_to_grid(sq, flipped);
            ((f32::from(col) + 0.5) / 8.0, (f32::from(row) + 0.5) / 8.0)
        };

        assert!(drawing_argbs().is_empty());
        assert!(!window.get_menu_has_drawings());

        // Plain right-drag e2 -> e4 shows a translucent green preview, then commits an arrow.
        let (e2x, e2y) = sq_center(Square::E2, false);
        let (e4x, e4y) = sq_center(Square::E4, false);
        window.invoke_board_right_down(e2x, e2y, false, false, false, false);
        assert_eq!(drawing_argbs(), vec![0x8c_15_78_1b]);
        window.invoke_board_pointer_move(e4x, e4y);
        assert_eq!(drawing_argbs(), vec![0x8c_15_78_1b]);
        window.invoke_board_right_up(e4x, e4y);
        assert_eq!(drawing_argbs(), vec![0xc8_15_78_1b]);
        assert!(window.get_menu_has_drawings());

        // Shift+Alt right-click on d4 commits a yellow circle (rendered beneath arrows).
        let (d4x, d4y) = sq_center(Square::D4, false);
        window.invoke_board_right_down(d4x, d4y, false, false, true, true);
        window.invoke_board_right_up(d4x, d4y);
        assert_eq!(drawing_argbs(), vec![0xc8_e6_8f_00, 0xc8_15_78_1b]);

        // Flipping the board re-orients rendered drawing paths.
        let before_flip = window
            .get_user_drawings()
            .row_data(0)
            .expect("circle")
            .commands;
        window.invoke_menu_action(SharedString::from("flip-board"));
        let after_flip = window
            .get_user_drawings()
            .row_data(0)
            .expect("circle")
            .commands;
        assert_ne!(before_flip, after_flip);
        window.invoke_menu_action(SharedString::from("flip-board"));

        // Playing 1. e4 via board left-click preserves root drawings and shows an empty layer on 1. e4.
        window.invoke_board_left_down(e2x, e2y, true);
        window.invoke_board_left_up(e2x, e2y);
        window.invoke_board_left_down(e4x, e4y, true);
        window.invoke_board_left_up(e4x, e4y);
        assert!(drawing_argbs().is_empty());
        assert!(!window.get_menu_has_drawings());

        // Navigating back to root restores the 2 committed drawings.
        window.invoke_nav_prev();
        assert_eq!(drawing_argbs(), vec![0xc8_e6_8f_00, 0xc8_15_78_1b]);
        assert!(window.get_menu_has_drawings());

        // Plain left-click on an empty non-move square (a4) clears drawings.
        let (a4x, a4y) = sq_center(Square::A4, false);
        window.invoke_board_left_down(a4x, a4y, true);
        window.invoke_board_left_up(a4x, a4y);
        assert!(drawing_argbs().is_empty());
        assert!(!window.get_menu_has_drawings());

        // Alt right-click draws a blue circle, and `C` (or menu clear-drawings) clears it.
        window.invoke_board_right_down(d4x, d4y, false, false, true, false);
        window.invoke_board_right_up(d4x, d4y);
        assert_eq!(drawing_argbs(), vec![0xc8_00_30_88]);
        assert!(window.invoke_key_pressed_event(
            SharedString::from("c"),
            false,
            false,
            false,
            false,
            false
        ));
        assert!(drawing_argbs().is_empty());
        assert!(!window.get_menu_has_drawings());

        let _ = std::fs::remove_file(&config_path);
    }

    #[test]
    fn headless_annotation_ui_comment_editor_nags_context_menu_and_pgn_round_trip() {
        use slint::platform::WindowEvent;
        use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
        use std::cell::Cell;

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
            std::env::temp_dir().join(format!("luft_m63_annotations_{}.toml", std::process::id()));
        let pgn_path =
            std::env::temp_dir().join(format!("luft_m63_roundtrip_{}.pgn", std::process::id()));
        let _ = std::fs::remove_file(&config_path);
        let _ = std::fs::remove_file(&pgn_path);

        let clipboard_writes = Rc::new(RefCell::new(Vec::new()));
        let window = MainWindow::new().expect("create MainWindow");
        let controller = Rc::new(RefCell::new(UiController::with_sinks(
            HashMap::new(),
            ConfigStore::in_memory(config_path.clone()),
            Box::new(RecordingClipboard {
                writes: Rc::clone(&clipboard_writes),
                next_read: Rc::new(RefCell::new(None)),
                read_count: Rc::new(RefCell::new(0)),
                ..RecordingClipboard::default()
            }),
            Box::new(RecordingFileIo {
                requests: Rc::new(RefCell::new(Vec::new())),
                events: Rc::new(RefCell::new(Vec::new())),
            }),
        )));
        wire_ui_callbacks(&window, Rc::clone(&controller));
        controller.borrow_mut().sync_all(&window);

        // Load a PGN with prose, clock/eval tags, drawings, and a nested variation.
        let seed_pgn = "\
[Event \"M6.3 Test\"]\n\
[Site \"?\"]\n\
[Date \"2026.12.17\"]\n\
[Round \"?\"]\n\
[White \"A\"]\n\
[Black \"B\"]\n\
[Result \"*\"]\n\n\
{ Root note [%csl Gd4] } 1. e4 { Initial e4 note [%eval 0.25] [%clk 0:09:58.7] [%cal Ge2e4] } 1... e5 (1... c5 2. Nf3 (2. Nc3 Nc6) 2... d6) 2. Nf3 *";
        controller
            .borrow_mut()
            .dispatch(&window, Action::ApplySmartPaste(seed_pgn.to_owned()));

        assert!(window.get_move_is_at_root());
        assert_eq!(window.get_comment_text().as_str(), "Root note");
        assert_eq!(window.get_current_move_nag(), 0);

        // Alt+1 on root does nothing.
        assert!(window.invoke_key_pressed_event(
            SharedString::from("1"),
            false,
            false,
            true,
            false,
            false,
        ));
        assert_eq!(window.get_current_move_nag(), 0);

        // Edit root comment; root drawing `[%csl Gd4]` stays intact.
        window.invoke_comment_edited(SharedString::from("Updated root note"));
        assert_eq!(
            controller.borrow().state.current_annotations().comment,
            "Updated root note"
        );
        assert_eq!(
            controller
                .borrow()
                .state
                .current_annotations()
                .drawings
                .len(),
            1
        );

        // Step to 1. e4: comment editor loads prose; move row shows comment indicator.
        window.invoke_nav_next();
        assert_eq!(window.get_comment_text().as_str(), "Initial e4 note");
        let e4_row = window.get_move_rows().row_data(0).expect("row 0");
        let e4_raw = e4_row.white_node_id;
        assert!(e4_row.white_has_comment);
        assert!(!e4_row.black_has_comment);

        // Edit 1. e4 comment prose and confirm [%eval], [%clk], and [%cal] survive untouched.
        window.invoke_comment_edited(SharedString::from("Best by test."));
        {
            let ctrl = controller.borrow();
            let ann = ctrl.state.current_annotations();
            assert_eq!(ann.comment, "Best by test.");
            assert_eq!(ann.eval.as_deref(), Some("0.25"));
            assert_eq!(ann.clock.as_deref(), Some("0:09:58.7"));
            assert_eq!(ann.drawings.len(), 1);
        }

        // NAG shortcuts Alt+1..Alt+6 set, replace, and toggle move-assessment NAGs.
        for (digit, expected_nag, expected_sym) in [
            ("1", 1, "!"),
            ("2", 2, "?"),
            ("3", 3, "!!"),
            ("4", 4, "??"),
            ("5", 5, "!?"),
            ("6", 6, "?!"),
        ] {
            assert!(window.invoke_key_pressed_event(
                SharedString::from(digit),
                false,
                false,
                true,
                false,
                false,
            ));
            assert_eq!(window.get_current_move_nag(), expected_nag);
            assert_eq!(
                window.get_move_status_title().as_str(),
                format!("1. e4{expected_sym}")
            );
            assert_eq!(
                window
                    .get_move_rows()
                    .row_data(0)
                    .expect("row 0")
                    .white_text
                    .as_str(),
                format!("e4{expected_sym}")
            );
        }
        // Pressing Alt+6 again toggles `?!` off.
        assert!(window.invoke_key_pressed_event(
            SharedString::from("6"),
            false,
            false,
            true,
            false,
            false,
        ));
        assert_eq!(window.get_current_move_nag(), 0);
        assert_eq!(window.get_move_status_title().as_str(), "1. e4");

        // Quick NAG chip toggle sets `!`.
        window.invoke_move_nag_toggled(1);
        assert_eq!(window.get_current_move_nag(), 1);
        assert_eq!(window.get_move_status_title().as_str(), "1. e4!");

        // Focus comment editor: NoTextInput shortcuts are suppressed, Global shortcuts still work.
        window.invoke_focus_comment_editor();
        assert!(window.get_comment_focused());
        assert!(!window.invoke_key_pressed_event(
            SharedString::from("f"),
            false,
            false,
            false,
            false,
            true,
        ));
        assert!(!window.get_menu_board_flipped());
        assert!(!window.invoke_key_pressed_event(
            SharedString::from("c"),
            false,
            false,
            false,
            false,
            true,
        ));
        assert!(window.get_menu_has_drawings());
        assert!(!window.invoke_key_pressed_event(
            SharedString::from(SlintKey::LeftArrow),
            false,
            false,
            false,
            false,
            true,
        ));
        assert_eq!(window.get_move_status_title().as_str(), "1. e4!");
        // Alt+5 (Global) still works while typing in the comment editor.
        assert!(window.invoke_key_pressed_event(
            SharedString::from("5"),
            false,
            false,
            true,
            false,
            true,
        ));
        assert_eq!(window.get_current_move_nag(), 5);

        // Dispatch real Slint key events while `comment-input` is focused: typing `f`, `c`,
        // `a`, `b`, `Space`, `LeftArrow`, and `Backspace` must stay inside the comment editor
        // rather than firing single-key or navigation shortcuts, and `Esc` returns focus.
        for key_text in [
            SharedString::from(" "),
            SharedString::from("f"),
            SharedString::from("c"),
            SharedString::from("a"),
            SharedString::from("b"),
            SharedString::from(SlintKey::LeftArrow),
            SharedString::from(SlintKey::Backspace),
        ] {
            window.window().dispatch_event(WindowEvent::KeyPressed {
                text: key_text.clone(),
            });
            window
                .window()
                .dispatch_event(WindowEvent::KeyReleased { text: key_text });
        }
        assert!(!window.get_menu_board_flipped());
        assert!(window.get_menu_has_drawings());
        assert!(window.get_menu_show_engine_arrows());
        assert!(window.get_menu_show_eval_bar());
        assert!(!window.get_menu_analysis_enabled());
        assert_eq!(window.get_move_status_title().as_str(), "1. e4!?");
        assert!(
            window.get_comment_text().as_str().contains("fcb"),
            "expected typed characters (minus backspaced 'a') in comment editor, got {:?}",
            window.get_comment_text()
        );
        // Restore clean comment text before round-trip checks.
        window.invoke_comment_edited(SharedString::from("Best by test."));

        let esc = SharedString::from(SlintKey::Escape);
        window
            .window()
            .dispatch_event(WindowEvent::KeyPressed { text: esc.clone() });
        window
            .window()
            .dispatch_event(WindowEvent::KeyReleased { text: esc });
        assert!(!window.get_comment_focused());

        // Move-list ContextMenu: prepare on main-line move vs variation move.
        window.invoke_move_context_menu_prepare(e4_raw);
        assert_eq!(window.get_context_menu_node_id(), e4_raw);
        assert!(!window.get_context_menu_can_promote());
        assert!(window.get_context_menu_can_delete());
        assert!(window.get_context_menu_can_set_nag());
        assert_eq!(window.get_context_menu_nag(), 5);

        // Locate 1... c5 and nested 2. Nc3 variation tokens.
        let find_token_id = |needle: &str| -> i32 {
            let rows = window.get_move_rows();
            for i in 0..rows.row_count() {
                let row = rows.row_data(i).expect("row");
                if row.is_variation {
                    for j in 0..row.tokens.row_count() {
                        let tok = row.tokens.row_data(j).expect("tok");
                        if tok.text.as_str().contains(needle) {
                            return tok.node_id;
                        }
                    }
                }
            }
            panic!("could not find variation token `{needle}`");
        };

        let c5_raw = find_token_id("c5");
        let nc3_raw = find_token_id("Nc3");

        window.invoke_move_context_menu_prepare(c5_raw);
        assert!(window.get_context_menu_can_promote());
        assert!(window.get_context_menu_can_delete());
        assert!(window.get_context_menu_can_set_nag());
        assert_eq!(window.get_context_menu_nag(), 0);

        // ContextMenu -> Set NAG (`!!`), then Edit Comment, then Clear NAG.
        window.invoke_move_context_action(c5_raw, SharedString::from("nag-3"));
        assert_eq!(window.get_move_status_title().as_str(), "1... c5!!");
        assert_eq!(window.get_current_move_nag(), 3);

        window.invoke_move_context_action(c5_raw, SharedString::from("edit-comment"));
        assert!(window.get_comment_focused());
        window.invoke_comment_edited(SharedString::from("Sharp Sicilian"));

        window.invoke_move_context_menu_prepare(c5_raw);
        assert_eq!(window.get_context_menu_nag(), 3);
        window.invoke_move_context_action(c5_raw, SharedString::from("nag-clear"));
        assert_eq!(window.get_current_move_nag(), 0);
        // Re-apply `!` on c5 so it survives the round-trip check.
        window.invoke_move_context_action(c5_raw, SharedString::from("nag-1"));
        assert_eq!(window.get_current_move_nag(), 1);

        // ContextMenu -> Promote to Main Line on nested `2. Nc3`, then Delete From Here on `2... Nc6`.
        let nc6_raw = find_token_id("Nc6");
        window.invoke_move_context_action(nc3_raw, SharedString::from("promote-to-main-line"));
        assert!(
            controller
                .borrow()
                .state
                .tree()
                .is_on_main_line(controller.borrow().state.current_node_id())
                .expect("valid node")
        );
        window.invoke_move_context_action(nc6_raw, SharedString::from("delete-from-here"));
        // After deleting 2... Nc6, cursor moves back to 2. Nc3.
        assert_eq!(window.get_move_status_title().as_str(), "2. Nc3");

        // ContextMenu -> Promote Variation on 1... e5 (now a variation after promoting c5/Nc3).
        let e5_raw = find_token_id("e5");
        window.invoke_move_context_action(e5_raw, SharedString::from("promote-variation"));
        assert!(
            controller
                .borrow()
                .state
                .tree()
                .is_on_main_line(controller.borrow().state.current_node_id())
                .expect("valid node")
        );

        // Full M6 gate round-trip: serialize -> write PGN file -> read back -> Copy PGN -> Smart Paste.
        let saved_pgn = controller.borrow().state.store().serialize_all();
        luft::write_pgn_file(&pgn_path, &saved_pgn).expect("write PGN file");
        let reloaded_games = luft::read_and_parse_pgn_file(&pgn_path).expect("read PGN file");
        assert_eq!(reloaded_games.len(), 1);
        assert_eq!(reloaded_games[0].to_pgn(), saved_pgn);

        // Also test clipboard CopyPgn -> NewGame -> SmartPaste round-trip.
        let copy_seen = Cell::new(false);
        window.invoke_menu_action(SharedString::from("copy-pgn"));
        let copied_pgn = clipboard_writes
            .borrow()
            .last()
            .cloned()
            .expect("copied PGN");
        copy_seen.set(!copied_pgn.is_empty());
        assert!(copy_seen.get());

        window.invoke_menu_action(SharedString::from("new-game"));
        assert_eq!(window.get_comment_text().as_str(), "");
        controller
            .borrow_mut()
            .dispatch(&window, Action::ApplySmartPaste(copied_pgn.clone()));
        assert_eq!(window.get_comment_text().as_str(), "Updated root note");
        assert_eq!(controller.borrow().state.tree().to_pgn(), copied_pgn);

        // Verify 1. e4 kept its prose, NAG `!?`, drawing, eval, and clock after reload.
        window.invoke_nav_next();
        assert_eq!(window.get_comment_text().as_str(), "Best by test.");
        assert_eq!(window.get_current_move_nag(), 5);
        {
            let ctrl = controller.borrow();
            let ann = ctrl.state.current_annotations();
            assert_eq!(ann.eval.as_deref(), Some("0.25"));
            assert_eq!(ann.clock.as_deref(), Some("0:09:58.7"));
            assert_eq!(ann.drawings.len(), 1);
        }

        let _ = std::fs::remove_file(&config_path);
        let _ = std::fs::remove_file(&pgn_path);
    }

    #[test]
    fn headless_whole_game_analysis_dialog_streaming_follow_cancel_and_strip() {
        use luft_engine::{EngineEvent, parse_line};
        use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
        use std::sync::mpsc;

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
            std::env::temp_dir().join(format!("luft_m73_batch_{}.toml", std::process::id()));
        let _ = std::fs::remove_file(&config_path);

        let mut cfg_store = ConfigStore::in_memory(config_path.clone());
        cfg_store
            .upsert_engine_profile(EngineProfile {
                id: "sf".to_owned(),
                name: "Stockfish".to_owned(),
                path: "/opt/stockfish".into(),
                kind: EngineKindOverride::AlphaBeta,
                ..EngineProfile::default()
            })
            .expect("sf");
        cfg_store
            .upsert_engine_profile(EngineProfile {
                id: "lc0".to_owned(),
                name: "Lc0".to_owned(),
                path: "/opt/lc0".into(),
                kind: EngineKindOverride::Mcts,
                ..EngineProfile::default()
            })
            .expect("lc0");
        cfg_store.set_active_engine("sf").expect("active sf");

        type LaunchedEngines = Rc<RefCell<Vec<(String, mpsc::Sender<EngineEvent>)>>>;
        let link = RecordingLink::default();
        let launched: LaunchedEngines = Rc::new(RefCell::new(Vec::new()));
        let link_for_factory = link.clone();
        let launched_for_factory = Rc::clone(&launched);
        let factory: EngineFactory = Box::new(move |profile| {
            let (tx, rx) = mpsc::channel();
            launched_for_factory
                .borrow_mut()
                .push((profile.id.clone(), tx));
            Ok(EngineSession::with_link(
                profile,
                Box::new(link_for_factory.clone()),
                rx,
            ))
        });

        let window = MainWindow::new().expect("create MainWindow");
        let controller = Rc::new(RefCell::new(
            UiController::with_sinks(
                HashMap::new(),
                cfg_store,
                Box::new(RecordingClipboard {
                    writes: Rc::new(RefCell::new(Vec::new())),
                    next_read: Rc::new(RefCell::new(None)),
                    read_count: Rc::new(RefCell::new(0)),
                    ..RecordingClipboard::default()
                }),
                Box::new(RecordingFileIo {
                    requests: Rc::new(RefCell::new(Vec::new())),
                    events: Rc::new(RefCell::new(Vec::new())),
                }),
            )
            .with_engine_factory(factory),
        ));
        wire_ui_callbacks(&window, Rc::clone(&controller));
        controller.borrow_mut().sync_all(&window);

        // Build Fool's mate: 1. f3 e5 2. g4 Qh4# with a manual comment on 2. g4.
        for san in ["f3", "e5", "g4", "Qh4#"] {
            controller
                .borrow_mut()
                .dispatch(&window, Action::PlaySanMove(san.to_owned()));
        }
        let main_line = controller.borrow().state.tree().main_line();
        let (root_id, f3_id, e5_id, g4_id, _qh4_id) = (
            main_line[0],
            main_line[1],
            main_line[2],
            main_line[3],
            main_line[4],
        );
        controller
            .borrow_mut()
            .dispatch(&window, Action::SelectNode(g4_id));
        controller
            .borrow_mut()
            .dispatch(&window, Action::SetComment("User note on g4.".to_owned()));
        controller
            .borrow_mut()
            .dispatch(&window, Action::SelectNode(root_id));
        assert!(!window.get_menu_has_auto_annotations());

        // Open Whole-Game Analysis dialog via Ctrl+Shift+A.
        let (ctrl_mod, meta_mod) = if cfg!(target_os = "macos") {
            (false, true)
        } else {
            (true, false)
        };
        assert!(window.invoke_key_pressed_event(
            SharedString::from("a"),
            ctrl_mod,
            meta_mod,
            false,
            true,
            false,
        ));
        assert!(window.get_game_analysis_open());
        assert!(!window.get_game_analysis_hide_depth());
        assert!(window.get_game_analysis_can_start());
        assert_eq!(
            window.get_game_analysis_auto_dir_label().as_str(),
            "Auto (Backwards)"
        );

        // Select Depth (index 1) for Stockfish, then switch to Lc0: Depth must hide and reset!
        window.invoke_game_analysis_limit_kind_selected(1);
        assert_eq!(window.get_game_analysis_limit_kind(), 1);
        window.invoke_game_analysis_engine_selected(SharedString::from("lc0"));
        assert!(window.get_game_analysis_hide_depth());
        assert_eq!(window.get_game_analysis_limit_kind(), 0);
        assert_eq!(
            window.get_game_analysis_auto_dir_label().as_str(),
            "Auto (Forwards)"
        );

        // Switch back to Stockfish, pick Depth 12, and start the batch analysis.
        window.invoke_game_analysis_engine_selected(SharedString::from("sf"));
        assert!(!window.get_game_analysis_hide_depth());
        window.invoke_game_analysis_limit_kind_selected(1);
        window.invoke_game_analysis_limit_preset_selected(0); // "12"
        assert_eq!(window.get_game_analysis_limit_text().as_str(), "12");
        window.invoke_game_analysis_start_requested();

        assert!(!window.get_game_analysis_open());
        assert!(window.get_batch_running());
        assert!(window.get_batch_follow_board());
        assert_eq!(launched.borrow().len(), 1);
        assert_eq!(launched.borrow()[0].0, "sf");

        let sf_tx = launched.borrow()[0].1.clone();
        sf_tx
            .send(EngineEvent::Ready {
                identity: EngineIdentity {
                    pid: 1,
                    name: Some("Stockfish 17".to_owned()),
                    author: None,
                    kind: EngineKind::AlphaBeta,
                    options: Vec::new(),
                    show_hidden: false,
                    skipped_options: Vec::new(),
                },
                restarts: 0,
            })
            .expect("ready");
        controller.borrow_mut().poll_engine(&window);

        // Live board following jumped to step 0 (`g4`, backwards order).
        assert_eq!(controller.borrow().state.current_node_id(), g4_id);
        assert_eq!(window.get_batch_detail().as_str(), "0 / 4 positions (0%)");
        let sent = link.take();
        assert!(sent.iter().any(|l| l == "go depth 12"), "{sent:?}");

        // Complete step 0 (`g4`): Black has mate in 1 (`Qh4#`).
        sf_tx
            .send(EngineEvent::Line(parse_line(
                "info depth 12 multipv 1 score mate 1 pv d8h4",
            )))
            .expect("info g4");
        sf_tx
            .send(EngineEvent::Line(parse_line("bestmove d8h4")))
            .expect("bm g4");
        controller.borrow_mut().poll_engine(&window);

        // Cache populated for `g4`, progress advanced to 1/4, board followed to `e5`.
        assert!(controller.borrow().analysis.get(g4_id).is_some());
        assert_eq!(controller.borrow().state.current_node_id(), e5_id);
        assert_eq!(window.get_batch_detail().as_str(), "1 / 4 positions (25%)");

        // Manual navigation pauses live following; clicking Follow re-enables it.
        window.invoke_nav_first();
        assert_eq!(controller.borrow().state.current_node_id(), root_id);
        assert!(!window.get_batch_follow_board());
        window.invoke_batch_follow_toggled();
        assert!(window.get_batch_follow_board());
        assert_eq!(controller.borrow().state.current_node_id(), e5_id);

        // Complete step 1 (`e5`, White to move, equal -0.20 with best `d2d4`):
        // streams Blunder (`??`), note, and best-line variation onto `g4`!
        sf_tx
            .send(EngineEvent::Line(parse_line(
                "info depth 12 multipv 1 score cp -20 pv d2d4",
            )))
            .expect("info e5");
        sf_tx
            .send(EngineEvent::Line(parse_line("bestmove d2d4")))
            .expect("bm e5");
        controller.borrow_mut().poll_engine(&window);
        assert_eq!(controller.borrow().state.current_node_id(), f3_id);
        assert_eq!(window.get_batch_tally().as_str(), "?? 1");
        assert!(window.get_menu_has_auto_annotations());

        // Complete steps 2 (`f3`) and 3 (`root`).
        sf_tx
            .send(EngineEvent::Line(parse_line(
                "info depth 12 multipv 1 score cp 50 pv e7e5",
            )))
            .expect("info f3");
        sf_tx
            .send(EngineEvent::Line(parse_line("bestmove e7e5")))
            .expect("bm f3");
        sf_tx
            .send(EngineEvent::Line(parse_line(
                "info depth 12 multipv 1 score cp 20 pv e2e4",
            )))
            .expect("info root");
        sf_tx
            .send(EngineEvent::Line(parse_line("bestmove e2e4")))
            .expect("bm root");
        controller.borrow_mut().poll_engine(&window);

        assert!(!window.get_batch_running());
        assert!(
            window
                .get_status_banner_text()
                .as_str()
                .contains("Game analysis complete (4 positions)")
        );
        assert!(controller.borrow().analysis.get(root_id).is_some());
        assert!(controller.borrow().analysis.get(f3_id).is_some());
        assert!(controller.borrow().analysis.get(e5_id).is_some());
        assert!(controller.borrow().analysis.get(g4_id).is_some());
        assert!(window.get_eval_graph().visible);
        assert!(!window.get_eval_graph().line_commands.is_empty());

        // Verify g4 kept the user comment alongside the auto-generated note, NAG, and variation.
        {
            let ctrl = controller.borrow();
            let g4_ann = ctrl.state.tree().node(g4_id).expect("g4").annotations();
            assert!(g4_ann.comment.contains("User note on g4."));
            assert!(g4_ann.comment.contains("Blunder. d4 was best."));
            assert_eq!(g4_ann.move_nag(), Some(Nag::BLUNDER));
            assert_eq!(
                ctrl.state.tree().node(e5_id).expect("e5").children().len(),
                2
            );
        }

        // Invoke "Remove Auto-Annotations" from Engine menu: strips generated annotations only.
        window.invoke_menu_action(SharedString::from("remove-auto-annotations"));
        assert!(!window.get_menu_has_auto_annotations());
        {
            let ctrl = controller.borrow();
            let g4_ann = ctrl.state.tree().node(g4_id).expect("g4").annotations();
            assert_eq!(g4_ann.comment, "User note on g4.");
            assert_eq!(g4_ann.move_nag(), None);
            assert_eq!(g4_ann.eval, None);
            assert_eq!(
                ctrl.state.tree().node(e5_id).expect("e5").children().len(),
                1
            );
        }

        // Start a second run on the already-warm Stockfish session (no second spawn!) and cancel.
        window.invoke_menu_action(SharedString::from("whole-game-analysis"));
        assert!(window.get_game_analysis_open());
        window.invoke_game_analysis_start_requested();
        assert_eq!(
            launched.borrow().len(),
            1,
            "warm session must be reused without respawning"
        );
        assert!(window.get_batch_running());
        assert!(!window.get_menu_can_undo(), "undo waits for the run");
        let _ = link.take();
        window.invoke_batch_cancel_requested();
        assert!(window.get_batch_cancelling());
        assert_eq!(link.take(), ["stop"]);

        sf_tx
            .send(EngineEvent::Line(parse_line("bestmove d8h4")))
            .expect("cancel bm");
        controller.borrow_mut().poll_engine(&window);
        assert!(!window.get_batch_running());
        assert_eq!(
            window.get_status_banner_text().as_str(),
            "Game analysis cancelled."
        );

        // Ctrl+Z is left to a focused text field, and otherwise undoes the annotation removal.
        let press = |key: &str, in_text_field: bool| {
            window.invoke_key_pressed_event(
                SharedString::from(key),
                ctrl_mod,
                meta_mod,
                false,
                false,
                in_text_field,
            )
        };
        assert!(window.get_menu_can_undo());
        assert!(!press("z", true));
        assert!(!window.get_menu_has_auto_annotations());
        assert!(press("z", false));
        assert!(window.get_menu_has_auto_annotations());
        assert!(window.get_menu_can_redo());

        // One step undoes the whole analysis run, the next one the comment typed before it.
        window.invoke_menu_action(SharedString::from("undo"));
        assert!(!window.get_menu_has_auto_annotations());
        controller
            .borrow_mut()
            .dispatch(&window, Action::SelectNode(g4_id));
        assert_eq!(window.get_comment_text().as_str(), "User note on g4.");
        assert!(press("z", false));
        assert_eq!(window.get_comment_text().as_str(), "");
        assert!(press("y", false));
        assert_eq!(window.get_comment_text().as_str(), "User note on g4.");

        // Undo the comment, `2... Qh4#`, and `2. g4`, then play a different second move: the
        // analysis cached for `2. g4` must not show up for it.
        for _ in 0..3 {
            assert!(press("z", false));
        }
        assert_eq!(controller.borrow().state.current_node_id(), e5_id);
        assert!(controller.borrow().analysis.get(g4_id).is_some());
        controller
            .borrow_mut()
            .dispatch(&window, Action::PlaySanMove("g3".to_owned()));
        {
            let ctrl = controller.borrow();
            let g3_id = ctrl.state.current_node_id();
            assert_ne!(g3_id, g4_id);
            assert!(ctrl.analysis.get(g3_id).is_none());
        }
        assert!(!window.get_menu_can_redo());

        let _ = std::fs::remove_file(&config_path);
    }

    #[test]
    fn headless_eval_graph_updates_live_hovers_and_clicks_to_navigate() {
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
            std::env::temp_dir().join(format!("luft_m74_graph_{}.toml", std::process::id()));
        let _ = std::fs::remove_file(&config_path);
        let cfg_store = ConfigStore::in_memory(config_path.clone());

        let window = MainWindow::new().expect("create MainWindow");
        let controller = Rc::new(RefCell::new(UiController::with_sinks(
            HashMap::new(),
            cfg_store,
            Box::new(RecordingClipboard {
                writes: Rc::new(RefCell::new(Vec::new())),
                next_read: Rc::new(RefCell::new(None)),
                read_count: Rc::new(RefCell::new(0)),
                ..RecordingClipboard::default()
            }),
            Box::new(RecordingFileIo {
                requests: Rc::new(RefCell::new(Vec::new())),
                events: Rc::new(RefCell::new(Vec::new())),
            }),
        )));
        wire_ui_callbacks(&window, Rc::clone(&controller));
        controller.borrow_mut().sync_all(&window);

        // Hidden on a fresh empty game.
        assert!(!window.get_eval_graph().visible);

        // Smart-pasting an annotated PGN with `[%eval]` tags and a blunder NAG displays the graph
        // immediately, even without any engine running.
        let pgn = "\
[Event \"Graph Test\"]
[Site \"?\"]
[Date \"2026.12.17\"]
[Round \"?\"]
[White \"A\"]
[Black \"B\"]
[Result \"0-1\"]

1. f3 { [%eval -0.50] } 1... e5 { [%eval 0.10] } 2. g4?? { [%eval #-1] [%luft eval=#-1;nag=4] } 2... Qh4# 0-1
";
        controller
            .borrow_mut()
            .dispatch(&window, Action::ApplySmartPaste(pgn.to_owned()));

        let main_line = controller.borrow().state.tree().main_line();
        assert_eq!(main_line.len(), 5);
        let (root_id, f3_id, e5_id, g4_id, qh4_id) = (
            main_line[0],
            main_line[1],
            main_line[2],
            main_line[3],
            main_line[4],
        );

        let graph = window.get_eval_graph();
        assert!(graph.visible);
        assert!(!graph.line_commands.is_empty());
        assert!(!graph.white_area_commands.is_empty());
        assert!(!graph.black_area_commands.is_empty());
        assert!(graph.cursor_on_main_line);
        assert_eq!(window.get_eval_graph_ticks().row_count(), 2);
        // Blunder marker on `2. g4??` (kind = 3).
        let markers = window.get_eval_graph_markers();
        assert!(
            (0..markers.row_count()).any(|i| {
                markers
                    .row_data(i)
                    .is_some_and(|m| m.kind == 3 && (m.x - 0.75).abs() < 1e-4)
            }),
            "expected blunder marker at x=0.75"
        );

        // Hovering updates the header readout and hover indicator without navigating away.
        assert_eq!(controller.borrow().state.current_node_id(), root_id);
        window.invoke_eval_graph_hovered(0.5); // 1... e5
        let hovered = window.get_eval_graph();
        assert!(hovered.hover_active);
        assert_eq!(hovered.header_left.as_str(), "1... e5");
        assert!(hovered.header_right.as_str().starts_with("+0.1"));
        assert_eq!(controller.borrow().state.current_node_id(), root_id);

        // Unhovering restores the active cursor readout.
        window.invoke_eval_graph_unhovered();
        let unhovered = window.get_eval_graph();
        assert!(!unhovered.hover_active);
        assert_eq!(unhovered.header_left.as_str(), "Eval · Start");

        // Clicking on the graph jumps directly to the nearest main-line move and moves the cursor.
        window.invoke_eval_graph_clicked(0.75); // 2. g4??
        assert_eq!(controller.borrow().state.current_node_id(), g4_id);
        let at_g4 = window.get_eval_graph();
        assert!((at_g4.cursor_x - 0.75).abs() < 1e-4);
        assert!(at_g4.cursor_has_y);
        assert!(at_g4.cursor_on_main_line);
        assert_eq!(at_g4.header_left.as_str(), "Eval · 2. g4");
        assert!(at_g4.header_right.as_str().contains("#-1"));

        // Clicking the right edge jumps to terminal checkmate `2... Qh4#` (E = 0.0).
        window.invoke_eval_graph_clicked(1.0);
        assert_eq!(controller.borrow().state.current_node_id(), qh4_id);
        assert_eq!(
            window.get_eval_graph().header_left.as_str(),
            "Eval · 2... Qh4#"
        );

        // Enter a side variation off `f3`: cursor tracks main-line ancestor (`f3`) as off-main-line,
        // and clicking the graph returns cleanly to the clicked main-line move (`e5`).
        controller
            .borrow_mut()
            .dispatch(&window, Action::SelectNode(f3_id));
        controller
            .borrow_mut()
            .dispatch(&window, Action::PlaySanMove("d5".to_owned()));
        let in_var = window.get_eval_graph();
        assert!(!in_var.cursor_on_main_line);
        assert!((in_var.cursor_x - 0.25).abs() < 1e-4);
        assert_eq!(in_var.header_left.as_str(), "Main line · 1. f3");

        window.invoke_eval_graph_clicked(0.5);
        assert_eq!(controller.borrow().state.current_node_id(), e5_id);
        assert!(window.get_eval_graph().cursor_on_main_line);

        // Removing auto-annotations strips `2. g4??`'s generated `[%eval]` and blunder marker while
        // keeping the user/manual `[%eval]` tags on `1. f3` and `1... e5` visible.
        window.invoke_menu_action(SharedString::from("remove-auto-annotations"));
        assert!(window.get_eval_graph().visible);
        let markers_after = window.get_eval_graph_markers();
        assert!(
            !(0..markers_after.row_count())
                .any(|i| markers_after.row_data(i).is_some_and(|m| m.kind == 3)),
            "auto-tagged blunder marker should be removed"
        );

        // Starting a New Game clears the graph and hides it again.
        window.invoke_menu_action(SharedString::from("new-game"));
        assert!(!window.get_eval_graph().visible);

        let _ = std::fs::remove_file(&config_path);
    }

    #[test]
    fn headless_link_import_via_smart_paste_and_file_menu_dialog() {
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

        let dir = locate_piece_set_dir(DEFAULT_PIECE_SET).expect("cburnett directory must exist");
        let pieces = load_piece_images(&dir).expect("cburnett SVGs must load");
        let clipboard_content = Rc::new(RefCell::new(None));
        let link_requests = Rc::new(RefCell::new(Vec::new()));
        let link_events = Rc::new(RefCell::new(Vec::new()));
        let controller = Rc::new(RefCell::new(
            UiController::with_sinks(
                pieces,
                ConfigStore::in_memory(PathBuf::from("test-link-import.toml")),
                Box::new(RecordingClipboard {
                    writes: Rc::new(RefCell::new(Vec::new())),
                    next_read: Rc::clone(&clipboard_content),
                    read_count: Rc::new(RefCell::new(0)),
                    ..RecordingClipboard::default()
                }),
                Box::new(RecordingFileIo {
                    requests: Rc::new(RefCell::new(Vec::new())),
                    events: Rc::new(RefCell::new(Vec::new())),
                }),
            )
            .with_link_import(Box::new(RecordingLinkImport::new(
                Rc::clone(&link_requests),
                Rc::clone(&link_events),
            ))),
        ));

        let window = MainWindow::new().expect("MainWindow must instantiate headlessly");
        controller.borrow_mut().sync_all(&window);
        wire_ui_callbacks(&window, Rc::clone(&controller));

        // 1. Smart Paste of a Chess.com URL submits off-UI fetch, streams progress, and loads game.
        *clipboard_content.borrow_mut() =
            Some("https://www.chess.com/game/live/123456789012".to_string());
        window.invoke_menu_action(SharedString::from(MenuCommand::SmartPaste.as_id()));
        assert!(window.get_link_import_running());
        assert_eq!(link_requests.borrow().len(), 1);
        let (req1, link1) = link_requests.borrow()[0].clone();
        assert_eq!(
            link1,
            ChessLink::ChessComGame {
                kind: luft::ChessComGameKind::Live,
                id: "123456789012".to_string(),
            }
        );

        link_events.borrow_mut().push(LinkImportEvent::Progress {
            request_id: req1,
            message: "Fetching Chess.com archive for hikaru (2024-06)...".to_string(),
        });
        controller.borrow_mut().poll_link_import(&window);
        assert!(window.get_link_import_running());
        assert_eq!(
            window.get_link_import_status().as_str(),
            "Fetching Chess.com archive for hikaru (2024-06)..."
        );

        let chesscom_games =
            luft_core::parse_pgn_games("[White \"Hikaru\"]\n[Black \"Magnus\"]\n\n1. e4 e5 *\n")
                .expect("valid game");
        link_events.borrow_mut().push(LinkImportEvent::Loaded {
            request_id: req1,
            result: luft::FetchedLink {
                link: link1,
                games: chesscom_games,
                initial_game_index: 0,
            },
        });
        controller.borrow_mut().poll_link_import(&window);
        assert!(!window.get_link_import_running());
        assert!(!window.get_game_picker_open());
        assert!(!window.get_status_banner_is_error());
        assert_eq!(
            window.get_status_banner_text().as_str(),
            "Imported Chess.com live game 123456789012"
        );
        assert_eq!(
            controller.borrow().state.tree().header("White"),
            Some("Hikaru")
        );

        // 2. Smart Paste of an unsupported URL shows clear error suggesting PGN paste without network call.
        *clipboard_content.borrow_mut() = Some("https://example.org/chess/42".to_string());
        window.invoke_menu_action(SharedString::from(MenuCommand::SmartPaste.as_id()));
        assert!(!window.get_link_import_running());
        assert_eq!(link_requests.borrow().len(), 1);
        assert!(window.get_status_banner_is_error());
        assert!(window.get_status_banner_text().as_str().contains("PGN"));

        // 3. File -> Import from Link... dialog: Paste, invalid URL validation, then valid study chapter link.
        window.invoke_menu_action(SharedString::from(MenuCommand::ImportLink.as_id()));
        assert!(window.get_link_import_open());
        assert_eq!(window.get_link_import_url().as_str(), "");
        assert!(!window.get_link_import_can_submit());

        // Invalid link keeps dialog open and displays red error suggesting PGN paste.
        window.invoke_link_import_url_changed(SharedString::from("https://lichess.org/training"));
        assert!(!window.get_link_import_can_submit());
        window.invoke_link_import_submitted();
        assert!(window.get_link_import_open());
        assert!(window.get_link_import_error().as_str().contains("PGN"));

        // Paste button fills clipboard URL, clears error, and displays live recognition hint.
        *clipboard_content.borrow_mut() =
            Some("https://lichess.org/study/XyZ98765/ChApTeR2".to_string());
        window.invoke_link_import_paste_requested();
        assert_eq!(
            window.get_link_import_url().as_str(),
            "https://lichess.org/study/XyZ98765/ChApTeR2"
        );
        assert_eq!(window.get_link_import_error().as_str(), "");
        assert!(window.get_link_import_can_submit());
        assert!(
            window
                .get_link_import_hint()
                .as_str()
                .contains("Lichess study XyZ98765")
        );

        // Submit closes dialog and dispatches background fetch.
        window.invoke_link_import_submitted();
        assert!(!window.get_link_import_open());
        assert!(window.get_link_import_running());
        assert_eq!(link_requests.borrow().len(), 2);
        let (req2, link2) = link_requests.borrow()[1].clone();

        // Linked chapter selects `initial_game_index` directly without opening the picker.
        let study_games = luft_core::parse_pgn_games(
            "[Event \"Chapter 1\"]\n\n1. e4 e5 *\n\n[Event \"Chapter 2\"]\n\n1. d4 d5 *\n",
        )
        .expect("two chapters");
        link_events.borrow_mut().push(LinkImportEvent::Loaded {
            request_id: req2,
            result: luft::FetchedLink {
                link: link2,
                games: study_games,
                initial_game_index: 1,
            },
        });
        controller.borrow_mut().poll_link_import(&window);
        assert!(!window.get_link_import_running());
        assert!(!window.get_game_picker_open());
        assert_eq!(controller.borrow().state.active_game_index(), 1);
        assert_eq!(window.get_game_badge_label().as_str(), "Game 2/2");
        assert_eq!(
            window.get_status_banner_text().as_str(),
            "Imported Lichess study XyZ98765 (chapter 2/2)"
        );

        // 4. Whole study URL (without chapter ID) opens the multi-game picker on load.
        window.invoke_menu_action(SharedString::from(MenuCommand::ImportLink.as_id()));
        window.invoke_link_import_url_changed(SharedString::from("lichess.org/study/AbCd1234"));
        window.invoke_link_import_submitted();
        let (req3, link3) = link_requests.borrow()[2].clone();
        let whole_study = luft_core::parse_pgn_games("1. c4 e5 *\n\n1. Nf3 d5 *\n").expect("study");
        link_events.borrow_mut().push(LinkImportEvent::Loaded {
            request_id: req3,
            result: luft::FetchedLink {
                link: link3,
                games: whole_study,
                initial_game_index: 0,
            },
        });
        controller.borrow_mut().poll_link_import(&window);
        assert!(window.get_game_picker_open());
        assert_eq!(
            window.get_status_banner_text().as_str(),
            "Imported Lichess study AbCd1234 (2 chapters)"
        );
        window.invoke_game_picker_closed();

        // 5. Cancelling an in-flight import hides the progress bar and ignores late events.
        *clipboard_content.borrow_mut() = Some("https://lichess.org/q7ZvsdUF".to_string());
        window.invoke_menu_action(SharedString::from(MenuCommand::SmartPaste.as_id()));
        assert!(window.get_link_import_running());
        let (req4, link4) = link_requests.borrow()[3].clone();
        window.invoke_link_import_cancelled();
        assert!(!window.get_link_import_running());
        assert_eq!(
            window.get_status_banner_text().as_str(),
            "Link import cancelled"
        );
        let late_games = luft_core::parse_pgn_games("[White \"Late\"]\n\n1. g4 *\n").expect("pgn");
        link_events.borrow_mut().push(LinkImportEvent::Loaded {
            request_id: req4,
            result: luft::FetchedLink {
                link: link4,
                games: late_games,
                initial_game_index: 0,
            },
        });
        controller.borrow_mut().poll_link_import(&window);
        assert_ne!(
            controller.borrow().state.tree().header("White"),
            Some("Late"),
            "cancelled import must not replace the active game"
        );

        // 6. Failed network fetch hides progress bar, shows clear error suggesting PGN paste, and preserves game.
        *clipboard_content.borrow_mut() = Some("https://lichess.org/Missing1".to_string());
        window.invoke_menu_action(SharedString::from(MenuCommand::SmartPaste.as_id()));
        let (req5, link5) = link_requests.borrow()[4].clone();
        link_events.borrow_mut().push(LinkImportEvent::Failed {
            request_id: req5,
            link: link5,
            error: "Lichess game Missing1 was not found (it may be private or deleted) — paste the PGN instead".to_string(),
        });
        controller.borrow_mut().poll_link_import(&window);
        assert!(!window.get_link_import_running());
        assert!(window.get_status_banner_is_error());
        assert!(
            window
                .get_status_banner_text()
                .as_str()
                .contains("paste the PGN instead")
        );
    }

    #[test]
    fn slint_keys_conversion_covers_every_default_binding_and_special_key() {
        let keymap = Keymap::default();
        for binding in keymap.bindings() {
            let keys = key_chord_to_slint_keys(Some(binding.chord));
            assert_ne!(
                keys,
                Keys::default(),
                "expected non-empty slint::Keys for {:?}",
                binding.chord
            );
        }

        let extra_chords = [
            KeyChord::unmodified(Key::Home),
            KeyChord::unmodified(Key::End),
            KeyChord::unmodified(Key::PageUp),
            KeyChord::unmodified(Key::PageDown),
            KeyChord::unmodified(Key::Delete),
            KeyChord::unmodified(Key::Tab),
            KeyChord::unmodified(Key::Enter),
            KeyChord::unmodified(Key::F(12)),
            KeyChord::unmodified(Key::char('?')),
            KeyChord::unmodified(Key::char(',')),
            KeyChord::primary(Key::char('+')),
            KeyChord::shift(Key::Left),
            KeyChord::shift(Key::Right),
        ];
        for chord in extra_chords {
            assert_ne!(
                key_chord_to_slint_keys(Some(chord)),
                Keys::default(),
                "expected non-empty slint::Keys for {chord:?}"
            );
        }

        assert_eq!(key_chord_to_slint_keys(None), Keys::default());
        assert_eq!(
            slint_text_to_key(&char::from(SlintKey::Shift).to_string(), false),
            None
        );
        assert_eq!(
            slint_text_to_key(&char::from(SlintKey::Delete).to_string(), false),
            Some(Key::Delete)
        );
        assert_eq!(
            slint_text_to_key(&char::from(SlintKey::PageUp).to_string(), false),
            Some(Key::PageUp)
        );
    }

    #[test]
    fn headless_shortcuts_remapping_persistence_and_cheat_sheet_overlay() {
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

        let dir = std::env::temp_dir().join(format!("luft-m91-shortcuts-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create test dir");
        let cfg_path = dir.join("config.toml");

        let config = ConfigStore::load_from_path(cfg_path.clone());
        let controller = Rc::new(RefCell::new(UiController::with_sinks(
            PieceAtlas::new(),
            config,
            Box::new(RecordingClipboard {
                writes: Rc::new(RefCell::new(Vec::new())),
                next_read: Rc::new(RefCell::new(None)),
                read_count: Rc::new(RefCell::new(0)),
                ..RecordingClipboard::default()
            }),
            Box::new(RecordingFileIo {
                requests: Rc::new(RefCell::new(Vec::new())),
                events: Rc::new(RefCell::new(Vec::new())),
            }),
        )));
        let window = MainWindow::new().expect("headless MainWindow");
        slint::set_xdg_app_id(APP_ID).expect("set xdg app id after MainWindow::new");
        let pref = PreferencesWindow::new().expect("headless PreferencesWindow");
        controller
            .borrow_mut()
            .set_preferences_window(pref.as_weak());
        controller.borrow_mut().sync_all(&window);
        controller
            .borrow_mut()
            .sync_preferences(&pref, false, false);
        wire_ui_callbacks(&window, Rc::clone(&controller));
        wire_preferences_callbacks(&window, &pref, Rc::clone(&controller));

        // 1. Seed two moves and verify new default Shift+Left / Shift+Right navigation.
        controller
            .borrow_mut()
            .dispatch(&window, Action::PlaySanMove("e4".to_owned()));
        controller
            .borrow_mut()
            .dispatch(&window, Action::PlaySanMove("e5".to_owned()));
        let end_node = controller.borrow().state.current_node_id();
        let root_node = controller.borrow().state.tree().root();

        assert!(window.invoke_key_pressed_event(
            SharedString::from(char::from(SlintKey::LeftArrow).to_string()),
            false,
            false,
            false,
            true,
            false,
        ));
        assert_eq!(controller.borrow().state.current_node_id(), root_node);
        assert!(window.invoke_key_pressed_event(
            SharedString::from(char::from(SlintKey::RightArrow).to_string()),
            false,
            false,
            false,
            true,
            false,
        ));
        assert_eq!(controller.borrow().state.current_node_id(), end_node);

        // 2. Pressing `?` (including with Shift=true as sent on US/DE keyboards) toggles the cheat sheet.
        assert!(!window.get_shortcut_help_open());
        assert!(!window.invoke_key_pressed_event(
            SharedString::from("?"),
            false,
            false,
            false,
            true,
            true, // suppressed while typing in text input
        ));
        assert!(!window.get_shortcut_help_open());

        assert!(window.invoke_key_pressed_event(
            SharedString::from("?"),
            false,
            false,
            false,
            true,
            false,
        ));
        assert!(window.get_shortcut_help_open());
        assert!(window.get_shortcut_help_left().row_count() > 0);
        assert!(window.get_shortcut_help_right().row_count() > 0);

        // Pressing `?` again closes it.
        assert!(window.invoke_key_pressed_event(
            SharedString::from("?"),
            false,
            false,
            false,
            true,
            false,
        ));
        assert!(!window.get_shortcut_help_open());

        // Help -> Keyboard Shortcuts opens it, and "Customize…" closes it & switches Preferences to tab 4.
        window.invoke_menu_action(SharedString::from(MenuCommand::ShortcutHelp.as_id()));
        assert!(window.get_shortcut_help_open());
        window.invoke_shortcut_help_open_preferences();
        assert!(!window.get_shortcut_help_open());
        assert_eq!(pref.get_active_tab(), 4);

        // 3. Interactive key recording in Preferences -> Shortcuts + conflict resolution (Option A).
        pref.invoke_shortcut_record_toggled(SharedString::from("first_move"));
        assert_eq!(pref.get_shortcut_recording_id().as_str(), "first_move");
        // Bare Shift key press is ignored and keeps recording active.
        pref.invoke_shortcut_key_recorded(
            SharedString::from("first_move"),
            SharedString::from(char::from(SlintKey::Shift).to_string()),
            false,
            false,
            false,
            true,
        );
        assert_eq!(pref.get_shortcut_recording_id().as_str(), "first_move");
        // Recording `Home` rebinds `first_move`, saves `[shortcuts]` to config.toml, and updates menu keys.
        pref.invoke_shortcut_key_recorded(
            SharedString::from("first_move"),
            SharedString::from(char::from(SlintKey::Home).to_string()),
            false,
            false,
            false,
            false,
        );
        assert_eq!(pref.get_shortcut_recording_id().as_str(), "");
        assert!(pref.get_shortcuts_has_overrides());
        assert_eq!(
            window.get_menu_shortcuts().first_move.keys,
            key_chord_to_slint_keys(Some(KeyChord::unmodified(Key::Home)))
        );

        // Old `Shift+Left` no longer fires; new `Home` jumps to root.
        assert!(!window.invoke_key_pressed_event(
            SharedString::from(char::from(SlintKey::LeftArrow).to_string()),
            false,
            false,
            false,
            true,
            false,
        ));
        assert!(window.invoke_key_pressed_event(
            SharedString::from(char::from(SlintKey::Home).to_string()),
            false,
            false,
            false,
            false,
            false,
        ));
        assert_eq!(controller.borrow().state.current_node_id(), root_node);

        // Rebinding `flip_board` to `A` displaces `toggle_arrows` and shows an inline notice.
        pref.invoke_shortcut_key_recorded(
            SharedString::from("flip_board"),
            SharedString::from("a"),
            false,
            false,
            false,
            false,
        );
        assert!(
            pref.get_shortcut_notice()
                .as_str()
                .contains("Toggle engine arrows")
        );
        assert!(!pref.get_shortcut_notice_is_error());
        assert_eq!(
            controller.borrow().keymap.chord_for(&Action::FlipBoard),
            Some(KeyChord::unmodified(Key::char('a')))
        );
        assert_eq!(
            controller.borrow().keymap.chord_for(&Action::ToggleArrows),
            None
        );
        assert_eq!(
            window.get_menu_shortcuts().show_engine_arrows.keys,
            Keys::default()
        );

        // Reloading config from disk preserves overrides cleanly.
        let reloaded_cfg = ConfigStore::load_from_path(cfg_path.clone());
        let (reloaded_keymap, warnings) = Keymap::from_overrides(&reloaded_cfg.config().shortcuts);
        assert!(warnings.is_empty());
        assert_eq!(
            reloaded_keymap.chord_for(&Action::FirstMove),
            Some(KeyChord::unmodified(Key::Home))
        );
        assert_eq!(
            reloaded_keymap.chord_for(&Action::FlipBoard),
            Some(KeyChord::unmodified(Key::char('a')))
        );
        assert_eq!(reloaded_keymap.chord_for(&Action::ToggleArrows), None);

        // Reset All Defaults clears `[shortcuts]` from disk and restores defaults.
        pref.invoke_shortcuts_reset_all();
        assert!(!pref.get_shortcuts_has_overrides());
        assert_eq!(
            controller.borrow().keymap.chord_for(&Action::FirstMove),
            Some(KeyChord::shift(Key::Left))
        );
        let on_disk = std::fs::read_to_string(&cfg_path).expect("read config");
        assert!(!on_disk.contains("[shortcuts]"), "{on_disk}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn headless_engine_io_log_viewer_banner_actions_and_about_dialog() {
        use luft_engine::{EngineEvent, UciLogDirection, UciLogEntry, parse_line};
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

        let clip_writes = Rc::new(RefCell::new(Vec::new()));
        let clipboard = RecordingClipboard {
            writes: Rc::clone(&clip_writes),
            next_read: Rc::new(RefCell::new(None)),
            read_count: Rc::new(RefCell::new(0)),
            ..RecordingClipboard::default()
        };
        let file_io = RecordingFileIo {
            requests: Rc::new(RefCell::new(Vec::new())),
            events: Rc::new(RefCell::new(Vec::new())),
        };
        let mut config = ConfigStore::in_memory(PathBuf::from("/tmp/luft-m92-config.toml"));
        config.config_mut().engines.push(EngineProfile {
            id: "sf".to_owned(),
            name: "Stockfish".to_owned(),
            path: PathBuf::from("/usr/bin/stockfish"),
            ..EngineProfile::default()
        });

        let (tx, rx) = std::sync::mpsc::channel();
        let rx_slot = Rc::new(RefCell::new(Some(rx)));
        let rx_slot_for_factory = Rc::clone(&rx_slot);
        let factory: EngineFactory = Box::new(move |profile| {
            let link = RecordingLink(std::sync::Arc::new(std::sync::Mutex::new(Vec::new())));
            let rx = rx_slot_for_factory
                .borrow_mut()
                .take()
                .expect("single fake engine spawn");
            Ok(EngineSession::with_link(profile, Box::new(link), rx))
        });

        let controller = Rc::new(RefCell::new(
            UiController::with_sinks(
                HashMap::new(),
                config,
                Box::new(clipboard),
                Box::new(file_io),
            )
            .with_engine_factory(factory),
        ));
        let window = MainWindow::new().expect("headless MainWindow");
        slint::set_xdg_app_id(APP_ID).expect("set xdg app id after MainWindow::new");
        let pref = PreferencesWindow::new().expect("headless PreferencesWindow");
        let log_win = EngineLogWindow::new().expect("headless EngineLogWindow");
        controller.borrow_mut().sync_all(&window);
        wire_ui_callbacks(&window, Rc::clone(&controller));
        wire_preferences_callbacks(&window, &pref, Rc::clone(&controller));
        wire_engine_log_callbacks(&window, &log_win, Rc::clone(&controller));

        // 1. About Luft dialog (`Help -> About Luft`): shows version/license/repo/config, copies to
        //    clipboard, and closes on `Esc`.
        assert!(!window.get_about_open());
        window.invoke_menu_action(SharedString::from("about"));
        assert!(window.get_about_open());
        assert_eq!(
            window.get_about_version().as_str(),
            env!("CARGO_PKG_VERSION")
        );
        assert_eq!(
            window.get_about_license().as_str(),
            env!("CARGO_PKG_LICENSE")
        );
        assert_eq!(
            window.get_about_config_path().as_str(),
            "/tmp/luft-m92-config.toml"
        );
        window.invoke_about_copy_repository();
        assert_eq!(
            clip_writes.borrow().last().map(String::as_str),
            Some(env!("CARGO_PKG_REPOSITORY"))
        );
        window.invoke_about_copy_config_path();
        assert_eq!(
            clip_writes.borrow().last().map(String::as_str),
            Some("/tmp/luft-m92-config.toml")
        );
        assert!(window.invoke_key_pressed_event(
            SharedString::from(char::from(SlintKey::Escape).to_string()),
            false,
            false,
            false,
            false,
            false,
        ));
        assert!(!window.get_about_open());

        // 2. Engine I/O Log viewer: opening when empty enables capture automatically, streams raw
        //    UCI lines, supports Hide info + direction filter + Copy Log + Clear.
        assert!(!window.get_menu_engine_io_logging());
        window.invoke_menu_action(SharedString::from("open-engine-io-log"));
        assert!(window.get_menu_engine_io_logging());
        assert!(log_win.get_capture_enabled());

        // Launch fake engine and emit raw IoLog entries + stderr + fatal crash.
        window.invoke_menu_action(SharedString::from("toggle-analysis"));
        tx.send(EngineEvent::IoLog(UciLogEntry {
            direction: UciLogDirection::ToEngine,
            line: "uci".to_owned(),
        }))
        .expect("send");
        tx.send(EngineEvent::IoLog(UciLogEntry {
            direction: UciLogDirection::FromEngine,
            line: "info depth 12 score cp 20 pv e2e4".to_owned(),
        }))
        .expect("send");
        tx.send(EngineEvent::IoLog(UciLogEntry {
            direction: UciLogDirection::FromEngine,
            line: "bestmove e2e4".to_owned(),
        }))
        .expect("send");
        tx.send(EngineEvent::IoLog(UciLogEntry {
            direction: UciLogDirection::Stderr,
            line: "fatal weights error".to_owned(),
        }))
        .expect("send");
        tx.send(EngineEvent::Line(parse_line("bestmove e2e4")))
            .expect("send");
        tx.send(EngineEvent::Stderr("fatal weights error".to_owned()))
            .expect("send");
        tx.send(EngineEvent::Crashed {
            exit_code: Some(1),
            restarting: false,
        })
        .expect("send");
        controller.borrow_mut().poll_engine(&window);

        // Fatal crash banner includes stderr detail and offers the "Engine Log" quick action.
        assert!(window.get_status_banner_is_error());
        assert!(
            window
                .get_status_banner_text()
                .as_str()
                .contains("fatal weights error"),
            "{}",
            window.get_status_banner_text()
        );
        assert_eq!(
            window.get_status_banner_action_label().as_str(),
            "Engine Log"
        );

        // All 4 log entries appear in EngineLogWindow; Hide info hides the `info depth ...` row.
        assert_eq!(log_win.get_rows().row_count(), 4);
        log_win.invoke_hide_info_toggled();
        assert_eq!(log_win.get_rows().row_count(), 3);
        log_win.invoke_copy_requested();
        let copied = clip_writes.borrow().last().cloned().expect("copied log");
        assert!(copied.contains(">> uci"), "{copied}");
        assert!(!copied.contains("info depth 12"), "{copied}");
        assert!(copied.contains("ERR fatal weights error"), "{copied}");

        // Copy Line callback copies a single inspected line to the clipboard.
        log_win.invoke_copy_line_requested(SharedString::from("[00:00.000] [Mock] >> uci"));
        assert_eq!(
            clip_writes.borrow().last().map(String::as_str),
            Some("[00:00.000] [Mock] >> uci")
        );

        // Sliding window caps visible rows cleanly at MAX_VISIBLE_LOG_ROWS under a burst.
        log_win.invoke_hide_info_toggled(); // show all again
        {
            let mut ctrl = controller.borrow_mut();
            for idx in 0..(MAX_VISIBLE_LOG_ROWS + 25) {
                ctrl.engine_io_log.push(
                    "Mock",
                    UciLogEntry {
                        direction: UciLogDirection::FromEngine,
                        line: format!("info depth {idx} score cp 12 pv e2e4"),
                    },
                );
            }
            ctrl.sync_engine_log_window(true);
        }
        assert_eq!(log_win.get_rows().row_count(), MAX_VISIBLE_LOG_ROWS);

        // Clear empties rows and summary; closing hides cleanly without crashing.
        log_win.invoke_clear_requested();
        assert_eq!(log_win.get_rows().row_count(), 0);
        log_win.invoke_close_requested();
        assert!(!controller.borrow().engine_log_visible);

        // Clicking the "Engine Log" banner action reopens the viewer.
        window.invoke_status_banner_action_clicked();
        assert!(controller.borrow().engine_log_visible);
    }

    #[test]
    fn downsample_texture_swatch_caps_large_images_and_keeps_small_ones() {
        let mut large_buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(512, 256);
        for px in large_buf.make_mut_slice() {
            *px = slint::Rgba8Pixel::new(120, 80, 40, 255);
        }
        let large = Image::from_rgba8(large_buf);
        let swatch = downsample_texture_swatch(&large, BOARD_SWATCH_MAX_PX);
        assert_eq!(swatch.size().width, BOARD_SWATCH_MAX_PX);
        assert_eq!(swatch.size().height, BOARD_SWATCH_MAX_PX / 2);
        let rgba = swatch.to_rgba8().expect("swatch must have RGBA pixels");
        assert_eq!(rgba.as_slice()[0], slint::Rgba8Pixel::new(120, 80, 40, 255));

        let small_buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(32, 32);
        let small = Image::from_rgba8(small_buf);
        let unchanged = downsample_texture_swatch(&small, BOARD_SWATCH_MAX_PX);
        assert_eq!(unchanged.size().width, 32);
        assert_eq!(unchanged.size().height, 32);
    }

    #[test]
    fn headless_multi_game_picker_and_incremental_move_list_stay_consistent() {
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

        let config_path = std::env::temp_dir().join(format!(
            "luft_m93_picker_movelist_{}.toml",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&config_path);

        let window = MainWindow::new().expect("create MainWindow");
        let controller = Rc::new(RefCell::new(UiController::with_sinks(
            HashMap::new(),
            ConfigStore::in_memory(config_path.clone()),
            Box::new(RecordingClipboard {
                writes: Rc::new(RefCell::new(Vec::new())),
                next_read: Rc::new(RefCell::new(None)),
                read_count: Rc::new(RefCell::new(0)),
                ..RecordingClipboard::default()
            }),
            Box::new(RecordingFileIo {
                requests: Rc::new(RefCell::new(Vec::new())),
                events: Rc::new(RefCell::new(Vec::new())),
            }),
        )));
        wire_ui_callbacks(&window, Rc::clone(&controller));
        controller.borrow_mut().sync_all(&window);

        let pgn = generate_thousand_game_pgn(50);
        let games = luft_core::parse_pgn_bytes(pgn.as_bytes()).expect("parse 50 games");
        controller.borrow_mut().dispatch(
            &window,
            Action::PgnFileLoaded {
                path: PathBuf::from("/tmp/fifty_games.pgn"),
                games,
            },
        );

        // Picker opens with all 50 summaries, then frees them once a game is selected.
        assert!(window.get_game_picker_open());
        assert_eq!(window.get_game_picker_items().row_count(), 50);
        assert_eq!(
            window
                .get_game_picker_items()
                .row_data(49)
                .expect("last game")
                .number_label
                .as_str(),
            "50"
        );

        controller
            .borrow_mut()
            .dispatch(&window, Action::SelectGame(37));
        assert!(!window.get_game_picker_open());
        assert_eq!(window.get_game_picker_items().row_count(), 0);
        assert_eq!(window.get_game_badge_label().as_str(), "Game 38/50");

        // Navigate across main line and into a variation, verifying incremental MoveListRow updates
        // match a fresh projection on every step.
        let actions = [
            Action::NextMove,
            Action::NextMove,
            Action::NextMove,
            Action::NextMove,
            Action::NextMove,
            Action::NextMove,
            Action::NextMove,
            Action::NextMove,
            Action::NextMove,
            Action::NextMove, // 5... a6 (has sibling variation 5... Nc6)
            Action::NextVariation,
            Action::NextMove,
            Action::ReturnToMainLine,
            Action::LastMove,
            Action::FirstMove,
        ];
        for action in actions {
            controller.borrow_mut().dispatch(&window, action);
            let expected_view = project_move_list(&controller.borrow().state);
            let model = window.get_move_rows();
            assert_eq!(model.row_count(), expected_view.rows.len());
            let mut main_idx = 0usize;
            for (idx, expected) in expected_view.rows.iter().enumerate() {
                let actual = model.row_data(idx).expect("row");
                match &expected.kind {
                    MoveRowKind::MainPair {
                        white_active,
                        black_active,
                        white_text,
                        black_text,
                        ..
                    } => {
                        let zebra = main_idx % 2 == 1;
                        main_idx += 1;
                        assert!(!actual.is_variation);
                        assert_eq!(actual.zebra, zebra);
                        assert_eq!(actual.white_active, *white_active);
                        assert_eq!(actual.black_active, *black_active);
                        assert_eq!(actual.white_text.as_str(), white_text.as_str());
                        assert_eq!(actual.black_text.as_str(), black_text.as_str());
                    }
                    MoveRowKind::VariationLine {
                        indent_level,
                        tokens,
                    } => {
                        assert!(actual.is_variation);
                        assert_eq!(actual.indent_level, i32::from(*indent_level));
                        assert_eq!(actual.tokens.row_count(), tokens.len());
                        for (t_idx, expected_tok) in tokens.iter().enumerate() {
                            let actual_tok = actual.tokens.row_data(t_idx).expect("token");
                            assert_eq!(actual_tok.is_active, expected_tok.is_active);
                            assert_eq!(actual_tok.text.as_str(), expected_tok.text.as_str());
                        }
                    }
                }
            }
        }
    }

    fn read_rss_kib() -> Option<u64> {
        let status = std::fs::read_to_string("/proc/self/status").ok()?;
        for line in status.lines() {
            if let Some(rest) = line.strip_prefix("VmRSS:") {
                return rest.split_whitespace().next()?.parse().ok();
            }
        }
        None
    }

    fn generate_thousand_game_pgn(count: usize) -> String {
        // Realistic ~40-move (80-ply) annotated game with [%eval], [%clk], and a variation.
        const SAMPLE_MOVES: &str = "\
1. e4 { [%eval 0.25] [%clk 0:10:00] } 1... c5 { [%eval 0.32] [%clk 0:09:58] } \
2. Nf3 { [%eval 0.28] [%clk 0:09:55] } 2... d6 { [%eval 0.35] [%clk 0:09:53] } \
3. d4 { [%eval 0.30] [%clk 0:09:50] } 3... cxd4 { [%eval 0.31] [%clk 0:09:49] } \
4. Nxd4 { [%eval 0.30] [%clk 0:09:47] } 4... Nf6 { [%eval 0.32] [%clk 0:09:45] } \
5. Nc3 { [%eval 0.30] [%clk 0:09:42] } 5... a6 { [%eval 0.35] [%clk 0:09:40] } \
(5... Nc6 6. Bg5 e6 7. Qd2 a6 8. O-O-O) \
6. Be3 { [%eval 0.28] [%clk 0:09:35] } 6... e5 { [%eval 0.30] [%clk 0:09:33] } \
7. Nb3 { [%eval 0.25] [%clk 0:09:30] } 7... Be6 { [%eval 0.27] [%clk 0:09:28] } \
8. f3 { [%eval 0.24] [%clk 0:09:25] } 8... Be7 { [%eval 0.26] [%clk 0:09:22] } \
9. Qd2 { [%eval 0.22] [%clk 0:09:18] } 9... O-O { [%eval 0.25] [%clk 0:09:15] } \
10. O-O-O { [%eval 0.20] [%clk 0:09:10] } 10... Nbd7 { [%eval 0.23] [%clk 0:09:05] } \
11. g4 { [%eval 0.30] [%clk 0:09:00] } 11... b5 { [%eval 0.28] [%clk 0:08:55] } \
12. g5 { [%eval 0.35] [%clk 0:08:50] } 12... b4 { [%eval 0.32] [%clk 0:08:45] } \
13. Ne2 { [%eval 0.25] [%clk 0:08:40] } 13... Ne8 { [%eval 0.22] [%clk 0:08:35] } \
14. f4 { [%eval 0.20] [%clk 0:08:30] } 14... a5 { [%eval 0.18] [%clk 0:08:25] } \
15. f5 { [%eval 0.22] [%clk 0:08:20] } 15... a4 { [%eval 0.15] [%clk 0:08:15] } \
16. Nbd4 { [%eval 0.10] [%clk 0:08:10] } 16... exd4 { [%eval 0.12] [%clk 0:08:05] } \
17. Nxd4 { [%eval 0.08] [%clk 0:08:00] } 17... Bxa2 { [%eval 0.25] [%clk 0:07:55] } \
18. Nc6 { [%eval 0.40] [%clk 0:07:50] } 18... Qc7 { [%eval 0.45] [%clk 0:07:45] } \
19. Nxe7+ { [%eval 0.50] [%clk 0:07:40] } 19... Kh8 { [%eval 0.48] [%clk 0:07:35] } \
20. g6 { [%eval 0.65] [%clk 0:07:30] } 20... Nef6 { [%eval 0.70] [%clk 0:07:25] } \
21. gxh7 { [%eval 0.75] [%clk 0:07:20] } 21... Rfe8 { [%eval 0.80] [%clk 0:07:15] } \
22. Nd5 { [%eval 0.85] [%clk 0:07:10] } 22... Bxd5 { [%eval 0.90] [%clk 0:07:05] } \
23. exd5 { [%eval 0.88] [%clk 0:07:00] } 23... a3 { [%eval 0.95] [%clk 0:06:55] } \
24. Kb1 { [%eval 1.00] [%clk 0:06:50] } 24... axb2 { [%eval 1.05] [%clk 0:06:45] } \
25. Kxb2 { [%eval 1.10] [%clk 0:06:40] } 25... Qa5 { [%eval 1.15] [%clk 0:06:35] } \
26. Bc4 { [%eval 1.20] [%clk 0:06:30] } 26... Qa3+ { [%eval 1.25] [%clk 0:06:25] } \
27. Kb1 { [%eval 1.30] [%clk 0:06:20] } 27... Qa1# 0-1";

        let mut out = String::with_capacity(count * (SAMPLE_MOVES.len() + 180));
        for i in 1..=count {
            if i > 1 {
                out.push_str("\n\n");
            }
            use std::fmt::Write as _;
            let _ = write!(
                out,
                "[Event \"Rated Blitz game #{i}\"]\n\
                 [Site \"https://lichess.org/game{i:04}\"]\n\
                 [Date \"2026.12.17\"]\n\
                 [White \"PlayerW{i}\"]\n\
                 [Black \"PlayerB{i}\"]\n\
                 [Result \"0-1\"]\n\
                 [Opening \"Sicilian Defense: Najdorf Variation\"]\n\n\
                 {SAMPLE_MOVES}"
            );
        }
        out
    }

    #[test]
    #[ignore = "performance and stress benchmark; run with cargo test --release --bin luft perf_stress_benchmark -- --ignored --nocapture"]
    fn perf_stress_benchmark() {
        use luft_engine::{EngineEvent, EngineIdentity, EngineLine, parse_line};
        use slint::platform::software_renderer::{
            MinimalSoftwareWindow, PremultipliedRgbaColor, RepaintBufferType,
        };
        use std::time::Instant;

        let created_windows: Rc<RefCell<Vec<Rc<MinimalSoftwareWindow>>>> =
            Rc::new(RefCell::new(Vec::new()));
        struct BenchPlatform {
            windows: Rc<RefCell<Vec<Rc<MinimalSoftwareWindow>>>>,
        }
        impl slint::platform::Platform for BenchPlatform {
            fn create_window_adapter(
                &self,
            ) -> std::result::Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError>
            {
                let win = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
                win.set_size(slint::PhysicalSize::new(1020, 700));
                self.windows.borrow_mut().push(Rc::clone(&win));
                Ok(win as Rc<dyn slint::platform::WindowAdapter>)
            }
        }
        let _ = slint::platform::set_platform(Box::new(BenchPlatform {
            windows: Rc::clone(&created_windows),
        }));

        let mut framebuffer = vec![PremultipliedRgbaColor::default(); 1020 * 700];
        let render_main = |fb: &mut [PremultipliedRgbaColor]| {
            if let Some(sw) = created_windows.borrow().first() {
                sw.draw_if_needed(|renderer| {
                    renderer.render(fb, 1020);
                });
            }
        };

        println!("=== M9.3 Performance & Stress Benchmark (with Slint render) ===");
        let rss0 = read_rss_kib().unwrap_or(0);
        println!("Initial RSS: {:.1} MiB", rss0 as f64 / 1024.0);

        // 1. Startup breakdown
        let t_start = Instant::now();
        let config_path =
            std::env::temp_dir().join(format!("luft_bench_{}.toml", std::process::id()));
        let _ = std::fs::remove_file(&config_path);
        let t0 = Instant::now();
        let config = ConfigStore::in_memory(config_path.clone());
        let roots = AssetRoots::discover(config.path());
        let d_roots = t0.elapsed();

        let t0 = Instant::now();
        let mut warnings = Vec::new();
        let pieces =
            load_configured_pieces(&roots, DEFAULT_PIECE_SET, &mut warnings).expect("pieces");
        let d_pieces = t0.elapsed();

        let t0 = Instant::now();
        let (theme, _) = resolve_board_theme(&roots, &config.config().board.theme);
        let d_theme = t0.elapsed();

        let t0 = Instant::now();
        let controller = Rc::new(RefCell::new(UiController::with_sinks(
            pieces,
            config,
            Box::new(RecordingClipboard {
                writes: Rc::new(RefCell::new(Vec::new())),
                next_read: Rc::new(RefCell::new(None)),
                read_count: Rc::new(RefCell::new(0)),
                ..RecordingClipboard::default()
            }),
            Box::new(RecordingFileIo {
                requests: Rc::new(RefCell::new(Vec::new())),
                events: Rc::new(RefCell::new(Vec::new())),
            }),
        )));
        let d_ctrl = t0.elapsed();

        let t0 = Instant::now();
        let window = MainWindow::new().expect("MainWindow");
        let d_main_win = t0.elapsed();

        let t0 = Instant::now();
        let pref_window = PreferencesWindow::new().expect("PreferencesWindow");
        let d_pref_win = t0.elapsed();

        let t0 = Instant::now();
        let log_window = EngineLogWindow::new().expect("EngineLogWindow");
        let d_log_win = t0.elapsed();

        let t0 = Instant::now();
        controller.borrow_mut().sync_all(&window);
        let (tex, _) = apply_board_theme(&window, &theme, None);
        controller.borrow_mut().set_active_theme(theme, tex);
        wire_ui_callbacks(&window, Rc::clone(&controller));
        wire_preferences_callbacks(&window, &pref_window, Rc::clone(&controller));
        wire_engine_log_callbacks(&window, &log_window, Rc::clone(&controller));
        let d_sync = t0.elapsed();

        let t0 = Instant::now();
        render_main(&mut framebuffer);
        let d_first_frame = t0.elapsed();
        let d_startup_total = t_start.elapsed();
        let rss_after_startup = read_rss_kib().unwrap_or(0);

        println!(
            "Startup total: {:?} (roots={:?}, pieces={:?}, theme={:?}, ctrl={:?}, MainWin={:?}, PrefWin={:?}, LogWin={:?}, sync+wire={:?}, first_frame={:?}) | RSS: {:.1} MiB",
            d_startup_total,
            d_roots,
            d_pieces,
            d_theme,
            d_ctrl,
            d_main_win,
            d_pref_win,
            d_log_win,
            d_sync,
            d_first_frame,
            rss_after_startup as f64 / 1024.0
        );

        // 2. 1,000-game PGN stress
        let pgn_1000 = generate_thousand_game_pgn(1_000);
        println!(
            "\n1,000-game PGN size: {:.2} MiB",
            pgn_1000.len() as f64 / (1024.0 * 1024.0)
        );

        let rss_before_pgn = read_rss_kib().unwrap_or(0);
        let t0 = Instant::now();
        let games = luft_core::parse_pgn_bytes(pgn_1000.as_bytes()).expect("parse 1000 games");
        let d_parse = t0.elapsed();
        let rss_after_parse = read_rss_kib().unwrap_or(0);
        println!(
            "parse_pgn_bytes(1000 games): {:?} ({} games) | RSS delta: +{:.1} MiB (total {:.1} MiB)",
            d_parse,
            games.len(),
            (rss_after_parse.saturating_sub(rss_before_pgn)) as f64 / 1024.0,
            rss_after_parse as f64 / 1024.0
        );

        let t0 = Instant::now();
        controller.borrow_mut().dispatch(
            &window,
            Action::PgnFileLoaded {
                path: PathBuf::from("/tmp/bench_1000.pgn"),
                games,
            },
        );
        let d_load_dispatch = t0.elapsed();
        let t0 = Instant::now();
        render_main(&mut framebuffer);
        let d_picker_render = t0.elapsed();
        let rss_after_picker = read_rss_kib().unwrap_or(0);
        println!(
            "1000-game picker open: dispatch={:?}, first_render={:?} | RSS: {:.1} MiB (+{:.1} MiB)",
            d_load_dispatch,
            d_picker_render,
            rss_after_picker as f64 / 1024.0,
            (rss_after_picker.saturating_sub(rss_after_parse)) as f64 / 1024.0
        );

        let t0 = Instant::now();
        controller
            .borrow_mut()
            .dispatch(&window, Action::SelectGame(500));
        render_main(&mut framebuffer);
        let d_select = t0.elapsed();
        println!("Action::SelectGame(500) + render: {:?}", d_select);

        let t0 = Instant::now();
        let saved = controller.borrow().state.store().serialize_all();
        let d_serialize = t0.elapsed();
        println!(
            "PgnStore::serialize_all(1000 games): {:?} ({:.2} MiB)",
            d_serialize,
            saved.len() as f64 / (1024.0 * 1024.0)
        );
        drop(saved);
        drop(pgn_1000);

        // 3. Long game navigation (build a 100-move = 200-ply game by repeating knight shuffles)
        let mut long_pgn = String::from("[Event \"Long Game\"]\n\n");
        long_pgn.push_str("1. Nf3 Nf6 2. Ng1 Ng8 ");
        for m in (3..=100).step_by(2) {
            use std::fmt::Write as _;
            let _ = write!(long_pgn, "{m}. Nf3 Nf6 {}. Ng1 Ng8 ", m + 1);
        }
        long_pgn.push('*');
        let long_tree = luft_core::parse_pgn(&long_pgn).expect("long game");
        assert!(long_tree.main_line().len() >= 200);
        controller.borrow_mut().dispatch(
            &window,
            Action::PgnFileLoaded {
                path: PathBuf::from("/tmp/long_200ply.pgn"),
                games: vec![long_tree],
            },
        );
        render_main(&mut framebuffer);

        let t0 = Instant::now();
        let mut nav_max = Duration::ZERO;
        for _ in 0..60 {
            let tm = Instant::now();
            controller.borrow_mut().dispatch(&window, Action::NextMove);
            render_main(&mut framebuffer);
            nav_max = nav_max.max(tm.elapsed());
        }
        let d_nav60 = t0.elapsed();
        println!(
            "\nNavigate 60 plies in 200-ply game (with render): total={:?}, avg={:.2} ms/move, max={:.2} ms",
            d_nav60,
            d_nav60.as_secs_f64() * 1000.0 / 60.0,
            nav_max.as_secs_f64() * 1000.0
        );

        // 4. Sustained Stockfish output on the 200-ply game (tests eval_graph + arrows + analysis + render)
        let (tx, rx) = std::sync::mpsc::channel::<EngineEvent>();
        let sent = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let profile = EngineProfile {
            id: "sf-bench".to_owned(),
            name: "Stockfish Bench".to_owned(),
            path: PathBuf::from("/usr/bin/stockfish"),
            ..EngineProfile::default()
        };
        let session = EngineSession::with_link(
            &profile,
            Box::new(RecordingLink(std::sync::Arc::clone(&sent))),
            rx,
        );
        {
            let mut ctrl = controller.borrow_mut();
            ctrl.engine = Some(session);
            ctrl.state.apply(Action::SetAnalysis(true));
            tx.send(EngineEvent::Ready {
                identity: EngineIdentity {
                    pid: 1,
                    name: Some("Stockfish 17".to_owned()),
                    author: None,
                    kind: EngineKind::AlphaBeta,
                    options: Vec::new(),
                    show_hidden: false,
                    skipped_options: Vec::new(),
                },
                restarts: 0,
            })
            .expect("send ready");
            ctrl.poll_engine(&window);
            ctrl.sync_engine(&window);
        }

        let sf_lines = [
            parse_line(
                "info depth 24 seldepth 36 multipv 1 score cp 42 wdl 320 560 120 nodes 45123456 nps 2345678 pv e2e4 c7c5 g1f3 d7d6 d2d4 c5d4 f3d4 g8f6 b1c3 a7a6 f1e2 e7e5",
            ),
            parse_line(
                "info depth 24 seldepth 34 multipv 2 score cp 35 wdl 290 580 130 nodes 45123456 nps 2345678 pv d2d4 d7d5 c2c4 e7e6 b1c3 g8f6 c4d5 e6d5 c1g5 f8e7 e2e3 e8g8",
            ),
            parse_line(
                "info depth 24 seldepth 33 multipv 3 score cp 28 wdl 270 590 140 nodes 45123456 nps 2345678 pv g1f3 d7d5 d2d4 g8f6 c2c4 e7e6 g2g3 f8e7 f1g2 e8g8 e1g1 d5c4",
            ),
        ];

        let mut sf_poll_times = Vec::new();
        let mut sf_render_times = Vec::new();
        for tick in 0..20 {
            for i in 0..500 {
                let mut line = sf_lines[i % 3].clone();
                if let EngineLine::Info(ref mut info) = line {
                    info.nodes = Some(100_000 + (tick * 500 + i) as u64 * 100);
                    info.depth = Some(15 + (tick as u32 % 12));
                    if let Some(luft_core::UciScore::Cp(ref mut cp)) = info.score {
                        *cp += (tick as i32) - 10;
                    }
                }
                tx.send(EngineEvent::Line(line)).expect("send");
            }
            let t0 = Instant::now();
            controller.borrow_mut().poll_engine(&window);
            sf_poll_times.push(t0.elapsed());
            let t1 = Instant::now();
            render_main(&mut framebuffer);
            sf_render_times.push(t1.elapsed());
        }
        let avg_ms = |v: &[Duration]| {
            v.iter().map(|d| d.as_secs_f64() * 1000.0).sum::<f64>() / v.len() as f64
        };
        let max_ms = |v: &[Duration]| {
            v.iter()
                .map(|d| d.as_secs_f64() * 1000.0)
                .fold(0.0_f64, f64::max)
        };
        println!(
            "Stockfish UI tick on 200-ply game (500 info/tick, 20 ticks): poll avg={:.2} ms (max {:.2} ms), render avg={:.2} ms (max {:.2} ms)",
            avg_ms(&sf_poll_times),
            max_ms(&sf_poll_times),
            avg_ms(&sf_render_times),
            max_ms(&sf_render_times),
        );

        // 5. Sustained Lc0 output (30 legal moves x VerboseMoveStats + MultiPV per tick)
        let (ltx, lrx) = std::sync::mpsc::channel::<EngineEvent>();
        let lsent = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let lprofile = EngineProfile {
            id: "lc0-bench".to_owned(),
            name: "Lc0 Bench".to_owned(),
            path: PathBuf::from("/usr/bin/lc0"),
            ..EngineProfile::default()
        };
        let lsession = EngineSession::with_link(
            &lprofile,
            Box::new(RecordingLink(std::sync::Arc::clone(&lsent))),
            lrx,
        );
        {
            let mut ctrl = controller.borrow_mut();
            ctrl.analysis.clear();
            ctrl.engine = Some(lsession);
            ltx.send(EngineEvent::Ready {
                identity: EngineIdentity {
                    pid: 2,
                    name: Some("Lc0 v0.31.0".to_owned()),
                    author: None,
                    kind: EngineKind::Mcts,
                    options: Vec::new(),
                    show_hidden: true,
                    skipped_options: Vec::new(),
                },
                restarts: 0,
            })
            .expect("send ready");
            ctrl.poll_engine(&window);
            ctrl.sync_engine(&window);
        }
        let legal_ucis: Vec<String> = controller
            .borrow()
            .state
            .current_position()
            .legal_moves()
            .into_iter()
            .map(|m| m.to_uci(luft_core::CastlingMode::Standard).to_string())
            .collect();
        let mut lc0_poll_times = Vec::new();
        let mut lc0_render_times = Vec::new();
        for tick in 0..20_u64 {
            for burst in 0..10_u64 {
                let mut total_n = 0_u64;
                for (mi, uci) in legal_ucis.iter().enumerate() {
                    let n = (20 - mi.min(19)) as u64 * (tick * 10 + burst + 1) * 15;
                    total_n += n;
                    let vline = format!(
                        "info string {uci:<5} (329 ) N: {n:>7} (+1) (P: 5.00%) (WL:  0.05000) (D:  0.500) (M: 50.0) (Q:  0.05000) (U: 0.01000) (S:  0.06000) (V:  0.0400)"
                    );
                    ltx.send(EngineEvent::Line(parse_line(&vline)))
                        .expect("send");
                    let iline = format!(
                        "info depth 12 seldepth 22 multipv {} score cp {} wdl 300 500 200 nodes {total_n} nps 15000 pv {uci}",
                        mi + 1,
                        30 - (mi as i32 * 3)
                    );
                    ltx.send(EngineEvent::Line(parse_line(&iline)))
                        .expect("send");
                }
                let node_line = format!(
                    "info string node  (20  ) N: {total_n:>7} (+0) (P: 0.00%) (WL:  0.05000) (D:  0.500) (M: 50.0) (Q:  0.05000) (U: 0.00000) (S:  0.05000) (V:  0.0400)"
                );
                ltx.send(EngineEvent::Line(parse_line(&node_line)))
                    .expect("send");
            }
            let t0 = Instant::now();
            controller.borrow_mut().poll_engine(&window);
            lc0_poll_times.push(t0.elapsed());
            let t1 = Instant::now();
            render_main(&mut framebuffer);
            lc0_render_times.push(t1.elapsed());
        }
        println!(
            "Lc0 UI tick on 200-ply game ({} legal moves x 10 bursts/tick, 20 ticks): poll avg={:.2} ms (max {:.2} ms), render avg={:.2} ms (max {:.2} ms)",
            legal_ucis.len(),
            avg_ms(&lc0_poll_times),
            max_ms(&lc0_poll_times),
            avg_ms(&lc0_render_times),
            max_ms(&lc0_render_times),
        );

        // 6. AssetCatalog::discover (Preferences -> Board & Pieces)
        let rss_before_cat = read_rss_kib().unwrap_or(0);
        let t0 = Instant::now();
        let _ = controller.borrow_mut().ensure_asset_catalog();
        let d_catalog = t0.elapsed();
        let rss_end = read_rss_kib().unwrap_or(0);
        println!(
            "\nAssetCatalog::discover (lazy on Preferences open): {:?} | RSS delta: +{:.1} MiB (final {:.1} MiB)",
            d_catalog,
            (rss_end.saturating_sub(rss_before_cat)) as f64 / 1024.0,
            rss_end as f64 / 1024.0
        );
    }

    #[test]
    fn bundled_app_icon_assets_and_desktop_targets_are_valid() {
        let assets = luft::locate_bundled_assets().expect("bundled assets directory");
        let icons_dir = assets.join("icons");

        // Master SVG loads in Slint and renders non-empty pixels.
        let svg_path = icons_dir.join("luft.svg");
        let svg_image = Image::load_from_path(&svg_path).expect("load luft.svg in Slint");
        assert_eq!(
            (svg_image.size().width, svg_image.size().height),
            (512, 512)
        );
        let rgba = svg_image
            .to_rgba8()
            .expect("Slint must rasterize luft.svg to RGBA8");
        assert!(
            rgba.as_slice().iter().any(|px| px.a > 200),
            "rendered SVG icon must have opaque pixels"
        );

        // Freedesktop hicolor PNG sizes have valid PNG headers and exact dimensions.
        for size in [16_u32, 32, 48, 64, 128, 256, 512] {
            let png_path = icons_dir.join("png").join(format!("luft-{size}.png"));
            let bytes = std::fs::read(&png_path)
                .unwrap_or_else(|e| panic!("read {}: {e}", png_path.display()));
            assert!(bytes.len() >= 24, "{} too short", png_path.display());
            assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n", "PNG signature");
            let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
            let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
            assert_eq!((w, h), (size, size), "PNG dimensions for {size}");
        }

        // Windows .ico header: reserved=0, type=1, 7 frames (16..256).
        let ico = std::fs::read(icons_dir.join("luft.ico")).expect("read luft.ico");
        assert!(ico.len() > 6 + 7 * 16);
        assert_eq!(u16::from_le_bytes([ico[0], ico[1]]), 0);
        assert_eq!(u16::from_le_bytes([ico[2], ico[3]]), 1);
        assert_eq!(u16::from_le_bytes([ico[4], ico[5]]), 7);

        // macOS .icns header: "icns" magic + exact file length + PNG chunks.
        let icns = std::fs::read(icons_dir.join("luft.icns")).expect("read luft.icns");
        assert!(icns.len() > 16);
        assert_eq!(&icns[..4], b"icns");
        assert_eq!(
            u32::from_be_bytes([icns[4], icns[5], icns[6], icns[7]]) as usize,
            icns.len()
        );

        // Desktop/release target files wire the icon consistently.
        let desktop =
            std::fs::read_to_string(assets.join("desktop/luft.desktop")).expect("read .desktop");
        assert!(desktop.contains(&format!("Icon={APP_ID}")));
        assert!(desktop.contains(&format!("StartupWMClass={APP_ID}")));
        assert!(desktop.contains("Exec=luft"));

        let plist =
            std::fs::read_to_string(assets.join("macos/Info.plist")).expect("read Info.plist");
        assert!(plist.contains("<string>luft.icns</string>"));
        assert!(plist.contains("<string>luft</string>"));

        let rc = std::fs::read_to_string(assets.join("windows/luft.rc")).expect("read luft.rc");
        assert!(rc.contains("../icons/luft.ico"));
    }

    #[test]
    fn headless_engine_pane_multipv_stepper_and_plus_minus_shortcuts_update_live_and_persist() {
        use luft_engine::{EngineEvent, UciOption, parse_line};
        use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
        use std::sync::mpsc::{self, Sender};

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

        let dir = std::env::temp_dir().join(format!("luft-multipv-pane-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create test dir");
        let cfg_path = dir.join("config.toml");

        let mut store = ConfigStore::load_from_path(cfg_path.clone());
        store
            .upsert_engine_profile(EngineProfile {
                id: "berserk".to_owned(),
                name: "Berserk".to_owned(),
                path: PathBuf::from("/usr/bin/berserk"),
                ..EngineProfile::default()
            })
            .expect("add alpha-beta engine");
        store
            .upsert_engine_profile(EngineProfile {
                id: "lc0".to_owned(),
                name: "Lc0".to_owned(),
                path: PathBuf::from("/usr/bin/lc0"),
                kind: EngineKindOverride::Mcts,
                ..EngineProfile::default()
            })
            .expect("add mcts engine");

        type LaunchedEngines = Rc<RefCell<Vec<(String, Sender<EngineEvent>)>>>;
        let launched: LaunchedEngines = Rc::default();
        let link = RecordingLink::default();
        let factory_launched = Rc::clone(&launched);
        let factory_link = link.clone();

        let mut ctrl = UiController::with_sinks(
            PieceAtlas::new(),
            store,
            Box::new(RecordingClipboard {
                writes: Rc::new(RefCell::new(Vec::new())),
                next_read: Rc::new(RefCell::new(None)),
                read_count: Rc::new(RefCell::new(0)),
                ..RecordingClipboard::default()
            }),
            Box::new(RecordingFileIo {
                requests: Rc::new(RefCell::new(Vec::new())),
                events: Rc::new(RefCell::new(Vec::new())),
            }),
        );
        ctrl.engine_factory = Some(Box::new(move |profile: &EngineProfile| {
            let (tx, rx) = mpsc::channel();
            factory_launched.borrow_mut().push((profile.id.clone(), tx));
            Ok(EngineSession::with_link(
                profile,
                Box::new(factory_link.clone()),
                rx,
            ))
        }));
        let controller = Rc::new(RefCell::new(ctrl));

        let window = MainWindow::new().expect("headless MainWindow");
        let pref = PreferencesWindow::new().expect("headless PreferencesWindow");
        controller.borrow_mut().sync_all(&window);
        wire_ui_callbacks(&window, Rc::clone(&controller));
        wire_preferences_callbacks(&window, &pref, Rc::clone(&controller));

        // 1. Before analysis starts, stepper is hidden and `+` / `-` are clean no-ops.
        assert!(!window.get_engine_multipv_visible());
        assert!(window.invoke_key_pressed_event(
            SharedString::from("+"),
            false,
            false,
            false,
            true,
            false
        ));
        assert!(
            controller
                .borrow()
                .config
                .config()
                .engine_by_id("berserk")
                .expect("berserk")
                .uci_options
                .is_empty()
        );

        // 2. Start analysis with an alpha-beta UCI engine advertising MultiPV 1..=500.
        controller
            .borrow_mut()
            .dispatch(&window, Action::ToggleAnalysis);
        let send = |idx: usize, event: EngineEvent| {
            launched.borrow()[idx].1.send(event).expect("send");
            controller.borrow_mut().poll_engine(&window);
        };
        send(
            0,
            EngineEvent::Ready {
                identity: EngineIdentity {
                    pid: 42,
                    name: Some("Berserk 13".to_owned()),
                    author: None,
                    kind: EngineKind::AlphaBeta,
                    options: vec![UciOption {
                        name: "MultiPV".to_owned(),
                        kind: UciOptionKind::Spin {
                            default: Some(1),
                            min: Some(1),
                            max: Some(500),
                        },
                    }],
                    show_hidden: false,
                    skipped_options: Vec::new(),
                },
                restarts: 0,
            },
        );
        let _ = link.take();

        // Nibbler default MultiPV=3 is displayed in the engine pane stepper.
        assert!(window.get_engine_multipv_visible());
        assert_eq!(window.get_engine_multipv_value(), 3);
        assert!(window.get_engine_multipv_can_decrease());
        assert!(window.get_engine_multipv_can_increase());

        // 3. Clicking `+` on the engine pane increases MultiPV to 4, sends live setoption, and persists.
        window.invoke_engine_multipv_stepped(1);
        assert_eq!(window.get_engine_multipv_value(), 4);
        assert_eq!(pref.get_engine_multipv_text().as_str(), "4");
        assert_eq!(link.take(), ["stop"]);
        send(0, EngineEvent::Line(parse_line("bestmove e2e4")));
        assert_eq!(
            link.take(),
            [
                "setoption name MultiPV value 4",
                "position startpos",
                "go infinite",
            ]
        );
        let saved = std::fs::read_to_string(&cfg_path).expect("read config");
        assert!(saved.contains("MultiPV = 4"), "{saved}");

        // 4. `+` shortcut works with Shift (US keyboard) and unmodified (European/numpad).
        assert!(window.invoke_key_pressed_event(
            SharedString::from("+"),
            false,
            false,
            false,
            true,
            false
        ));
        assert_eq!(window.get_engine_multipv_value(), 5);
        assert!(window.invoke_key_pressed_event(
            SharedString::from("+"),
            false,
            false,
            false,
            false,
            false
        ));
        assert_eq!(window.get_engine_multipv_value(), 6);

        // 5. `-` shortcut decreases down to min=1 and clamps there (does not jump back to Nibbler default 3).
        for expected in (1..6).rev() {
            assert!(window.invoke_key_pressed_event(
                SharedString::from("-"),
                false,
                false,
                false,
                false,
                false
            ));
            assert_eq!(window.get_engine_multipv_value(), expected);
        }
        assert!(!window.get_engine_multipv_can_decrease());
        assert!(window.invoke_key_pressed_event(
            SharedString::from("-"),
            false,
            false,
            false,
            false,
            false
        ));
        assert_eq!(window.get_engine_multipv_value(), 1);

        // 6. Switching to an MCTS/Lc0 engine hides the stepper and ignores `+`/`-`.
        controller
            .borrow_mut()
            .dispatch(&window, Action::SelectEngine("lc0".to_owned()));
        send(
            1,
            EngineEvent::Ready {
                identity: EngineIdentity {
                    pid: 43,
                    name: Some("Lc0 v0.31".to_owned()),
                    author: None,
                    kind: EngineKind::Mcts,
                    options: vec![UciOption {
                        name: "MultiPV".to_owned(),
                        kind: UciOptionKind::Spin {
                            default: Some(1),
                            min: Some(1),
                            max: Some(500),
                        },
                    }],
                    show_hidden: true,
                    skipped_options: Vec::new(),
                },
                restarts: 0,
            },
        );
        assert!(!window.get_engine_multipv_visible());
        assert!(window.invoke_key_pressed_event(
            SharedString::from("+"),
            false,
            false,
            false,
            false,
            false
        ));
        assert!(
            controller
                .borrow()
                .config
                .config()
                .engine_by_id("lc0")
                .expect("lc0")
                .uci_options
                .is_empty()
        );

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn headless_window_size_restores_at_startup_and_persists_on_close() {
        use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};

        struct WindowSizePlatform;
        impl slint::platform::Platform for WindowSizePlatform {
            fn create_window_adapter(
                &self,
            ) -> std::result::Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError>
            {
                let win = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
                win.set_size(slint::PhysicalSize::new(1020, 700));
                Ok(win as Rc<dyn slint::platform::WindowAdapter>)
            }
        }
        let _ = slint::platform::set_platform(Box::new(WindowSizePlatform));

        let dir = std::env::temp_dir().join(format!("luft-window-size-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create test dir");
        let cfg_path = dir.join("config.toml");

        let make_ctrl = |store: ConfigStore| {
            UiController::with_sinks(
                PieceAtlas::new(),
                store,
                Box::new(RecordingClipboard {
                    writes: Rc::new(RefCell::new(Vec::new())),
                    next_read: Rc::new(RefCell::new(None)),
                    read_count: Rc::new(RefCell::new(0)),
                    ..RecordingClipboard::default()
                }),
                Box::new(RecordingFileIo {
                    requests: Rc::new(RefCell::new(Vec::new())),
                    events: Rc::new(RefCell::new(Vec::new())),
                }),
            )
        };

        // 1. Default size on first launch does not create config.toml unnecessarily.
        let window = MainWindow::new().expect("headless MainWindow");
        let mut ctrl = make_ctrl(ConfigStore::load_from_path(cfg_path.clone()));
        apply_saved_window_geometry(&window, ctrl.config.config().window);
        ctrl.save_window_geometry_now(&window);
        assert!(!cfg_path.exists());

        // 2. Resizing the window and closing persists the new size to config.toml.
        window
            .window()
            .set_size(slint::LogicalSize::new(1360.0, 840.0));
        ctrl.save_window_geometry_now(&window);
        assert!(cfg_path.exists());

        // 3. Reloading config on the next launch restores 1360x840 onto MainWindow.
        let reloaded_store = ConfigStore::load_from_path(cfg_path.clone());
        let saved = reloaded_store.config().window;
        assert_eq!(
            saved,
            WindowConfig {
                width: Some(1360),
                height: Some(840),
                maximized: false,
            }
        );
        let next_window = MainWindow::new().expect("second MainWindow");
        apply_saved_window_geometry(&next_window, saved);
        assert_eq!(next_window.get_initial_width(), 1360.0);
        assert_eq!(next_window.get_initial_height(), 840.0);
        assert_eq!(
            next_window.window().size(),
            slint::PhysicalSize::new(1360, 840)
        );

        // 4. Broken config on disk is never overwritten by closing the window.
        std::fs::write(&cfg_path, "not valid = [toml").expect("write broken config");
        let mut broken_ctrl = make_ctrl(ConfigStore::load_from_path(cfg_path.clone()));
        assert!(broken_ctrl.config.broken_file_on_disk());
        next_window
            .window()
            .set_size(slint::LogicalSize::new(1500.0, 920.0));
        broken_ctrl.save_window_geometry_now(&next_window);
        assert_eq!(
            std::fs::read_to_string(&cfg_path).expect("read broken"),
            "not valid = [toml"
        );

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn headless_engine_dropdown_and_scroll_wheel_navigation_with_preference_toggle() {
        use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};

        struct ScrollAndEnginePlatform;
        impl slint::platform::Platform for ScrollAndEnginePlatform {
            fn create_window_adapter(
                &self,
            ) -> std::result::Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError>
            {
                let win = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
                win.set_size(slint::PhysicalSize::new(1020, 700));
                Ok(win as Rc<dyn slint::platform::WindowAdapter>)
            }
        }
        let _ = slint::platform::set_platform(Box::new(ScrollAndEnginePlatform));

        let dir = std::env::temp_dir().join(format!("luft-scroll-engine-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create test dir");
        let cfg_path = dir.join("config.toml");

        let mut store = ConfigStore::load_from_path(cfg_path.clone());
        assert!(store.config().general.scroll_wheel_navigation);
        store
            .upsert_engine_profile(EngineProfile {
                id: "sf".to_owned(),
                name: "Stockfish 17".to_owned(),
                path: PathBuf::from("/usr/bin/stockfish"),
                ..EngineProfile::default()
            })
            .expect("add stockfish");
        store
            .upsert_engine_profile(EngineProfile {
                id: "lc0".to_owned(),
                name: "Lc0".to_owned(),
                path: PathBuf::from("/usr/bin/lc0"),
                kind: EngineKindOverride::Mcts,
                ..EngineProfile::default()
            })
            .expect("add lc0");

        let controller = Rc::new(RefCell::new(UiController::with_sinks(
            PieceAtlas::new(),
            store,
            Box::new(RecordingClipboard {
                writes: Rc::new(RefCell::new(Vec::new())),
                next_read: Rc::new(RefCell::new(None)),
                read_count: Rc::new(RefCell::new(0)),
                ..RecordingClipboard::default()
            }),
            Box::new(RecordingFileIo {
                requests: Rc::new(RefCell::new(Vec::new())),
                events: Rc::new(RefCell::new(Vec::new())),
            }),
        )));

        let window = MainWindow::new().expect("MainWindow");
        let pref = PreferencesWindow::new().expect("PreferencesWindow");
        wire_ui_callbacks(&window, Rc::clone(&controller));
        wire_preferences_callbacks(&window, &pref, Rc::clone(&controller));
        controller.borrow_mut().sync_all(&window);
        controller
            .borrow_mut()
            .sync_preferences(&pref, false, false);

        // 1. Engine dropdown reflects active engine and switches via menu-action.
        assert_eq!(window.get_active_engine_name().as_str(), "Stockfish 17");
        window.invoke_menu_action(SharedString::from("engine:lc0"));
        assert_eq!(window.get_active_engine_name().as_str(), "Lc0");

        // Clicking "Configure engines…" opens Preferences directly to the Engines tab (index 2).
        window.invoke_engine_configure_requested();
        assert_eq!(pref.get_active_tab(), 2);

        // 2. Scroll wheel navigation is on by default: down -> next move, up -> previous move.
        assert!(window.get_scroll_wheel_navigation());
        assert!(pref.get_scroll_wheel_navigation());
        let tree = luft_core::parse_pgn("1. e4 e5 2. Nf3 Nc6 *").expect("parse test game");
        controller.borrow_mut().dispatch(
            &window,
            Action::PgnFileLoaded {
                path: dir.join("game.pgn"),
                games: vec![tree],
            },
        );
        assert!(window.get_move_is_at_root());

        // Discrete mouse wheel down (-60px) -> 1. e4, then 1... e5.
        window.invoke_board_wheel_scrolled(-60.0);
        assert_eq!(window.get_move_status_title().as_str(), "1. e4");
        window.invoke_board_wheel_scrolled(-60.0);
        assert_eq!(window.get_move_status_title().as_str(), "1... e5");

        // Smooth trackpad deltas accumulate past threshold (20px) to step once.
        window.invoke_board_wheel_scrolled(-8.0);
        assert_eq!(window.get_move_status_title().as_str(), "1... e5");
        window.invoke_board_wheel_scrolled(-14.0);
        assert_eq!(window.get_move_status_title().as_str(), "2. Nf3");

        // Discrete mouse wheel up (+60px) -> back to 1... e5.
        window.invoke_board_wheel_scrolled(60.0);
        assert_eq!(window.get_move_status_title().as_str(), "1... e5");

        // 3. Toggling off in Preferences disables scroll wheel navigation and persists to disk.
        pref.invoke_scroll_wheel_navigation_toggled(false);
        assert!(!window.get_scroll_wheel_navigation());
        assert!(!pref.get_scroll_wheel_navigation());
        window.invoke_board_wheel_scrolled(-60.0);
        assert_eq!(window.get_move_status_title().as_str(), "1... e5");
        let reloaded = luft::load_config_from_path(&cfg_path);
        assert_eq!(reloaded.warning, None);
        assert!(!reloaded.config.general.scroll_wheel_navigation);

        // Re-enabling restores scroll wheel navigation immediately.
        pref.invoke_scroll_wheel_navigation_toggled(true);
        assert!(window.get_scroll_wheel_navigation());
        window.invoke_board_wheel_scrolled(-60.0);
        assert_eq!(window.get_move_status_title().as_str(), "2. Nf3");

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn board_editor_window_opens_from_menu_and_shortcut_and_edits_independently() {
        use luft::square_to_grid;
        use luft_core::{Piece, Role};
        use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};

        struct BoardEditorTestPlatform;
        impl slint::platform::Platform for BoardEditorTestPlatform {
            fn create_window_adapter(
                &self,
            ) -> std::result::Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError>
            {
                let win = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
                win.set_size(slint::PhysicalSize::new(1020, 700));
                Ok(win as Rc<dyn slint::platform::WindowAdapter>)
            }
        }
        let _ = slint::platform::set_platform(Box::new(BoardEditorTestPlatform));

        let dir = std::env::temp_dir().join(format!("luft-board-editor-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create test dir");
        let cfg_path = dir.join("config.toml");
        let mut store = ConfigStore::load_from_path(cfg_path);
        store
            .upsert_engine_profile(EngineProfile {
                id: "sf".to_owned(),
                name: "Stockfish".to_owned(),
                path: PathBuf::from("/usr/bin/stockfish"),
                ..EngineProfile::default()
            })
            .expect("add stockfish profile");
        let link = RecordingLink::default();
        let factory: EngineFactory = {
            let link = link.clone();
            Box::new(move |profile: &EngineProfile| {
                let (_tx, rx) = std::sync::mpsc::channel();
                Ok(EngineSession::with_link(
                    profile,
                    Box::new(link.clone()),
                    rx,
                ))
            })
        };
        let controller = Rc::new(RefCell::new(
            UiController::with_sinks(
                PieceAtlas::new(),
                store,
                Box::new(RecordingClipboard {
                    writes: Rc::new(RefCell::new(Vec::new())),
                    next_read: Rc::new(RefCell::new(None)),
                    read_count: Rc::new(RefCell::new(0)),
                    ..RecordingClipboard::default()
                }),
                Box::new(RecordingFileIo {
                    requests: Rc::new(RefCell::new(Vec::new())),
                    events: Rc::new(RefCell::new(Vec::new())),
                }),
            )
            .with_engine_factory(factory),
        ));

        let window = MainWindow::new().expect("MainWindow");
        let editor_win = BoardEditorWindow::new().expect("BoardEditorWindow");
        wire_ui_callbacks(&window, Rc::clone(&controller));
        wire_board_editor_callbacks(&window, &editor_win, Rc::clone(&controller));
        controller.borrow_mut().sync_all(&window);

        // Play 1. e4 and turn on analysis in the main window.
        controller
            .borrow_mut()
            .dispatch(&window, Action::PlaySanMove("e4".to_owned()));
        controller
            .borrow_mut()
            .dispatch(&window, Action::SetAnalysis(true));
        let main_fen_after_e4 = controller.borrow().state.current_position().to_fen();
        assert!(controller.borrow().state.analysis_enabled());

        // Open via File -> Setup Position... menu item; pre-populates from 1. e4 without
        // disturbing the main window or stopping analysis.
        window.invoke_menu_action(SharedString::from(MenuCommand::SetupPosition.as_id()));
        assert!(controller.borrow().board_editor_visible);
        assert_eq!(
            controller.borrow().board_editor_state.draft().to_fen(),
            main_fen_after_e4
        );
        assert_eq!(editor_win.get_squares().row_count(), 64);
        assert_eq!(editor_win.get_top_palette().row_count(), 6);
        assert_eq!(editor_win.get_bottom_palette().row_count(), 6);
        assert_eq!(
            editor_win
                .get_top_palette()
                .row_data(0)
                .expect("top palette 0")
                .code
                .as_str(),
            "bK"
        );
        assert_eq!(
            editor_win
                .get_bottom_palette()
                .row_data(0)
                .expect("bottom palette 0")
                .code
                .as_str(),
            "wK"
        );

        let sq_center = |sq: Square, flipped: bool| {
            let (col, row) = square_to_grid(sq, flipped);
            ((f32::from(col) + 0.5) / 8.0, (f32::from(row) + 0.5) / 8.0)
        };

        // Drag White Queen from palette onto d4 -> drag ghost activates, then drops wQ on d4.
        let (d4x, d4y) = sq_center(Square::D4, false);
        editor_win.invoke_palette_pointer_down(SharedString::from("wQ"), 0.2, 1.08);
        assert_eq!(editor_win.get_active_tool_kind(), 2);
        editor_win.invoke_pointer_move(d4x, d4y);
        assert!(editor_win.get_drag_active());
        editor_win.invoke_pointer_up(d4x, d4y);
        assert!(!editor_win.get_drag_active());
        assert_eq!(
            controller
                .borrow()
                .board_editor_state
                .draft()
                .piece_at(Square::D4),
            Some(Piece {
                color: Color::White,
                role: Role::Queen
            })
        );

        // Click-to-stamp White Queen onto c4, then click c4 again to toggle it off.
        let (c4x, c4y) = sq_center(Square::C4, false);
        editor_win.invoke_board_left_down(c4x, c4y);
        editor_win.invoke_pointer_up(c4x, c4y);
        assert_eq!(
            controller
                .borrow()
                .board_editor_state
                .draft()
                .piece_at(Square::C4),
            Some(Piece {
                color: Color::White,
                role: Role::Queen
            })
        );
        editor_win.invoke_board_left_down(c4x, c4y);
        editor_win.invoke_pointer_up(c4x, c4y);
        assert_eq!(
            controller
                .borrow()
                .board_editor_state
                .draft()
                .piece_at(Square::C4),
            None
        );

        // Switch to Pointer tool, drag d4 -> d5, then drag d5 off-board to delete.
        editor_win.invoke_select_pointer_tool();
        assert_eq!(editor_win.get_active_tool_kind(), 0);
        let (d5x, d5y) = sq_center(Square::D5, false);
        editor_win.invoke_board_left_down(d4x, d4y);
        editor_win.invoke_pointer_move(d5x, d5y);
        editor_win.invoke_pointer_up(d5x, d5y);
        assert_eq!(
            controller
                .borrow()
                .board_editor_state
                .draft()
                .piece_at(Square::D4),
            None
        );
        assert_eq!(
            controller
                .borrow()
                .board_editor_state
                .draft()
                .piece_at(Square::D5),
            Some(Piece {
                color: Color::White,
                role: Role::Queen
            })
        );
        editor_win.invoke_board_left_down(d5x, d5y);
        editor_win.invoke_pointer_move(1.2, d5y);
        editor_win.invoke_pointer_up(1.2, d5y);
        assert_eq!(
            controller
                .borrow()
                .board_editor_state
                .draft()
                .piece_at(Square::D5),
            None
        );

        // Right-click deletes the White pawn on e4.
        let (e4x, e4y) = sq_center(Square::E4, false);
        editor_win.invoke_board_right_down(e4x, e4y);
        assert_eq!(
            controller
                .borrow()
                .board_editor_state
                .draft()
                .piece_at(Square::E4),
            None
        );

        // Flip swaps palettes and flips editor only (main window remains unflipped).
        editor_win.invoke_flip_requested();
        assert!(controller.borrow().board_editor_state.flipped());
        assert!(!controller.borrow().state.board_flipped());
        assert_eq!(
            editor_win
                .get_top_palette()
                .row_data(0)
                .expect("flipped top palette 0")
                .code
                .as_str(),
            "wK"
        );
        assert_eq!(
            editor_win
                .get_bottom_palette()
                .row_data(0)
                .expect("flipped bottom palette 0")
                .code
                .as_str(),
            "bK"
        );

        // Clear (preserves side to move: Black after 1. e4), Start Position, and Current Board presets.
        editor_win.invoke_clear_board_requested();
        assert_eq!(
            controller.borrow().board_editor_state.draft().to_fen(),
            "8/8/8/8/8/8/8/8 b - - 0 1"
        );
        editor_win.invoke_start_position_requested();
        assert_eq!(
            controller.borrow().board_editor_state.draft().to_fen(),
            luft_core::PositionState::initial().to_fen()
        );
        editor_win.invoke_current_board_requested();
        assert_eq!(
            controller.borrow().board_editor_state.draft().to_fen(),
            main_fen_after_e4
        );

        // Close editor and reopen via Ctrl+E shortcut; main window position & analysis untouched.
        editor_win.invoke_close_requested();
        assert!(!controller.borrow().board_editor_visible);
        assert_eq!(
            controller.borrow().state.current_position().to_fen(),
            main_fen_after_e4
        );
        assert!(controller.borrow().state.analysis_enabled());

        let is_macos = cfg!(target_os = "macos");
        let handled = window.invoke_key_pressed_event(
            SharedString::from("e"),
            !is_macos,
            is_macos,
            false,
            false,
            false,
        );
        assert!(handled);
        assert!(controller.borrow().board_editor_visible);
        assert_eq!(
            controller.borrow().board_editor_state.draft().to_fen(),
            main_fen_after_e4
        );

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn board_editor_metadata_fen_chess960_shortcuts_and_dual_load_workflow() {
        use std::sync::mpsc::{self, Sender};

        use luft_engine::{EngineEvent, EngineIdentity, parse_line};
        use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};

        struct BoardEditorM113Platform;
        impl slint::platform::Platform for BoardEditorM113Platform {
            fn create_window_adapter(
                &self,
            ) -> std::result::Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError>
            {
                let win = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
                win.set_size(slint::PhysicalSize::new(1020, 700));
                Ok(win as Rc<dyn slint::platform::WindowAdapter>)
            }
        }
        let _ = slint::platform::set_platform(Box::new(BoardEditorM113Platform));

        let dir =
            std::env::temp_dir().join(format!("luft-board-editor-m113-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create test dir");
        let cfg_path = dir.join("config.toml");
        let mut store = ConfigStore::load_from_path(cfg_path);
        store
            .upsert_engine_profile(EngineProfile {
                id: "sf".to_owned(),
                name: "Stockfish".to_owned(),
                path: PathBuf::from("/usr/bin/stockfish"),
                ..EngineProfile::default()
            })
            .expect("add stockfish profile");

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

        let clip_writes = Rc::new(RefCell::new(Vec::<String>::new()));
        let clip_read = Rc::new(RefCell::new(None::<String>));
        let controller = Rc::new(RefCell::new(
            UiController::with_sinks(
                PieceAtlas::new(),
                store,
                Box::new(RecordingClipboard {
                    writes: Rc::clone(&clip_writes),
                    next_read: Rc::clone(&clip_read),
                    read_count: Rc::new(RefCell::new(0)),
                    ..RecordingClipboard::default()
                }),
                Box::new(RecordingFileIo {
                    requests: Rc::new(RefCell::new(Vec::new())),
                    events: Rc::new(RefCell::new(Vec::new())),
                }),
            )
            .with_engine_factory(factory),
        ));

        let window = MainWindow::new().expect("MainWindow");
        let editor_win = BoardEditorWindow::new().expect("BoardEditorWindow");
        wire_ui_callbacks(&window, Rc::clone(&controller));
        wire_board_editor_callbacks(&window, &editor_win, Rc::clone(&controller));
        controller.borrow_mut().sync_all(&window);

        // Start analysis in the main window and bring mock Stockfish (with UCI_Chess960) to Ready.
        controller
            .borrow_mut()
            .dispatch(&window, Action::SetAnalysis(true));
        assert!(controller.borrow().state.analysis_enabled());
        assert_eq!(launched.borrow().len(), 1);
        let engine_tx = launched.borrow()[0].1.clone();
        let mut options = Vec::new();
        if let luft_engine::EngineLine::Option(opt) =
            parse_line("option name UCI_Chess960 type check default false")
        {
            options.push(opt);
        }
        let identity = EngineIdentity {
            pid: 99,
            name: Some("Stockfish 17".to_owned()),
            author: None,
            kind: EngineKind::AlphaBeta,
            options,
            show_hidden: false,
            skipped_options: Vec::new(),
        };
        engine_tx
            .send(EngineEvent::Ready {
                identity,
                restarts: 0,
            })
            .expect("send ready");
        controller.borrow_mut().poll_engine(&window);
        let _ = link.take();

        // Open Board Editor and verify live metadata sync.
        controller
            .borrow_mut()
            .dispatch(&window, Action::OpenBoardEditor);
        assert!(controller.borrow().board_editor_visible);
        assert!(editor_win.get_position_valid());
        assert!(editor_win.get_turn_is_white());
        assert!(!editor_win.get_is_chess960());
        assert_eq!(editor_win.get_white_castling().row_count(), 2);
        assert_eq!(editor_win.get_black_castling().row_count(), 2);

        // Metadata controls: side to move, castling checkbox, counters -> live FEN updates.
        editor_win.invoke_turn_changed(false);
        editor_win.invoke_castling_toggled(true, SharedString::from("h1"), false);
        editor_win.invoke_halfmoves_stepped(2);
        editor_win.invoke_fullmoves_stepped(3);
        assert_eq!(
            editor_win.get_fen_text().as_str(),
            "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR b Qkq - 2 4"
        );

        // Bidirectional FEN bar: invalid syntax disables Load; valid puzzle FEN re-enables Load.
        editor_win.invoke_fen_edited(SharedString::from("invalid-fen"));
        assert!(editor_win.get_fen_has_error());
        assert!(!editor_win.get_position_valid());

        let puzzle_fen = "4k3/8/8/8/8/8/3Q4/4K3 w - - 0 1";
        editor_win.invoke_fen_edited(SharedString::from(puzzle_fen));
        assert!(!editor_win.get_fen_has_error());
        assert!(editor_win.get_position_valid());

        // Copy FEN button + Ctrl+C shortcut write live FEN to clipboard.
        editor_win.invoke_copy_fen_requested();
        assert_eq!(
            clip_writes.borrow().last().map(String::as_str),
            Some(puzzle_fen)
        );
        assert!(editor_win.get_validation_is_notice());

        let is_macos = cfg!(target_os = "macos");
        // Shortcuts are ignored when a text input has focus.
        assert!(!editor_win.invoke_editor_key_pressed(
            SharedString::from("c"),
            !is_macos,
            is_macos,
            false,
            false,
            true,
        ));
        assert!(editor_win.invoke_editor_key_pressed(
            SharedString::from("c"),
            !is_macos,
            is_macos,
            false,
            false,
            false,
        ));
        assert_eq!(clip_writes.borrow().len(), 2);

        // Ctrl+V shortcut pastes a valid FEN (with en passant candidate) from clipboard.
        let ep_fen = "rnbqkbnr/ppppp1pp/8/4Pp2/8/8/PPPP1PPP/RNBQKBNR w KQkq - 0 3";
        *clip_read.borrow_mut() = Some(ep_fen.to_owned());
        assert!(editor_win.invoke_editor_key_pressed(
            SharedString::from("v"),
            !is_macos,
            is_macos,
            false,
            false,
            false,
        ));
        assert_eq!(editor_win.get_ep_options().row_count(), 2);
        editor_win.invoke_ep_selected(SharedString::from("f6"));
        assert!(editor_win.get_fen_text().as_str().contains(" f6 "));

        // Load Position (engine stopped): replaces main game, stops analysis, closes editor.
        editor_win.invoke_fen_edited(SharedString::from(puzzle_fen));
        editor_win.invoke_load_position_requested();
        assert!(!controller.borrow().board_editor_visible);
        assert_eq!(
            controller.borrow().state.current_position().to_fen(),
            puzzle_fen
        );
        assert!(!controller.borrow().state.analysis_enabled());

        // Reopen editor, switch to Chess960, load SP 0, and click Load & Analyze.
        controller
            .borrow_mut()
            .dispatch(&window, Action::OpenBoardEditor);
        editor_win.invoke_castling_mode_changed(true);
        assert!(editor_win.get_is_chess960());
        editor_win.invoke_sp_edited(SharedString::from("960"));
        assert!(!editor_win.get_sp_error().is_empty());
        editor_win.invoke_sp_edited(SharedString::from("0"));
        assert!(editor_win.get_sp_error().is_empty());
        assert_eq!(editor_win.get_white_castling().row_count(), 2);
        assert_eq!(
            editor_win
                .get_white_castling()
                .row_data(0)
                .expect("c960 white rook 0")
                .label
                .as_str(),
            "F (O-O-O)"
        );

        let sp0_fen = editor_win.get_fen_text().to_string();
        let _ = link.take();
        editor_win.invoke_load_and_analyze_requested();
        assert!(!controller.borrow().board_editor_visible);
        assert!(controller.borrow().state.analysis_enabled());
        assert_eq!(
            controller.borrow().state.tree().castling_mode(),
            CastlingMode::Chess960
        );
        assert_eq!(
            controller.borrow().state.current_position().to_fen(),
            sp0_fen
        );

        // Engine may still be finishing its prior stop; deliver bestmove so queued options + go flush.
        engine_tx
            .send(EngineEvent::Line(parse_line("bestmove e2e4")))
            .expect("send bestmove");
        controller.borrow_mut().poll_engine(&window);
        let sent = link.take();
        assert!(
            sent.iter()
                .any(|line| line == "setoption name UCI_Chess960 value true"),
            "expected UCI_Chess960 true after Load & Analyze, got: {sent:?}"
        );
        assert!(
            sent.iter()
                .any(|line| line.starts_with(&format!("position fen {sp0_fen}"))),
            "expected position fen for SP 0, got: {sent:?}"
        );
        assert!(
            sent.iter().any(|line| line.starts_with("go ")),
            "expected engine go command after Load & Analyze, got: {sent:?}"
        );

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn smart_paste_image_priority_file_import_and_vision_worker_handoff() {
        use luft_vision::{
            BoardOrientation, OrientationEstimate, PieceClass, SideToMoveInference,
            SquareRecognition,
        };
        use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};

        struct VisionM125Platform;
        impl slint::platform::Platform for VisionM125Platform {
            fn create_window_adapter(
                &self,
            ) -> std::result::Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError>
            {
                let win = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
                win.set_size(slint::PhysicalSize::new(1020, 700));
                Ok(win as Rc<dyn slint::platform::WindowAdapter>)
            }
        }
        let _ = slint::platform::set_platform(Box::new(VisionM125Platform));

        let dir = std::env::temp_dir().join(format!(
            "luft_m125_vision_paste_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        std::fs::create_dir_all(&dir).expect("create temp config dir");
        let cfg = ConfigStore::load_from_path(dir.join("config.toml"));
        let pieces_dir = locate_piece_set_dir(DEFAULT_PIECE_SET).expect("bundled cburnett pieces");

        let clip_text = Rc::new(RefCell::new(None::<String>));
        let clip_image = Rc::new(RefCell::new(None::<RgbaImage>));
        let clip_image_reads = Rc::new(RefCell::new(0usize));
        let file_requests = Rc::new(RefCell::new(Vec::<FileIoRequest>::new()));
        let file_events = Rc::new(RefCell::new(Vec::<FileIoEvent>::new()));
        let vision_requests = Rc::new(RefCell::new(Vec::<(u64, VisionRequest)>::new()));
        let vision_events = Rc::new(RefCell::new(Vec::<VisionEvent>::new()));
        let vision_cancels = Rc::new(RefCell::new(0usize));

        let controller = Rc::new(RefCell::new(
            UiController::with_sinks(
                load_piece_images(&pieces_dir).expect("load pieces"),
                cfg,
                Box::new(RecordingClipboard {
                    writes: Rc::default(),
                    next_read: Rc::clone(&clip_text),
                    read_count: Rc::default(),
                    next_image: Rc::clone(&clip_image),
                    image_read_count: Rc::clone(&clip_image_reads),
                }),
                Box::new(RecordingFileIo {
                    requests: Rc::clone(&file_requests),
                    events: Rc::clone(&file_events),
                }),
            )
            .with_vision(Box::new(RecordingVision::new(
                Rc::clone(&vision_requests),
                Rc::clone(&vision_events),
                Rc::clone(&vision_cancels),
            ))),
        ));

        let window = MainWindow::new().expect("MainWindow must instantiate");
        let editor_win = BoardEditorWindow::new().expect("BoardEditorWindow must instantiate");
        controller.borrow_mut().board_editor_window = Some(editor_win.as_weak());
        wire_ui_callbacks(&window, Rc::clone(&controller));
        wire_board_editor_callbacks(&window, &editor_win, Rc::clone(&controller));
        controller.borrow_mut().sync_all(&window);

        let sample_bitmap =
            RgbaImage::from_rgba(4, 4, vec![180u8; 4 * 4 * 4]).expect("valid 4x4 RGBA bitmap");

        // 1. Priority: valid FEN text beats a simultaneously present clipboard RGBA bitmap.
        let fen = "4k3/8/8/8/8/8/4P3/4K3 w - - 0 1";
        *clip_text.borrow_mut() = Some(fen.to_owned());
        *clip_image.borrow_mut() = Some(sample_bitmap.clone());
        window.invoke_menu_action(SharedString::from(MenuCommand::SmartPaste.as_id()));
        assert_eq!(controller.borrow().state.current_position().to_fen(), fen);
        assert!(vision_requests.borrow().is_empty());
        assert_eq!(*clip_image_reads.borrow(), 0);

        // 2. Priority: local image `file://` URI beats a simultaneously present clipboard bitmap.
        *clip_text.borrow_mut() = Some("file:///tmp/my%20board.png\r\n".to_owned());
        window.invoke_menu_action(SharedString::from(MenuCommand::SmartPaste.as_id()));
        assert_eq!(vision_requests.borrow().len(), 1);
        assert_eq!(
            vision_requests.borrow()[0],
            (
                1,
                VisionRequest::RecognizeFile {
                    path: PathBuf::from("/tmp/my board.png")
                }
            )
        );
        assert!(
            window
                .get_status_banner_text()
                .as_str()
                .contains("my board.png")
        );
        assert_eq!(window.get_status_banner_action_label().as_str(), "Cancel");
        assert!(!window.get_status_banner_is_error());

        // 3. Clicking Cancel cancels request 1 and ignores any late event for request 1.
        window.invoke_status_banner_action_clicked();
        assert_eq!(*vision_cancels.borrow(), 1);
        assert_eq!(
            window.get_status_banner_text().as_str(),
            "Image recognition cancelled"
        );
        assert_eq!(window.get_status_banner_action_label().as_str(), "");
        vision_events.borrow_mut().push(VisionEvent::Failed {
            request_id: 1,
            source: VisionImageSource::File(PathBuf::from("/tmp/my board.png")),
            image: None,
            board_not_found: false,
            error: "stale failure must be ignored".to_owned(),
        });
        controller.borrow_mut().poll_vision(&window);
        assert_eq!(
            window.get_status_banner_text().as_str(),
            "Image recognition cancelled"
        );

        // 4. Clipboard with only an RGBA bitmap submits `RecognizeImage` from Clipboard.
        *clip_text.borrow_mut() = None;
        *clip_image.borrow_mut() = Some(sample_bitmap.clone());
        window.invoke_menu_action(SharedString::from(MenuCommand::SmartPaste.as_id()));
        assert_eq!(vision_requests.borrow().len(), 2);
        assert_eq!(
            vision_requests.borrow()[1],
            (
                2,
                VisionRequest::RecognizeImage {
                    source: VisionImageSource::Clipboard,
                    image: Arc::new(sample_bitmap.clone()),
                }
            )
        );
        assert!(
            window
                .get_status_banner_text()
                .as_str()
                .contains("clipboard image")
        );

        // Progress event updates status banner while preserving the Cancel action.
        vision_events.borrow_mut().push(VisionEvent::Progress {
            request_id: 2,
            message: "Loading board-vision model...".to_owned(),
        });
        controller.borrow_mut().poll_vision(&window);
        assert_eq!(
            window.get_status_banner_text().as_str(),
            "Loading board-vision model..."
        );
        assert_eq!(window.get_status_banner_action_label().as_str(), "Cancel");

        // Recognition completion opens Board Editor with the recognized draft & orientation
        // without replacing the main window's current game.
        let recognized_fen = "4k3/8/8/8/3Q4/8/8/4K3 b - - 0 1";
        let draft = luft_core::PositionDraft::from_fen(recognized_fen, CastlingMode::Standard)
            .expect("valid recognized draft");
        let squares: Box<[SquareRecognition; 64]> = Box::new(std::array::from_fn(|i| {
            let sq = Square::ALL[i];
            let class = PieceClass::from_piece(draft.piece_at(sq));
            SquareRecognition {
                square: sq,
                raw_class: class,
                raw_confidence: 0.99,
                final_class: class,
                confidence: 0.99,
                margin: 0.98,
                repaired: false,
                repair_reason: None,
                low_confidence: false,
            }
        }));
        let result = RecognitionResult {
            draft,
            orientation: OrientationEstimate {
                orientation: BoardOrientation::BlackBottom,
                white_bottom_score: 0.1,
                black_bottom_score: 8.5,
                confidence: 0.99,
                ambiguous: false,
            },
            side_to_move: SideToMoveInference::DefaultWhite,
            squares,
            overall_confidence: 0.99,
            localization: None,
            board_rect: None,
        };
        vision_events.borrow_mut().push(VisionEvent::Recognized {
            request_id: 2,
            source: VisionImageSource::Clipboard,
            image: Arc::new(sample_bitmap.clone()),
            result: Box::new(result),
        });
        controller.borrow_mut().poll_vision(&window);
        assert!(controller.borrow().board_editor_visible);
        assert!(controller.borrow().board_editor_state.flipped());
        assert_eq!(editor_win.get_fen_text().as_str(), recognized_fen);
        assert_eq!(controller.borrow().state.current_position().to_fen(), fen);
        assert!(!controller.borrow().state.board_flipped());
        assert!(
            window
                .get_status_banner_text()
                .as_str()
                .contains("Recognized position from clipboard image")
        );
        assert_eq!(window.get_status_banner_action_label().as_str(), "");

        // Clicking Load Position carries the recognized Black-bottom orientation into MainWindow
        // so the rendered 64 squares match the Board Editor without rotating 180°.
        let editor_squares_before: Vec<(i32, i32, bool, SharedString, SharedString)> = (0..64)
            .map(|i| {
                let sq = editor_win.get_squares().row_data(i).expect("editor square");
                (sq.col, sq.row, sq.has_piece, sq.rank_label, sq.file_label)
            })
            .collect();
        editor_win.invoke_load_position_requested();
        assert!(!controller.borrow().board_editor_visible);
        assert!(controller.borrow().state.board_flipped());
        assert!(window.get_menu_board_flipped());
        assert_eq!(
            controller.borrow().state.current_position().to_fen(),
            recognized_fen
        );
        let main_squares_after: Vec<(i32, i32, bool, SharedString, SharedString)> = (0..64)
            .map(|i| {
                let sq = window.get_squares().row_data(i).expect("main square");
                (sq.col, sq.row, sq.has_piece, sq.rank_label, sq.file_label)
            })
            .collect();
        assert_eq!(main_squares_after, editor_squares_before);

        // 5. Browser-style "Copy Image" (non-chess URL text + RGBA bitmap) falls back to bitmap.
        *clip_text.borrow_mut() = Some("https://cdn.example.com/diagrams/puzzle.png".to_owned());
        *clip_image.borrow_mut() = Some(sample_bitmap.clone());
        window.invoke_menu_action(SharedString::from(MenuCommand::SmartPaste.as_id()));
        assert_eq!(vision_requests.borrow().len(), 3);
        assert!(matches!(
            vision_requests.borrow()[2],
            (
                3,
                VisionRequest::RecognizeImage {
                    source: VisionImageSource::Clipboard,
                    ..
                }
            )
        ));

        // 6. `File -> Import Position from Image...` opens image picker, feeds chosen file into
        //    `VisionWorker`, and surfaces worker failure in the error banner.
        window.invoke_menu_action(SharedString::from(MenuCommand::ImportImage.as_id()));
        assert_eq!(
            file_requests.borrow().last(),
            Some(&FileIoRequest::OpenImageDialog { initial_dir: None })
        );
        let chosen = PathBuf::from("/tmp/scanned_book.webp");
        file_events.borrow_mut().push(FileIoEvent::ImagePathPicked {
            path: chosen.clone(),
        });
        controller.borrow_mut().poll_file_io(&window);
        assert_eq!(vision_requests.borrow().len(), 4);
        assert_eq!(
            vision_requests.borrow()[3],
            (
                4,
                VisionRequest::RecognizeFile {
                    path: chosen.clone()
                }
            )
        );
        vision_events.borrow_mut().push(VisionEvent::Failed {
            request_id: 4,
            source: VisionImageSource::File(chosen),
            image: None,
            board_not_found: true,
            error: "No chessboard detected in scanned_book.webp".to_owned(),
        });
        controller.borrow_mut().poll_vision(&window);
        assert!(window.get_status_banner_is_error());
        assert!(
            window
                .get_status_banner_text()
                .as_str()
                .contains("No chessboard detected")
        );

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn board_editor_vision_review_rotate_180_crop_fallback_and_editor_paste() {
        use luft_vision::{
            BoardOrientation, OrientationEstimate, PieceClass, RepairReason, SideToMoveInference,
            SquareRecognition,
        };
        use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};

        struct VisionM126Platform;
        impl slint::platform::Platform for VisionM126Platform {
            fn create_window_adapter(
                &self,
            ) -> std::result::Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError>
            {
                let win = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
                win.set_size(slint::PhysicalSize::new(1020, 700));
                Ok(win as Rc<dyn slint::platform::WindowAdapter>)
            }
        }
        let _ = slint::platform::set_platform(Box::new(VisionM126Platform));

        let dir = std::env::temp_dir().join(format!(
            "luft_m126_vision_review_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        std::fs::create_dir_all(&dir).expect("create temp config dir");
        let cfg = ConfigStore::load_from_path(dir.join("config.toml"));
        let pieces_dir = locate_piece_set_dir(DEFAULT_PIECE_SET).expect("bundled cburnett pieces");

        let clip_text = Rc::new(RefCell::new(None::<String>));
        let clip_image = Rc::new(RefCell::new(None::<RgbaImage>));
        let clip_image_reads = Rc::new(RefCell::new(0usize));
        let vision_requests = Rc::new(RefCell::new(Vec::<(u64, VisionRequest)>::new()));
        let vision_events = Rc::new(RefCell::new(Vec::<VisionEvent>::new()));
        let vision_cancels = Rc::new(RefCell::new(0usize));

        let controller = Rc::new(RefCell::new(
            UiController::with_sinks(
                load_piece_images(&pieces_dir).expect("load pieces"),
                cfg,
                Box::new(RecordingClipboard {
                    writes: Rc::default(),
                    next_read: Rc::clone(&clip_text),
                    read_count: Rc::default(),
                    next_image: Rc::clone(&clip_image),
                    image_read_count: Rc::clone(&clip_image_reads),
                }),
                Box::new(RecordingFileIo {
                    requests: Rc::default(),
                    events: Rc::default(),
                }),
            )
            .with_vision(Box::new(RecordingVision::new(
                Rc::clone(&vision_requests),
                Rc::clone(&vision_events),
                Rc::clone(&vision_cancels),
            ))),
        ));

        let window = MainWindow::new().expect("MainWindow must instantiate");
        let editor_win = BoardEditorWindow::new().expect("BoardEditorWindow must instantiate");
        controller.borrow_mut().board_editor_window = Some(editor_win.as_weak());
        wire_ui_callbacks(&window, Rc::clone(&controller));
        wire_board_editor_callbacks(&window, &editor_win, Rc::clone(&controller));
        controller.borrow_mut().sync_all(&window);

        let full_screen_img = Arc::new(
            RgbaImage::from_rgba(400, 300, vec![160u8; 400 * 300 * 4])
                .expect("valid 400x300 test screenshot"),
        );

        // 1. Pasting an image where Stage 1 returns `BoardNotFound` with decoded image routes
        //    directly into `BoardEditorWindow` with the interactive Adjust Crop overlay open.
        *clip_image.borrow_mut() = Some((*full_screen_img).clone());
        window.invoke_menu_action(SharedString::from(MenuCommand::SmartPaste.as_id()));
        assert_eq!(vision_requests.borrow().len(), 1);
        vision_events.borrow_mut().push(VisionEvent::Failed {
            request_id: 1,
            source: VisionImageSource::Clipboard,
            image: Some(Arc::clone(&full_screen_img)),
            board_not_found: true,
            error: "No chessboard detected in clipboard image".to_owned(),
        });
        controller.borrow_mut().poll_vision(&window);

        assert!(controller.borrow().board_editor_visible);
        assert!(editor_win.get_vision_review_active());
        assert!(editor_win.get_vision_board_not_found());
        assert!(editor_win.get_crop_overlay_open());
        assert!(!editor_win.get_crop_can_recognize());
        assert!(!editor_win.get_vision_can_rotate());

        // 2. Dragging a rectangle over the crop canvas enables Recognize Crop and dispatches
        //    `VisionRequest::RecognizeCrop` with exact pixel coordinates.
        editor_win.invoke_crop_pointer_down(0.25, 0.20);
        editor_win.invoke_crop_pointer_move(0.75, 0.80);
        editor_win.invoke_crop_pointer_up(0.75, 0.80);
        assert!(editor_win.get_crop_has_selection());
        assert!(editor_win.get_crop_can_recognize());

        editor_win.invoke_crop_recognize_requested();
        assert!(!editor_win.get_crop_overlay_open());
        assert!(editor_win.get_vision_busy());
        assert_eq!(vision_requests.borrow().len(), 2);
        assert_eq!(
            vision_requests.borrow()[1],
            (
                2,
                VisionRequest::RecognizeCrop {
                    source: VisionImageSource::Clipboard,
                    image: Arc::clone(&full_screen_img),
                    rect: BoardRect {
                        x: 100,
                        y: 60,
                        width: 200,
                        height: 180,
                    },
                    options: PostprocessOptions::default(),
                }
            )
        );

        // 3. Completing crop recognition populates Board Editor with highlights, orientation notice,
        //    thumbnail, and clears busy state.
        let recognized_fen = "4k3/8/8/8/8/2N5/8/4K3 w - - 0 1";
        let draft = luft_core::PositionDraft::from_fen(recognized_fen, CastlingMode::Standard)
            .expect("recognized draft");
        let squares: Box<[SquareRecognition; 64]> = Box::new(std::array::from_fn(|i| {
            let sq = Square::ALL[i];
            let cls = PieceClass::from_piece(draft.piece_at(sq));
            let is_low = sq == Square::C3;
            let is_repaired = sq == Square::E8;
            SquareRecognition {
                square: sq,
                raw_class: cls,
                raw_confidence: if is_low { 0.65 } else { 0.99 },
                final_class: cls,
                confidence: if is_low { 0.65 } else { 0.99 },
                margin: 0.9,
                repaired: is_repaired,
                repair_reason: is_repaired.then_some(RepairReason::MissingKingAdded),
                low_confidence: is_low,
            }
        }));
        let result = RecognitionResult {
            draft,
            orientation: OrientationEstimate {
                orientation: BoardOrientation::WhiteBottom,
                white_bottom_score: 1.8,
                black_bottom_score: 1.2,
                confidence: 0.65,
                ambiguous: true,
            },
            side_to_move: SideToMoveInference::DefaultWhite,
            squares,
            overall_confidence: 0.88,
            localization: None,
            board_rect: Some(BoardRect {
                x: 100,
                y: 60,
                width: 200,
                height: 180,
            }),
        };
        vision_events.borrow_mut().push(VisionEvent::Recognized {
            request_id: 2,
            source: VisionImageSource::Clipboard,
            image: Arc::clone(&full_screen_img),
            result: Box::new(result),
        });
        controller.borrow_mut().poll_vision(&window);

        assert!(!editor_win.get_vision_busy());
        assert!(!editor_win.get_vision_board_not_found());
        assert!(editor_win.get_vision_orientation_ambiguous());
        assert_eq!(editor_win.get_vision_low_confidence_count(), 1);
        assert_eq!(editor_win.get_vision_repaired_count(), 1);
        assert_eq!(
            editor_win.get_vision_orientation_label().as_str(),
            "White at bottom"
        );
        assert!(editor_win.get_vision_can_rotate());
        assert_eq!(editor_win.get_fen_text().as_str(), recognized_fen);
        let low_count = (0..64)
            .filter(|&i| {
                editor_win
                    .get_squares()
                    .row_data(i)
                    .expect("sq")
                    .is_low_confidence
            })
            .count();
        let rep_count = (0..64)
            .filter(|&i| {
                editor_win
                    .get_squares()
                    .row_data(i)
                    .expect("sq")
                    .is_repaired
            })
            .count();
        assert_eq!(low_count, 1);
        assert_eq!(rep_count, 1);

        // 4. Clicking Rotate 180° inverts coordinates & FEN (`c3 -> f6`, `e1 -> d8`, `e8 -> d1`),
        //    clears ambiguity, and sets orientation to Black at bottom.
        editor_win.invoke_rotate_180_requested();
        let rotated_fen = "3K4/8/5N2/8/8/8/8/3k4 w - - 0 1";
        assert_eq!(editor_win.get_fen_text().as_str(), rotated_fen);
        assert!(!editor_win.get_vision_orientation_ambiguous());
        assert_eq!(
            editor_win.get_vision_orientation_label().as_str(),
            "Black at bottom"
        );
        assert!(controller.borrow().board_editor_state.flipped());

        // 5. Esc closes Adjust Crop overlay without closing the Board Editor window.
        editor_win.invoke_adjust_crop_requested();
        assert!(editor_win.get_crop_overlay_open());
        let is_macos = cfg!(target_os = "macos");
        assert!(editor_win.invoke_editor_key_pressed(
            SharedString::from(char::from(SlintKey::Escape).to_string()),
            false,
            false,
            false,
            false,
            false,
        ));
        assert!(!editor_win.get_crop_overlay_open());
        assert!(controller.borrow().board_editor_visible);

        // 6. Ctrl+V inside Board Editor supports pasting a clipboard RGBA image bitmap and a
        //    local image file path cleanly.
        *clip_text.borrow_mut() = None;
        *clip_image.borrow_mut() = Some((*full_screen_img).clone());
        assert!(editor_win.invoke_editor_key_pressed(
            SharedString::from("v"),
            !is_macos,
            is_macos,
            false,
            false,
            false,
        ));
        assert_eq!(vision_requests.borrow().len(), 3);
        assert!(matches!(
            vision_requests.borrow()[2],
            (
                3,
                VisionRequest::RecognizeImage {
                    source: VisionImageSource::Clipboard,
                    ..
                }
            )
        ));
        assert!(editor_win.get_vision_busy());

        *clip_text.borrow_mut() = Some("/tmp/another_diagram.png".to_owned());
        assert!(editor_win.invoke_editor_key_pressed(
            SharedString::from("v"),
            !is_macos,
            is_macos,
            false,
            false,
            false,
        ));
        assert_eq!(vision_requests.borrow().len(), 4);
        assert_eq!(
            vision_requests.borrow()[3],
            (
                4,
                VisionRequest::RecognizeFile {
                    path: PathBuf::from("/tmp/another_diagram.png")
                }
            )
        );

        // 7. Clicking Load Position commits the rotated position with Black-bottom orientation,
        //    closes the editor, and cancels the still-in-flight editor vision request.
        editor_win.invoke_load_position_requested();
        assert!(!controller.borrow().board_editor_visible);
        assert_eq!(*vision_cancels.borrow(), 1);
        assert_eq!(
            controller.borrow().state.current_position().to_fen(),
            rotated_fen
        );
        assert!(controller.borrow().state.board_flipped());

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn end_to_end_clipboard_bitmap_through_real_vision_worker_to_board_editor_and_load_analyze() {
        use std::sync::mpsc::{self, Sender};

        use luft_engine::{EngineEvent, EngineIdentity};
        use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};

        struct VisionE2ePlatform;
        impl slint::platform::Platform for VisionE2ePlatform {
            fn create_window_adapter(
                &self,
            ) -> std::result::Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError>
            {
                let win = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
                win.set_size(slint::PhysicalSize::new(1020, 700));
                Ok(win as Rc<dyn slint::platform::WindowAdapter>)
            }
        }
        let _ = slint::platform::set_platform(Box::new(VisionE2ePlatform));

        let dir = std::env::temp_dir().join(format!(
            "luft_m127_e2e_vision_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        std::fs::create_dir_all(&dir).expect("create temp config dir");
        let mut store = ConfigStore::load_from_path(dir.join("config.toml"));
        store
            .upsert_engine_profile(EngineProfile {
                id: "sf".to_owned(),
                name: "Stockfish".to_owned(),
                path: PathBuf::from("/usr/bin/stockfish"),
                ..EngineProfile::default()
            })
            .expect("add stockfish profile");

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

        let pieces_dir = locate_piece_set_dir(DEFAULT_PIECE_SET).expect("bundled cburnett pieces");
        let clip_text = Rc::new(RefCell::new(None::<String>));
        let clip_image = Rc::new(RefCell::new(None::<RgbaImage>));
        let clip_image_reads = Rc::new(RefCell::new(0usize));

        // Note: intentionally uses the REAL `VisionWorker` wired by `UiController::with_sinks`
        // (lazy-loading the bundled `assets/models/chess_piece_cnn_v1.lvis` on first paste).
        let controller = Rc::new(RefCell::new(
            UiController::with_sinks(
                load_piece_images(&pieces_dir).expect("load pieces"),
                store,
                Box::new(RecordingClipboard {
                    writes: Rc::default(),
                    next_read: Rc::clone(&clip_text),
                    read_count: Rc::default(),
                    next_image: Rc::clone(&clip_image),
                    image_read_count: Rc::clone(&clip_image_reads),
                }),
                Box::new(RecordingFileIo {
                    requests: Rc::default(),
                    events: Rc::default(),
                }),
            )
            .with_engine_factory(factory),
        ));

        let window = MainWindow::new().expect("MainWindow must instantiate");
        let editor_win = BoardEditorWindow::new().expect("BoardEditorWindow must instantiate");
        controller.borrow_mut().board_editor_window = Some(editor_win.as_weak());
        wire_ui_callbacks(&window, Rc::clone(&controller));
        wire_board_editor_callbacks(&window, &editor_win, Rc::clone(&controller));
        controller.borrow_mut().sync_all(&window);

        let poll_until_vision_idle = |ctrl: &Rc<RefCell<UiController>>, win: &MainWindow| {
            let deadline = Instant::now() + Duration::from_secs(30);
            while ctrl.borrow().active_vision.is_some() {
                ctrl.borrow_mut().poll_vision(win);
                if ctrl.borrow().active_vision.is_none() {
                    break;
                }
                assert!(
                    Instant::now() < deadline,
                    "timed out waiting for real VisionWorker to finish"
                );
                std::thread::sleep(Duration::from_millis(10));
            }
        };

        let fixtures_dir =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/vision");

        // 1. Mock clipboard RGBA bitmap (full-screen cluttered green board) -> Smart Paste ->
        //    real off-thread `VisionWorker` -> opens `BoardEditorWindow` with recognized FEN.
        let cluttered_img =
            RgbaImage::from_file(fixtures_dir.join("cluttered_fullscreen_green.png"))
                .expect("decode cluttered fixture");
        let start_fen = controller.borrow().state.current_position().to_fen();
        *clip_image.borrow_mut() = Some(cluttered_img);

        window.invoke_menu_action(SharedString::from(MenuCommand::SmartPaste.as_id()));
        assert!(controller.borrow().active_vision.is_some());
        assert_eq!(window.get_status_banner_action_label().as_str(), "Cancel");
        assert!(!controller.borrow().board_editor_visible);
        assert_eq!(
            controller.borrow().state.current_position().to_fen(),
            start_fen
        );

        poll_until_vision_idle(&controller, &window);

        let expected_cluttered_fen =
            "r1bqk2r/pppp1ppp/2n2n2/2b1p3/2B1P3/5N2/PPPP1PPP/RNBQ1RK1 w kq - 0 1";
        assert!(controller.borrow().board_editor_visible);
        assert!(editor_win.get_vision_review_active());
        assert!(!editor_win.get_vision_busy());
        assert!(!editor_win.get_vision_board_not_found());
        assert!(!editor_win.get_vision_orientation_ambiguous());
        assert!(editor_win.get_position_valid());
        assert_eq!(editor_win.get_fen_text().as_str(), expected_cluttered_fen);
        assert_eq!(
            controller.borrow().state.current_position().to_fen(),
            start_fen,
            "main board must remain unchanged until user commits in Board Editor"
        );

        // 2. Click `Load & Analyze`: loads recognized position into MainWindow and starts engine.
        editor_win.invoke_load_and_analyze_requested();
        assert!(!controller.borrow().board_editor_visible);
        assert_eq!(
            controller.borrow().state.current_position().to_fen(),
            expected_cluttered_fen
        );
        assert!(!controller.borrow().state.board_flipped());
        assert!(controller.borrow().state.analysis_enabled());
        assert_eq!(launched.borrow().len(), 1);

        let engine_tx = launched.borrow()[0].1.clone();
        engine_tx
            .send(EngineEvent::Ready {
                identity: EngineIdentity {
                    pid: 127,
                    name: Some("Stockfish 17".to_owned()),
                    author: None,
                    kind: EngineKind::AlphaBeta,
                    options: Vec::new(),
                    show_hidden: false,
                    skipped_options: Vec::new(),
                },
                restarts: 0,
            })
            .expect("send Ready");
        controller.borrow_mut().poll_engine(&window);
        let sent = link.take();
        assert!(
            sent.iter()
                .any(|line| line == &format!("position fen {expected_cluttered_fen}")),
            "expected engine to search recognized FEN, got: {sent:?}"
        );
        assert!(
            sent.iter().any(|line| line.starts_with("go ")),
            "expected engine `go` after Load & Analyze, got: {sent:?}"
        );

        // 3. Pasting a non-board bitmap triggers real Stage 1 `BoardNotFound` -> opens
        //    Board Editor directly in Adjust Crop overlay without disrupting the main board.
        let mut non_board_rgba = Vec::with_capacity(320 * 240 * 4);
        for y in 0..240_u32 {
            for x in 0..320_u32 {
                non_board_rgba.extend_from_slice(&[
                    ((x * 255) / 320) as u8,
                    ((y * 255) / 240) as u8,
                    120,
                    255,
                ]);
            }
        }
        *clip_image.borrow_mut() =
            Some(RgbaImage::from_rgba(320, 240, non_board_rgba).expect("valid gradient"));
        window.invoke_menu_action(SharedString::from(MenuCommand::SmartPaste.as_id()));
        poll_until_vision_idle(&controller, &window);

        assert!(controller.borrow().board_editor_visible);
        assert!(editor_win.get_vision_board_not_found());
        assert!(editor_win.get_crop_overlay_open());
        assert_eq!(
            controller.borrow().state.current_position().to_fen(),
            expected_cluttered_fen
        );
        assert!(controller.borrow().state.analysis_enabled());

        // 4. Pasting a hatched book diagram directly inside Board Editor (`Ctrl+V` / `Cmd+V`)
        //    recognizes it cleanly, exits crop mode, and `Load Position` pauses analysis.
        let book_img = RgbaImage::from_file(fixtures_dir.join("book_diagram_hatched.png"))
            .expect("decode book diagram fixture");
        *clip_image.borrow_mut() = Some(book_img);
        let is_macos = cfg!(target_os = "macos");
        assert!(editor_win.invoke_editor_key_pressed(
            SharedString::from("v"),
            !is_macos,
            is_macos,
            false,
            false,
            false,
        ));
        poll_until_vision_idle(&controller, &window);

        let expected_book_fen = "8/5pk1/6p1/3P3p/2Q4P/6P1/5PK1/4q3 w - - 0 1";
        assert!(!editor_win.get_crop_overlay_open());
        assert!(!editor_win.get_vision_board_not_found());
        assert_eq!(editor_win.get_fen_text().as_str(), expected_book_fen);

        editor_win.invoke_load_position_requested();
        assert!(!controller.borrow().board_editor_visible);
        assert_eq!(
            controller.borrow().state.current_position().to_fen(),
            expected_book_fen
        );
        assert!(!controller.borrow().state.analysis_enabled());

        // 5. Enabling Fast image paste lets a generous-margin dashboard screenshot
        //    (`small_board_corner.png`) run through the real `VisionWorker` and load straight
        //    onto `MainWindow` without opening `BoardEditorWindow`.
        controller.borrow_mut().dispatch(
            &window,
            Action::UpdatePreference(PreferenceUpdate::FastImagePaste(true)),
        );
        let corner_img = RgbaImage::from_file(fixtures_dir.join("small_board_corner.png"))
            .expect("decode small_board_corner fixture");
        *clip_image.borrow_mut() = Some(corner_img);
        window.invoke_menu_action(SharedString::from(MenuCommand::SmartPaste.as_id()));
        poll_until_vision_idle(&controller, &window);

        let expected_corner_fen =
            "r2q1rk1/ppp2ppp/2np1n2/2b1p3/2B1P1b1/2NP1N2/PPP2PPP/R1BQ1RK1 w - - 0 1";
        assert!(
            !controller.borrow().board_editor_visible,
            "fast image paste on a high-confidence generous-margin screenshot must skip Board Editor"
        );
        assert_eq!(
            controller.borrow().state.current_position().to_fen(),
            expected_corner_fen
        );
        assert!(
            window
                .get_status_banner_text()
                .as_str()
                .contains("Loaded position from clipboard image")
        );

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn fast_image_paste_preference_loads_high_confidence_directly_and_falls_back_when_uncertain() {
        use luft_vision::{
            BoardOrientation, OrientationEstimate, PieceClass, SideToMoveInference,
            SquareRecognition,
        };
        use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};

        struct FastPastePlatform;
        impl slint::platform::Platform for FastPastePlatform {
            fn create_window_adapter(
                &self,
            ) -> std::result::Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError>
            {
                let win = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
                win.set_size(slint::PhysicalSize::new(1020, 700));
                Ok(win as Rc<dyn slint::platform::WindowAdapter>)
            }
        }
        let _ = slint::platform::set_platform(Box::new(FastPastePlatform));

        let dir = std::env::temp_dir().join(format!(
            "luft_fast_image_paste_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        std::fs::create_dir_all(&dir).expect("create temp config dir");
        let cfg_path = dir.join("config.toml");
        let store = ConfigStore::load_from_path(cfg_path.clone());
        assert!(
            !store.config().general.fast_image_paste,
            "fast_image_paste must default to false"
        );

        let pieces_dir = locate_piece_set_dir(DEFAULT_PIECE_SET).expect("bundled cburnett pieces");
        let clip_image = Rc::new(RefCell::new(None::<RgbaImage>));
        let vision_requests = Rc::new(RefCell::new(Vec::<(u64, VisionRequest)>::new()));
        let vision_events = Rc::new(RefCell::new(Vec::<VisionEvent>::new()));
        let vision_cancels = Rc::new(RefCell::new(0usize));

        let controller = Rc::new(RefCell::new(
            UiController::with_sinks(
                load_piece_images(&pieces_dir).expect("load pieces"),
                store,
                Box::new(RecordingClipboard {
                    writes: Rc::default(),
                    next_read: Rc::default(),
                    read_count: Rc::default(),
                    next_image: Rc::clone(&clip_image),
                    image_read_count: Rc::default(),
                }),
                Box::new(RecordingFileIo {
                    requests: Rc::default(),
                    events: Rc::default(),
                }),
            )
            .with_vision(Box::new(RecordingVision::new(
                Rc::clone(&vision_requests),
                Rc::clone(&vision_events),
                Rc::clone(&vision_cancels),
            ))),
        ));

        let window = MainWindow::new().expect("MainWindow");
        let pref = PreferencesWindow::new().expect("PreferencesWindow");
        let editor_win = BoardEditorWindow::new().expect("BoardEditorWindow");
        controller.borrow_mut().preferences = Some(pref.as_weak());
        controller.borrow_mut().board_editor_window = Some(editor_win.as_weak());
        wire_ui_callbacks(&window, Rc::clone(&controller));
        wire_preferences_callbacks(&window, &pref, Rc::clone(&controller));
        wire_board_editor_callbacks(&window, &editor_win, Rc::clone(&controller));
        controller.borrow_mut().sync_all(&window);
        controller
            .borrow_mut()
            .sync_preferences(&pref, false, false);

        assert!(!pref.get_fast_image_paste());

        // Toggle Fast image paste ON in Preferences -> persists to config.toml live.
        pref.invoke_fast_image_paste_toggled(true);
        assert!(pref.get_fast_image_paste());
        let reloaded = luft::load_config_from_path(&cfg_path);
        assert!(reloaded.config.general.fast_image_paste);

        let sample_img =
            Arc::new(RgbaImage::from_rgba(64, 64, vec![140u8; 64 * 64 * 4]).expect("rgba"));
        *clip_image.borrow_mut() = Some((*sample_img).clone());

        let make_result =
            |fen: &str, orientation: BoardOrientation, ambiguous: bool, low_sq: Option<Square>| {
                let draft = luft_core::PositionDraft::from_fen(fen, CastlingMode::Standard)
                    .expect("valid fen");
                let squares: Box<[SquareRecognition; 64]> = Box::new(std::array::from_fn(|i| {
                    let sq = Square::ALL[i];
                    let cls = PieceClass::from_piece(draft.piece_at(sq));
                    let is_low = low_sq == Some(sq);
                    let conf = if is_low { 0.62 } else { 0.99 };
                    SquareRecognition {
                        square: sq,
                        raw_class: cls,
                        raw_confidence: conf,
                        final_class: cls,
                        confidence: conf,
                        margin: 0.95,
                        repaired: false,
                        repair_reason: None,
                        low_confidence: is_low,
                    }
                }));
                RecognitionResult {
                    draft,
                    orientation: OrientationEstimate {
                        orientation,
                        white_bottom_score: 9.0,
                        black_bottom_score: 0.5,
                        confidence: if ambiguous { 0.55 } else { 0.99 },
                        ambiguous,
                    },
                    side_to_move: SideToMoveInference::DefaultWhite,
                    squares,
                    overall_confidence: if low_sq.is_some() { 0.84 } else { 0.99 },
                    localization: None,
                    board_rect: None,
                }
            };

        // 1. High-confidence paste loads straight onto MainWindow (preserving Black-bottom flip)
        //    WITHOUT opening Board Editor.
        let fast_fen = "r1bqk2r/pppp1ppp/2n2n2/2b1p3/2B1P3/5N2/PPPP1PPP/RNBQ1RK1 w kq - 0 1";
        window.invoke_menu_action(SharedString::from(MenuCommand::SmartPaste.as_id()));
        vision_events.borrow_mut().push(VisionEvent::Recognized {
            request_id: 1,
            source: VisionImageSource::Clipboard,
            image: Arc::clone(&sample_img),
            result: Box::new(make_result(
                fast_fen,
                BoardOrientation::BlackBottom,
                false,
                None,
            )),
        });
        controller.borrow_mut().poll_vision(&window);

        assert!(!controller.borrow().board_editor_visible);
        assert_eq!(
            controller.borrow().state.current_position().to_fen(),
            fast_fen
        );
        assert!(controller.borrow().state.board_flipped());
        assert!(window.get_menu_board_flipped());
        assert!(
            window
                .get_status_banner_text()
                .as_str()
                .contains("Loaded position from clipboard image")
        );

        // 2. Uncertain (low-confidence square) paste falls back to opening Board Editor without
        //    overwriting the main board.
        let uncertain_fen = "4k3/8/8/8/3Q4/8/8/4K3 w - - 0 1";
        window.invoke_menu_action(SharedString::from(MenuCommand::SmartPaste.as_id()));
        vision_events.borrow_mut().push(VisionEvent::Recognized {
            request_id: 2,
            source: VisionImageSource::Clipboard,
            image: Arc::clone(&sample_img),
            result: Box::new(make_result(
                uncertain_fen,
                BoardOrientation::WhiteBottom,
                false,
                Some(Square::D4),
            )),
        });
        controller.borrow_mut().poll_vision(&window);

        assert!(controller.borrow().board_editor_visible);
        assert_eq!(editor_win.get_fen_text().as_str(), uncertain_fen);
        assert_eq!(editor_win.get_vision_low_confidence_count(), 1);
        assert_eq!(
            controller.borrow().state.current_position().to_fen(),
            fast_fen,
            "uncertain fallback must leave main board intact until reviewed"
        );

        // Toggle Fast image paste back OFF -> persists false.
        pref.invoke_fast_image_paste_toggled(false);
        assert!(!pref.get_fast_image_paste());
        let reloaded = luft::load_config_from_path(&cfg_path);
        assert!(!reloaded.config.general.fast_image_paste);

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn headless_board_move_animations_overlay_preemption_and_snap_rules() {
        use luft_engine::{
            EngineEvent, EngineIdentity, EngineLine, SearchAction, SearchConfig, SearchInfo,
            SearchKind, SearchLimit, SearchMachine, SearchRequest, parse_line,
        };
        use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};

        struct AnimPlatform;
        impl slint::platform::Platform for AnimPlatform {
            fn create_window_adapter(
                &self,
            ) -> std::result::Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError>
            {
                let win = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
                win.set_size(slint::PhysicalSize::new(1020, 700));
                Ok(win as Rc<dyn slint::platform::WindowAdapter>)
            }
        }
        let _ = slint::platform::set_platform(Box::new(AnimPlatform));

        let dir = std::env::temp_dir().join(format!("luft-anim-m13-2-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create test dir");
        let cfg_path = dir.join("config.toml");

        let controller = Rc::new(RefCell::new(UiController::with_sinks(
            PieceAtlas::new(),
            ConfigStore::load_from_path(cfg_path),
            Box::new(RecordingClipboard {
                writes: Rc::new(RefCell::new(Vec::new())),
                next_read: Rc::new(RefCell::new(None)),
                read_count: Rc::new(RefCell::new(0)),
                ..RecordingClipboard::default()
            }),
            Box::new(RecordingFileIo {
                requests: Rc::new(RefCell::new(Vec::new())),
                events: Rc::new(RefCell::new(Vec::new())),
            }),
        )));

        let window = MainWindow::new().expect("MainWindow");
        wire_ui_callbacks(&window, Rc::clone(&controller));
        controller.borrow_mut().sync_all(&window);

        let hidden_grid_coords = |win: &MainWindow| -> Vec<(i32, i32)> {
            let model = win.get_squares();
            (0..model.row_count())
                .filter_map(|i| model.row_data(i))
                .filter(|sq| sq.hide_piece)
                .map(|sq| (sq.col, sq.row))
                .collect()
        };
        let square_center = |sq: Square, flipped: bool| -> (f32, f32) {
            let (col, row) = square_to_grid(sq, flipped);
            ((f32::from(col) + 0.5) / 8.0, (f32::from(row) + 0.5) / 8.0)
        };

        // 0. Idle at rest: no sprites active, timer stopped, no hidden squares.
        assert!(!window.get_anim_0_active());
        assert!(!window.get_anim_1_active());
        assert!(!controller.borrow().is_board_animation_timer_running());
        assert!(hidden_grid_coords(&window).is_empty());

        // Load a sample game with castling; GameReplaced snaps.
        let tree = luft_core::parse_pgn("1. e4 e5 2. Nf3 Nc6 3. Bb5 a6 4. Ba4 Nf6 5. O-O Be7 *")
            .expect("parse game");
        let main_line = tree.main_line();
        let node_e4 = main_line[1];
        let node_nf6 = main_line[8];
        controller.borrow_mut().dispatch(
            &window,
            Action::PgnFileLoaded {
                path: dir.join("game.pgn"),
                games: vec![tree],
            },
        );
        assert!(!window.get_anim_0_active());
        assert!(!controller.borrow().is_board_animation_timer_running());

        // 1. 1-ply forward via scroll wheel -> 1. e4 animates e2 (4,6) -> e4 (4,4).
        window.invoke_board_wheel_scrolled(-60.0);
        assert!(window.get_anim_0_active());
        assert!(!window.get_anim_1_active());
        assert!((window.get_anim_0_col() - 4.0).abs() < 1e-4);
        assert!((window.get_anim_0_row() - 6.0).abs() < 1e-4);
        assert_eq!(hidden_grid_coords(&window), vec![(4, 4)]);
        assert!(controller.borrow().is_board_animation_timer_running());

        // Mid-flight tick updates only scalar coordinates while keeping e4 hidden.
        let mid_tick = controller
            .borrow_mut()
            .tick_board_animation(&window, Instant::now() + Duration::from_millis(50));
        assert_eq!(mid_tick, AnimationTick::InFlight);
        assert!(window.get_anim_0_active());
        assert!(window.get_anim_0_row() < 6.0 && window.get_anim_0_row() > 4.0);
        assert_eq!(hidden_grid_coords(&window), vec![(4, 4)]);
        assert!(controller.borrow().is_board_animation_timer_running());

        // Finish tick clears sprites, unhides e4 in place, and stops the timer immediately.
        let end_tick = controller
            .borrow_mut()
            .tick_board_animation(&window, Instant::now() + Duration::from_millis(150));
        assert_eq!(end_tick, AnimationTick::Finished);
        assert!(!window.get_anim_0_active());
        assert!(!window.get_anim_1_active());
        assert!(hidden_grid_coords(&window).is_empty());
        assert!(!controller.borrow().is_board_animation_timer_running());

        // 2. Rapid scrolling / instant preemption: step back to root, then rapidly forward x2.
        window.invoke_board_wheel_scrolled(60.0);
        assert!(window.get_anim_0_active());
        assert_eq!(hidden_grid_coords(&window), vec![(4, 6)]); // e2 hidden on backward step

        window.invoke_board_wheel_scrolled(-60.0); // preempt -> 1. e4
        assert!(window.get_anim_0_active());
        assert_eq!(hidden_grid_coords(&window), vec![(4, 4)]); // e2 unhidden, e4 hidden

        window.invoke_board_wheel_scrolled(-60.0); // preempt -> 1... e5
        assert!(window.get_anim_0_active());
        assert!((window.get_anim_0_col() - 4.0).abs() < 1e-4);
        assert!((window.get_anim_0_row() - 1.0).abs() < 1e-4); // e7 start
        assert_eq!(hidden_grid_coords(&window), vec![(4, 3)]); // e4 unhidden, e5 hidden
        assert!(controller.borrow().is_board_animation_timer_running());

        // 3. Distant move-list jump (>1 ply) to 4... Nf6 snaps and cancels in-flight animation.
        window.invoke_move_selected(node_nf6.raw() as i32);
        assert!(!window.get_anim_0_active());
        assert!(!controller.borrow().is_board_animation_timer_running());
        assert!(hidden_grid_coords(&window).is_empty());

        // 4. Castling 5. O-O animates BOTH sprites (slot 0 = rook h1->f1, slot 1 = king e1->g1).
        window.invoke_nav_next();
        assert!(window.get_anim_0_active());
        assert!(window.get_anim_1_active());
        assert!((window.get_anim_0_col() - 7.0).abs() < 1e-4);
        assert!((window.get_anim_0_row() - 7.0).abs() < 1e-4);
        assert!((window.get_anim_1_col() - 4.0).abs() < 1e-4);
        assert!((window.get_anim_1_row() - 7.0).abs() < 1e-4);
        let mut castle_hidden = hidden_grid_coords(&window);
        castle_hidden.sort();
        assert_eq!(castle_hidden, vec![(5, 7), (6, 7)]); // f1 & g1 hidden

        let castle_mid = controller
            .borrow_mut()
            .tick_board_animation(&window, Instant::now() + Duration::from_millis(50));
        assert_eq!(castle_mid, AnimationTick::InFlight);
        assert!(window.get_anim_0_col() < 7.0 && window.get_anim_0_col() > 5.0);
        assert!(window.get_anim_1_col() > 4.0 && window.get_anim_1_col() < 6.0);

        let castle_end = controller
            .borrow_mut()
            .tick_board_animation(&window, Instant::now() + Duration::from_millis(150));
        assert_eq!(castle_end, AnimationTick::Finished);
        assert!(!window.get_anim_0_active());
        assert!(!window.get_anim_1_active());
        assert!(hidden_grid_coords(&window).is_empty());
        assert!(!controller.borrow().is_board_animation_timer_running());

        // Adjacent move-list click (1 ply back to 4... Nf6) animates!
        window.invoke_move_selected(node_nf6.raw() as i32);
        assert!(window.get_anim_0_active());
        assert!(window.get_anim_1_active());

        // Board flip cancels in-flight animation immediately and stops timer.
        window.invoke_nav_flip();
        assert!(!window.get_anim_0_active());
        assert!(!window.get_anim_1_active());
        assert!(!controller.borrow().is_board_animation_timer_running());
        assert!(hidden_grid_coords(&window).is_empty());
        window.invoke_nav_flip(); // restore White-bottom

        // Shift+Left (`FirstMove`) snaps even when 1 ply from root.
        window.invoke_move_selected(node_e4.raw() as i32);
        window.invoke_nav_first();
        assert!(!window.get_anim_0_active());
        assert!(!controller.borrow().is_board_animation_timer_running());
        assert!(hidden_grid_coords(&window).is_empty());

        // 5. New game -> click-click move animates, drag-drop move snaps, drag start cancels!
        controller.borrow_mut().dispatch(&window, Action::NewGame);
        let (e2x, e2y) = square_center(Square::E2, false);
        let (e4x, e4y) = square_center(Square::E4, false);
        let (e7x, e7y) = square_center(Square::E7, false);
        let (e5x, e5y) = square_center(Square::E5, false);

        // Click-click e2 -> e4 animates.
        window.invoke_board_left_down(e2x, e2y, true);
        window.invoke_board_left_up(e2x, e2y);
        window.invoke_board_left_down(e4x, e4y, true);
        window.invoke_board_left_up(e4x, e4y);
        assert!(window.get_anim_0_active());
        assert_eq!(hidden_grid_coords(&window), vec![(4, 4)]);
        assert!(controller.borrow().is_board_animation_timer_running());

        // Starting a drag on e7 cancels the in-flight e2->e4 glide immediately!
        window.invoke_board_left_down(e7x, e7y, true);
        window.invoke_board_pointer_move(e5x, e5y);
        assert!(!window.get_anim_0_active());
        assert!(!controller.borrow().is_board_animation_timer_running());
        // Only the drag origin (e7 = col 4, row 1) is hidden, NOT e4!
        assert_eq!(hidden_grid_coords(&window), vec![(4, 1)]);

        // Dropping the dragged piece on e5 SNAPS (does not animate!).
        window.invoke_board_left_up(e5x, e5y);
        assert!(!window.get_anim_0_active());
        assert!(!controller.borrow().is_board_animation_timer_running());
        assert!(hidden_grid_coords(&window).is_empty());

        // 6. Hover preview cancels in-flight animation; F1 and engine arrow-click animate!
        let seed_analysis = |ctrl: &mut UiController, node: NodeId, info_line: &str| {
            let mut machine = SearchMachine::new(SearchConfig::default());
            let _ = machine.set_desired(Some(SearchRequest {
                node,
                position: "position startpos".to_owned(),
                side_to_move: ctrl.state.current_position().turn(),
                castling_mode: CastlingMode::Standard,
                limit: SearchLimit::Infinite,
                searchmoves: Vec::new(),
                kind: SearchKind::Normal,
            }));
            let search = machine
                .handle_event(&EngineEvent::Ready {
                    identity: EngineIdentity {
                        pid: 0,
                        name: None,
                        author: None,
                        kind: EngineKind::AlphaBeta,
                        options: Vec::new(),
                        show_hidden: false,
                        skipped_options: Vec::new(),
                    },
                    restarts: 0,
                })
                .into_iter()
                .find_map(|a| match a {
                    SearchAction::Started { search, .. } => Some(search),
                    _ => None,
                })
                .expect("search id");
            let EngineLine::Info(info) = parse_line(info_line) else {
                panic!("expected UCI info line");
            };
            let eval = info
                .eval()
                .map(|e| e.to_white_pov(ctrl.state.current_position().turn()));
            ctrl.analysis.apply(&SearchAction::Started {
                search,
                node,
                kind: SearchKind::Normal,
            });
            ctrl.analysis.apply(&SearchAction::Info(SearchInfo {
                search,
                node,
                kind: SearchKind::Normal,
                info,
                eval,
            }));
        };
        let current_after_e5 = controller.borrow().state.current_node_id();
        {
            let mut ctrl = controller.borrow_mut();
            seed_analysis(
                &mut ctrl,
                current_after_e5,
                "info depth 12 multipv 1 score cp 25 pv g1f3 b8c6",
            );
            ctrl.last_analysis_engine_name = Some("MockSF".to_owned());
            ctrl.sync_analysis_view(&window);
            ctrl.sync_engine_arrows(&window);
        }

        // Trigger a 1-ply backward animation, then hover analysis line -> cancels immediately.
        window.invoke_nav_prev();
        assert!(window.get_anim_0_active());
        window.invoke_nav_next(); // back to e5 (animating e7->e5)
        assert!(window.get_anim_0_active());
        window.invoke_analysis_line_hovered(0, 1);
        assert!(!window.get_anim_0_active());
        assert!(!controller.borrow().is_board_animation_timer_running());
        assert!(hidden_grid_coords(&window).is_empty());
        window.invoke_analysis_line_unhovered(0, 1);

        // Press F1 (`PlayEngineLine(0)`) -> plays g1f3 with animation!
        controller
            .borrow_mut()
            .dispatch(&window, Action::PlayEngineLine(0));
        assert!(window.get_anim_0_active());
        assert_eq!(hidden_grid_coords(&window), vec![(5, 5)]); // f3 hidden
        assert!(controller.borrow().is_board_animation_timer_running());
        controller
            .borrow_mut()
            .tick_board_animation(&window, Instant::now() + Duration::from_millis(150));
        assert!(!window.get_anim_0_active());

        // Engine arrowhead click on c6 plays b8c6 with animation!
        let current_after_nf3 = controller.borrow().state.current_node_id();
        {
            let mut ctrl = controller.borrow_mut();
            seed_analysis(
                &mut ctrl,
                current_after_nf3,
                "info depth 12 multipv 1 score cp 20 pv b8c6",
            );
            ctrl.sync_engine_arrows(&window);
        }
        let (c6x, c6y) = square_center(Square::C6, false);
        window.invoke_board_left_down(c6x, c6y, true);
        window.invoke_board_left_up(c6x, c6y);
        assert!(window.get_anim_0_active());
        assert_eq!(hidden_grid_coords(&window), vec![(2, 2)]); // c6 hidden

        // 7. Promotion picker opens and chooses cleanly without lingering animation.
        controller.borrow_mut().dispatch(
            &window,
            Action::LoadFen {
                fen: "k7/4P3/8/8/8/8/8/4K3 w - - 0 1".to_owned(),
                castling_mode: CastlingMode::Standard,
            },
        );
        assert!(!window.get_anim_0_active());
        let (e7x, e7y) = square_center(Square::E7, false);
        let (e8x, e8y) = square_center(Square::E8, false);
        window.invoke_board_left_down(e7x, e7y, true);
        window.invoke_board_left_up(e7x, e7y);
        window.invoke_board_left_down(e8x, e8y, true);
        window.invoke_board_left_up(e8x, e8y);
        assert!(window.get_promotion_active());
        assert!(!window.get_anim_0_active());
        window.invoke_promotion_chosen(0);
        assert!(!window.get_promotion_active());
        assert!(!window.get_anim_0_active());
        assert!(!controller.borrow().is_board_animation_timer_running());
        assert!(hidden_grid_coords(&window).is_empty());

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn headless_batch_analysis_follow_animates_single_ply_and_snaps_jumps() {
        use luft_engine::{EngineEvent, parse_line};
        use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
        use std::sync::mpsc;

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

        let dir = std::env::temp_dir().join(format!(
            "luft_m134_batch_anim_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("temp dir");

        let mut cfg_store = ConfigStore::in_memory(dir.join("config.toml"));
        cfg_store
            .upsert_engine_profile(EngineProfile {
                id: "sf".to_owned(),
                name: "Stockfish".to_owned(),
                path: "/opt/stockfish".into(),
                kind: EngineKindOverride::AlphaBeta,
                ..EngineProfile::default()
            })
            .expect("sf");
        cfg_store.set_active_engine("sf").expect("active sf");

        type LaunchedEngines = Rc<RefCell<Vec<(String, mpsc::Sender<EngineEvent>)>>>;
        let link = RecordingLink::default();
        let launched: LaunchedEngines = Rc::new(RefCell::new(Vec::new()));
        let link_for_factory = link.clone();
        let launched_for_factory = Rc::clone(&launched);
        let factory: EngineFactory = Box::new(move |profile| {
            let (tx, rx) = mpsc::channel();
            launched_for_factory
                .borrow_mut()
                .push((profile.id.clone(), tx));
            Ok(EngineSession::with_link(
                profile,
                Box::new(link_for_factory.clone()),
                rx,
            ))
        });

        let window = MainWindow::new().expect("create MainWindow");
        let controller = Rc::new(RefCell::new(
            UiController::with_sinks(
                HashMap::new(),
                cfg_store,
                Box::new(RecordingClipboard::default()),
                Box::new(RecordingFileIo {
                    requests: Rc::new(RefCell::new(Vec::new())),
                    events: Rc::new(RefCell::new(Vec::new())),
                }),
            )
            .with_engine_factory(factory),
        ));
        wire_ui_callbacks(&window, Rc::clone(&controller));
        controller.borrow_mut().sync_all(&window);

        let hidden_grid_coords = |win: &MainWindow| -> Vec<(i32, i32)> {
            let model = win.get_squares();
            (0..model.row_count())
                .filter_map(|i| model.row_data(i))
                .filter(|sq| sq.hide_piece)
                .map(|sq| (sq.col, sq.row))
                .collect()
        };

        // --- Part 1: Backwards batch follow (1. f3 e5 2. g4 Qh4#) ---
        for san in ["f3", "e5", "g4", "Qh4#"] {
            controller
                .borrow_mut()
                .dispatch(&window, Action::PlaySanMove(san.to_owned()));
        }
        let main_line = controller.borrow().state.tree().main_line();
        let (root_id, f3_id, e5_id, g4_id) =
            (main_line[0], main_line[1], main_line[2], main_line[3]);
        controller.borrow_mut().dispatch(&window, Action::FirstMove);
        assert_eq!(controller.borrow().state.current_node_id(), root_id);

        controller
            .borrow_mut()
            .dispatch(&window, Action::OpenGameAnalysis);
        window.invoke_game_analysis_limit_kind_selected(1); // Depth
        window.invoke_game_analysis_limit_preset_selected(0); // 12
        window.invoke_game_analysis_start_requested();
        assert!(window.get_batch_running());
        assert!(window.get_batch_follow_board());

        let sf_tx = launched.borrow()[0].1.clone();
        sf_tx
            .send(EngineEvent::Ready {
                identity: EngineIdentity {
                    pid: 1,
                    name: Some("Stockfish 17".to_owned()),
                    author: None,
                    kind: EngineKind::AlphaBeta,
                    options: Vec::new(),
                    show_hidden: false,
                    skipped_options: Vec::new(),
                },
                restarts: 0,
            })
            .expect("ready");
        controller.borrow_mut().poll_engine(&window);

        // Initial multi-ply jump root -> g4 snaps cleanly (no animation).
        assert_eq!(controller.borrow().state.current_node_id(), g4_id);
        assert!(!window.get_anim_0_active());
        assert!(!controller.borrow().is_board_animation_timer_running());
        assert!(hidden_grid_coords(&window).is_empty());

        // Step 0 (`g4`) completes -> board follows 1 ply back to `e5` with White pawn g4 (6,4) -> g2 (6,6).
        sf_tx
            .send(EngineEvent::Line(parse_line(
                "info depth 12 multipv 1 score mate 1 pv d8h4",
            )))
            .expect("info g4");
        sf_tx
            .send(EngineEvent::Line(parse_line("bestmove d8h4")))
            .expect("bm g4");
        controller.borrow_mut().poll_engine(&window);

        assert_eq!(controller.borrow().state.current_node_id(), e5_id);
        assert!(window.get_anim_0_active());
        assert!(!window.get_anim_1_active());
        assert!((window.get_anim_0_col() - 6.0).abs() < 1e-4);
        assert!((window.get_anim_0_row() - 4.0).abs() < 1e-4);
        assert_eq!(hidden_grid_coords(&window), vec![(6, 6)]); // g2 hidden while gliding
        assert!(controller.borrow().is_board_animation_timer_running());

        let mid_tick = controller
            .borrow_mut()
            .tick_board_animation(&window, Instant::now() + Duration::from_millis(50));
        assert_eq!(mid_tick, AnimationTick::InFlight);
        assert!(window.get_anim_0_row() > 4.0 && window.get_anim_0_row() < 6.0);

        let end_tick = controller
            .borrow_mut()
            .tick_board_animation(&window, Instant::now() + Duration::from_millis(150));
        assert_eq!(end_tick, AnimationTick::Finished);
        assert!(!window.get_anim_0_active());
        assert!(!controller.borrow().is_board_animation_timer_running());
        assert!(hidden_grid_coords(&window).is_empty());

        // Stepping 1 ply back pauses follow; clicking Follow glides 1 ply forward (f3 -> e5).
        window.invoke_nav_prev();
        assert_eq!(controller.borrow().state.current_node_id(), f3_id);
        assert!(!window.get_batch_follow_board());
        controller
            .borrow_mut()
            .tick_board_animation(&window, Instant::now() + Duration::from_millis(150));

        window.invoke_batch_follow_toggled();
        assert!(window.get_batch_follow_board());
        assert_eq!(controller.borrow().state.current_node_id(), e5_id);
        assert!(window.get_anim_0_active());
        assert!((window.get_anim_0_col() - 4.0).abs() < 1e-4);
        assert!((window.get_anim_0_row() - 1.0).abs() < 1e-4); // e7 -> e5
        assert_eq!(hidden_grid_coords(&window), vec![(4, 3)]); // e5 hidden

        // Jumping to root (>1 ply away) and clicking Follow snaps immediately.
        window.invoke_nav_first();
        assert_eq!(controller.borrow().state.current_node_id(), root_id);
        window.invoke_batch_follow_toggled();
        assert_eq!(controller.borrow().state.current_node_id(), e5_id);
        assert!(!window.get_anim_0_active());
        assert!(!controller.borrow().is_board_animation_timer_running());
        assert!(hidden_grid_coords(&window).is_empty());

        // Multiple steps completing in one poll (`e5 -> f3 -> root`, 2 plies) snap cleanly!
        for (info, bm) in [
            (
                "info depth 12 multipv 1 score cp -20 pv d2d4",
                "bestmove d2d4",
            ),
            (
                "info depth 12 multipv 1 score cp 50 pv e7e5",
                "bestmove e7e5",
            ),
            (
                "info depth 12 multipv 1 score cp 20 pv e2e4",
                "bestmove e2e4",
            ),
        ] {
            sf_tx
                .send(EngineEvent::Line(parse_line(info)))
                .expect("info");
            sf_tx.send(EngineEvent::Line(parse_line(bm))).expect("bm");
        }
        controller.borrow_mut().poll_engine(&window);
        assert!(!window.get_batch_running());
        assert_eq!(controller.borrow().state.current_node_id(), root_id);
        assert!(!window.get_anim_0_active());
        assert!(!controller.borrow().is_board_animation_timer_running());
        assert!(hidden_grid_coords(&window).is_empty());

        // --- Part 2: Forwards batch follow with castling, preemption, and MoveAnimation::Off ---
        let tree =
            luft_core::parse_pgn("1. e4 e5 2. Nf3 Nc6 3. Bb5 a6 4. Ba4 Nf6 5. O-O Be7 6. Re1 *")
                .expect("parse ruy lopez");
        let ruy_line = tree.main_line();
        let node_nf6 = ruy_line[8];
        let node_oo = ruy_line[9];
        let node_be7 = ruy_line[10];
        let node_re1 = ruy_line[11];
        controller.borrow_mut().dispatch(
            &window,
            Action::PgnFileLoaded {
                path: dir.join("ruy.pgn"),
                games: vec![tree],
            },
        );

        controller
            .borrow_mut()
            .dispatch(&window, Action::OpenGameAnalysis);
        window.invoke_game_analysis_full_game_changed(false);
        window.invoke_game_analysis_start_move_changed(SharedString::from("5"));
        window.invoke_game_analysis_end_move_changed(SharedString::from("6"));
        window.invoke_game_analysis_direction_selected(2); // Forwards
        window.invoke_game_analysis_limit_kind_selected(1); // Depth
        window.invoke_game_analysis_limit_preset_selected(0); // 12
        window.invoke_game_analysis_start_requested();
        assert!(window.get_batch_running());

        // Engine is already warm, so Started fired immediately and jumped root -> Nf6 (snap).
        assert_eq!(controller.borrow().state.current_node_id(), node_nf6);
        assert!(!window.get_anim_0_active());
        assert!(!controller.borrow().is_board_animation_timer_running());

        // Complete Nf6 -> follows 1 ply forward to 5. O-O animating BOTH rook & king sprites!
        sf_tx
            .send(EngineEvent::Line(parse_line(
                "info depth 12 multipv 1 score cp 25 pv e1g1",
            )))
            .expect("info nf6");
        sf_tx
            .send(EngineEvent::Line(parse_line("bestmove e1g1")))
            .expect("bm nf6");
        controller.borrow_mut().poll_engine(&window);

        assert_eq!(controller.borrow().state.current_node_id(), node_oo);
        assert!(window.get_anim_0_active());
        assert!(window.get_anim_1_active());
        assert!((window.get_anim_0_col() - 7.0).abs() < 1e-4); // rook h1
        assert!((window.get_anim_0_row() - 7.0).abs() < 1e-4);
        assert!((window.get_anim_1_col() - 4.0).abs() < 1e-4); // king e1
        assert!((window.get_anim_1_row() - 7.0).abs() < 1e-4);
        let mut castle_hidden = hidden_grid_coords(&window);
        castle_hidden.sort();
        assert_eq!(castle_hidden, vec![(5, 7), (6, 7)]); // f1 & g1 hidden
        assert!(controller.borrow().is_board_animation_timer_running());

        // Preempt in-flight castling animation with next 1-ply step 5... Be7 (f8 (5,0) -> e7 (4,1)).
        sf_tx
            .send(EngineEvent::Line(parse_line(
                "info depth 12 multipv 1 score cp 20 pv f8e7",
            )))
            .expect("info oo");
        sf_tx
            .send(EngineEvent::Line(parse_line("bestmove f8e7")))
            .expect("bm oo");
        controller.borrow_mut().poll_engine(&window);

        assert_eq!(controller.borrow().state.current_node_id(), node_be7);
        assert!(window.get_anim_0_active());
        assert!(!window.get_anim_1_active());
        assert!((window.get_anim_0_col() - 5.0).abs() < 1e-4);
        assert!((window.get_anim_0_row() - 0.0).abs() < 1e-4);
        assert_eq!(hidden_grid_coords(&window), vec![(4, 1)]); // only e7 hidden; f1 & g1 unhidden!

        // Disable animations live via MoveAnimation::Off -> next 1-ply step 6. Re1 snaps cleanly.
        controller.borrow_mut().dispatch(
            &window,
            Action::UpdatePreference(PreferenceUpdate::MoveAnimation(MoveAnimation::Off)),
        );
        sf_tx
            .send(EngineEvent::Line(parse_line(
                "info depth 12 multipv 1 score cp 25 pv f1e1",
            )))
            .expect("info be7");
        sf_tx
            .send(EngineEvent::Line(parse_line("bestmove f1e1")))
            .expect("bm be7");
        controller.borrow_mut().poll_engine(&window);

        assert_eq!(controller.borrow().state.current_node_id(), node_re1);
        assert!(!window.get_anim_0_active());
        assert!(!window.get_anim_1_active());
        assert!(!controller.borrow().is_board_animation_timer_running());
        assert!(hidden_grid_coords(&window).is_empty());

        let _ = std::fs::remove_dir_all(dir);
    }

    fn init_headless_slint_platform() {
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
    }

    fn make_temp_test_dir(prefix: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "luft_{prefix}_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("create temp test dir");
        dir
    }

    #[test]
    fn headless_close_guard_prompts_for_unsaved_changes_and_closes_every_window() {
        use slint::platform::WindowEvent;

        init_headless_slint_platform();
        let dir = make_temp_test_dir("close_guard");
        let requests = Rc::new(RefCell::new(Vec::new()));
        let events = Rc::new(RefCell::new(Vec::new()));
        let window = MainWindow::new().expect("create MainWindow");
        let secondary_windows = Rc::new(RefCell::new(SecondaryWindows::default()));
        let controller = Rc::new(RefCell::new(UiController::with_sinks(
            HashMap::new(),
            ConfigStore::in_memory(dir.join("config.toml")),
            Box::new(RecordingClipboard::default()),
            Box::new(RecordingFileIo {
                requests: Rc::clone(&requests),
                events: Rc::clone(&events),
            }),
        )));
        controller
            .borrow_mut()
            .attach_secondary_windows(Rc::downgrade(&secondary_windows));
        wire_ui_callbacks(&window, Rc::clone(&controller));
        wire_main_window_close(&window, Rc::clone(&controller));
        controller.borrow_mut().sync_all(&window);
        let show = || {
            window.show().expect("show MainWindow");
            window
                .window()
                .dispatch_event(WindowEvent::WindowActiveChanged(true));
        };
        let request_close = || window.window().dispatch_event(WindowEvent::CloseRequested);
        let press = |key: SlintKey| {
            for event in [
                WindowEvent::KeyPressed { text: key.into() },
                WindowEvent::KeyReleased { text: key.into() },
            ] {
                window.window().dispatch_event(event);
            }
        };
        let play = |san: &str| {
            controller
                .borrow_mut()
                .dispatch(&window, Action::PlaySanMove(san.to_owned()));
        };
        let finish = |event: FileIoEvent| {
            events.borrow_mut().push(event);
            controller.borrow_mut().poll_file_io(&window);
        };
        let submitted_token = || match requests.borrow().last() {
            Some(FileIoRequest::SavePgnDialog { token, .. }) => *token,
            other => panic!("expected a Save As request, got {other:?}"),
        };

        // Nothing unsaved: closes at once, together with the secondary windows.
        show();
        controller
            .borrow_mut()
            .dispatch(&window, Action::OpenPreferences);
        let pref = secondary_windows
            .borrow()
            .preferences
            .as_ref()
            .expect("PreferencesWindow created")
            .clone_strong();
        assert!(window.window().is_visible() && pref.window().is_visible());
        request_close();
        assert!(!window.window().is_visible() && !pref.window().is_visible());

        // Unsaved move: the prompt opens and takes the keyboard, even from the comment field.
        show();
        play("e4");
        window.invoke_focus_comment_editor();
        request_close();
        assert!(window.window().is_visible());
        assert!(window.get_close_prompt_open());
        assert_eq!(window.get_close_prompt_primary_label().as_str(), "Save");
        assert_eq!(
            window.get_close_prompt_message().as_str(),
            "This game has unsaved changes."
        );
        press(SlintKey::LeftArrow);
        assert_ne!(
            controller.borrow().state.current_node_id(),
            controller.borrow().state.tree().root(),
            "shortcuts are blocked while the prompt is open"
        );
        press(SlintKey::Escape);
        assert!(!window.get_close_prompt_open() && window.window().is_visible());

        // Enter saves; dismissing the Save As dialog or a failed write keeps the window open.
        for outcome in [
            FileIoEvent::Cancelled,
            FileIoEvent::Failed("disk full".to_owned()),
        ] {
            request_close();
            press(SlintKey::Return);
            assert!(window.get_close_prompt_open());
            assert_eq!(window.get_close_prompt_primary_label().as_str(), "");
            assert_eq!(
                window.get_close_prompt_message().as_str(),
                "Luft closes once this game is saved."
            );
            finish(outcome);
            assert!(!window.get_close_prompt_open() && window.window().is_visible());
        }
        assert_eq!(requests.borrow().len(), 2);

        // A successful save closes.
        request_close();
        window.invoke_close_prompt_primary();
        finish(FileIoEvent::Saved {
            path: dir.join("game.pgn"),
            token: submitted_token(),
        });
        assert!(!window.get_close_prompt_open() && !window.window().is_visible());

        // A replaced unsaved game is offered back; discarding closes without saving.
        show();
        play("e5");
        controller.borrow_mut().dispatch(&window, Action::NewGame);
        request_close();
        assert_eq!(window.get_close_prompt_primary_label().as_str(), "Go Back");
        assert!(
            window
                .get_close_prompt_message()
                .contains("“game.pgn” has unsaved changes")
        );
        press(SlintKey::Return);
        assert!(!window.get_close_prompt_open() && window.window().is_visible());
        assert_eq!(window.get_window_title().as_str(), "Luft — game.pgn*");
        request_close();
        window.invoke_close_prompt_discarded();
        assert!(!window.window().is_visible());
        assert_eq!(requests.borrow().len(), 3, "discarding must not save");

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn headless_secondary_windows_are_created_lazily_and_wired_on_first_open() {
        init_headless_slint_platform();
        let dir = make_temp_test_dir("lazy_secondary_windows");
        let cfg_store = ConfigStore::in_memory(dir.join("config.toml"));
        let window = MainWindow::new().expect("create MainWindow");
        let secondary_windows = Rc::new(RefCell::new(SecondaryWindows::default()));
        let controller = Rc::new(RefCell::new(UiController::with_sinks(
            HashMap::new(),
            cfg_store,
            Box::new(RecordingClipboard::default()),
            Box::new(RecordingFileIo {
                requests: Rc::new(RefCell::new(Vec::new())),
                events: Rc::new(RefCell::new(Vec::new())),
            }),
        )));
        controller
            .borrow_mut()
            .attach_secondary_windows(Rc::downgrade(&secondary_windows));
        wire_ui_callbacks(&window, Rc::clone(&controller));
        wire_main_window_close(&window, Rc::clone(&controller));
        controller.borrow_mut().sync_all(&window);

        // Startup creates zero secondary windows and starts zero idle timers.
        assert!(secondary_windows.borrow().preferences.is_none());
        assert!(secondary_windows.borrow().engine_log.is_none());
        assert!(secondary_windows.borrow().board_editor.is_none());
        assert!(!controller.borrow().is_background_poll_timer_running());
        assert!(!controller.borrow().is_engine_repaint_timer_running());
        assert!(!controller.borrow().is_window_geometry_timer_running());
        assert!(!controller.borrow().is_board_animation_timer_running());

        // Opening Preferences lazily creates and wires only PreferencesWindow.
        controller
            .borrow_mut()
            .dispatch(&window, Action::OpenPreferences);
        assert!(secondary_windows.borrow().preferences.is_some());
        assert!(secondary_windows.borrow().engine_log.is_none());
        assert!(secondary_windows.borrow().board_editor.is_none());
        let pref = secondary_windows
            .borrow()
            .preferences
            .as_ref()
            .expect("PreferencesWindow created")
            .clone_strong();
        pref.invoke_score_pov_selected(1); // SideToMove
        assert_eq!(controller.borrow().state.score_pov(), ScorePov::SideToMove);
        // Opening again reuses the existing window without panic or duplicate state.
        controller
            .borrow_mut()
            .dispatch(&window, Action::OpenPreferences);
        assert!(secondary_windows.borrow().preferences.is_some());

        // Opening Engine I/O Log lazily creates and wires only EngineLogWindow.
        controller
            .borrow_mut()
            .dispatch(&window, Action::OpenEngineIoLog);
        assert!(secondary_windows.borrow().engine_log.is_some());
        assert!(secondary_windows.borrow().board_editor.is_none());
        let log_win = secondary_windows
            .borrow()
            .engine_log
            .as_ref()
            .expect("EngineLogWindow created")
            .clone_strong();
        let before_hide_info = controller.borrow().engine_io_log.hide_info;
        log_win.invoke_hide_info_toggled();
        assert_eq!(
            controller.borrow().engine_io_log.hide_info,
            !before_hide_info
        );

        // Opening Board Editor lazily creates and wires BoardEditorWindow.
        controller
            .borrow_mut()
            .dispatch(&window, Action::OpenBoardEditor);
        assert!(secondary_windows.borrow().board_editor.is_some());
        let editor_win = secondary_windows
            .borrow()
            .board_editor
            .as_ref()
            .expect("BoardEditorWindow created")
            .clone_strong();
        editor_win.invoke_clear_board_requested();
        assert_eq!(
            controller.borrow().board_editor_state.draft().to_fen(),
            "8/8/8/8/8/8/8/8 w - - 0 1"
        );

        controller.borrow_mut().stop_all_timers();
        secondary_windows.borrow_mut().clear();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn headless_background_and_geometry_timers_run_strictly_on_demand() {
        struct TrackingFileIo {
            in_flight: Rc<RefCell<usize>>,
            events: Rc<RefCell<Vec<FileIoEvent>>>,
        }

        impl FileIoSink for TrackingFileIo {
            fn submit(&mut self, _request: FileIoRequest) {
                *self.in_flight.borrow_mut() += 1;
            }

            fn drain_events(&mut self) -> Vec<FileIoEvent> {
                let drained = std::mem::take(&mut *self.events.borrow_mut());
                let mut count = self.in_flight.borrow_mut();
                *count = count.saturating_sub(drained.len());
                drained
            }

            fn has_pending_work(&self) -> bool {
                *self.in_flight.borrow() > 0 || !self.events.borrow().is_empty()
            }
        }

        init_headless_slint_platform();
        let dir = make_temp_test_dir("on_demand_background_timers");
        let cfg_store = ConfigStore::in_memory(dir.join("config.toml"));
        let file_in_flight = Rc::new(RefCell::new(0usize));
        let file_events = Rc::new(RefCell::new(Vec::new()));
        let link_requests = Rc::new(RefCell::new(Vec::new()));
        let link_events = Rc::new(RefCell::new(Vec::new()));
        let vision_requests = Rc::new(RefCell::new(Vec::new()));
        let vision_events = Rc::new(RefCell::new(Vec::new()));
        let vision_cancelled = Rc::new(RefCell::new(0usize));

        let window = MainWindow::new().expect("create MainWindow");
        let controller = Rc::new(RefCell::new(
            UiController::with_sinks(
                HashMap::new(),
                cfg_store,
                Box::new(RecordingClipboard::default()),
                Box::new(TrackingFileIo {
                    in_flight: Rc::clone(&file_in_flight),
                    events: Rc::clone(&file_events),
                }),
            )
            .with_link_import(Box::new(RecordingLinkImport::new(
                Rc::clone(&link_requests),
                Rc::clone(&link_events),
            )))
            .with_vision(Box::new(RecordingVision::new(
                Rc::clone(&vision_requests),
                Rc::clone(&vision_events),
                Rc::clone(&vision_cancelled),
            ))),
        ));
        wire_ui_callbacks(&window, Rc::clone(&controller));
        controller.borrow_mut().sync_all(&window);

        // Idle at startup: zero timers running.
        assert!(!controller.borrow().is_background_poll_timer_running());
        assert!(!controller.borrow().is_engine_repaint_timer_running());
        assert!(!controller.borrow().is_window_geometry_timer_running());
        assert!(!controller.borrow().is_board_animation_timer_running());

        // 1. File I/O wakes the background poll timer and stops it once drained.
        controller.borrow_mut().dispatch(&window, Action::OpenPgn);
        assert!(controller.borrow().is_background_poll_timer_running());
        file_events.borrow_mut().push(FileIoEvent::Cancelled);
        controller.borrow_mut().poll_background(&window);
        assert!(!controller.borrow().is_background_poll_timer_running());

        // 2. Link import wakes the background poll timer and stops it on cancellation.
        controller.borrow_mut().dispatch(
            &window,
            Action::ImportLink("https://lichess.org/abcdefgh".to_owned()),
        );
        assert!(controller.borrow().is_background_poll_timer_running());
        controller
            .borrow_mut()
            .dispatch(&window, Action::CancelLinkImport);
        assert!(!controller.borrow().is_background_poll_timer_running());

        // 3. Vision recognition wakes the background poll timer and stops it on cancellation.
        controller
            .borrow_mut()
            .dispatch(&window, Action::RecognizeImageFile(dir.join("diagram.png")));
        assert!(controller.borrow().is_background_poll_timer_running());
        controller
            .borrow_mut()
            .dispatch(&window, Action::CancelImageRecognition);
        assert!(!controller.borrow().is_background_poll_timer_running());

        // 4. Window resize schedules a one-shot debounce timer and stops after flushing.
        window
            .window()
            .set_size(slint::LogicalSize::new(1180.0, 760.0));
        window.invoke_window_geometry_changed();
        assert!(controller.borrow().is_window_geometry_timer_running());
        controller
            .borrow_mut()
            .flush_window_geometry_debounce(&window);
        assert!(!controller.borrow().is_window_geometry_timer_running());
        let saved = controller.borrow().config.config().window;
        assert_eq!(saved.width, Some(1180));
        assert_eq!(saved.height, Some(760));

        controller.borrow_mut().stop_all_timers();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn headless_engine_wakeups_drive_search_and_throttled_repaints() {
        use luft_engine::{EngineEvent, EngineIdentity, parse_line};
        use std::sync::atomic::{AtomicUsize, Ordering};

        init_headless_slint_platform();
        let dir = make_temp_test_dir("on_demand_engine_timer");
        let mut cfg_store = ConfigStore::in_memory(dir.join("config.toml"));
        cfg_store
            .upsert_engine_profile(EngineProfile {
                id: "sf".to_owned(),
                name: "Stockfish".to_owned(),
                path: PathBuf::from("/fake/stockfish"),
                args: Vec::new(),
                kind: EngineKindOverride::Auto,
                node_limit: None,
                nibbler_defaults: false,
                uci_options: BTreeMap::new(),
            })
            .expect("add stockfish profile");
        cfg_store.set_active_engine("sf").expect("set active");

        let link = RecordingLink::default();
        let launched: Rc<RefCell<Vec<std::sync::mpsc::Sender<EngineEvent>>>> =
            Rc::new(RefCell::new(Vec::new()));
        let launched_for_factory = Rc::clone(&launched);
        let link_for_factory = link.clone();
        let factory: EngineFactory = Box::new(move |profile| {
            let (tx, rx) = std::sync::mpsc::channel();
            launched_for_factory.borrow_mut().push(tx);
            Ok(EngineSession::with_link(
                profile,
                Box::new(link_for_factory.clone()),
                rx,
            ))
        });

        let window = MainWindow::new().expect("create MainWindow");
        let controller = Rc::new(RefCell::new(
            UiController::with_sinks(
                HashMap::new(),
                cfg_store,
                Box::new(RecordingClipboard::default()),
                Box::new(RecordingFileIo {
                    requests: Rc::new(RefCell::new(Vec::new())),
                    events: Rc::new(RefCell::new(Vec::new())),
                }),
            )
            .with_engine_factory(factory),
        ));
        wire_ui_callbacks(&window, Rc::clone(&controller));
        controller.borrow_mut().sync_all(&window);

        // No engine launched at startup -> timer is stopped.
        assert!(!controller.borrow().is_engine_repaint_timer_running());

        // Stand-in for the event loop: counts wakeups, which the test answers with
        // `on_engine_output` at controlled times.
        let wakes = std::sync::Arc::new(AtomicUsize::new(0));
        let counter = std::sync::Arc::clone(&wakes);
        let waker = EngineWaker::new(move || {
            counter.fetch_add(1, Ordering::SeqCst);
        });
        controller.borrow_mut().engine_waker = Some(waker.clone());
        let take_wakes = || wakes.swap(0, Ordering::SeqCst);
        let timer_running = || controller.borrow().is_engine_repaint_timer_running();

        // Starting analysis (`Space`) needs no timer: the engine announces its own output.
        controller
            .borrow_mut()
            .dispatch(&window, Action::ToggleAnalysis);
        assert!(!timer_running());

        let tx = launched.borrow()[0].clone();
        let send = |line: &str| {
            let priority = if line.starts_with("bestmove") {
                WakePriority::Urgent
            } else {
                WakePriority::Routine
            };
            tx.send(EngineEvent::Line(parse_line(line))).expect("send");
            waker.wake(priority);
        };
        let output_at = |now: Instant| controller.borrow_mut().on_engine_output(&window, now);
        let repaint_at = |now: Instant| {
            // The real one-shot timer has stopped by the time its callback runs.
            if let Some(timer) = &controller.borrow().engine_repaint_timer {
                timer.stop();
            }
            controller.borrow_mut().on_engine_repaint_due(&window, now);
        };
        let rows = || window.get_analysis_rows().row_count();
        let ms = Duration::from_millis;

        tx.send(EngineEvent::Ready {
            identity: EngineIdentity {
                pid: 1,
                name: Some("Stockfish 17".to_owned()),
                author: None,
                kind: EngineKind::AlphaBeta,
                options: Vec::new(),
                show_hidden: false,
                skipped_options: Vec::new(),
            },
            restarts: 0,
        })
        .expect("send Ready");
        waker.wake(WakePriority::Urgent);
        assert_eq!(take_wakes(), 1);
        let start = Instant::now();
        output_at(start);
        assert!(link.take().iter().any(|l| l == "go infinite"));

        // A burst of output costs one wakeup, and the first result is painted at once.
        send("info depth 1 multipv 1 score cp 20 nodes 30 pv e2e4");
        send("info depth 1 multipv 2 score cp 10 nodes 60 pv d2d4");
        assert_eq!(take_wakes(), 1);
        output_at(start + ms(2));
        assert_eq!(rows(), 2);

        // Later output waits for the throttle without waking the UI again.
        assert!(timer_running());
        send("info depth 2 multipv 3 score cp 5 nodes 90 pv g1f3");
        send("info depth 2 multipv 1 score cp 21 nodes 99 pv e2e4");
        assert_eq!(take_wakes(), 0);
        assert_eq!(rows(), 2);
        repaint_at(start + ms(122));
        assert_eq!(rows(), 3);
        assert!(timer_running());

        // Navigating stops the search. `bestmove` gets through although output is held back, and
        // the next search starts in the same wakeup.
        controller
            .borrow_mut()
            .dispatch(&window, Action::PlayUciMove("e2e4".to_owned()));
        assert_eq!(link.take(), vec!["stop".to_owned()]);
        assert_eq!(rows(), 0);
        send("bestmove e2e4");
        assert_eq!(take_wakes(), 1);
        output_at(start + ms(130));
        assert_eq!(
            link.take(),
            vec![
                "position startpos moves e2e4".to_owned(),
                "go infinite".to_owned()
            ]
        );

        // The first result of the new position skips the throttle, but only the first one, and
        // output without a move does not count.
        send("info string NNUE evaluation using nn.nnue");
        assert_eq!(take_wakes(), 1);
        output_at(start + ms(131));
        assert_eq!(rows(), 0);
        send("info depth 1 multipv 1 score cp -20 nodes 30 pv e7e5");
        assert_eq!(take_wakes(), 1);
        output_at(start + ms(132));
        assert_eq!(rows(), 1);
        send("info depth 1 multipv 2 score cp -25 nodes 60 pv c7c5");
        assert_eq!(take_wakes(), 0);

        // An urgent wakeup inside the interval drains at once but still paints later.
        waker.wake(WakePriority::Urgent);
        output_at(start + ms(140));
        assert_eq!(rows(), 1);
        repaint_at(start + ms(252));
        assert_eq!(rows(), 2);

        // Stopping analysis: after `bestmove` the timer runs out once and nothing wakes any more.
        controller
            .borrow_mut()
            .dispatch(&window, Action::ToggleAnalysis);
        take_wakes();
        send("bestmove e7e5");
        assert_eq!(take_wakes(), 1);
        output_at(start + ms(400));
        repaint_at(start + ms(520));
        assert!(!timer_running());
        assert_eq!(take_wakes(), 0);

        // A UCI button pressed while idle needs no timer either; its replies announce themselves.
        controller.borrow_mut().dispatch(
            &window,
            Action::PressEngineButton {
                profile_id: "sf".to_owned(),
                name: "Clear Hash".to_owned(),
            },
        );
        assert!(!timer_running());
        send("info string hash cleared");
        assert_eq!(take_wakes(), 1);
        output_at(start + ms(600));
        repaint_at(start + ms(720));
        assert!(!timer_running());

        controller.borrow_mut().stop_all_timers();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn headless_revisited_node_keeps_earlier_analysis_until_the_new_search_catches_up() {
        use luft_core::EngineKind;
        use luft_engine::{EngineEvent, EngineIdentity, parse_line};

        init_headless_slint_platform();
        let dir = make_temp_test_dir("revisited_node_keeps_analysis");
        let mut cfg_store = ConfigStore::in_memory(dir.join("config.toml"));
        cfg_store
            .upsert_engine_profile(EngineProfile {
                id: "sf".to_owned(),
                name: "Stockfish".to_owned(),
                path: PathBuf::from("/fake/stockfish"),
                ..EngineProfile::default()
            })
            .expect("add stockfish profile");
        cfg_store.set_active_engine("sf").expect("set active");

        let link = RecordingLink::default();
        let launched: Rc<RefCell<Vec<std::sync::mpsc::Sender<EngineEvent>>>> = Rc::default();
        let launched_for_factory = Rc::clone(&launched);
        let link_for_factory = link.clone();
        let factory: EngineFactory = Box::new(move |profile| {
            let (tx, rx) = std::sync::mpsc::channel();
            launched_for_factory.borrow_mut().push(tx);
            Ok(EngineSession::with_link(
                profile,
                Box::new(link_for_factory.clone()),
                rx,
            ))
        });
        let window = MainWindow::new().expect("create MainWindow");
        let controller = Rc::new(RefCell::new(
            UiController::with_sinks(
                HashMap::new(),
                cfg_store,
                Box::new(RecordingClipboard::default()),
                Box::new(RecordingFileIo {
                    requests: Rc::new(RefCell::new(Vec::new())),
                    events: Rc::new(RefCell::new(Vec::new())),
                }),
            )
            .with_engine_factory(factory),
        ));
        wire_ui_callbacks(&window, Rc::clone(&controller));
        controller.borrow_mut().sync_all(&window);
        let dispatch = |action| controller.borrow_mut().dispatch(&window, action);
        dispatch(Action::PlayUciMove("e2e4".to_owned()));
        dispatch(Action::PrevMove);
        dispatch(Action::ToggleAnalysis);

        let tx = launched.borrow()[0].clone();
        let send = |lines: &[&str]| {
            for line in lines {
                tx.send(EngineEvent::Line(parse_line(line))).expect("send");
            }
            controller.borrow_mut().poll_engine(&window);
        };
        tx.send(EngineEvent::Ready {
            identity: EngineIdentity {
                pid: 1,
                name: Some("Stockfish 17".to_owned()),
                author: None,
                kind: EngineKind::AlphaBeta,
                options: Vec::new(),
                show_hidden: false,
                skipped_options: Vec::new(),
            },
            restarts: 0,
        })
        .expect("send Ready");
        send(&[
            "info depth 20 multipv 1 score cp 150 nps 1000000 pv e2e4 e7e5",
            "info depth 20 multipv 2 score cp 120 pv d2d4 d7d5",
        ]);

        // Everything the earlier analysis is shown in.
        let shown = || {
            let rows: Vec<_> = window
                .get_analysis_rows()
                .iter()
                .map(|r| (r.uci.to_string(), r.score.to_string(), r.stat.to_string()))
                .collect();
            let arrows: Vec<_> = window
                .get_engine_arrows()
                .iter()
                .map(|a| a.commands.to_string())
                .collect();
            let graph: Vec<_> = controller
                .borrow()
                .eval_graph
                .points
                .iter()
                .map(|p| format!("{p:?}"))
                .take(1)
                .collect();
            (rows, arrows, window.get_eval_bar(), graph)
        };
        let status = || window.get_engine_status().to_string();
        let earlier = shown();
        assert_eq!((earlier.0.len(), earlier.1.len()), (2, 2));

        // Leaving and returning shows the earlier analysis at once, through the engine's switch
        // and the restart from depth 1.
        dispatch(Action::NextMove);
        send(&["bestmove e2e4"]);
        assert_eq!(window.get_analysis_rows().row_count(), 0);
        dispatch(Action::PrevMove);
        assert_eq!(shown(), earlier);
        send(&["bestmove e7e5"]);
        assert_eq!(shown(), earlier);
        send(&["info depth 7 multipv 1 score cp -80 nps 1200000 pv a2a3 e7e5"]);
        assert_eq!(shown(), earlier);
        assert_eq!(
            status(),
            "Stockfish 17 · catching up · depth 7 of 20 · 1.2M n/s"
        );

        // Once as deep, the new search takes over.
        send(&[
            "info depth 20 multipv 1 score cp 90 nps 1200000 pv g1f3 d7d5",
            "info depth 20 multipv 2 score cp 80 pv c2c4 e7e5",
        ]);
        let newer = shown();
        assert_eq!(newer.0[0].0, "g1f3");
        assert_ne!(newer.1, earlier.1);
        assert_ne!(newer.2, earlier.2);
        assert_ne!(newer.3, earlier.3);
        assert_eq!(status(), "Stockfish 17 · analysing · depth 20 · 1.2M n/s");

        // Pausing while catching up returns to the deeper analysis, not to the shallow restart.
        dispatch(Action::ToggleAnalysis);
        send(&["bestmove g1f3"]);
        dispatch(Action::ToggleAnalysis);
        send(&["info depth 3 multipv 1 score cp 1 pv a2a3"]);
        dispatch(Action::ToggleAnalysis);
        send(&["bestmove a2a3"]);
        assert_eq!(shown(), newer);
        assert_eq!(status(), "Stockfish 17 · idle · depth 20");

        controller.borrow_mut().stop_all_timers();
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Live latency check on a real event loop (opt-in via `--ignored`). Prints navigation to
    /// first arrow, the duration of a warm 40-ply batch at 100 ms/move, and idle wakeups.
    /// Path: `LUFT_TEST_STOCKFISH`.
    #[test]
    #[ignore = "requires a local Stockfish binary"]
    fn live_engine_latency() {
        use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
        use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};

        type Task = Box<dyn FnOnce() + Send>;
        struct Proxy(std::sync::Mutex<Sender<Task>>);
        impl slint::platform::EventLoopProxy for Proxy {
            fn quit_event_loop(&self) -> std::result::Result<(), slint::EventLoopError> {
                Ok(())
            }
            fn invoke_from_event_loop(
                &self,
                event: Task,
            ) -> std::result::Result<(), slint::EventLoopError> {
                self.0
                    .lock()
                    .expect("proxy")
                    .send(event)
                    .map_err(|_| slint::EventLoopError::EventLoopTerminated)
            }
        }
        struct LoopPlatform(Sender<Task>);
        impl slint::platform::Platform for LoopPlatform {
            fn create_window_adapter(
                &self,
            ) -> std::result::Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError>
            {
                let win = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
                win.set_size(slint::PhysicalSize::new(1020, 700));
                Ok(win as Rc<dyn slint::platform::WindowAdapter>)
            }
            fn new_event_loop_proxy(&self) -> Option<Box<dyn slint::platform::EventLoopProxy>> {
                Some(Box::new(Proxy(std::sync::Mutex::new(self.0.clone()))))
            }
        }
        /// Runs the event loop until `done` or `timeout`; returns the number of loop wakeups.
        fn run_until(tasks: &Receiver<Task>, timeout: Duration, done: &dyn Fn() -> bool) -> u32 {
            let deadline = Instant::now() + timeout;
            let mut wakeups = 0;
            while !done() {
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    break;
                }
                let timer = slint::platform::duration_until_next_timer_update();
                match tasks.recv_timeout(timer.map_or(left, |t| t.min(left))) {
                    Ok(task) => {
                        task();
                        wakeups += 1;
                    }
                    Err(RecvTimeoutError::Timeout) => {
                        wakeups += u32::from(timer.is_some_and(|t| t < left));
                    }
                    Err(RecvTimeoutError::Disconnected) => panic!("event loop closed"),
                }
                slint::platform::update_timers_and_animations();
            }
            wakeups
        }

        let (task_tx, tasks) = channel();
        slint::platform::set_platform(Box::new(LoopPlatform(task_tx))).expect("platform");
        let stockfish =
            std::env::var("LUFT_TEST_STOCKFISH").unwrap_or_else(|_| "/usr/bin/stockfish".into());
        let dir = make_temp_test_dir("live_latency");
        let mut cfg_store = ConfigStore::in_memory(dir.join("config.toml"));
        cfg_store
            .upsert_engine_profile(EngineProfile {
                id: "sf".to_owned(),
                name: "Stockfish".to_owned(),
                path: stockfish.into(),
                uci_options: BTreeMap::from([("Threads".to_owned(), UciOptionValue::Int(3))]),
                ..EngineProfile::default()
            })
            .expect("profile");
        cfg_store.set_active_engine("sf").expect("active");
        let window = MainWindow::new().expect("create MainWindow");
        let controller = Rc::new(RefCell::new(UiController::with_sinks(
            HashMap::new(),
            cfg_store,
            Box::new(RecordingClipboard::default()),
            Box::new(RecordingFileIo {
                requests: Rc::new(RefCell::new(Vec::new())),
                events: Rc::new(RefCell::new(Vec::new())),
            }),
        )));
        wire_ui_callbacks(&window, Rc::clone(&controller));
        controller.borrow_mut().sync_all(&window);
        let dispatch = |action| controller.borrow_mut().dispatch(&window, action);
        for uci in "e2e4 e7e5 g1f3 b8c6 f1b5 a7a6 b5a4 g8f6 e1g1 f8e7 f1e1 b7b5 a4b3 d7d6 c2c3 \
                    e8g8 h2h3 c6b8 d2d4 b8d7 b1d2 c8b7 b3c2 f8e8 d2f1 e7f8 f1g3 g7g6 a2a4 c7c5 \
                    d4d5 c5c4 c1g5 h7h6 g5e3 d7c5 d1d2 h6h5 e3g5 f8e7"
            .split_whitespace()
        {
            dispatch(Action::PlayUciMove(uci.to_owned()));
        }
        assert_eq!(controller.borrow().state.tree().main_line().len(), 41);
        let _ = run_until(&tasks, Duration::from_secs(2), &|| {
            controller.borrow().opening_index.is_some()
        });

        let arrows = || window.get_engine_arrows().row_count();
        dispatch(Action::ToggleAnalysis);
        run_until(&tasks, Duration::from_secs(10), &|| arrows() > 0);
        assert!(arrows() > 0, "no analysis from Stockfish");
        let mut latencies = Vec::new();
        let mut first_counts = Vec::new();
        for _ in 0..30 {
            run_until(&tasks, Duration::from_millis(400), &|| false);
            let start = Instant::now();
            dispatch(Action::PrevMove);
            assert_eq!(arrows(), 0, "a new position starts without arrows");
            run_until(&tasks, Duration::from_secs(5), &|| arrows() > 0);
            latencies.push(start.elapsed());
            first_counts.push(arrows());
        }
        // Revisited nodes show their earlier arrows at once and never flash empty.
        for _ in 0..10 {
            dispatch(Action::NextMove);
            run_until(&tasks, Duration::from_millis(400), &|| arrows() == 0);
            assert!(arrows() > 0, "a revisited position lost its arrows");
        }
        latencies.sort_unstable();
        println!(
            "navigation -> first arrow: median {:?}, max {:?}; arrows in first paint: {first_counts:?}",
            latencies[latencies.len() / 2],
            latencies[latencies.len() - 1],
        );
        let wakeups = run_until(&tasks, Duration::from_secs(2), &|| false);
        println!("while analysing: {:.1} wakeups/s", f64::from(wakeups) / 2.0);

        dispatch(Action::OpenGameAnalysis);
        window.invoke_game_analysis_limit_kind_selected(0); // Time per move
        controller.borrow_mut().game_analysis_form.movetime_text = "100ms".to_owned();
        let start = Instant::now();
        window.invoke_game_analysis_start_requested();
        assert!(window.get_batch_running());
        run_until(&tasks, Duration::from_secs(20), &|| {
            !window.get_batch_running()
        });
        assert!(!window.get_batch_running(), "batch did not finish");
        println!("warm 40-ply batch at 100 ms/move: {:?}", start.elapsed());

        run_until(&tasks, Duration::from_millis(500), &|| false);
        let idle = run_until(&tasks, Duration::from_secs(2), &|| false);
        println!("idle wakeups in 2 s: {idle}");
        assert_eq!(idle, 0);
        assert!(!controller.borrow().is_engine_repaint_timer_running());
        controller.borrow_mut().stop_all_timers();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn headless_search_focus_exclude_and_context_menu_workflow() {
        use luft_engine::{EngineEvent, EngineIdentity, parse_line};

        init_headless_slint_platform();
        let dir = make_temp_test_dir("search_focus_exclude_workflow");
        let mut cfg_store = ConfigStore::in_memory(dir.join("config.toml"));
        cfg_store
            .upsert_engine_profile(EngineProfile {
                id: "sf".to_owned(),
                name: "Stockfish".to_owned(),
                path: PathBuf::from("/fake/stockfish"),
                args: Vec::new(),
                kind: EngineKindOverride::Auto,
                node_limit: None,
                nibbler_defaults: false,
                uci_options: BTreeMap::new(),
            })
            .expect("add stockfish profile");
        cfg_store.set_active_engine("sf").expect("set active");

        let link = RecordingLink::default();
        let launched: Rc<RefCell<Vec<std::sync::mpsc::Sender<EngineEvent>>>> =
            Rc::new(RefCell::new(Vec::new()));
        let launched_for_factory = Rc::clone(&launched);
        let link_for_factory = link.clone();
        let factory: EngineFactory = Box::new(move |profile| {
            let (tx, rx) = std::sync::mpsc::channel();
            launched_for_factory.borrow_mut().push(tx);
            Ok(EngineSession::with_link(
                profile,
                Box::new(link_for_factory.clone()),
                rx,
            ))
        });

        let window = MainWindow::new().expect("create MainWindow");
        let controller = Rc::new(RefCell::new(
            UiController::with_sinks(
                HashMap::new(),
                cfg_store,
                Box::new(RecordingClipboard::default()),
                Box::new(RecordingFileIo {
                    requests: Rc::new(RefCell::new(Vec::new())),
                    events: Rc::new(RefCell::new(Vec::new())),
                }),
            )
            .with_engine_factory(factory),
        ));
        wire_ui_callbacks(&window, Rc::clone(&controller));
        controller.borrow_mut().sync_all(&window);

        let root = controller.borrow().state.current_node_id();

        // Start continuous analysis (`Space`) and bring mock Stockfish to Ready.
        controller
            .borrow_mut()
            .dispatch(&window, Action::ToggleAnalysis);
        let tx = launched.borrow()[0].clone();
        tx.send(EngineEvent::Ready {
            identity: EngineIdentity {
                pid: 1,
                name: Some("Stockfish 17".to_owned()),
                author: None,
                kind: EngineKind::AlphaBeta,
                options: Vec::new(),
                show_hidden: false,
                skipped_options: Vec::new(),
            },
            restarts: 0,
        })
        .expect("send Ready");
        controller.borrow_mut().poll_engine(&window);
        assert!(link.take().iter().any(|l| l == "go infinite"));

        // Feed 3 candidate lines into normal analysis.
        for info in [
            "info depth 16 multipv 1 score cp 35 pv e2e4 e7e5",
            "info depth 16 multipv 2 score cp 25 pv d2d4 d7d5",
            "info depth 16 multipv 3 score cp 20 pv g1f3 g8f6",
        ] {
            tx.send(EngineEvent::Line(parse_line(info)))
                .expect("send info");
        }
        controller.borrow_mut().poll_engine(&window);

        assert!(!window.get_search_focus_active());
        assert!(!window.get_menu_has_search_focus());
        assert!(window.get_menu_can_exclude_top_move());
        assert_eq!(window.get_analysis_rows().row_count(), 3);
        assert_eq!(window.get_engine_arrows().row_count(), 3);
        let normal_cached = controller
            .borrow()
            .analysis
            .get(root)
            .expect("normal cache")
            .clone();

        // Prepare context menu on row 1 (`d2d4` -> `d4`) and invoke Focus.
        window.invoke_analysis_context_menu_prepare(1);
        assert_eq!(window.get_analysis_context_uci().as_str(), "d2d4");
        assert_eq!(window.get_analysis_context_san().as_str(), "d4");
        assert!(window.get_analysis_context_can_focus());
        assert!(window.get_analysis_context_can_exclude());
        assert!(!window.get_analysis_context_has_filter());

        window.invoke_analysis_context_action(
            SharedString::from("d2d4"),
            SharedString::from("focus"),
        );
        assert!(window.get_search_focus_active());
        assert_eq!(
            window.get_search_focus_kind(),
            SearchFocusBannerKind::Focus.code()
        );
        assert_eq!(window.get_search_focus_label().as_str(), "Focus: d4");
        assert!(window.get_menu_has_search_focus());
        // Old normal rows/arrows are immediately cleared while awaiting restricted output.
        assert_eq!(window.get_analysis_rows().row_count(), 0);
        assert_eq!(window.get_engine_arrows().row_count(), 0);
        assert!(link.take().iter().any(|l| l == "stop"));

        // Finish previous search -> engine launches `go infinite searchmoves d2d4`.
        tx.send(EngineEvent::Line(parse_line("bestmove e2e4")))
            .expect("send bestmove");
        controller.borrow_mut().poll_engine(&window);
        let sent = link.take();
        assert!(
            sent.iter().any(|l| l == "go infinite searchmoves d2d4"),
            "expected restricted go command, got: {sent:?}"
        );

        // Restricted output populates panel & arrows with ONLY `d2d4` without polluting normal cache.
        tx.send(EngineEvent::Line(parse_line(
            "info depth 18 multipv 1 score cp 28 pv d2d4 d7d5",
        )))
        .expect("send restricted info");
        controller.borrow_mut().poll_engine(&window);
        assert_eq!(window.get_analysis_rows().row_count(), 1);
        let focused_row = window.get_analysis_rows().row_data(0).expect("focused row");
        assert_eq!(focused_row.uci.as_str(), "d2d4");
        assert!(focused_row.is_focused);
        assert_eq!(window.get_engine_arrows().row_count(), 1);
        let normal_after = controller
            .borrow()
            .analysis
            .get(root)
            .expect("normal cache preserved")
            .clone();
        assert!(!normal_after.running);
        assert_eq!(normal_after.lines, normal_cached.lines);
        assert_eq!(normal_after.depth, normal_cached.depth);

        // Context menu on sole focused row disables Focus and enables Clear Move Filter.
        window.invoke_analysis_context_menu_prepare(0);
        assert!(!window.get_analysis_context_can_focus());
        assert!(window.get_analysis_context_has_filter());

        // Clicking the lit inline Focus button toggles focus back off -> restores normal cache at once.
        window.invoke_analysis_row_focus_clicked(0);
        assert!(!window.get_search_focus_active());
        assert!(!window.get_menu_has_search_focus());
        assert_eq!(window.get_analysis_rows().row_count(), 3);
        assert_eq!(window.get_engine_arrows().row_count(), 3);
        assert!(link.take().iter().any(|l| l == "stop"));
        tx.send(EngineEvent::Line(parse_line("bestmove d2d4")))
            .expect("send bestmove");
        controller.borrow_mut().poll_engine(&window);
        assert!(link.take().iter().any(|l| l == "go infinite"));
        // Refill normal cache for alpha-beta restart.
        for info in [
            "info depth 16 multipv 1 score cp 35 pv e2e4 e7e5",
            "info depth 16 multipv 2 score cp 25 pv d2d4 d7d5",
            "info depth 16 multipv 3 score cp 20 pv g1f3 g8f6",
        ] {
            tx.send(EngineEvent::Line(parse_line(info)))
                .expect("send info");
        }
        controller.borrow_mut().poll_engine(&window);

        // Inline Exclude on row 0 (`e2e4`) excludes `e4` and sends 19 searchmoves without `e2e4`.
        window.invoke_analysis_row_exclude_clicked(0);
        assert!(window.get_search_focus_active());
        assert_eq!(
            window.get_search_focus_kind(),
            SearchFocusBannerKind::Exclude.code()
        );
        assert_eq!(window.get_search_focus_label().as_str(), "Exclude: e4");
        let _ = link.take();
        tx.send(EngineEvent::Line(parse_line("bestmove e2e4")))
            .expect("send bestmove");
        controller.borrow_mut().poll_engine(&window);
        let sent = link.take();
        let go_cmd = sent
            .iter()
            .find(|l| l.starts_with("go infinite searchmoves "))
            .expect("restricted exclude go command");
        let moves: Vec<&str> = go_cmd
            .strip_prefix("go infinite searchmoves ")
            .expect("prefix")
            .split_whitespace()
            .collect();
        assert_eq!(moves.len(), 19);
        assert!(!moves.contains(&"e2e4"));
        assert!(moves.contains(&"d2d4"));

        // Feed restricted output (`d2d4`, `g1f3`), then quick-exclude top move via Engine menu.
        for info in [
            "info depth 15 multipv 1 score cp 22 pv d2d4 d7d5",
            "info depth 15 multipv 2 score cp 18 pv g1f3 g8f6",
        ] {
            tx.send(EngineEvent::Line(parse_line(info)))
                .expect("send restricted info");
        }
        controller.borrow_mut().poll_engine(&window);
        // The default `X` shortcut quick-excludes the current top move.
        assert!(window.invoke_key_pressed_event(
            SharedString::from("x"),
            false,
            false,
            false,
            false,
            false
        ));
        assert_eq!(window.get_search_focus_label().as_str(), "Exclude: e4, d4");
        let _ = link.take();
        tx.send(EngineEvent::Line(parse_line("bestmove d2d4")))
            .expect("send bestmove");
        controller.borrow_mut().poll_engine(&window);
        let sent = link.take();
        let go_cmd = sent
            .iter()
            .find(|l| l.starts_with("go infinite searchmoves "))
            .expect("second restricted exclude go command");
        let moves: Vec<&str> = go_cmd
            .strip_prefix("go infinite searchmoves ")
            .expect("prefix")
            .split_whitespace()
            .collect();
        assert_eq!(moves.len(), 18);
        assert!(!moves.contains(&"e2e4"));
        assert!(!moves.contains(&"d2d4"));

        // Feed restricted output (`g1f3`), then play top filtered line (`F1`) -> filter auto-resets!
        tx.send(EngineEvent::Line(parse_line(
            "info depth 14 multipv 1 score cp 18 pv g1f3 g8f6",
        )))
        .expect("send g1f3 info");
        controller.borrow_mut().poll_engine(&window);
        controller
            .borrow_mut()
            .dispatch(&window, Action::PlayEngineLine(0));
        assert!(!window.get_search_focus_active());
        assert!(!controller.borrow().state.search_focus().is_active());
        assert_eq!(
            controller
                .borrow()
                .state
                .current_node()
                .incoming()
                .expect("incoming")
                .uci,
            "g1f3"
        );
        let _ = link.take();
        tx.send(EngineEvent::Line(parse_line("bestmove g1f3")))
            .expect("send bestmove");
        controller.borrow_mut().poll_engine(&window);
        let sent = link.take();
        assert!(sent.iter().any(|l| l == "position startpos moves g1f3"));
        assert!(sent.iter().any(|l| l == "go infinite"));

        controller.borrow_mut().stop_all_timers();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn headless_search_focus_all_legal_moves_excluded_pauses_and_resumes_on_clear() {
        use luft_engine::{EngineEvent, EngineIdentity, parse_line};

        init_headless_slint_platform();
        let dir = make_temp_test_dir("search_focus_all_excluded");
        let mut cfg_store = ConfigStore::in_memory(dir.join("config.toml"));
        cfg_store
            .upsert_engine_profile(EngineProfile {
                id: "sf".to_owned(),
                name: "Stockfish".to_owned(),
                path: PathBuf::from("/fake/stockfish"),
                args: Vec::new(),
                kind: EngineKindOverride::Auto,
                node_limit: None,
                nibbler_defaults: false,
                uci_options: BTreeMap::new(),
            })
            .expect("add stockfish profile");
        cfg_store.set_active_engine("sf").expect("set active");

        let link = RecordingLink::default();
        let launched: Rc<RefCell<Vec<std::sync::mpsc::Sender<EngineEvent>>>> =
            Rc::new(RefCell::new(Vec::new()));
        let launched_for_factory = Rc::clone(&launched);
        let link_for_factory = link.clone();
        let factory: EngineFactory = Box::new(move |profile| {
            let (tx, rx) = std::sync::mpsc::channel();
            launched_for_factory.borrow_mut().push(tx);
            Ok(EngineSession::with_link(
                profile,
                Box::new(link_for_factory.clone()),
                rx,
            ))
        });

        let window = MainWindow::new().expect("create MainWindow");
        let controller = Rc::new(RefCell::new(
            UiController::with_sinks(
                HashMap::new(),
                cfg_store,
                Box::new(RecordingClipboard::default()),
                Box::new(RecordingFileIo {
                    requests: Rc::new(RefCell::new(Vec::new())),
                    events: Rc::new(RefCell::new(Vec::new())),
                }),
            )
            .with_engine_factory(factory),
        ));
        wire_ui_callbacks(&window, Rc::clone(&controller));
        controller.borrow_mut().sync_all(&window);

        // Load a 2-legal-move position (`h8g8`, `h8h7`) and start analysis.
        controller.borrow_mut().dispatch(
            &window,
            Action::LoadFen {
                fen: "7k/8/5K2/8/8/8/P7/8 b - - 0 1".to_owned(),
                castling_mode: CastlingMode::Standard,
            },
        );
        controller
            .borrow_mut()
            .dispatch(&window, Action::ToggleAnalysis);
        let tx = launched.borrow()[0].clone();
        tx.send(EngineEvent::Ready {
            identity: EngineIdentity {
                pid: 1,
                name: Some("Stockfish 17".to_owned()),
                author: None,
                kind: EngineKind::AlphaBeta,
                options: Vec::new(),
                show_hidden: false,
                skipped_options: Vec::new(),
            },
            restarts: 0,
        })
        .expect("send Ready");
        controller.borrow_mut().poll_engine(&window);
        assert!(link.take().iter().any(|l| l == "go infinite"));

        // Exclude first legal move -> searches only `h8h7`.
        controller
            .borrow_mut()
            .dispatch(&window, Action::ExcludeSearchMove("h8g8".to_owned()));
        let _ = link.take();
        tx.send(EngineEvent::Line(parse_line("bestmove h8g8")))
            .expect("send bestmove");
        controller.borrow_mut().poll_engine(&window);
        assert!(
            link.take()
                .iter()
                .any(|l| l == "go infinite searchmoves h8h7")
        );

        // Exclude the remaining legal move -> gracefully pauses engine with hint.
        controller
            .borrow_mut()
            .dispatch(&window, Action::ExcludeSearchMove("h8h7".to_owned()));
        assert!(window.get_search_focus_active());
        assert_eq!(
            window.get_search_focus_kind(),
            SearchFocusBannerKind::AllExcluded.code()
        );
        assert_eq!(
            window.get_search_focus_label().as_str(),
            "All legal moves excluded"
        );
        assert!(window.get_engine_status().as_str().contains("paused"));
        assert!(
            window
                .get_analysis_empty_text()
                .as_str()
                .contains("All legal moves are excluded")
        );
        assert_eq!(window.get_analysis_rows().row_count(), 0);
        assert_eq!(window.get_engine_arrows().row_count(), 0);
        assert!(link.take().iter().any(|l| l == "stop"));

        // After `bestmove`, no new `go` is sent and no engine timer runs at idle.
        tx.send(EngineEvent::Line(parse_line("bestmove h8h7")))
            .expect("send bestmove");
        controller.borrow_mut().poll_engine(&window);
        assert!(link.take().is_empty());
        assert!(!controller.borrow().is_engine_repaint_timer_running());
        assert!(controller.borrow().state.analysis_enabled());

        // Clicking Clear on the pill banner immediately resumes normal unrestricted search!
        window.invoke_search_focus_clear_clicked();
        assert!(!window.get_search_focus_active());
        let sent = link.take();
        assert!(sent.iter().any(|l| l == "go infinite"));

        // The default `Shift+X` shortcut clears a filter the same way (but not while typing).
        controller
            .borrow_mut()
            .dispatch(&window, Action::ExcludeSearchMove("h8g8".to_owned()));
        assert!(window.get_search_focus_active());
        assert!(!window.invoke_key_pressed_event(
            SharedString::from("X"),
            false,
            false,
            false,
            true,
            true
        ));
        assert!(window.get_search_focus_active());
        assert!(window.invoke_key_pressed_event(
            SharedString::from("X"),
            false,
            false,
            false,
            true,
            false
        ));
        assert!(!window.get_search_focus_active());
        assert!(!controller.borrow().state.search_focus().is_active());

        controller.borrow_mut().stop_all_timers();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn headless_show_threat_runs_transient_null_move_search_and_auto_clears() {
        use luft_engine::{EngineEvent, EngineIdentity, parse_line};

        init_headless_slint_platform();
        let dir = make_temp_test_dir("show_threat_workflow");
        let mut cfg_store = ConfigStore::in_memory(dir.join("config.toml"));
        cfg_store
            .upsert_engine_profile(EngineProfile {
                id: "sf".to_owned(),
                name: "Stockfish".to_owned(),
                path: PathBuf::from("/fake/stockfish"),
                args: Vec::new(),
                kind: EngineKindOverride::Auto,
                node_limit: None,
                nibbler_defaults: false,
                uci_options: BTreeMap::new(),
            })
            .expect("add stockfish profile");
        cfg_store.set_active_engine("sf").expect("set active");

        let link = RecordingLink::default();
        let launched: Rc<RefCell<Vec<std::sync::mpsc::Sender<EngineEvent>>>> =
            Rc::new(RefCell::new(Vec::new()));
        let launched_for_factory = Rc::clone(&launched);
        let link_for_factory = link.clone();
        let factory: EngineFactory = Box::new(move |profile| {
            let (tx, rx) = std::sync::mpsc::channel();
            launched_for_factory.borrow_mut().push(tx);
            Ok(EngineSession::with_link(
                profile,
                Box::new(link_for_factory.clone()),
                rx,
            ))
        });

        let window = MainWindow::new().expect("create MainWindow");
        let controller = Rc::new(RefCell::new(
            UiController::with_sinks(
                HashMap::new(),
                cfg_store,
                Box::new(RecordingClipboard::default()),
                Box::new(RecordingFileIo {
                    requests: Rc::new(RefCell::new(Vec::new())),
                    events: Rc::new(RefCell::new(Vec::new())),
                }),
            )
            .with_engine_factory(factory),
        ));
        wire_ui_callbacks(&window, Rc::clone(&controller));
        controller.borrow_mut().sync_all(&window);

        // Black to move after 1. e4 e5 2. Qh5 Nc6 3. Bc4: White threatens Qxf7#.
        controller.borrow_mut().dispatch(
            &window,
            Action::LoadFen {
                fen: "r1bqkbnr/pppp1ppp/2n5/4p2Q/2B1P3/8/PPPP1PPP/RNB1K1NR b KQkq - 3 3".to_owned(),
                castling_mode: CastlingMode::Standard,
            },
        );
        let node = controller.borrow().state.current_node_id();
        let tree_len = controller.borrow().state.tree().len();
        assert!(!controller.borrow().state.analysis_enabled());
        assert!(!window.get_threat_active());
        assert!(!window.get_menu_show_threat());

        // Engine -> Show Threat starts the engine even though continuous analysis is off.
        window.invoke_menu_action(SharedString::from(MenuCommand::ShowThreat.as_id()));
        assert!(controller.borrow().state.show_threat());
        assert!(window.get_menu_show_threat());
        assert_eq!(launched.borrow().len(), 1);
        let tx = launched.borrow()[0].clone();
        tx.send(EngineEvent::Ready {
            identity: EngineIdentity {
                pid: 1,
                name: Some("Stockfish 17".to_owned()),
                author: None,
                kind: EngineKind::AlphaBeta,
                options: Vec::new(),
                show_hidden: false,
                skipped_options: Vec::new(),
            },
            restarts: 0,
        })
        .expect("send Ready");
        controller.borrow_mut().poll_engine(&window);
        let sent = link.take();
        assert!(
            sent.iter().any(|l| l
                == "position fen r1bqkbnr/pppp1ppp/2n5/4p2Q/2B1P3/8/PPPP1PPP/RNB1K1NR w KQkq - 0 4"),
            "null-move position not sent: {sent:?}"
        );
        assert!(sent.iter().any(|l| l == "go infinite"));
        assert!(window.get_engine_visible());
        assert!(window.get_threat_active());
        assert_eq!(window.get_threat_label().as_str(), "Threat: searching…");
        assert!(
            window
                .get_engine_status()
                .as_str()
                .contains("threat search")
        );
        assert!(
            window
                .get_analysis_empty_text()
                .as_str()
                .contains("opponent's threat")
        );

        // The threat line becomes a crimson arrow + header readout; nothing else is touched.
        tx.send(EngineEvent::Line(parse_line(
            "info depth 9 seldepth 3 multipv 1 score mate 1 pv h5f7",
        )))
        .expect("send info");
        controller.borrow_mut().poll_engine(&window);
        let label = window.get_threat_label().to_string();
        assert!(label.starts_with("Threat: 4. Qxf7#"), "label: {label}");
        assert!(label.contains("#1"), "White-POV score: {label}");
        assert!(label.contains("depth 9/3"), "progress: {label}");
        let arrows = window.get_engine_arrows();
        assert_eq!(arrows.row_count(), 1);
        let threat_arrow = arrows.row_data(0).expect("threat arrow");
        assert_eq!(
            threat_arrow.fill.as_argb_encoded() & 0x00ff_ffff,
            luft::THREAT_RGB
        );
        assert!(controller.borrow().head_moves.is_empty());
        assert!(controller.borrow().analysis.get(node).is_none());
        assert!(controller.borrow().analysis.threat(node).is_some());
        assert_eq!(controller.borrow().state.tree().len(), tree_len);
        assert_eq!(controller.borrow().state.current_node_id(), node);
        assert!(!controller.borrow().state.is_dirty());

        // Hide stops the threat search; with analysis off no new search starts.
        window.invoke_threat_clear_clicked();
        assert!(!window.get_threat_active());
        assert!(!window.get_menu_show_threat());
        assert_eq!(window.get_engine_arrows().row_count(), 0);
        assert!(link.take().iter().any(|l| l == "stop"));
        tx.send(EngineEvent::Line(parse_line("bestmove h5f7")))
            .expect("send bestmove");
        controller.borrow_mut().poll_engine(&window);
        assert!(!link.take().iter().any(|l| l.starts_with("go")));
        assert!(controller.borrow().analysis.threat(node).is_none());

        // Toggling again (default `T` shortcut) then playing a move auto-clears the threat.
        assert!(window.invoke_key_pressed_event(
            SharedString::from("t"),
            false,
            false,
            false,
            false,
            false
        ));
        assert!(window.get_threat_active());
        assert!(window.get_menu_show_threat());
        assert!(link.take().iter().any(|l| l == "go infinite"));
        controller
            .borrow_mut()
            .dispatch(&window, Action::PlayUciLine(vec!["g7g6".to_owned()]));
        assert!(!controller.borrow().state.show_threat());
        assert!(!window.get_threat_active());
        assert!(link.take().iter().any(|l| l == "stop"));
        tx.send(EngineEvent::Line(parse_line("bestmove h5f7")))
            .expect("send bestmove");
        controller.borrow_mut().poll_engine(&window);
        assert!(!link.take().iter().any(|l| l.starts_with("go")));

        // In check: a non-fatal status note, no threat search.
        controller.borrow_mut().dispatch(
            &window,
            Action::LoadFen {
                fen: "4k3/8/8/8/8/8/4r3/4K3 w - - 0 1".to_owned(),
                castling_mode: CastlingMode::Standard,
            },
        );
        let _ = link.take();
        // The checkable menu item flips its own check mark before the action is refused.
        window.set_menu_show_threat(true);
        window.invoke_menu_action(SharedString::from(MenuCommand::ShowThreat.as_id()));
        assert!(!window.get_menu_show_threat());
        assert!(!controller.borrow().state.show_threat());
        assert!(!window.get_threat_active());
        assert_eq!(
            window.get_status_banner_text().as_str(),
            "Show Threat is unavailable while in check."
        );
        assert!(!window.get_status_banner_is_error());
        assert!(!link.take().iter().any(|l| l.starts_with("go")));

        controller.borrow_mut().stop_all_timers();
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Replays real Stockfish 19 and Lc0 v0.33 transcripts (recorded with `searchmoves` and a
    /// null-move threat FEN) through the whole UI pipeline: Focus filter -> `go ... searchmoves`
    /// -> panel rows and arrows restricted to the focused moves, then `T` -> crimson threat arrow
    /// and header readout, without touching the game tree or the normal per-node cache.
    #[test]
    fn headless_recorded_stockfish_and_lc0_searchmoves_and_threat_transcripts() {
        use luft_engine::{EngineEvent, EngineIdentity, parse_line};

        const SF: &str =
            include_str!("../../../tests/fixtures/uci/stockfish19_searchmoves_threat.txt");
        const LC0: &str =
            include_str!("../../../tests/fixtures/uci/lc0_v033_searchmoves_threat.txt");
        // Black to move after 1. e4 e5 2. Qh5 Nc6 3. Bc4; passing the turn allows Qxf7#.
        const FEN: &str = "r1bqkbnr/pppp1ppp/2n5/4p2Q/2B1P3/8/PPPP1PPP/RNB1K1NR b KQkq - 3 3";
        const THREAT_FEN: &str =
            "position fen r1bqkbnr/pppp1ppp/2n5/4p2Q/2B1P3/8/PPPP1PPP/RNB1K1NR w KQkq - 0 4";
        let focused = ["d8e7", "g7g6", "g8h6"];

        init_headless_slint_platform();
        for (transcript, kind, engine_name) in [
            (SF, EngineKind::AlphaBeta, "Stockfish 19"),
            (LC0, EngineKind::Mcts, "Lc0 v0.33.0-rc0"),
        ] {
            let dir = make_temp_test_dir("recorded_searchmoves_threat");
            let mut cfg_store = ConfigStore::in_memory(dir.join("config.toml"));
            cfg_store
                .upsert_engine_profile(EngineProfile {
                    id: "eng".to_owned(),
                    name: engine_name.to_owned(),
                    path: PathBuf::from("/fake/engine"),
                    args: Vec::new(),
                    kind: EngineKindOverride::Auto,
                    node_limit: None,
                    nibbler_defaults: false,
                    uci_options: BTreeMap::new(),
                })
                .expect("add profile");
            cfg_store.set_active_engine("eng").expect("set active");

            let link = RecordingLink::default();
            let launched: Rc<RefCell<Vec<std::sync::mpsc::Sender<EngineEvent>>>> =
                Rc::new(RefCell::new(Vec::new()));
            let launched_for_factory = Rc::clone(&launched);
            let link_for_factory = link.clone();
            let factory: EngineFactory = Box::new(move |profile| {
                let (tx, rx) = std::sync::mpsc::channel();
                launched_for_factory.borrow_mut().push(tx);
                Ok(EngineSession::with_link(
                    profile,
                    Box::new(link_for_factory.clone()),
                    rx,
                ))
            });
            let window = MainWindow::new().expect("create MainWindow");
            let controller = Rc::new(RefCell::new(
                UiController::with_sinks(
                    HashMap::new(),
                    cfg_store,
                    Box::new(RecordingClipboard::default()),
                    Box::new(RecordingFileIo {
                        requests: Rc::new(RefCell::new(Vec::new())),
                        events: Rc::new(RefCell::new(Vec::new())),
                    }),
                )
                .with_engine_factory(factory),
            ));
            wire_ui_callbacks(&window, Rc::clone(&controller));
            controller.borrow_mut().sync_all(&window);

            controller.borrow_mut().dispatch(
                &window,
                Action::LoadFen {
                    fen: FEN.to_owned(),
                    castling_mode: CastlingMode::Standard,
                },
            );
            let node = controller.borrow().state.current_node_id();
            let tree_len = controller.borrow().state.tree().len();
            controller
                .borrow_mut()
                .dispatch(&window, Action::FocusSearchMove("g7g6".to_owned()));
            for mv in ["d8e7", "g8h6"] {
                controller
                    .borrow_mut()
                    .dispatch(&window, Action::AddFocusSearchMove(mv.to_owned()));
            }
            assert_eq!(
                window.get_search_focus_label().as_str(),
                "Focus: g6, Qe7, Nh6",
                "{engine_name}"
            );
            controller
                .borrow_mut()
                .dispatch(&window, Action::ToggleAnalysis);
            let tx = launched.borrow()[0].clone();
            tx.send(EngineEvent::Ready {
                identity: EngineIdentity {
                    pid: 1,
                    name: Some(engine_name.to_owned()),
                    author: None,
                    kind,
                    options: Vec::new(),
                    show_hidden: kind == EngineKind::Mcts,
                    skipped_options: Vec::new(),
                },
                restarts: 0,
            })
            .expect("send Ready");
            controller.borrow_mut().poll_engine(&window);
            let sent = link.take();
            assert!(
                sent.iter()
                    .any(|l| l == "go infinite searchmoves d8e7 g7g6 g8h6"),
                "{engine_name}: {sent:?}"
            );

            // Replay the recorded restricted search (everything before its `bestmove`).
            let mut lines = transcript.lines();
            for text in lines.by_ref().take_while(|l| !l.starts_with("bestmove")) {
                tx.send(EngineEvent::Line(parse_line(text)))
                    .expect("send restricted line");
            }
            controller.borrow_mut().poll_engine(&window);
            let rows = window.get_analysis_rows();
            assert!(rows.row_count() > 0, "{engine_name}");
            let row_moves: Vec<String> = (0..rows.row_count())
                .filter_map(|i| rows.row_data(i))
                .map(|row| row.uci.to_string())
                .collect();
            assert_eq!(row_moves[0], "g7g6", "{engine_name}: {row_moves:?}");
            assert!(
                row_moves.iter().all(|m| focused.contains(&m.as_str())),
                "{engine_name}: rows outside the focus: {row_moves:?}"
            );
            let heads: Vec<String> = controller
                .borrow()
                .head_moves
                .iter()
                .map(|(_, uci)| uci.clone())
                .collect();
            assert!(!heads.is_empty(), "{engine_name}");
            assert!(
                heads.iter().all(|m| focused.contains(&m.as_str())),
                "{engine_name}: arrows outside the focus: {heads:?}"
            );
            assert!(controller.borrow().analysis.get(node).is_none());
            let restricted_best = controller
                .borrow()
                .analysis
                .restricted(node)
                .and_then(|a| a.best_line().map(|l| l.first_move.clone()));
            assert_eq!(restricted_best.as_deref(), Some("g7g6"), "{engine_name}");

            // `T` swaps in the recorded null-move threat search.
            assert!(window.invoke_key_pressed_event(
                SharedString::from("t"),
                false,
                false,
                false,
                false,
                false
            ));
            assert!(window.get_threat_active(), "{engine_name}");
            assert!(link.take().iter().any(|l| l == "stop"), "{engine_name}");
            tx.send(EngineEvent::Line(parse_line("bestmove g7g6 ponder h5f3")))
                .expect("send bestmove");
            controller.borrow_mut().poll_engine(&window);
            let sent = link.take();
            assert!(
                sent.iter().any(|l| l == THREAT_FEN),
                "{engine_name}: {sent:?}"
            );
            assert!(
                sent.iter().any(|l| l == "go infinite"),
                "{engine_name}: {sent:?}"
            );
            for text in lines.take_while(|l| !l.starts_with("bestmove")) {
                tx.send(EngineEvent::Line(parse_line(text)))
                    .expect("send threat line");
            }
            controller.borrow_mut().poll_engine(&window);
            let label = window.get_threat_label().to_string();
            assert!(
                label.starts_with("Threat: 4. Qxf7#") && label.contains("#1"),
                "{engine_name}: {label}"
            );
            // The focused-line arrows stay; the crimson threat arrow is drawn on top of them.
            let arrows = window.get_engine_arrows();
            let crimson: Vec<bool> = (0..arrows.row_count())
                .filter_map(|i| arrows.row_data(i))
                .map(|a| a.fill.as_argb_encoded() & 0x00ff_ffff == luft::THREAT_RGB)
                .collect();
            assert_eq!(crimson.last(), Some(&true), "{engine_name}: {crimson:?}");
            assert_eq!(crimson.iter().filter(|&&c| c).count(), 1, "{engine_name}");
            let threat_best = controller
                .borrow()
                .analysis
                .threat(node)
                .and_then(|a| a.best_line())
                .and_then(|l| l.best_eval())
                .and_then(|e| e.score);
            // White-POV mate: White delivers Qxf7# in one.
            assert_eq!(
                threat_best,
                Some(luft_core::Score::Mate {
                    winner: Color::White,
                    moves: 1
                }),
                "{engine_name}"
            );
            assert!(controller.borrow().analysis.get(node).is_none());
            assert_eq!(controller.borrow().state.tree().len(), tree_len);
            assert_eq!(controller.borrow().state.current_node_id(), node);

            controller.borrow_mut().stop_all_timers();
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn headless_opening_strip_lazy_load_transpositions_view_and_preferences() {
        use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};

        struct OpeningStripPlatform;
        impl slint::platform::Platform for OpeningStripPlatform {
            fn create_window_adapter(
                &self,
            ) -> std::result::Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError>
            {
                let win = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
                win.set_size(slint::PhysicalSize::new(1020, 700));
                Ok(win as Rc<dyn slint::platform::WindowAdapter>)
            }
        }
        let _ = slint::platform::set_platform(Box::new(OpeningStripPlatform));

        let dir = std::env::temp_dir().join(format!("luft-opening-strip-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create test dir");
        let cfg_path = dir.join("config.toml");

        let store = ConfigStore::load_from_path(cfg_path.clone());
        assert!(store.config().general.show_opening_name);
        assert_eq!(
            store.config().general.opening_name_position,
            OpeningNamePosition::AboveMoves
        );

        let controller = Rc::new(RefCell::new(UiController::with_sinks(
            PieceAtlas::new(),
            store,
            Box::new(RecordingClipboard {
                writes: Rc::new(RefCell::new(Vec::new())),
                next_read: Rc::new(RefCell::new(None)),
                read_count: Rc::new(RefCell::new(0)),
                ..RecordingClipboard::default()
            }),
            Box::new(RecordingFileIo {
                requests: Rc::new(RefCell::new(Vec::new())),
                events: Rc::new(RefCell::new(Vec::new())),
            }),
        )));

        let window = MainWindow::new().expect("MainWindow");
        let pref = PreferencesWindow::new().expect("PreferencesWindow");
        wire_ui_callbacks(&window, Rc::clone(&controller));
        wire_preferences_callbacks(&window, &pref, Rc::clone(&controller));
        controller.borrow_mut().sync_all(&window);
        controller
            .borrow_mut()
            .sync_preferences(&pref, false, false);

        // 1. At idle startup on the standard initial position: dataset is NOT loaded yet,
        //    no timers are running, and the opening strip is hidden cleanly.
        assert!(
            controller.borrow().opening_index.is_none(),
            "ECO dataset must load lazily after startup"
        );
        assert!(!controller.borrow().is_background_poll_timer_running());
        assert!(!controller.borrow().is_engine_repaint_timer_running());
        assert_eq!(window.get_opening_eco().as_str(), "");
        assert_eq!(window.get_opening_name().as_str(), "");
        assert!(!window.get_opening_below_moves());
        assert!(window.get_menu_show_opening_name());
        assert_eq!(pref.get_opening_name_index(), 0);

        // 2. Playing a standard opening lazily loads the ECO dataset once and displays it,
        //    preserving the deepest match out of book and hiding again at root.
        let ruy = luft_core::parse_pgn("1. e4 e5 2. Nf3 Nc6 3. Bb5 a6 4. Ba4 h5 5. h4 *")
            .expect("parse ruy");
        controller.borrow_mut().dispatch(
            &window,
            Action::PgnFileLoaded {
                path: dir.join("ruy.pgn"),
                games: vec![ruy],
            },
        );
        // Still at ply 0 (root): strip stays hidden and dataset still not loaded.
        assert!(controller.borrow().opening_index.is_none());
        assert!(controller.borrow().opening_index_rx.is_none());
        assert_eq!(window.get_opening_name().as_str(), "");

        // Jump to the end (out of book after Morphy Defense 3... a6 4. Ba4): kicks off
        // non-blocking off-thread load and updates the strip once ready, then stops the timer.
        controller.borrow_mut().dispatch(&window, Action::LastMove);
        let deadline = Instant::now() + Duration::from_secs(10);
        while controller.borrow().opening_index.is_none() {
            controller.borrow_mut().poll_background(&window);
            assert!(
                Instant::now() < deadline,
                "off-thread ECO opening dataset load timed out"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(
            controller
                .borrow()
                .opening_index
                .as_ref()
                .and_then(Option::as_ref)
                .is_some(),
            "ECO dataset should now be lazily loaded"
        );
        assert!(window.get_opening_eco().as_str().starts_with('C'));
        assert!(
            window.get_opening_name().as_str().contains("Ruy Lopez"),
            "got: {} · {}",
            window.get_opening_eco(),
            window.get_opening_name()
        );
        assert!(!controller.borrow().is_background_poll_timer_running());
        assert!(!controller.borrow().is_engine_repaint_timer_running());

        // Returning to root hides the strip cleanly.
        controller.borrow_mut().dispatch(&window, Action::FirstMove);
        assert_eq!(window.get_opening_eco().as_str(), "");
        assert_eq!(window.get_opening_name().as_str(), "");

        // 3. Transposition: Bishop's Opening move order reaching Two Knights Defense.
        let transposed =
            luft_core::parse_pgn("1. e4 e5 2. Bc4 Nf6 3. Nf3 Nc6 *").expect("parse transposed");
        controller.borrow_mut().dispatch(
            &window,
            Action::PgnFileLoaded {
                path: dir.join("transposed.pgn"),
                games: vec![transposed],
            },
        );
        controller.borrow_mut().dispatch(&window, Action::LastMove);
        assert!(
            window.get_opening_name().as_str().contains("Two Knights"),
            "expected Two Knights transposition match, got: {} · {}",
            window.get_opening_eco(),
            window.get_opening_name()
        );

        // 4. View menu toggles visibility and Above/Below placement live.
        window.invoke_menu_action(SharedString::from(
            MenuCommand::OpeningNamePosition(OpeningNamePosition::BelowMoves).as_id(),
        ));
        assert!(window.get_opening_below_moves());
        assert!(!window.get_opening_name().is_empty());

        window.invoke_menu_action(SharedString::from(MenuCommand::ShowOpeningName.as_id()));
        assert!(!window.get_menu_show_opening_name());
        assert_eq!(window.get_opening_eco().as_str(), "");
        assert_eq!(window.get_opening_name().as_str(), "");

        window.invoke_menu_action(SharedString::from(MenuCommand::ShowOpeningName.as_id()));
        assert!(window.get_menu_show_opening_name());
        assert!(window.get_opening_below_moves());
        assert!(window.get_opening_name().as_str().contains("Two Knights"));

        // 5. Preferences -> General updates live and persists to config.toml in place.
        pref.invoke_opening_name_selected(1); // Below moves
        assert_eq!(pref.get_opening_name_index(), 1);
        assert!(window.get_opening_below_moves());
        assert!(!window.get_opening_name().is_empty());
        let reloaded = luft::load_config_from_path(&cfg_path);
        assert!(reloaded.config.general.show_opening_name);
        assert_eq!(
            reloaded.config.general.opening_name_position,
            OpeningNamePosition::BelowMoves
        );

        pref.invoke_opening_name_selected(2); // Hidden
        assert_eq!(pref.get_opening_name_index(), 2);
        assert!(!window.get_menu_show_opening_name());
        assert_eq!(window.get_opening_name().as_str(), "");
        let reloaded = luft::load_config_from_path(&cfg_path);
        assert!(!reloaded.config.general.show_opening_name);
        assert_eq!(
            reloaded.config.general.opening_name_position,
            OpeningNamePosition::BelowMoves
        );

        pref.invoke_opening_name_selected(0); // Above moves
        assert_eq!(pref.get_opening_name_index(), 0);
        assert!(window.get_menu_show_opening_name());
        assert!(!window.get_opening_below_moves());
        assert!(window.get_opening_name().as_str().contains("Two Knights"));
        let reloaded = luft::load_config_from_path(&cfg_path);
        assert!(reloaded.config.general.show_opening_name);
        assert_eq!(
            reloaded.config.general.opening_name_position,
            OpeningNamePosition::AboveMoves
        );

        // 6. Chess960 and unmatched custom FEN hide the opening strip cleanly.
        controller.borrow_mut().dispatch(
            &window,
            Action::LoadFen {
                fen: "rk2r3/pppppppp/8/8/8/8/PPPPPPPP/RK2R3 w AEae - 0 1".to_owned(),
                castling_mode: CastlingMode::Chess960,
            },
        );
        controller
            .borrow_mut()
            .dispatch(&window, Action::PlaySanMove("e4".to_owned()));
        assert_eq!(window.get_opening_eco().as_str(), "");
        assert_eq!(window.get_opening_name().as_str(), "");

        controller.borrow_mut().dispatch(
            &window,
            Action::LoadFen {
                fen: "8/8/4k3/8/8/4K3/3P4/8 w - - 0 1".to_owned(),
                castling_mode: CastlingMode::Standard,
            },
        );
        assert_eq!(window.get_opening_eco().as_str(), "");
        assert_eq!(window.get_opening_name().as_str(), "");

        controller.borrow_mut().stop_all_timers();
        let _ = std::fs::remove_dir_all(dir);
    }
}

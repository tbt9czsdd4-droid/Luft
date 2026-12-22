//! Preferences window contents and persistence.

use std::collections::BTreeMap;
use std::rc::Rc;

use luft::{
    Action, ArrowLabel, ArrowStyle, AssetSource, BoardCoordinates, DrainReport, EngineKindOverride,
    EngineProbeKey, EngineProfile, EvalBarPlacement, KnightArrowStyle, MoveAnimation,
    OpeningNamePosition, PreferenceUpdate, ScorePov, UciOptionValue,
    effective_identity_for_profile, format_cli_args, format_engine_node_limit, format_loss,
    format_node_limit_input, format_visit_share_percent, nibbler_default_for_option,
    option_invalidates_analysis_cache, piece_set_display_name, preview_arrow_layer,
    project_uci_option_rows, resolve_board_theme, resolve_piece_set,
};
use luft_core::EngineKind;
use luft_engine::{EngineIdentity, UciOptionKind};
use slint::{ComponentHandle, Image, ModelRc, SharedString, VecModel};

use super::assets::{apply_board_theme, load_piece_images};
use super::{slint_color, update_model_in_place};
use crate::ui::{
    ArrowHeadLabel, BoardArrow, BoardThemeOption, BoardThemeRow, EngineProfileItem, MainWindow,
    PieceSetOption, PieceSetRow, PreferencesWindow, PreviewSquare, UciOptionRow,
};
use crate::wiring::wire_preferences_callbacks_borrowed;
use crate::{BoardThemeEntry, EngineProbeState, PieceSetEntry, UiController};

/// Node-limit preset buttons shown in Preferences -> Analysis (0 = Unlimited).
pub(crate) const NODE_LIMIT_PRESETS: [Option<u64>; 5] = [
    None,
    Some(1_000_000),
    Some(5_000_000),
    Some(10_000_000),
    Some(25_000_000),
];

/// Step size for `arrow_good_loss` and `arrow_bad_loss` steppers in Preferences.
pub(crate) const LOSS_FINE_STEP: f64 = 0.005;

/// Step size for `arrow_min_visit_share` stepper in Preferences (0.5%).
pub(crate) const VISIT_SHARE_STEP: f64 = 0.005;

/// Columns per row in the Preferences -> Piece set grid.
const PIECE_SET_GRID_COLS: usize = 4;

/// Columns per row in the Preferences -> More themes grid.
const MORE_THEME_GRID_COLS: usize = 4;

/// Columns per row in the Preferences -> Featured themes row.
const FEATURED_THEME_GRID_COLS: usize = 5;

/// Per-engine node-limit preset chips (`None` = inherit default, `Some(0)` = explicit unlimited).
pub(crate) const ENGINE_NODE_LIMIT_PRESETS: [Option<u64>; 5] = [
    None,
    Some(0),
    Some(1_000_000),
    Some(5_000_000),
    Some(10_000_000),
];

/// Lc0 backend preset chips in Preferences -> Engines (`None` = engine default).
pub(crate) const LC0_BACKEND_PRESETS: [Option<&str>; 6] = [
    None,
    Some("cuda-auto"),
    Some("cudnn-auto"),
    Some("blas"),
    Some("eigen"),
    Some("metal"),
];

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

pub(crate) fn find_uci_option<'a>(
    options: &'a BTreeMap<String, UciOptionValue>,
    name: &str,
) -> Option<&'a UciOptionValue> {
    options
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v)
}

pub(crate) fn uci_option_i64(
    options: &BTreeMap<String, UciOptionValue>,
    name: &str,
) -> Option<i64> {
    match find_uci_option(options, name)? {
        UciOptionValue::Int(n) => Some(*n),
        UciOptionValue::String(s) => s.trim().parse::<i64>().ok(),
        UciOptionValue::Bool(_) => None,
    }
}

pub(crate) fn uci_option_string(
    options: &BTreeMap<String, UciOptionValue>,
    name: &str,
) -> Option<String> {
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

impl UiController {
    pub(crate) fn set_preferences_window(&mut self, pref: slint::Weak<PreferencesWindow>) {
        self.preferences = Some(pref);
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

    pub(super) fn sync_board_preferences(&mut self, pref: &PreferencesWindow, load_catalog: bool) {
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

    pub(crate) fn selected_engine_profile(&self) -> Option<EngineProfile> {
        let cfg = self.config.config();
        self.selected_engine_pref_id
            .as_deref()
            .and_then(|id| cfg.engine_by_id(id))
            .or_else(|| cfg.active_engine_profile())
            .cloned()
    }

    pub(crate) fn discovered_identity_for_profile(
        &self,
        profile: &EngineProfile,
    ) -> Option<EngineIdentity> {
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

    pub(crate) fn spin_bounds_for(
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

    pub(crate) fn sync_uci_options_list(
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

    pub(crate) fn sync_engine_preferences(
        &mut self,
        pref: &PreferencesWindow,
        trigger_probe: bool,
    ) {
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
        pref.set_found_engines(ModelRc::new(VecModel::from(self.found_engine_items())));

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

        let suggestion = self
            .suggestion_for_profile(&profile)
            .map(|settings| format!("Suggested for this computer: {}", settings.describe()))
            .unwrap_or_default();
        pref.set_engine_suggestion_text(SharedString::from(suggestion));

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

    pub(crate) fn sync_preferences(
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
        pref.set_show_players(cfg.general.show_players);
        pref.set_scroll_wheel_navigation(cfg.general.scroll_wheel_navigation);
        pref.set_fast_image_paste(cfg.general.fast_image_paste);
        pref.set_confirm_unsaved(cfg.general.confirm_unsaved);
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

    pub(crate) fn open_preferences_on_tab(&mut self, tab: Option<i32>) {
        let Some(pref) = self.ensure_preferences_window() else {
            return;
        };
        self.shortcut_recording_id = None;
        self.shortcut_notice = None;
        pref.set_save_error(SharedString::new());
        if let Some(tab_index) = tab {
            pref.set_active_tab(tab_index);
        }
        self.search_for_engines_if_none();
        self.sync_preferences(&pref, false, true);
        if let Err(err) = pref.show() {
            eprintln!("luft: failed to open Preferences window: {err}");
        } else {
            pref.invoke_focus_window();
        }
        self.start_asset_catalog_load();
    }

    pub(crate) fn open_preferences(&mut self) {
        self.open_preferences_on_tab(None);
    }

    pub(super) fn persist_preference(&mut self, update: &PreferenceUpdate, window: &MainWindow) {
        let mut save_err: Option<String> = None;
        let result = match update {
            PreferenceUpdate::ScorePov(pov) => Some(self.config.set_score_pov(*pov)),
            PreferenceUpdate::EvalBar(placement) => Some(self.config.set_eval_bar(*placement)),
            PreferenceUpdate::OpeningName { show, position } => {
                Some(self.config.set_opening_name_display(*show, *position))
            }
            PreferenceUpdate::ShowPlayers(show) => Some(self.config.set_show_players(*show)),
            PreferenceUpdate::ScrollWheelNavigation(enabled) => {
                self.wheel_scroll_accum = 0.0;
                window.set_scroll_wheel_navigation(*enabled);
                Some(self.config.set_scroll_wheel_navigation(*enabled))
            }
            PreferenceUpdate::ConfirmUnsaved(enabled) => {
                Some(self.config.set_confirm_unsaved(*enabled))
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
                self.selected_engine_pref_id = Some(id.clone());
                let res = self.config.upsert_engine_profile(profile);
                self.track_new_engine_profile(id);
                self.sync_engine_menu(window);
                Some(res)
            }
            PreferenceUpdate::AddFoundEngine(found) => {
                let id = self.config.config().next_engine_id(found.display_name());
                let profile = EngineProfile {
                    id: id.clone(),
                    ..found.clone()
                };
                let message = self.engine_added_message(&profile);
                self.selected_engine_pref_id = Some(id.clone());
                let res = self.config.upsert_engine_profile(profile);
                self.set_banner(window, &message, false);
                self.switch_engine(&id, window);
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
                self.search_for_engines_if_none();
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
        let trigger_probe = matches!(
            update,
            PreferenceUpdate::UpdateEngineProfile(_) | PreferenceUpdate::AddFoundEngine(_)
        );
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
}

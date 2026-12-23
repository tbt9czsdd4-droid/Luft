//! Preferences window callbacks.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use luft::{
    Action, ArrowLabel, ArrowStyle, BoardCoordinates, EngineKindOverride, EngineProbeKey,
    EngineProfile, EvalBarPlacement, KeyChord, KnightArrowStyle, Modifiers, MoveAnimation,
    OpeningNamePosition, PathPickTarget, PreferenceUpdate, ScorePov, UciOptionValue, WindowLayout,
    parse_cli_args, parse_engine_node_limit, parse_loss_input, parse_node_limit,
    parse_visit_share_percent_input,
};
use slint::{CloseRequestResponse, ComponentHandle, SharedString};

use super::{Context, Wire, nth};
use crate::UiController;
use crate::controller::{
    ENGINE_NODE_LIMIT_PRESETS, LC0_BACKEND_PRESETS, LOSS_FINE_STEP, NODE_LIMIT_PRESETS,
    VISIT_SHARE_STEP, initial_dir_for_path, set_engine_path, slint_text_to_key, uci_option_string,
};
use crate::ui::{MainWindow, PreferencesWindow};

#[cfg(test)]
pub(crate) fn wire_preferences_callbacks(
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

pub(crate) fn wire_preferences_callbacks_borrowed(
    main_window: &MainWindow,
    win: &PreferencesWindow,
    ctrl: &mut UiController,
    controller: Rc<RefCell<UiController>>,
) {
    ctrl.set_preferences_window(win.as_weak());
    ctrl.sync_preferences(win, false, false);

    let wire = Wire::new(main_window, win, controller);
    wire_general_and_board(win, &wire);
    wire_engine_profiles(win, &wire);
    wire_engine_options(win, &wire);
    wire_analysis(win, &wire);
    wire_shortcuts(win, &wire);

    on!(wire, win.on_close_requested, |cx| {
        stop_recording(cx);
        let _ = cx.win.hide();
    });
    win.window().on_close_requested(move || {
        wire.run(|cx| {
            stop_recording(cx);
            CloseRequestResponse::HideWindow
        })
    });
}

type PrefWire = Wire<PreferencesWindow>;
type PrefContext<'a> = Context<'a, PreferencesWindow>;

fn wire_general_and_board(win: &PreferencesWindow, wire: &PrefWire) {
    on!(wire, win.on_window_layout_selected, |cx, index| {
        cx.update(nth(&WindowLayout::ALL, index).map(PreferenceUpdate::WindowLayout));
    });
    on!(wire, win.on_score_pov_selected, |cx, index| {
        cx.update(nth(&ScorePov::ALL, index).map(PreferenceUpdate::ScorePov));
    });
    on!(wire, win.on_eval_bar_selected, |cx, index| {
        cx.update(nth(&EvalBarPlacement::ALL, index).map(PreferenceUpdate::EvalBar));
    });
    on!(wire, win.on_opening_name_selected, |cx, index| {
        let position = match index {
            0 => Some(OpeningNamePosition::AboveMoves),
            1 => Some(OpeningNamePosition::BelowMoves),
            2 => None,
            _ => return,
        };
        cx.update(PreferenceUpdate::OpeningName {
            show: position.is_some(),
            position,
        });
    });
    on!(wire, win.on_scroll_wheel_navigation_toggled, |cx, on| {
        cx.update(PreferenceUpdate::ScrollWheelNavigation(on));
    });
    on!(wire, win.on_show_players_toggled, |cx, on| {
        cx.update(PreferenceUpdate::ShowPlayers(on));
    });
    on!(wire, win.on_fast_image_paste_toggled, |cx, on| {
        cx.update(PreferenceUpdate::FastImagePaste(on));
    });
    on!(wire, win.on_confirm_unsaved_toggled, |cx, on| {
        cx.update(PreferenceUpdate::ConfirmUnsaved(on));
    });

    on!(wire, win.on_piece_set_selected, |cx, id| {
        cx.update(PreferenceUpdate::BoardPieces(id.into()));
    });
    on!(wire, win.on_board_theme_selected, |cx, id| {
        cx.update(PreferenceUpdate::BoardTheme(id.into()));
    });
    on!(wire, win.on_board_coordinates_selected, |cx, index| {
        cx.update(nth(&BoardCoordinates::ALL, index).map(PreferenceUpdate::BoardCoordinates));
    });
    on!(wire, win.on_highlight_last_move_toggled, |cx, on| {
        cx.update(PreferenceUpdate::HighlightLastMove(on));
    });
    on!(wire, win.on_highlight_check_toggled, |cx, on| {
        cx.update(PreferenceUpdate::HighlightCheck(on));
    });
    on!(wire, win.on_show_legal_moves_toggled, |cx, on| {
        cx.update(PreferenceUpdate::ShowLegalMoves(on));
    });
    on!(wire, win.on_move_animation_selected, |cx, index| {
        cx.update(nth(&MoveAnimation::ALL, index).map(PreferenceUpdate::MoveAnimation));
    });
}

/// List of engines and the settings of the selected one (M5.4).
fn wire_engine_profiles(win: &PreferencesWindow, wire: &PrefWire) {
    on!(wire, win.on_engine_add_requested, |cx| {
        cx.update(PreferenceUpdate::AddEngineProfile);
    });
    on!(wire, win.on_found_engine_add_requested, |cx, index| {
        if let Ok(index) = usize::try_from(index) {
            cx.ctrl.add_found_engine(index, cx.main);
        }
    });
    on!(wire, win.on_engine_suggestion_apply_requested, |cx| {
        cx.ctrl.apply_suggested_settings(cx.main);
    });
    on!(wire, win.on_engine_selected, |cx, id| {
        if cx.ctrl.selected_engine_pref_id.as_deref() != Some(id.as_str()) {
            cx.ctrl.selected_engine_pref_id = Some(id.into());
            cx.ctrl.uci_option_filter.clear();
            cx.ctrl.uci_option_modified_only = false;
        }
        cx.ctrl.sync_engine_preferences(cx.win, true);
    });
    on!(wire, win.on_engine_set_active_requested, |cx, id| {
        cx.dispatch(Action::SelectEngine(id.into()));
    });
    on!(wire, win.on_engine_remove_requested, |cx, id| {
        cx.update(PreferenceUpdate::RemoveEngineProfile(id.into()));
    });

    on!(wire, win.on_engine_name_submitted, |cx, text| {
        edit_engine(cx, |profile| profile.name = text.trim().to_owned());
    });
    on!(wire, win.on_engine_path_submitted, |cx, text| {
        let path = PathBuf::from(text.trim());
        edit_engine(cx, |profile| {
            if profile.path != path {
                set_engine_path(profile, path);
            }
        });
    });
    on!(wire, win.on_engine_browse_binary_requested, |cx| {
        if let Some(profile) = cx.ctrl.selected_engine_profile() {
            cx.dispatch(Action::PickEnginePath {
                initial_dir: initial_dir_for_path(&profile.path),
                target: PathPickTarget::EngineBinary {
                    profile_id: profile.id,
                },
            });
        }
    });
    on!(wire, win.on_engine_args_submitted, |cx, text| {
        match parse_cli_args(&text) {
            _ if cx.ctrl.selected_engine_profile().is_none() => {}
            Ok(args) => {
                edit_engine(cx, |profile| profile.args = args);
                cx.win.set_engine_args_error(SharedString::new());
            }
            Err(err) => cx.win.set_engine_args_error(err.into()),
        }
    });
    on!(wire, win.on_engine_kind_selected, |cx, index| {
        if let Some(kind) = nth(&EngineKindOverride::ALL, index) {
            edit_engine(cx, |profile| profile.kind = kind);
        }
    });
    on!(wire, win.on_engine_nibbler_defaults_toggled, |cx, on| {
        edit_engine(cx, |profile| profile.nibbler_defaults = on);
    });
    on!(wire, win.on_engine_node_limit_submitted, |cx, text| {
        match parse_engine_node_limit(&text) {
            _ if cx.ctrl.selected_engine_profile().is_none() => {}
            Ok(limit) => {
                edit_engine(cx, |profile| profile.node_limit = limit);
                cx.win.set_engine_node_limit_error(SharedString::new());
            }
            Err(err) => cx.win.set_engine_node_limit_error(err.into()),
        }
    });
    on!(wire, win.on_engine_node_limit_preset_selected, |cx, i| {
        if let Some(limit) = nth(&ENGINE_NODE_LIMIT_PRESETS, i) {
            edit_engine(cx, |profile| profile.node_limit = limit);
        }
    });
}

/// Saves the selected engine with the changes that `edit` makes, if there are any.
fn edit_engine(cx: &mut PrefContext<'_>, edit: impl FnOnce(&mut EngineProfile)) {
    if let Some(profile) = cx.ctrl.selected_engine_profile() {
        let mut edited = profile.clone();
        edit(&mut edited);
        if edited != profile {
            cx.update(PreferenceUpdate::UpdateEngineProfile(edited));
        }
    }
}

/// UCI options: the rows for common ones and the list of all (M5.5).
fn wire_engine_options(win: &PreferencesWindow, wire: &PrefWire) {
    on!(wire, win.on_engine_number_stepped, |cx, name, delta| {
        cx.ctrl.step_common_number(&name, delta, cx.main);
    });
    on!(wire, win.on_engine_number_submitted, |cx, name, text| {
        cx.ctrl.submit_common_number(&name, &text, cx.main, cx.win);
    });
    on!(wire, win.on_engine_text_submitted, |cx, name, text| {
        cx.ctrl.submit_common_text(&name, &text, cx.main);
    });
    on!(wire, win.on_engine_backend_preset_selected, |cx, index| {
        if let Some(preset) = nth(&LC0_BACKEND_PRESETS, index) {
            let value = preset.map(|name| UciOptionValue::String(name.to_owned()));
            cx.ctrl.set_selected_option("Backend", value, cx.main);
        }
    });
    on!(wire, win.on_engine_browse_syzygy_requested, |cx| {
        if let Some(profile) = cx.ctrl.selected_engine_profile() {
            cx.dispatch(Action::PickEnginePath {
                initial_dir: dir_of_option(&profile, "SyzygyPath"),
                target: PathPickTarget::EngineSyzygyPath {
                    profile_id: profile.id,
                },
            });
        }
    });
    on!(wire, win.on_engine_browse_weights_requested, |cx| {
        if let Some(profile) = cx.ctrl.selected_engine_profile() {
            cx.dispatch(Action::PickEnginePath {
                initial_dir: dir_of_option(&profile, "WeightsFile")
                    .or_else(|| initial_dir_for_path(&profile.path)),
                target: PathPickTarget::EngineWeightsFile {
                    profile_id: profile.id,
                },
            });
        }
    });

    on!(wire, win.on_engine_uci_requery_requested, |cx| {
        if let Some(profile) = cx.ctrl.selected_engine_profile() {
            let key = EngineProbeKey::from_profile(&profile);
            cx.ctrl.probe_cache.remove(&key);
            cx.ctrl.sync_engine_preferences(cx.win, true);
        }
    });
    on!(wire, win.on_engine_uci_filter_changed, |cx, text| {
        cx.ctrl.uci_option_filter = text.into();
        show_filtered_options(cx);
    });
    on!(wire, win.on_engine_uci_modified_only_toggled, |cx, on| {
        cx.ctrl.uci_option_modified_only = on;
        show_filtered_options(cx);
    });
    on!(wire, win.on_engine_uci_check_toggled, |cx, name, on| {
        cx.ctrl
            .set_listed_option(&name, UciOptionValue::Bool(on), cx.main);
    });
    on!(wire, win.on_engine_uci_combo_selected, |cx, name, value| {
        cx.ctrl
            .set_listed_option(&name, UciOptionValue::String(value.into()), cx.main);
    });
    on!(wire, win.on_engine_uci_spin_stepped, |cx, name, delta| {
        cx.ctrl.step_listed_number(&name, delta, cx.main);
    });
    on!(wire, win.on_engine_uci_spin_submitted, |cx, name, text| {
        cx.ctrl.submit_listed_number(&name, &text, cx.main, cx.win);
    });
    on!(
        wire,
        win.on_engine_uci_string_submitted,
        |cx, name, text| {
            cx.ctrl.submit_listed_text(&name, &text, cx.main, cx.win);
        }
    );
    on!(wire, win.on_engine_uci_button_pressed, |cx, name| {
        if let Some(profile) = cx.ctrl.selected_engine_profile() {
            cx.dispatch(Action::PressEngineButton {
                profile_id: profile.id,
                name: name.into(),
            });
        }
    });
    on!(wire, win.on_engine_uci_option_reset, |cx, name| {
        cx.ctrl.set_selected_option(&name, None, cx.main);
    });
    on!(wire, win.on_engine_uci_reset_all_requested, |cx| {
        let profile = cx.ctrl.selected_engine_profile();
        cx.update(profile.map(|profile| PreferenceUpdate::ResetEngineUciOptions(profile.id)));
    });
}

fn dir_of_option(profile: &EngineProfile, name: &str) -> Option<PathBuf> {
    let path = uci_option_string(&profile.uci_options, name)?;
    initial_dir_for_path(Path::new(&path))
}

fn show_filtered_options(cx: &mut PrefContext<'_>) {
    if let Some(profile) = cx.ctrl.selected_engine_profile() {
        cx.ctrl.sync_uci_options_list(cx.win, &profile, false);
    }
}

fn wire_analysis(win: &PreferencesWindow, wire: &PrefWire) {
    on!(wire, win.on_show_arrows_toggled, |cx, on| {
        cx.update(PreferenceUpdate::ShowArrows(on));
    });
    on!(wire, win.on_arrow_style_selected, |cx, index| {
        cx.update(nth(&ArrowStyle::ALL, index).map(PreferenceUpdate::ArrowStyle));
    });
    on!(wire, win.on_knight_arrows_selected, |cx, index| {
        cx.update(nth(&KnightArrowStyle::ALL, index).map(PreferenceUpdate::KnightArrows));
    });
    on!(wire, win.on_arrow_label_selected, |cx, index| {
        cx.update(nth(&ArrowLabel::ALL, index).map(PreferenceUpdate::ArrowLabel));
    });
    on!(wire, win.on_show_next_move_arrow_toggled, |cx, on| {
        cx.update(PreferenceUpdate::ShowNextMoveArrow(on));
    });
    on!(wire, win.on_show_lc0_stats_toggled, |cx, on| {
        cx.update(PreferenceUpdate::ShowLc0Stats(on));
    });

    on!(wire, win.on_step_good_loss, |cx, delta| {
        let current = cx.ctrl.config.config().analysis.arrow_good_loss;
        let next = step_share(current, delta, LOSS_FINE_STEP);
        cx.update(PreferenceUpdate::ArrowGoodLoss(next));
    });
    on!(wire, win.on_good_loss_submitted, |cx, text| {
        let current = cx.ctrl.config.config().analysis.arrow_good_loss;
        let typed = parse_loss_input(&text);
        submit_share(cx, current, typed, PreferenceUpdate::ArrowGoodLoss);
    });
    on!(wire, win.on_step_bad_loss, |cx, delta| {
        let current = cx.ctrl.config.config().analysis.arrow_bad_loss;
        let next = step_share(current, delta, LOSS_FINE_STEP);
        cx.update(PreferenceUpdate::ArrowBadLoss(next));
    });
    on!(wire, win.on_bad_loss_submitted, |cx, text| {
        let current = cx.ctrl.config.config().analysis.arrow_bad_loss;
        let typed = parse_loss_input(&text);
        submit_share(cx, current, typed, PreferenceUpdate::ArrowBadLoss);
    });
    on!(wire, win.on_step_min_visit, |cx, delta| {
        let current = cx.ctrl.config.config().analysis.arrow_min_visit_share;
        let next = step_share(current, delta, VISIT_SHARE_STEP);
        cx.update(PreferenceUpdate::ArrowMinVisitShare(next));
    });
    on!(wire, win.on_min_visit_submitted, |cx, text| {
        let current = cx.ctrl.config.config().analysis.arrow_min_visit_share;
        let typed = parse_visit_share_percent_input(&text);
        submit_share(cx, current, typed, PreferenceUpdate::ArrowMinVisitShare);
    });
    on!(wire, win.on_reset_arrow_thresholds, |cx| {
        cx.update(PreferenceUpdate::ResetAnalysisThresholds);
    });

    on!(wire, win.on_node_limit_submitted, |cx, text| {
        match parse_node_limit(&text) {
            Ok(limit) => cx.update(PreferenceUpdate::DefaultNodeLimit(limit)),
            Err(err) => cx.win.set_node_limit_error(err.into()),
        }
    });
    on!(wire, win.on_node_limit_preset_selected, |cx, index| {
        cx.update(nth(&NODE_LIMIT_PRESETS, index).map(PreferenceUpdate::DefaultNodeLimit));
    });
}

fn step_share(current: f64, delta: i32, step: f64) -> f64 {
    (current + f64::from(delta) * step).clamp(0.0, 1.0)
}

/// Saves a typed threshold, or shows the current one again if there is nothing to save.
fn submit_share(
    cx: &mut PrefContext<'_>,
    current: f64,
    typed: Option<f64>,
    update: fn(f64) -> PreferenceUpdate,
) {
    match typed {
        Some(value) if (current - value).abs() > 1e-6 => cx.update(update(value)),
        _ => cx.ctrl.sync_preferences(cx.win, false, false),
    }
}

fn wire_shortcuts(win: &PreferencesWindow, wire: &PrefWire) {
    on!(wire, win.on_shortcut_record_toggled, |cx, action_id| {
        if cx.ctrl.shortcut_recording_id.as_deref() == Some(action_id.as_str()) {
            cx.ctrl.shortcut_recording_id = None;
        } else {
            cx.ctrl.shortcut_recording_id = Some(action_id.into());
            cx.ctrl.shortcut_notice = None;
        }
        cx.ctrl.sync_shortcuts_preferences(cx.win);
    });
    on!(wire, win.on_shortcut_record_cancelled, |cx| stop_recording(
        cx
    ));
    on!(
        wire,
        win.on_shortcut_key_recorded,
        |cx, action_id, text, ctrl, meta, alt, shift| {
            if let Some(key) = slint_text_to_key(&text, ctrl || meta) {
                let modifiers = Modifiers::from_host_raw(ctrl, meta, alt, shift);
                cx.update(PreferenceUpdate::SetShortcut {
                    action_id: action_id.into(),
                    chord: Some(KeyChord::new(modifiers, key)),
                });
            }
        }
    );
    on!(wire, win.on_shortcut_cleared, |cx, action_id| {
        cx.update(PreferenceUpdate::SetShortcut {
            action_id: action_id.into(),
            chord: None,
        });
    });
    on!(wire, win.on_shortcut_reset, |cx, action_id| {
        cx.update(PreferenceUpdate::ResetShortcut(action_id.into()));
    });
    on!(wire, win.on_shortcuts_reset_all, |cx| {
        cx.update(PreferenceUpdate::ResetAllShortcuts);
    });
}

fn stop_recording(cx: &mut PrefContext<'_>) {
    cx.ctrl.shortcut_recording_id = None;
    cx.ctrl.sync_shortcuts_preferences(cx.win);
}

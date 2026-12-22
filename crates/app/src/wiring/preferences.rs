//! Preferences window callbacks.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use luft::{
    Action, ArrowLabel, ArrowStyle, BoardCoordinates, EngineKindOverride, EngineProbeKey,
    EvalBarPlacement, KeyChord, KnightArrowStyle, Modifiers, MoveAnimation, OpeningNamePosition,
    PathPickTarget, PreferenceUpdate, ScorePov, UciOptionValue, infer_engine_name_from_path,
    nibbler_default_for_option, normalize_uci_option_override, parse_cli_args,
    parse_engine_node_limit, parse_loss_input, parse_node_limit, parse_spin_input,
    parse_visit_share_percent_input, step_hash_mb_bounded,
};
use luft_engine::UciOptionKind;
use slint::{ComponentHandle, SharedString};

use crate::UiController;
use crate::controller::{
    ENGINE_NODE_LIMIT_PRESETS, LC0_BACKEND_PRESETS, LOSS_FINE_STEP, NODE_LIMIT_PRESETS,
    VISIT_SHARE_STEP, find_uci_option, initial_dir_for_path, slint_text_to_key, uci_option_i64,
    uci_option_string,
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
        pref_window.on_show_players_toggled(move |show| {
            dispatch_pref(PreferenceUpdate::ShowPlayers(show), &main_weak, &controller);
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
        pref_window.on_confirm_unsaved_toggled(move |enabled| {
            dispatch_pref(
                PreferenceUpdate::ConfirmUnsaved(enabled),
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
        let main_weak = main_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_found_engine_add_requested(move |index| {
            if let (Some(win), Ok(index)) = (main_weak.upgrade(), usize::try_from(index)) {
                controller.borrow_mut().add_found_engine(index, &win);
            }
        });
    }

    {
        let main_weak = main_window.as_weak();
        let controller = Rc::clone(&controller);
        pref_window.on_engine_suggestion_apply_requested(move || {
            if let Some(win) = main_weak.upgrade() {
                controller.borrow_mut().apply_suggested_settings(&win);
            }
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

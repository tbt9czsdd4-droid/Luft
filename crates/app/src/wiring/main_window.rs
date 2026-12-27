//! Main window callbacks and its close request.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use luft::{
    Action, AnimationPolicy, BatchLimitKind, ClosePrompt, ENGINE_REPAINT_INTERVAL,
    GameAnalysisForm, KeyChord, LineHover, Modifiers, PointerMoveUpdate, direction_from_index,
    promotion_role_from_index, sides_from_index,
};
use luft_core::{Color, Nag};
use slint::private_unstable_api::re_exports::WindowInner;
use slint::{CloseRequestResponse, ComponentHandle, Timer};

use super::{Context, Wire};
use crate::UiController;
use crate::controller::slint_text_to_key;
use crate::ui::MainWindow;

pub(crate) fn wire_ui_callbacks(win: &MainWindow, controller: Rc<RefCell<UiController>>) {
    controller
        .borrow_mut()
        .attach_ui_host(win.as_weak(), Rc::downgrade(&controller));
    controller.borrow_mut().attach_engine_waker(win.as_weak());
    let wire = Wire::new(win, win, controller);

    {
        let wire = wire.clone();
        win.on_engine_output_ready(move || {
            let Some(win) = wire.win.upgrade() else {
                return;
            };
            if let Ok(mut ctrl) = wire.controller.try_borrow_mut() {
                ctrl.on_engine_output(&win, Instant::now());
                return;
            }
            // Re-entrant call: the waker stays silent until this wakeup is handled, so retry.
            let win_weak = wire.win.clone();
            Timer::single_shot(ENGINE_REPAINT_INTERVAL, move || {
                if let Some(win) = win_weak.upgrade() {
                    win.invoke_engine_output_ready();
                }
            });
        });
    }

    wire_board(win, &wire);
    wire_side_panel(win, &wire);
    wire_dialogs(win, &wire);
    wire_game_analysis(win, &wire);

    // --- Menu, keyboard, and window ---
    let win_weak = win.as_weak();
    win.on_any_popup_open(move || {
        win_weak.upgrade().is_some_and(|win| {
            let inner = WindowInner::from_pub(win.window());
            // Reading the counter makes Slint ask again when a popup opens or closes.
            inner.popups_generation();
            !inner.active_popups().is_empty()
        })
    });
    win.set_callbacks_ready(true);
    on!(wire, win.on_menu_action, |cx, id| {
        if let Some(action) = cx.ctrl.menu_action(&id) {
            cx.dispatch(action);
            // Choosing an entry flips its check mark, even if the action was refused.
            cx.ctrl.sync_menu(cx.main);
        }
    });
    on!(
        wire,
        win.on_key_pressed_event,
        |cx, text, ctrl, meta, alt, shift, text_input_focused| {
            let Some(key) = slint_text_to_key(&text, ctrl || meta) else {
                return false;
            };
            let chord = KeyChord::new(Modifiers::from_host_raw(ctrl, meta, alt, shift), key);
            let Some(action) = cx.ctrl.keymap.lookup(chord, text_input_focused).cloned() else {
                return false;
            };
            let allowed_in_modal = action == Action::CancelInteraction
                || (cx.ctrl.state.shortcut_help_open() && action == Action::ToggleShortcutHelp);
            if !cx.ctrl.state.modal_open() || allowed_in_modal {
                cx.dispatch(action);
            }
            true
        }
    );
    on!(wire, win.on_window_geometry_changed, |cx| {
        cx.ctrl.note_window_geometry_changed(cx.main);
    });
    on!(wire, win.on_side_panel_resized, |cx| {
        cx.ctrl.on_side_panel_resized(cx.main);
    });
    on!(wire, win.on_status_banner_dismissed, |cx| {
        cx.ctrl.clear_banner(cx.main);
    });
    on!(wire, win.on_status_banner_second_clicked, |cx| {
        cx.ctrl.handle_banner_action(cx.main, 1);
    });
    on!(wire, win.on_status_banner_action_clicked, |cx| {
        cx.ctrl.handle_banner_action(cx.main, 0);
    });
}

type MainContext<'a> = Context<'a, MainWindow>;

fn wire_board(win: &MainWindow, wire: &Wire<MainWindow>) {
    on!(wire, win.on_board_left_down, |cx, nx, ny, plain_click| {
        let ctrl = &mut *cx.ctrl;
        let effects =
            ctrl.pointer
                .on_left_down(nx, ny, plain_click, &mut ctrl.state, &ctrl.head_moves);
        ctrl.apply_effects(&effects, cx.main);
    });
    on!(wire, win.on_board_pointer_move, |cx, nx, ny| {
        let flipped = cx.ctrl.state.board_flipped();
        match cx.ctrl.pointer.on_pointer_move(nx, ny, flipped) {
            PointerMoveUpdate::None => {}
            PointerMoveUpdate::GhostOnly => cx.ctrl.sync_drag_ghost(cx.main),
            PointerMoveUpdate::BoardAndGhost => {
                if cx.ctrl.pointer.dragging_from().is_some() {
                    cx.ctrl.cancel_board_animation(cx.main, false);
                }
                cx.ctrl.sync_board(cx.main);
            }
            PointerMoveUpdate::DrawingsOnly => cx.ctrl.sync_user_drawings(cx.main),
        }
    });
    on!(wire, win.on_board_left_up, |cx, nx, ny| {
        let ctrl = &mut *cx.ctrl;
        let policy = if ctrl.pointer.dragging_from().is_some() {
            AnimationPolicy::Snap
        } else {
            AnimationPolicy::AnimateSinglePly
        };
        let effects = ctrl.pointer.on_left_up(nx, ny, &mut ctrl.state);
        ctrl.apply_effects_with_policy(&effects, cx.main, policy);
    });
    on!(wire, win.on_board_left_cancel, |cx| {
        if cx.ctrl.pointer.on_cancel() {
            cx.ctrl.sync_board(cx.main);
        }
    });
    on!(
        wire,
        win.on_board_right_down,
        |cx, nx, ny, ctrl_mod, meta, alt, shift| {
            let ctrl = &mut *cx.ctrl;
            if ctrl
                .pointer
                .on_right_down(nx, ny, ctrl_mod, meta, alt, shift, &ctrl.state)
            {
                ctrl.sync_user_drawings(cx.main);
            }
        }
    );
    on!(wire, win.on_board_right_up, |cx, nx, ny| {
        let ctrl = &mut *cx.ctrl;
        let effects = ctrl.pointer.on_right_up(nx, ny, &mut ctrl.state);
        ctrl.apply_effects(&effects, cx.main);
    });
    on!(wire, win.on_board_right_cancel, |cx| {
        if cx.ctrl.pointer.on_right_cancel() {
            cx.ctrl.sync_user_drawings(cx.main);
        }
    });
    on!(wire, win.on_board_wheel_scrolled, |cx, delta_y| {
        cx.ctrl.handle_board_wheel_scroll(delta_y, cx.main);
    });
    on!(wire, win.on_promotion_chosen, |cx, role_index| {
        if let Some(role) = promotion_role_from_index(role_index) {
            cx.dispatch(Action::ChoosePromotion(role));
        }
    });
    on!(wire, win.on_promotion_cancelled, |cx| {
        cx.dispatch(Action::CancelInteraction);
    });
}

fn wire_side_panel(win: &MainWindow, wire: &Wire<MainWindow>) {
    // --- Navigation, evaluation graph, and retry session ---
    on!(wire, win.on_nav_first, |cx| {
        cx.dispatch(Action::FirstMove);
    });
    on!(wire, win.on_nav_prev, |cx| cx.dispatch(Action::PrevMove));
    on!(wire, win.on_nav_next, |cx| cx.dispatch(Action::NextMove));
    on!(wire, win.on_nav_last, |cx| cx.dispatch(Action::LastMove));
    on!(wire, win.on_nav_flip, |cx| {
        cx.dispatch(Action::FlipBoard);
    });
    on!(wire, win.on_eval_graph_clicked, |cx, x_norm| {
        cx.ctrl.handle_eval_graph_click(x_norm, cx.main);
    });
    on!(wire, win.on_eval_graph_hovered, |cx, x_norm| {
        cx.ctrl.handle_eval_graph_hover(x_norm, cx.main);
    });
    on!(wire, win.on_eval_graph_unhovered, |cx| {
        cx.ctrl.handle_eval_graph_unhover(cx.main);
    });
    on!(wire, win.on_retry_requested, |cx, white| {
        let side = if white { Color::White } else { Color::Black };
        cx.dispatch(Action::RetryMistakes(side));
    });
    on!(wire, win.on_retry_continued, |cx| {
        cx.ctrl.continue_retry(cx.main);
    });
    on!(wire, win.on_retry_left, |cx| {
        cx.dispatch(Action::StopRetry);
    });

    // --- Moves and comments ---
    on!(wire, win.on_move_selected, |cx, raw_id| {
        if let Some(node_id) = cx.ctrl.move_list.resolve_raw_id(raw_id) {
            cx.dispatch(Action::SelectNode(node_id));
        }
    });
    on!(wire, win.on_comment_edited, |cx, text| {
        cx.dispatch(Action::SetComment(text.into()));
    });
    on!(wire, win.on_move_nag_toggled, |cx, code| {
        let nag = u8::try_from(code).ok().map(Nag);
        if let Some(nag) = nag.filter(|nag| nag.is_move_assessment()) {
            cx.dispatch(Action::SetMoveNag(Some(nag)));
        }
    });
    on!(wire, win.on_move_context_menu_prepare, |cx, raw_id| {
        cx.ctrl.prepare_move_context_menu(raw_id, cx.main);
    });
    on!(wire, win.on_move_context_action, |cx, raw_id, id| {
        cx.ctrl.handle_move_context_action(raw_id, &id, cx.main);
    });

    // --- Engine panel ---
    on!(wire, win.on_engine_configure_requested, |cx| {
        cx.ctrl.open_preferences_on_tab(Some(2));
    });
    on!(wire, win.on_engine_multipv_stepped, |cx, delta| {
        cx.dispatch(if delta >= 0 {
            Action::IncreaseMultiPv
        } else {
            Action::DecreaseMultiPv
        });
    });
    on!(wire, win.on_analysis_line_hovered, |cx, row, plies| {
        if let Some(hover) = line_hover(row, plies) {
            cx.ctrl.set_line_hover(Some(hover), cx.main);
        }
    });
    on!(wire, win.on_analysis_line_unhovered, |cx, row, plies| {
        // Moving between moves may report the new hover before the old one ends.
        let hover = line_hover(row, plies);
        if hover.is_some() && cx.ctrl.line_hover == hover {
            cx.ctrl.set_line_hover(None, cx.main);
        }
    });
    on!(wire, win.on_analysis_line_clicked, |cx, row, plies| {
        if let Some(LineHover { row, plies }) = line_hover(row, plies)
            && !cx.ctrl.state.modal_open()
        {
            cx.ctrl.play_shown_line(row, plies, cx.main);
        }
    });
    on!(wire, win.on_analysis_row_focus_clicked, |cx, row| {
        if let Ok(row) = usize::try_from(row)
            && !cx.ctrl.state.modal_open()
        {
            cx.ctrl.handle_analysis_row_focus_click(row, cx.main);
        }
    });
    on!(wire, win.on_analysis_row_exclude_clicked, |cx, row| {
        if let Ok(row) = usize::try_from(row)
            && !cx.ctrl.state.modal_open()
        {
            cx.ctrl.handle_analysis_row_exclude_click(row, cx.main);
        }
    });
    on!(wire, win.on_analysis_context_menu_prepare, |cx, row| {
        if let Ok(row) = usize::try_from(row) {
            cx.ctrl.prepare_analysis_context_menu(row, cx.main);
        }
    });
    on!(wire, win.on_analysis_context_action, |cx, uci, id| {
        if !cx.ctrl.state.modal_open() {
            cx.ctrl.handle_analysis_context_action(&uci, &id, cx.main);
        }
    });
    on!(wire, win.on_search_focus_clear_clicked, |cx| {
        if !cx.ctrl.state.modal_open() {
            cx.dispatch(Action::ClearSearchFocus);
        }
    });
    on!(wire, win.on_threat_clear_clicked, |cx| {
        if !cx.ctrl.state.modal_open() {
            cx.dispatch(Action::ClearThreat);
        }
    });
}

fn line_hover(row: i32, plies: i32) -> Option<LineHover> {
    Some(LineHover {
        row: usize::try_from(row).ok()?,
        plies: usize::try_from(plies).ok()?,
    })
}

fn wire_dialogs(win: &MainWindow, wire: &Wire<MainWindow>) {
    // --- Game picker ---
    on!(wire, win.on_game_picker_requested, |cx| {
        cx.dispatch(Action::OpenGamePicker);
    });
    on!(wire, win.on_game_picker_selected, |cx, index| {
        if let Ok(index) = usize::try_from(index) {
            cx.dispatch(Action::SelectGame(index));
        }
    });
    on!(wire, win.on_game_picker_filter_changed, |cx, filter| {
        cx.ctrl.filter_game_picker(&filter, cx.main);
    });
    on!(wire, win.on_game_picker_selection_moved, |cx, rows| {
        cx.ctrl.move_game_picker_selection(rows, cx.main);
    });
    on!(wire, win.on_game_picker_accepted, |cx| {
        cx.ctrl.accept_game_picker_selection(cx.main);
    });
    on!(wire, win.on_game_picker_closed, |cx| {
        cx.dispatch(Action::CloseGamePicker);
    });

    // --- Import from Link (M8.3) ---
    on!(wire, win.on_link_import_url_changed, |cx, text| {
        cx.ctrl.link_import_url_text = text.into();
        cx.ctrl.link_import_error.clear();
        cx.ctrl.sync_link_import_dialog_fields(cx.main);
    });
    on!(wire, win.on_link_import_paste_requested, |cx| {
        let ctrl = &mut *cx.ctrl;
        match ctrl.clipboard.get_text() {
            Ok(Some(text)) => {
                ctrl.link_import_url_text = text.trim().to_owned();
                ctrl.link_import_error.clear();
            }
            Ok(None) => {
                ctrl.link_import_error = "Clipboard is empty or does not contain text".to_owned();
            }
            Err(err) => {
                eprintln!("luft: {err:#}");
                ctrl.link_import_error = "Failed to read system clipboard".to_owned();
            }
        }
        ctrl.sync_link_import_dialog_fields(cx.main);
    });
    on!(wire, win.on_link_import_submitted, |cx| {
        let raw = cx.ctrl.link_import_url_text.clone();
        cx.dispatch(Action::ImportLink(raw));
    });
    on!(wire, win.on_link_import_closed, |cx| {
        cx.dispatch(Action::CloseLinkImport);
    });
    on!(wire, win.on_link_import_cancelled, |cx| {
        cx.dispatch(Action::CancelLinkImport);
    });

    // --- Shortcut help and About ---
    on!(wire, win.on_shortcut_help_closed, |cx| {
        close_shortcut_help(cx)
    });
    on!(wire, win.on_shortcut_help_open_preferences, |cx| {
        close_shortcut_help(cx);
        cx.ctrl.open_preferences_on_tab(Some(4));
    });
    on!(wire, win.on_about_closed, |cx| {
        cx.dispatch(Action::CloseAbout);
    });
    on!(wire, win.on_about_copy_repository, |cx| {
        let notice = cx.copy(env!("CARGO_PKG_REPOSITORY"), "Copied repository URL");
        cx.main.set_about_notice(notice);
    });
    on!(wire, win.on_about_copy_config_path, |cx| {
        let path = cx.ctrl.config.path().to_string_lossy().into_owned();
        let notice = cx.copy(&path, "Copied config file path");
        cx.main.set_about_notice(notice);
    });

    // --- Unsaved changes ---
    on!(wire, win.on_close_prompt_primary, |cx| {
        match cx.ctrl.state.close_prompt() {
            Some(ClosePrompt::UnsavedGame) => cx.dispatch(Action::SaveAndClose),
            Some(ClosePrompt::UnsavedReplacedGames) => cx.dispatch(Action::ReturnToUnsavedGame),
            Some(ClosePrompt::Saving) | None => {}
        }
    });
    on!(wire, win.on_close_prompt_discarded, |cx| {
        cx.dispatch(Action::DiscardAndClose);
    });
    on!(wire, win.on_close_prompt_cancelled, |cx| {
        cx.dispatch(Action::CancelClose);
    });
}

fn close_shortcut_help(cx: &mut MainContext<'_>) {
    if cx.ctrl.state.shortcut_help_open() {
        cx.dispatch(Action::CancelInteraction);
    }
}

/// Whole-game analysis: its dialog and the progress of a running batch (M7.3).
fn wire_game_analysis(win: &MainWindow, wire: &Wire<MainWindow>) {
    on!(wire, win.on_game_analysis_closed, |cx| {
        cx.dispatch(Action::CloseGameAnalysis);
    });
    on!(wire, win.on_game_analysis_engine_selected, |cx, id| {
        let profile = cx.ctrl.config.config().engine_by_id(&id);
        let known_kind = profile.and_then(|p| cx.ctrl.known_kind_for_profile(p));
        cx.ctrl
            .game_analysis_form
            .select_engine(id.to_string(), known_kind);
        cx.ctrl.sync_game_analysis_dialog(cx.main, true);
    });
    on!(wire, win.on_game_analysis_limit_kind_selected, |cx, i| {
        if let Some(kind) = BatchLimitKind::from_index(i) {
            edit_form(cx, |form| form.limit_kind = kind);
        }
    });
    on!(wire, win.on_game_analysis_limit_text_changed, |cx, text| {
        edit_form(cx, |form| form.set_active_limit_text(text.into()));
    });
    on!(wire, win.on_game_analysis_limit_preset_selected, |cx, i| {
        if let Ok(index) = usize::try_from(i) {
            edit_form(cx, |form| form.select_limit_preset(index));
        }
    });
    on!(wire, win.on_game_analysis_sides_selected, |cx, i| {
        if let Some(sides) = sides_from_index(i) {
            edit_form(cx, |form| form.sides = sides);
        }
    });
    on!(wire, win.on_game_analysis_full_game_changed, |cx, on| {
        edit_form(cx, |form| form.full_game = on);
    });
    on!(wire, win.on_game_analysis_start_move_changed, |cx, text| {
        edit_form(cx, |form| form.start_move_text = text.into());
    });
    on!(wire, win.on_game_analysis_end_move_changed, |cx, text| {
        edit_form(cx, |form| form.end_move_text = text.into());
    });
    on!(wire, win.on_game_analysis_direction_selected, |cx, i| {
        if let Some(direction) = direction_from_index(i) {
            edit_form(cx, |form| form.direction = direction);
        }
    });
    on!(wire, win.on_game_analysis_follow_toggled, |cx, on| {
        edit_form(cx, |form| form.follow_board = on);
    });
    on!(wire, win.on_game_analysis_emit_eval_toggled, |cx, on| {
        edit_form(cx, |form| form.emit_eval = on);
    });
    on!(wire, win.on_game_analysis_emit_nags_toggled, |cx, on| {
        edit_form(cx, |form| form.emit_nags = on);
    });
    on!(wire, win.on_game_analysis_emit_notes_toggled, |cx, on| {
        edit_form(cx, |form| form.emit_notes = on);
    });
    on!(
        wire,
        win.on_game_analysis_emit_variations_toggled,
        |cx, on| {
            edit_form(cx, |form| form.emit_variations = on);
        }
    );
    on!(wire, win.on_game_analysis_open_preferences, |cx| {
        cx.dispatch(Action::CloseGameAnalysis);
        cx.dispatch(Action::OpenPreferences);
    });
    on!(wire, win.on_game_analysis_start_requested, |cx| {
        cx.ctrl.start_game_analysis(cx.main);
    });
    on!(wire, win.on_batch_cancel_requested, |cx| {
        cx.dispatch(Action::CancelGameAnalysis);
    });
    on!(wire, win.on_batch_follow_toggled, |cx| {
        let ctrl = &mut *cx.ctrl;
        let follow_node = ctrl.active_batch.as_mut().and_then(|batch| {
            batch.follow_board = !batch.follow_board;
            batch.progress.current_node.filter(|_| batch.follow_board)
        });
        if let Some(node) = follow_node
            && ctrl.state.follow_batch_node(node)
        {
            let policy = if ctrl.preview.is_some() {
                AnimationPolicy::Snap
            } else {
                AnimationPolicy::AnimateSinglePly
            };
            ctrl.line_hover = None;
            ctrl.preview = None;
            ctrl.reconcile_board_animation(cx.main, policy, Instant::now());
            ctrl.sync_board(cx.main);
            ctrl.sync_move_list(cx.main);
            ctrl.sync_menu(cx.main);
            ctrl.sync_analysis_view(cx.main);
            ctrl.sync_engine_arrows(cx.main);
            ctrl.sync_eval_bar(cx.main);
        }
        ctrl.sync_batch_progress(cx.main);
    });
}

fn edit_form(cx: &mut MainContext<'_>, edit: impl FnOnce(&mut GameAnalysisForm)) {
    edit(&mut cx.ctrl.game_analysis_form);
    cx.ctrl.sync_game_analysis_dialog(cx.main, false);
}

/// Route closing the main window through [`Action::RequestClose`], which may ask about unsaved
/// changes and waits for a running save.
pub(crate) fn wire_main_window_close(
    main_window: &MainWindow,
    controller: Rc<RefCell<UiController>>,
) {
    let wire = Wire::new(main_window, main_window, controller);
    main_window.window().on_close_requested(move || {
        wire.run(|cx| {
            // Hides the window itself (`Effect::CloseWindow`) as soon as nothing is left to wait for.
            let save_in_flight = cx.ctrl.file_io.save_in_flight();
            cx.ctrl.state.set_save_in_flight(save_in_flight);
            cx.dispatch(Action::RequestClose);
            CloseRequestResponse::KeepWindowShown
        })
    });
}

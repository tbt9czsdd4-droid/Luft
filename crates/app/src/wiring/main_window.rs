//! Main window callbacks and its close request.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use luft::{
    Action, AnimationPolicy, BatchLimitKind, ClosePrompt, ENGINE_REPAINT_INTERVAL, KeyChord,
    LineHover, MenuCommand, Modifiers, PointerMoveUpdate, direction_from_index,
    promotion_role_from_index, sides_from_index,
};
use luft_core::{Color, Nag};
use slint::{ComponentHandle, SharedString, Timer};

use crate::UiController;
use crate::controller::{ENGINE_MENU_PREFIX, slint_text_to_key};
use crate::ui::MainWindow;

pub(crate) fn wire_ui_callbacks(window: &MainWindow, controller: Rc<RefCell<UiController>>) {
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
        window.on_retry_requested(move |white| {
            if let Some(win) = win_weak.upgrade() {
                let side = if white { Color::White } else { Color::Black };
                controller
                    .borrow_mut()
                    .dispatch(&win, Action::RetryMistakes(side));
            }
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_retry_continued(move || {
            if let Some(win) = win_weak.upgrade() {
                controller.borrow_mut().continue_retry(&win);
            }
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_retry_left(move || {
            if let Some(win) = win_weak.upgrade() {
                controller.borrow_mut().dispatch(&win, Action::StopRetry);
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
        window.on_game_picker_filter_changed(move |filter| {
            if let Some(win) = win_weak.upgrade() {
                controller
                    .borrow_mut()
                    .filter_game_picker(filter.as_str(), &win);
            }
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_game_picker_selection_moved(move |rows| {
            if let Some(win) = win_weak.upgrade() {
                controller
                    .borrow_mut()
                    .move_game_picker_selection(rows, &win);
            }
        });
    }

    {
        let win_weak = window.as_weak();
        let controller = Rc::clone(&controller);
        window.on_game_picker_accepted(move || {
            if let Some(win) = win_weak.upgrade() {
                controller.borrow_mut().accept_game_picker_selection(&win);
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
        window.on_side_panel_resized(move || {
            if let Some(win) = win_weak.upgrade() {
                controller.borrow_mut().on_side_panel_resized(&win);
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

/// Route closing the main window through [`Action::RequestClose`], which may ask about unsaved
/// changes and waits for a running save.
pub(crate) fn wire_main_window_close(
    main_window: &MainWindow,
    controller: Rc<RefCell<UiController>>,
) {
    let main_weak = main_window.as_weak();
    main_window.window().on_close_requested(move || {
        let Some(main_win) = main_weak.upgrade() else {
            return slint::CloseRequestResponse::HideWindow;
        };
        // Hides the window itself (`Effect::CloseWindow`) as soon as nothing is left to wait for.
        let mut ctrl = controller.borrow_mut();
        let save_in_flight = ctrl.file_io.save_in_flight();
        ctrl.state.set_save_in_flight(save_in_flight);
        ctrl.dispatch(&main_win, Action::RequestClose);
        slint::CloseRequestResponse::KeepWindowShown
    });
}

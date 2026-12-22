//! Board Editor window callbacks.

use std::cell::RefCell;
use std::rc::Rc;

use luft::{EditorTool, Modifiers, piece_from_asset_code};
use luft_core::{CastlingMode, Color};
use slint::ComponentHandle;

use crate::UiController;
use crate::ui::{BoardEditorWindow, MainWindow};

#[cfg(test)]
pub(crate) fn wire_board_editor_callbacks(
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

pub(crate) fn wire_board_editor_callbacks_borrowed(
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

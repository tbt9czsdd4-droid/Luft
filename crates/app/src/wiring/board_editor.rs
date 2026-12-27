//! Board Editor window callbacks.

use std::cell::RefCell;
use std::rc::Rc;

use luft::{EditorPointerUpdate, EditorTool, Modifiers, piece_from_asset_code};
use luft_core::{CastlingMode, Color};
use slint::{CloseRequestResponse, ComponentHandle};

use super::{Context, Wire};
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
    win: &BoardEditorWindow,
    ctrl: &mut UiController,
    controller: Rc<RefCell<UiController>>,
) {
    ctrl.set_board_editor_window(win);
    let wire = Wire::new(main_window, win, controller);

    // --- Pieces and tools ---
    on!(wire, win.on_palette_pointer_down, |cx, code, nx, ny| {
        if let Some(piece) = piece_from_asset_code(&code) {
            cx.ctrl
                .board_editor_state
                .palette_pointer_down(piece, nx, ny);
            cx.ctrl.sync_board_editor_tools(cx.win);
        }
    });
    on!(wire, win.on_board_left_down, |cx, nx, ny| {
        if cx.ctrl.board_editor_state.board_left_down(nx, ny) {
            cx.ctrl.sync_board_editor_board(cx.win);
            cx.ctrl.sync_board_editor_metadata(cx.win);
            cx.ctrl.sync_board_editor_vision(cx.win);
        }
    });
    on!(wire, win.on_board_right_down, |cx, nx, ny| {
        let update = cx.ctrl.board_editor_state.board_right_down(nx, ny);
        show_pointer_update(cx, update);
    });
    on!(wire, win.on_pointer_move, |cx, nx, ny| {
        let update = cx.ctrl.board_editor_state.pointer_move(nx, ny);
        show_pointer_update(cx, update);
    });
    on!(wire, win.on_pointer_up, |cx, nx, ny| {
        let update = cx.ctrl.board_editor_state.pointer_up(nx, ny);
        show_pointer_update(cx, update);
    });
    on!(wire, win.on_pointer_cancel, |cx| {
        let update = cx.ctrl.board_editor_state.pointer_cancel();
        show_pointer_update(cx, update);
    });
    on!(wire, win.on_select_pointer_tool, |cx| {
        select_tool(cx, EditorTool::Pointer);
    });
    on!(wire, win.on_select_trash_tool, |cx| {
        select_tool(cx, EditorTool::Trash);
    });

    // --- Whole board ---
    on!(wire, win.on_start_position_requested, |cx| {
        cx.ctrl.board_editor_state.reset_startpos();
        show_other_position(cx);
    });
    on!(wire, win.on_clear_board_requested, |cx| {
        cx.ctrl.board_editor_state.clear_board();
        show_other_position(cx);
    });
    on!(wire, win.on_current_board_requested, |cx| {
        let current = cx.ctrl.state.current_position().clone();
        cx.ctrl.board_editor_state.load_position(&current);
        show_other_position(cx);
    });
    on!(wire, win.on_random_chess960_requested, |cx| {
        cx.ctrl.board_editor_state.load_random_chess960();
        show_other_position(cx);
    });
    on!(wire, win.on_flip_requested, |cx| {
        cx.ctrl.board_editor_state.flip();
        cx.ctrl.sync_board_editor_board(cx.win);
        cx.ctrl.sync_board_editor_tools(cx.win);
        cx.ctrl.sync_board_editor_drag(cx.win);
    });
    on!(wire, win.on_rotate_180_requested, |cx| {
        cx.ctrl.board_editor_state.rotate_180();
        cx.ctrl.sync_board_editor_tools(cx.win);
        show_board(cx);
    });

    // --- Side to move, castling, counters, and FEN ---
    on!(wire, win.on_turn_changed, |cx, is_white| {
        let turn = if is_white { Color::White } else { Color::Black };
        cx.ctrl.board_editor_state.set_turn(turn);
        show_metadata(cx);
        cx.ctrl.sync_board_editor_vision(cx.win);
    });
    on!(wire, win.on_castling_mode_changed, |cx, on| {
        cx.ctrl.board_editor_state.set_castling_mode(if on {
            CastlingMode::Chess960
        } else {
            CastlingMode::Standard
        });
        show_metadata(cx);
    });
    on!(wire, win.on_castling_toggled, |cx, white, rook, on| {
        cx.ctrl
            .board_editor_state
            .set_castling_right_by_name(white, &rook, on);
        show_metadata(cx);
    });
    on!(wire, win.on_ep_selected, |cx, choice| {
        cx.ctrl.board_editor_state.set_ep_choice(&choice);
        show_metadata(cx);
    });
    on!(wire, win.on_halfmoves_stepped, |cx, delta| {
        cx.ctrl.board_editor_state.step_halfmoves(delta);
        show_metadata(cx);
    });
    on!(wire, win.on_halfmoves_edited, |cx, text| {
        cx.ctrl.board_editor_state.set_halfmoves_input(&text);
        show_metadata(cx);
    });
    on!(wire, win.on_halfmoves_committed, |cx| {
        cx.ctrl.board_editor_state.commit_halfmoves_input();
        show_metadata(cx);
    });
    on!(wire, win.on_fullmoves_stepped, |cx, delta| {
        cx.ctrl.board_editor_state.step_fullmoves(delta);
        show_metadata(cx);
    });
    on!(wire, win.on_fullmoves_edited, |cx, text| {
        cx.ctrl.board_editor_state.set_fullmoves_input(&text);
        show_metadata(cx);
    });
    on!(wire, win.on_fullmoves_committed, |cx| {
        cx.ctrl.board_editor_state.commit_fullmoves_input();
        show_metadata(cx);
    });
    on!(wire, win.on_sp_edited, |cx, text| {
        let board_changed = cx.ctrl.board_editor_state.set_chess960_sp_input(&text);
        show_typed_position(cx, board_changed);
    });
    on!(wire, win.on_sp_committed, |cx| {
        cx.ctrl.board_editor_state.commit_chess960_sp_input();
        show_metadata(cx);
    });
    on!(wire, win.on_fen_edited, |cx, text| {
        let board_changed = cx.ctrl.board_editor_state.set_fen_input(&text);
        show_typed_position(cx, board_changed);
    });
    on!(wire, win.on_fen_committed, |cx| {
        cx.ctrl.board_editor_state.commit_fen_input();
        show_metadata(cx);
    });
    on!(wire, win.on_copy_fen_requested, |cx| {
        cx.ctrl.copy_board_editor_fen(cx.win);
    });

    // --- Crop of a recognized image ---
    on!(wire, win.on_adjust_crop_requested, |cx| {
        if cx.ctrl.board_editor_state.open_crop_overlay() {
            cx.ctrl.refresh_board_editor_vision_images();
            cx.ctrl.sync_board_editor_drag(cx.win);
            cx.ctrl.sync_board_editor_vision(cx.win);
        }
    });
    on!(wire, win.on_crop_pointer_down, |cx, nx, ny| {
        if cx.ctrl.board_editor_state.crop_pointer_down(nx, ny) {
            cx.ctrl.sync_board_editor_vision(cx.win);
        }
    });
    on!(wire, win.on_crop_pointer_move, |cx, nx, ny| {
        if cx.ctrl.board_editor_state.crop_pointer_move(nx, ny) {
            cx.ctrl.sync_board_editor_vision(cx.win);
        }
    });
    on!(wire, win.on_crop_pointer_up, |cx, nx, ny| {
        if cx.ctrl.board_editor_state.crop_pointer_up(nx, ny) {
            cx.ctrl.sync_board_editor_vision(cx.win);
        }
    });
    on!(wire, win.on_crop_pointer_cancel, |cx| {
        if cx.ctrl.board_editor_state.crop_pointer_cancel() {
            cx.ctrl.sync_board_editor_vision(cx.win);
        }
    });
    on!(wire, win.on_crop_recognize_requested, |cx| {
        cx.ctrl.submit_board_editor_crop(cx.main, cx.win);
    });
    on!(wire, win.on_crop_cancel_requested, |cx| {
        let _ = cx.ctrl.board_editor_state.crop_pointer_cancel();
        cx.ctrl.board_editor_state.close_crop_overlay();
        cx.ctrl.sync_board_editor_vision(cx.win);
    });

    // --- Window ---
    on!(wire, win.on_load_position_requested, |cx| {
        cx.ctrl.commit_board_editor(cx.main, cx.win, false);
    });
    on!(wire, win.on_load_and_analyze_requested, |cx| {
        cx.ctrl.commit_board_editor(cx.main, cx.win, true);
    });
    on!(
        wire,
        win.on_editor_key_pressed,
        |cx, text, control, meta, alt, shift, text_focused| {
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
            cx.ctrl.handle_board_editor_key(
                cx.main,
                cx.win,
                &text,
                mods,
                control || meta,
                text_focused,
            )
        }
    );
    on!(wire, win.on_close_requested, |cx| {
        cx.ctrl.close_board_editor(cx.win);
    });
    win.window().on_close_requested(move || {
        wire.run(|cx| {
            let ctrl = &mut *cx.ctrl;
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
            CloseRequestResponse::HideWindow
        })
    });
}

type EditorContext<'a> = Context<'a, BoardEditorWindow>;

fn select_tool(cx: &mut EditorContext<'_>, tool: EditorTool) {
    cx.ctrl.board_editor_state.select_tool(tool);
    cx.ctrl.sync_board_editor_tools(cx.win);
    cx.ctrl.sync_board_editor_drag(cx.win);
}

/// Shows everything but the pieces: side to move, castling, counters, FEN, and messages.
fn show_metadata(cx: &mut EditorContext<'_>) {
    cx.ctrl.sync_board_editor_metadata(cx.win);
}

fn show_board(cx: &mut EditorContext<'_>) {
    cx.ctrl.sync_board_editor_board(cx.win);
    cx.ctrl.sync_board_editor_drag(cx.win);
    cx.ctrl.sync_board_editor_metadata(cx.win);
    cx.ctrl.sync_board_editor_vision(cx.win);
}

/// Shows a position that does not come from the recognized image, if there was one.
fn show_other_position(cx: &mut EditorContext<'_>) {
    cx.ctrl.refresh_board_editor_vision_images();
    show_board(cx);
}

/// After typing: text that is not a position yet leaves the board as it is.
fn show_typed_position(cx: &mut EditorContext<'_>, board_changed: bool) {
    if board_changed {
        show_other_position(cx);
    } else {
        show_metadata(cx);
    }
}

fn show_pointer_update(cx: &mut EditorContext<'_>, update: EditorPointerUpdate) {
    if update.board_changed {
        cx.ctrl.sync_board_editor_board(cx.win);
    }
    if update.ghost_changed {
        cx.ctrl.sync_board_editor_drag(cx.win);
    }
    if update.metadata_changed {
        cx.ctrl.sync_board_editor_metadata(cx.win);
        cx.ctrl.sync_board_editor_vision(cx.win);
    }
}

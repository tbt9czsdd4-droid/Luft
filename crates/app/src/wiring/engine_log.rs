//! Engine I/O log window callbacks.

use std::cell::RefCell;
use std::rc::Rc;

use luft::{Action, EngineLogFilter};
use slint::{CloseRequestResponse, ComponentHandle, SharedString};

use super::{Context, Wire};
use crate::UiController;
use crate::ui::{EngineLogWindow, MainWindow};

#[cfg(test)]
pub(crate) fn wire_engine_log_callbacks(
    main_window: &MainWindow,
    log_window: &EngineLogWindow,
    controller: Rc<RefCell<UiController>>,
) {
    let mut ctrl = controller.borrow_mut();
    wire_engine_log_callbacks_borrowed(main_window, log_window, &mut ctrl, Rc::clone(&controller));
}

pub(crate) fn wire_engine_log_callbacks_borrowed(
    main_window: &MainWindow,
    win: &EngineLogWindow,
    ctrl: &mut UiController,
    controller: Rc<RefCell<UiController>>,
) {
    ctrl.set_engine_log_window(win);
    let wire = Wire::new(main_window, win, controller);

    on!(wire, win.on_capture_toggled, |cx| {
        cx.dispatch(Action::ToggleEngineIoLog);
    });
    on!(wire, win.on_filter_selected, |cx, index| {
        if let Some(filter) = EngineLogFilter::from_index(index) {
            cx.ctrl.engine_io_log.filter = filter;
            show_other_rows(cx);
        }
    });
    on!(wire, win.on_hide_info_toggled, |cx| {
        cx.ctrl.engine_io_log.hide_info ^= true;
        show_other_rows(cx);
    });
    on!(wire, win.on_clear_requested, |cx| {
        cx.ctrl.engine_io_log.clear();
        show_other_rows(cx);
    });
    on!(wire, win.on_auto_scroll_toggled, |cx| {
        let auto_scroll = !cx.ctrl.engine_io_log.auto_scroll;
        cx.ctrl.engine_io_log.auto_scroll = auto_scroll;
        cx.ctrl
            .populate_engine_log_window(cx.win, false, auto_scroll);
    });

    on!(wire, win.on_copy_requested, |cx| {
        let text = cx.ctrl.engine_io_log.export_filtered_text();
        let notice = match cx.ctrl.engine_io_log.filtered_entries().count() {
            0 => "Nothing to copy".into(),
            count => cx.copy(&text, &format!("Copied {count} lines")),
        };
        cx.win.set_copy_notice(notice);
    });
    on!(wire, win.on_copy_line_requested, |cx, line| {
        let notice = cx.copy(&line, "Copied line");
        cx.win.set_copy_notice(notice);
    });

    on!(wire, win.on_close_requested, |cx| {
        cx.ctrl.engine_log_visible = false;
        let _ = cx.win.hide();
    });
    win.window().on_close_requested(move || {
        wire.run(|cx| {
            cx.ctrl.engine_log_visible = false;
            CloseRequestResponse::HideWindow
        })
    });
}

/// Refreshes the list after a change of its filter or contents.
fn show_other_rows(cx: &mut Context<'_, EngineLogWindow>) {
    cx.win.set_copy_notice(SharedString::new());
    cx.ctrl.populate_engine_log_window(cx.win, false, false);
}

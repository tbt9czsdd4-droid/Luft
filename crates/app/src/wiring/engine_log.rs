//! Engine I/O log window callbacks.

use std::cell::RefCell;
use std::rc::Rc;

use luft::{Action, EngineLogFilter};
use slint::{ComponentHandle, SharedString};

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

//! Engine I/O log window.

use luft::{Action, MAX_VISIBLE_LOG_ROWS};
use slint::{ComponentHandle, Model, ModelRc, SharedString};

use crate::ui::{EngineLogRow, EngineLogWindow, MainWindow};
use crate::wiring::wire_engine_log_callbacks_borrowed;
use crate::{BatchBackend, UiController};

impl UiController {
    pub(crate) fn set_engine_log_window(&mut self, log_win: &EngineLogWindow) {
        log_win.set_rows(ModelRc::from(self.engine_log_rows_model.clone()));
        self.engine_log_window = Some(log_win.as_weak());
    }

    pub(super) fn sync_engine_io_logging(&mut self, window: &MainWindow) {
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

    pub(super) fn open_engine_log_window(&mut self, window: &MainWindow) {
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

    pub(crate) fn sync_engine_log_window(&mut self, scroll_on_new_rows: bool) {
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

    pub(crate) fn populate_engine_log_window(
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
}

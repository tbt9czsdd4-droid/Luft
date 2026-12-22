//! Connects Slint window callbacks to [`UiController`](crate::UiController), one module per window.

mod board_editor;
mod engine_log;
mod main_window;
mod preferences;

pub(crate) use board_editor::wire_board_editor_callbacks_borrowed;
pub(crate) use engine_log::wire_engine_log_callbacks_borrowed;
pub(crate) use main_window::{wire_main_window_close, wire_ui_callbacks};
pub(crate) use preferences::wire_preferences_callbacks_borrowed;

#[cfg(test)]
pub(crate) use {
    board_editor::wire_board_editor_callbacks, engine_log::wire_engine_log_callbacks,
    preferences::wire_preferences_callbacks,
};

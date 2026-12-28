//! Main window geometry, title, banners, and close prompt.

use std::rc::Weak;
use std::time::{Duration, Instant};

use luft::{
    Action, ClosePrompt, MAX_WINDOW_HEIGHT, MAX_WINDOW_WIDTH, MIN_WINDOW_HEIGHT, MIN_WINDOW_WIDTH,
    PreferenceUpdate, ReadPicture, WindowConfig, WindowLayout,
};
use slint::{ComponentHandle, SharedString, Timer, TimerMode};

use crate::ui::MainWindow;
use crate::{BannerAction, UiController};

/// Delay after the last window resize before persisting `[window]` to `config.toml`.
const WINDOW_GEOMETRY_SAVE_DEBOUNCE: Duration = Duration::from_millis(800);

/// How long a message stays that is neither an error nor has a button.
pub(crate) const BANNER_DURATION: Duration = Duration::from_secs(6);

impl UiController {
    fn read_window_geometry(&mut self, window: &MainWindow) -> Option<WindowConfig> {
        let slint_win = window.window();
        if slint_win.is_minimized() {
            return None;
        }
        let maximized = slint_win.is_maximized();
        let custom_panel_width = window.get_custom_panel_width().round();
        let panel_width = (custom_panel_width > 0.0).then_some(custom_panel_width as u32);
        let custom_bottom_height = window.get_custom_bottom_height().round();
        // Everything but the window's size and state.
        let saved = WindowConfig {
            panel_width,
            bottom_height: (custom_bottom_height > 0.0).then_some(custom_bottom_height as u32),
            ..self.config.config().window
        };
        let scale = slint_win.scale_factor();
        let scale = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        };
        let logical = slint_win.size().to_logical(scale);
        let raw_w = logical.width.round();
        let raw_h = logical.height.round();
        let valid_size = raw_w.is_finite()
            && raw_h.is_finite()
            && raw_w >= MIN_WINDOW_WIDTH as f32
            && raw_h >= MIN_WINDOW_HEIGHT as f32
            && raw_w <= MAX_WINDOW_WIDTH as f32
            && raw_h <= MAX_WINDOW_HEIGHT as f32;

        if !maximized {
            if !valid_size {
                // Some tiling compositors ignore the minimum size: keep the last valid one.
                return Some(saved);
            }
            let normal = (raw_w as u32, raw_h as u32);
            self.window_geometry_last_normal = Some(normal);
            return Some(WindowConfig {
                width: Some(normal.0),
                height: Some(normal.1),
                maximized: false,
                ..saved
            });
        }

        let (width, height) = self
            .window_geometry_last_normal
            .unwrap_or_else(|| self.config.config().window.effective_size());
        Some(WindowConfig {
            width: Some(width),
            height: Some(height),
            maximized: true,
            ..saved
        })
    }

    fn should_persist_window_geometry(&self, candidate: WindowConfig) -> bool {
        !self.config.broken_file_on_disk()
            && !candidate.effective_matches(&self.config.config().window)
    }

    pub(crate) fn note_window_geometry_changed(&mut self, window: &MainWindow) {
        let Some(current) = self.read_window_geometry(window) else {
            return;
        };
        if !self.should_persist_window_geometry(current) {
            self.window_geometry_pending = None;
            self.stop_window_geometry_timer();
            return;
        }
        self.window_geometry_pending = Some((current, Instant::now()));
        self.schedule_window_geometry_save();
    }

    pub(crate) fn flush_window_geometry_debounce(&mut self, window: &MainWindow) {
        if self.window_geometry_pending.is_none() {
            return;
        }
        self.save_window_geometry_now(window);
    }

    fn schedule_window_geometry_save(&mut self) {
        let Some(host) = self.ui_host.clone() else {
            return;
        };
        let win_weak = host.main_window;
        let ctrl_weak = host.controller;
        let timer = self
            .window_geometry_timer
            .get_or_insert_with(Timer::default);
        timer.start(
            TimerMode::SingleShot,
            WINDOW_GEOMETRY_SAVE_DEBOUNCE,
            move || {
                let Some(win) = win_weak.upgrade() else {
                    return;
                };
                let Some(ctrl_rc) = ctrl_weak.upgrade() else {
                    return;
                };
                if let Ok(mut ctrl) = ctrl_rc.try_borrow_mut() {
                    ctrl.flush_window_geometry_debounce(&win);
                }
            },
        );
    }

    pub(super) fn stop_window_geometry_timer(&mut self) {
        if let Some(timer) = &self.window_geometry_timer {
            timer.stop();
        }
    }

    pub(crate) fn save_window_geometry_now(&mut self, window: &MainWindow) {
        self.window_geometry_pending = None;
        self.stop_window_geometry_timer();
        if let Some(current) = self.read_window_geometry(window)
            && self.should_persist_window_geometry(current)
        {
            let current = current.clamped();
            // The layout is no part of the geometry: it keeps the value that the file has.
            let _ = self.config.update(|config| {
                config.window = WindowConfig {
                    layout: config.window.layout,
                    ..current
                };
            });
        }
    }

    /// Shows the window in `layout` and saves the choice.
    pub(super) fn toggle_window_layout(&mut self, window: &MainWindow) {
        // Not the saved layout: if saving fails, the next press still switches back.
        let layout = if window.get_nibbler_layout() {
            WindowLayout::Classic
        } else {
            WindowLayout::Nibbler
        };
        self.persist_preference(&PreferenceUpdate::WindowLayout(layout), window);
    }

    pub(super) fn save_window_layout(
        &mut self,
        layout: WindowLayout,
        window: &MainWindow,
    ) -> anyhow::Result<()> {
        let nibbler = layout == WindowLayout::Nibbler;
        if self.state.retry().is_some() && window.get_nibbler_layout() != nibbler {
            // The scroll position from before the session belongs to the other layout.
            self.last_comment_node = None;
        }
        window.set_nibbler_layout(nibbler);
        self.sync_move_list_only(window);
        let saved = self.config.update(|config| config.window.layout = layout);
        // Also without a change: choosing the current layout has toggled its check mark.
        self.sync_menu(window);
        saved.map(drop)
    }

    pub(super) fn sync_about(&self, window: &MainWindow) {
        let open = self.state.about_open();
        let was_open = window.get_about_open();
        window.set_about_open(open);
        if open && !was_open {
            window.set_about_notice(SharedString::new());
        }
        window.set_about_version(SharedString::from(env!("CARGO_PKG_VERSION")));
        window.set_about_license(SharedString::from(env!("CARGO_PKG_LICENSE")));
        window.set_about_repository(SharedString::from(env!("CARGO_PKG_REPOSITORY")));
        window.set_about_config_path(SharedString::from(
            self.config.path().to_string_lossy().as_ref(),
        ));
    }

    pub(super) fn sync_close_prompt(&self, window: &MainWindow) {
        let Some(prompt) = self.state.close_prompt() else {
            window.set_close_prompt_open(false);
            return;
        };
        let replaced = self.state.unsaved_replaced_count();
        let file_name = self
            .state
            .store()
            .file_name()
            .map(|name| format!("“{name}”"));
        let (title, message, primary) = match prompt {
            ClosePrompt::UnsavedGame => {
                let mut message = format!(
                    "{} has unsaved changes.",
                    file_name.as_deref().unwrap_or("This game")
                );
                match replaced {
                    0 => {}
                    1 => message
                        .push_str(" So does a game you replaced earlier; Discard drops both."),
                    n => message.push_str(&format!(
                        " So do {n} games you replaced earlier; Discard drops them all."
                    )),
                }
                ("Save changes before closing?", message, "Save")
            }
            ClosePrompt::UnsavedReplacedGames => {
                let latest = self
                    .state
                    .latest_unsaved_replaced()
                    .and_then(|store| store.file_name());
                let message = match (replaced, latest) {
                    (0 | 1, Some(name)) => format!(
                        "“{name}” has unsaved changes from before you replaced it. Go back to save it?"
                    ),
                    (0 | 1, None) => {
                        "A game you replaced was never saved. Go back to save it?".to_owned()
                    }
                    (n, _) => format!(
                        "{n} games you replaced have unsaved changes. Go back to the latest one?"
                    ),
                };
                ("Close without saving a replaced game?", message, "Go Back")
            }
            ClosePrompt::Saving => (
                "Saving…",
                format!(
                    "Luft closes once {} is saved.",
                    file_name.as_deref().unwrap_or("this game")
                ),
                "",
            ),
        };
        window.set_close_prompt_title(SharedString::from(title));
        window.set_close_prompt_message(SharedString::from(message));
        window.set_close_prompt_primary_label(SharedString::from(primary));
        if !window.get_close_prompt_open() {
            window.set_close_prompt_open(true);
            // Take the focus from any text field, so Enter and Esc answer the prompt.
            window.invoke_focus_main_keys();
        }
    }

    /// Persist the window geometry and hide every window, which ends the event loop.
    pub(super) fn close_main_window(&mut self, window: &MainWindow) {
        self.save_window_geometry_now(window);
        self.stop_all_timers();
        if let Some(secondary) = self
            .ui_host
            .as_ref()
            .and_then(|host| host.secondary_windows.as_ref())
            .and_then(Weak::upgrade)
        {
            secondary.borrow().hide_all();
        }
        if let Err(err) = window.hide() {
            eprintln!("luft: failed to close the main window: {err}");
        }
    }

    pub(super) fn sync_window_title(&self, window: &MainWindow) {
        window.set_window_title(SharedString::from(self.state.window_title()));
        window.set_game_badge_label(SharedString::from(self.state.store().game_badge_label()));
    }

    /// Shows a message. An error stays until it is dismissed or replaced, anything else goes away
    /// by itself.
    pub(crate) fn set_banner(&mut self, window: &MainWindow, message: &str, is_error: bool) {
        self.show_banner(window, message, is_error, [None; 2]);
    }

    /// Shows a message with a button, which stays until it is dismissed or replaced.
    pub(crate) fn set_banner_with_action(
        &mut self,
        window: &MainWindow,
        message: &str,
        is_error: bool,
        action: BannerAction,
    ) {
        self.show_banner(window, message, is_error, [Some(action), None]);
    }

    /// Shows a message about the position just loaded from a picture, with buttons to check it.
    pub(super) fn show_picture_banner(&mut self, window: &MainWindow, message: &str) {
        let read = self.state.read_picture();
        let actions = match read.and_then(ReadPicture::other_side) {
            Some(side) => [
                Some(BannerAction::SwitchAssumedSide(side)),
                Some(BannerAction::ReviewReadPicture),
            ],
            None => [Some(BannerAction::ReviewReadPicture), None],
        };
        self.show_banner(window, message, false, actions);
    }

    pub(super) fn is_picture_banner(&self) -> bool {
        self.banner_actions
            .contains(&Some(BannerAction::ReviewReadPicture))
    }

    /// Adds a note to the message on display and keeps its buttons.
    pub(super) fn extend_banner(&mut self, window: &MainWindow, note: &str) {
        let text = format!("{} — {note}", window.get_status_banner_text());
        let is_error = window.get_status_banner_is_error();
        self.show_banner(window, &text, is_error, self.banner_actions);
    }

    pub(crate) fn clear_banner(&mut self, window: &MainWindow) {
        self.show_banner(window, "", false, [None; 2]);
    }

    fn show_banner(
        &mut self,
        window: &MainWindow,
        message: &str,
        is_error: bool,
        actions: [Option<BannerAction>; 2],
    ) {
        self.banner_actions = actions;
        let [label, second_label] = actions.map(|action| action.map_or("", BannerAction::label));
        window.set_status_banner_text(SharedString::from(message));
        window.set_status_banner_is_error(is_error);
        window.set_status_banner_action_label(SharedString::from(label));
        window.set_status_banner_second_label(SharedString::from(second_label));
        // The timer always belongs to the message on display.
        self.stop_banner_timer();
        if !message.is_empty() && !is_error && actions == [None; 2] {
            self.start_banner_timer();
        }
    }

    fn start_banner_timer(&mut self) {
        let Some(host) = self.ui_host.clone() else {
            return;
        };
        let timer = self.banner_timer.get_or_insert_with(Timer::default);
        timer.start(TimerMode::SingleShot, BANNER_DURATION, move || {
            if let Some(win) = host.main_window.upgrade()
                && let Some(ctrl) = host.controller.upgrade()
                && let Ok(mut ctrl) = ctrl.try_borrow_mut()
            {
                ctrl.clear_banner(&win);
            }
        });
    }

    pub(super) fn stop_banner_timer(&mut self) {
        if let Some(timer) = &self.banner_timer {
            timer.stop();
        }
    }

    /// Runs the first (0) or second (1) button of the message.
    pub(crate) fn handle_banner_action(&mut self, window: &MainWindow, button: usize) {
        let Some(action) = self.banner_actions.get(button).copied().flatten() else {
            return;
        };
        match action {
            BannerAction::OpenEnginesPreferences => {
                self.open_preferences_on_tab(Some(2));
            }
            BannerAction::OpenEngineIoLog => {
                self.dispatch(window, Action::OpenEngineIoLog);
            }
            BannerAction::AddFoundEngine(_) => self.accept_engine_offer(window),
            BannerAction::CancelImageRecognition => {
                self.dispatch(window, Action::CancelImageRecognition);
            }
            BannerAction::ReviewReadPicture => {
                self.dispatch(window, Action::ReviewReadPicture);
            }
            BannerAction::SwitchAssumedSide(_) => {
                self.dispatch(window, Action::SwitchAssumedSide);
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn is_banner_timer_running(&self) -> bool {
        self.banner_timer.as_ref().is_some_and(Timer::running)
    }

    #[cfg(test)]
    pub(crate) fn is_window_geometry_timer_running(&self) -> bool {
        self.window_geometry_timer
            .as_ref()
            .is_some_and(Timer::running)
    }
}

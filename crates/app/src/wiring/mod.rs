//! Connects Slint window callbacks to [`UiController`], one module per window.
//!
//! `on!` connects one callback; its body gets a [`Context`] and the callback's arguments:
//!
//! ```ignore
//! on!(wire, window.on_nav_next, |cx| cx.dispatch(Action::NextMove));
//! ```

use std::cell::RefCell;
use std::rc::Rc;

use luft::{Action, PreferenceUpdate};
use slint::{ComponentHandle, SharedString, Weak};

use crate::UiController;
use crate::ui::MainWindow;

/// Runs `$body` whenever `$window` sends `$callback`; see [`Wire::run`].
macro_rules! on {
    ($wire:ident, $window:ident.$callback:ident, |$cx:ident $(, $arg:ident)*| $body:expr) => {{
        let wire = $wire.clone();
        $window.$callback(move |$($arg),*| wire.run(|$cx| $body));
    }};
}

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

/// What the callbacks of window `W` need, held weakly so that no window keeps itself alive.
struct Wire<W: ComponentHandle> {
    main: Weak<MainWindow>,
    win: Weak<W>,
    controller: Rc<RefCell<UiController>>,
}

impl<W: ComponentHandle> Clone for Wire<W> {
    fn clone(&self) -> Self {
        Self {
            main: self.main.clone(),
            win: self.win.clone(),
            controller: Rc::clone(&self.controller),
        }
    }
}

impl<W: ComponentHandle + 'static> Wire<W> {
    fn new(main: &MainWindow, win: &W, controller: Rc<RefCell<UiController>>) -> Self {
        Self {
            main: main.as_weak(),
            win: win.as_weak(),
            controller,
        }
    }

    /// Calls `handle` with the controller borrowed. Does nothing once a window is gone.
    fn run<R: Default>(&self, handle: impl FnOnce(&mut Context<'_, W>) -> R) -> R {
        let (Some(main), Some(win)) = (self.main.upgrade(), self.win.upgrade()) else {
            return R::default();
        };
        handle(&mut Context {
            ctrl: &mut self.controller.borrow_mut(),
            main: &main,
            win: &win,
        })
    }
}

/// The controller, the main window, and the window whose callback is running.
struct Context<'a, W> {
    ctrl: &'a mut UiController,
    main: &'a MainWindow,
    win: &'a W,
}

impl<W> Context<'_, W> {
    fn dispatch(&mut self, action: Action) {
        self.ctrl.dispatch(self.main, action);
    }

    /// Changes a setting; `None` changes nothing.
    fn update(&mut self, update: impl Into<Option<PreferenceUpdate>>) {
        if let Some(update) = update.into() {
            self.dispatch(Action::UpdatePreference(update));
        }
    }

    /// Copies `text` and returns the notice to show: `copied`, or that it failed.
    fn copy(&mut self, text: &str, copied: &str) -> SharedString {
        match self.ctrl.clipboard.set_text(text) {
            Ok(()) => copied.into(),
            Err(err) => {
                eprintln!("luft: {err:#}");
                "Failed to copy to clipboard".into()
            }
        }
    }
}

/// Entry `index` of a list that Slint shows as options.
fn nth<T: Copy>(options: &[T], index: i32) -> Option<T> {
    options.get(usize::try_from(index).ok()?).copied()
}

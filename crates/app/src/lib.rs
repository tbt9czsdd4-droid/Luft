//! Headless application modules (`Action`, `AppState`, `Effect`, and `Keymap`) for Luft.
//!
//! Kept independent of Slint window creation so every state transition, tree edit,
//! navigation command, and keymap lookup is testable without opening a window.

pub mod action;
pub mod keymap;
pub mod state;

pub use action::Action;
pub use keymap::{Key, KeyBinding, KeyChord, Keymap, Modifiers, ShortcutScope};
pub use state::{AppState, Effect, PendingPromotion};

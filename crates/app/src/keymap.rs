//! Platform-neutral keyboard shortcuts and default navigation/board keymap.
//!
//! Maps [`KeyChord`]s to [`Action`]s while respecting `Ctrl` = `Cmd` on macOS
//! and suppressing text-editing / single-key shortcuts when a text input has focus.

use luft_core::Nag;

use crate::action::Action;

/// Normalized modifier flags (`primary` maps to `Ctrl` on Linux/Windows and `Cmd`/Meta on macOS).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Modifiers {
    pub primary: bool,
    pub alt: bool,
    pub shift: bool,
}

impl Modifiers {
    pub const NONE: Self = Self {
        primary: false,
        alt: false,
        shift: false,
    };
    pub const PRIMARY: Self = Self {
        primary: true,
        alt: false,
        shift: false,
    };
    pub const ALT: Self = Self {
        primary: false,
        alt: true,
        shift: false,
    };
    pub const SHIFT: Self = Self {
        primary: false,
        alt: false,
        shift: true,
    };
    pub const PRIMARY_SHIFT: Self = Self {
        primary: true,
        alt: false,
        shift: true,
    };

    pub const fn is_empty(self) -> bool {
        !self.primary && !self.alt && !self.shift
    }

    /// Normalize raw keyboard modifier flags, treating `meta` as `primary` on macOS
    /// and `ctrl` as `primary` on Linux/Windows.
    pub const fn from_raw(ctrl: bool, meta: bool, alt: bool, shift: bool, is_macos: bool) -> Self {
        Self {
            primary: if is_macos { meta } else { ctrl },
            alt,
            shift,
        }
    }

    /// Normalize raw keyboard modifier flags for the current host target OS.
    pub const fn from_host_raw(ctrl: bool, meta: bool, alt: bool, shift: bool) -> Self {
        Self::from_raw(ctrl, meta, alt, shift, cfg!(target_os = "macos"))
    }
}

/// Platform-neutral keyboard key identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Key {
    /// Printable character normalized to lowercase for ASCII letters (e.g. `'f'`, `'1'`, `','`).
    Char(char),
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    Backspace,
    Enter,
    Escape,
    Space,
    /// Function key (`1`..=`12`).
    F(u8),
}

impl Key {
    /// Construct a `Key::Char`, normalizing ASCII letters to lowercase.
    pub const fn char(ch: char) -> Self {
        Self::Char(ch.to_ascii_lowercase())
    }

    /// Human-readable key cap label (e.g. `"F"`, `"Left"`, `"Esc"`, `"F2"`).
    pub fn display_label(self) -> String {
        match self {
            Self::Char(ch) if ch.is_ascii_alphabetic() => ch.to_ascii_uppercase().to_string(),
            Self::Char(ch) => ch.to_string(),
            Self::Left => "Left".to_string(),
            Self::Right => "Right".to_string(),
            Self::Up => "Up".to_string(),
            Self::Down => "Down".to_string(),
            Self::Home => "Home".to_string(),
            Self::End => "End".to_string(),
            Self::Backspace => "Backspace".to_string(),
            Self::Enter => "Enter".to_string(),
            Self::Escape => "Esc".to_string(),
            Self::Space => "Space".to_string(),
            Self::F(n) => format!("F{n}"),
        }
    }
}

/// A key plus its normalized modifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct KeyChord {
    pub modifiers: Modifiers,
    pub key: Key,
}

impl KeyChord {
    pub const fn new(modifiers: Modifiers, key: Key) -> Self {
        Self { modifiers, key }
    }

    pub const fn unmodified(key: Key) -> Self {
        Self {
            modifiers: Modifiers::NONE,
            key,
        }
    }

    pub const fn primary(key: Key) -> Self {
        Self {
            modifiers: Modifiers::PRIMARY,
            key,
        }
    }

    pub const fn primary_shift(key: Key) -> Self {
        Self {
            modifiers: Modifiers::PRIMARY_SHIFT,
            key,
        }
    }

    pub const fn alt(key: Key) -> Self {
        Self {
            modifiers: Modifiers::ALT,
            key,
        }
    }

    /// Format this chord for menus, preferences, and cheat sheets (e.g. `"Ctrl+Up"` or `"Cmd+Up"`).
    pub fn display_label(self, is_macos: bool) -> String {
        let mut parts = Vec::with_capacity(4);
        if self.modifiers.primary {
            parts.push(if is_macos { "Cmd" } else { "Ctrl" }.to_string());
        }
        if self.modifiers.alt {
            parts.push("Alt".to_string());
        }
        if self.modifiers.shift {
            parts.push("Shift".to_string());
        }
        parts.push(self.key.display_label());
        parts.join("+")
    }
}

/// Context in which a shortcut is allowed to fire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ShortcutScope {
    /// Fires only when no text field has keyboard focus (single keys and text-editing chords).
    NoTextInput,
    /// Fires regardless of text field focus (e.g. `Esc`, `Ctrl+N`, `Ctrl+Up`, `Alt+1`–`Alt+6`).
    Global,
}

/// One shortcut entry binding a [`KeyChord`] to an [`Action`].
#[derive(Debug, Clone, PartialEq)]
pub struct KeyBinding {
    pub chord: KeyChord,
    pub action: Action,
    pub scope: ShortcutScope,
}

/// Lookup table mapping keyboard chords to [`Action`]s.
#[derive(Debug, Clone, PartialEq)]
pub struct Keymap {
    bindings: Vec<KeyBinding>,
}

impl Default for Keymap {
    fn default() -> Self {
        Self::default_navigation_and_board()
    }
}

impl Keymap {
    /// Default navigation, variation, board, and annotation shortcuts from `ROADMAP.md`.
    pub fn default_navigation_and_board() -> Self {
        use Action::*;
        use ShortcutScope::{Global, NoTextInput};

        let bindings = vec![
            // Tree navigation
            KeyBinding {
                chord: KeyChord::unmodified(Key::Left),
                action: PrevMove,
                scope: NoTextInput,
            },
            KeyBinding {
                chord: KeyChord::unmodified(Key::Right),
                action: NextMove,
                scope: NoTextInput,
            },
            KeyBinding {
                chord: KeyChord::unmodified(Key::Home),
                action: FirstMove,
                scope: NoTextInput,
            },
            KeyBinding {
                chord: KeyChord::unmodified(Key::End),
                action: LastMove,
                scope: NoTextInput,
            },
            KeyBinding {
                chord: KeyChord::unmodified(Key::Up),
                action: PrevVariation,
                scope: NoTextInput,
            },
            KeyBinding {
                chord: KeyChord::unmodified(Key::Down),
                action: NextVariation,
                scope: NoTextInput,
            },
            KeyBinding {
                chord: KeyChord::unmodified(Key::Backspace),
                action: VariationBranchPoint,
                scope: NoTextInput,
            },
            KeyBinding {
                chord: KeyChord::primary(Key::char('r')),
                action: ReturnToMainLine,
                scope: Global,
            },
            // Variation & tree edits
            KeyBinding {
                chord: KeyChord::primary(Key::Up),
                action: PromoteVariation,
                scope: Global,
            },
            KeyBinding {
                chord: KeyChord::primary(Key::char('l')),
                action: PromoteToMainLine,
                scope: Global,
            },
            KeyBinding {
                chord: KeyChord::primary(Key::Backspace),
                action: DeleteFromHere,
                scope: NoTextInput,
            },
            KeyBinding {
                chord: KeyChord::primary(Key::char('n')),
                action: NewGame,
                scope: Global,
            },
            KeyBinding {
                chord: KeyChord::primary(Key::char('o')),
                action: OpenPgn,
                scope: Global,
            },
            KeyBinding {
                chord: KeyChord::primary(Key::char('s')),
                action: SavePgn,
                scope: Global,
            },
            KeyBinding {
                chord: KeyChord::primary(Key::char('c')),
                action: CopyFen,
                scope: NoTextInput,
            },
            KeyBinding {
                chord: KeyChord::primary_shift(Key::char('c')),
                action: CopyPgn,
                scope: Global,
            },
            KeyBinding {
                chord: KeyChord::primary(Key::char('v')),
                action: SmartPaste,
                scope: NoTextInput,
            },
            KeyBinding {
                chord: KeyChord::primary(Key::char(',')),
                action: OpenPreferences,
                scope: Global,
            },
            // Board & view toggles
            KeyBinding {
                chord: KeyChord::unmodified(Key::char('f')),
                action: FlipBoard,
                scope: NoTextInput,
            },
            KeyBinding {
                chord: KeyChord::unmodified(Key::char('c')),
                action: ClearDrawings,
                scope: NoTextInput,
            },
            KeyBinding {
                chord: KeyChord::unmodified(Key::char('a')),
                action: ToggleArrows,
                scope: NoTextInput,
            },
            KeyBinding {
                chord: KeyChord::unmodified(Key::char('b')),
                action: ToggleEvalBar,
                scope: NoTextInput,
            },
            KeyBinding {
                chord: KeyChord::unmodified(Key::Escape),
                action: CancelInteraction,
                scope: Global,
            },
            // Engine
            KeyBinding {
                chord: KeyChord::unmodified(Key::Space),
                action: ToggleAnalysis,
                scope: NoTextInput,
            },
            KeyBinding {
                chord: KeyChord::primary_shift(Key::char('a')),
                action: OpenGameAnalysis,
                scope: Global,
            },
            KeyBinding {
                chord: KeyChord::unmodified(Key::F(1)),
                action: PlayEngineLine(0),
                scope: NoTextInput,
            },
            KeyBinding {
                chord: KeyChord::unmodified(Key::F(2)),
                action: PlayEngineLine(1),
                scope: NoTextInput,
            },
            KeyBinding {
                chord: KeyChord::unmodified(Key::F(3)),
                action: PlayEngineLine(2),
                scope: NoTextInput,
            },
            KeyBinding {
                chord: KeyChord::unmodified(Key::F(4)),
                action: PlayEngineLine(3),
                scope: NoTextInput,
            },
            // Move-assessment NAGs ($1-$6)
            KeyBinding {
                chord: KeyChord::alt(Key::char('1')),
                action: SetMoveNag(Some(Nag::GOOD)),
                scope: Global,
            },
            KeyBinding {
                chord: KeyChord::alt(Key::char('2')),
                action: SetMoveNag(Some(Nag::MISTAKE)),
                scope: Global,
            },
            KeyBinding {
                chord: KeyChord::alt(Key::char('3')),
                action: SetMoveNag(Some(Nag::BRILLIANT)),
                scope: Global,
            },
            KeyBinding {
                chord: KeyChord::alt(Key::char('4')),
                action: SetMoveNag(Some(Nag::BLUNDER)),
                scope: Global,
            },
            KeyBinding {
                chord: KeyChord::alt(Key::char('5')),
                action: SetMoveNag(Some(Nag::INTERESTING)),
                scope: Global,
            },
            KeyBinding {
                chord: KeyChord::alt(Key::char('6')),
                action: SetMoveNag(Some(Nag::DUBIOUS)),
                scope: Global,
            },
        ];

        Self { bindings }
    }

    /// Resolve a [`KeyChord`] to its bound [`Action`], honoring `text_input_focused`.
    pub fn lookup(&self, chord: KeyChord, text_input_focused: bool) -> Option<&Action> {
        self.bindings.iter().find_map(|binding| {
            let allowed = binding.scope == ShortcutScope::Global || !text_input_focused;
            if allowed && binding.chord == chord {
                Some(&binding.action)
            } else {
                None
            }
        })
    }

    /// Return the first [`KeyChord`] bound to `action`, if any (useful for menus and help overlays).
    pub fn chord_for(&self, action: &Action) -> Option<KeyChord> {
        self.bindings
            .iter()
            .find(|binding| &binding.action == action)
            .map(|binding| binding.chord)
    }

    /// All configured bindings in display order.
    pub fn bindings(&self) -> &[KeyBinding] {
        &self.bindings
    }

    /// Bind (or rebind) `chord` to `action` in `scope`, replacing any existing binding for `chord`.
    pub fn bind(&mut self, chord: KeyChord, action: Action, scope: ShortcutScope) {
        if let Some(existing) = self.bindings.iter_mut().find(|b| b.chord == chord) {
            existing.action = action;
            existing.scope = scope;
        } else {
            self.bindings.push(KeyBinding {
                chord,
                action,
                scope,
            });
        }
    }

    /// Remove any binding for `chord`. Returns `true` if a binding was removed.
    pub fn unbind_chord(&mut self, chord: KeyChord) -> bool {
        if let Some(pos) = self.bindings.iter().position(|b| b.chord == chord) {
            self.bindings.remove(pos);
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn default_keymap_has_no_duplicate_chords_and_covers_roadmap_shortcuts() {
        let keymap = Keymap::default();
        let mut seen = HashSet::new();
        for binding in keymap.bindings() {
            assert!(
                seen.insert(binding.chord),
                "duplicate shortcut chord in default keymap: {:?}",
                binding.chord
            );
        }

        let expected = [
            (KeyChord::unmodified(Key::Left), Action::PrevMove),
            (KeyChord::unmodified(Key::Right), Action::NextMove),
            (KeyChord::unmodified(Key::Home), Action::FirstMove),
            (KeyChord::unmodified(Key::End), Action::LastMove),
            (KeyChord::unmodified(Key::Up), Action::PrevVariation),
            (KeyChord::unmodified(Key::Down), Action::NextVariation),
            (
                KeyChord::unmodified(Key::Backspace),
                Action::VariationBranchPoint,
            ),
            (KeyChord::primary(Key::char('r')), Action::ReturnToMainLine),
            (KeyChord::primary(Key::Up), Action::PromoteVariation),
            (KeyChord::primary(Key::char('l')), Action::PromoteToMainLine),
            (KeyChord::primary(Key::Backspace), Action::DeleteFromHere),
            (KeyChord::primary(Key::char('n')), Action::NewGame),
            (KeyChord::primary(Key::char('o')), Action::OpenPgn),
            (KeyChord::primary(Key::char('s')), Action::SavePgn),
            (KeyChord::primary(Key::char('c')), Action::CopyFen),
            (KeyChord::primary_shift(Key::char('c')), Action::CopyPgn),
            (KeyChord::primary(Key::char('v')), Action::SmartPaste),
            (KeyChord::primary(Key::char(',')), Action::OpenPreferences),
            (KeyChord::unmodified(Key::char('f')), Action::FlipBoard),
            (KeyChord::unmodified(Key::char('c')), Action::ClearDrawings),
            (KeyChord::unmodified(Key::char('a')), Action::ToggleArrows),
            (KeyChord::unmodified(Key::char('b')), Action::ToggleEvalBar),
            (KeyChord::unmodified(Key::Escape), Action::CancelInteraction),
            (KeyChord::unmodified(Key::Space), Action::ToggleAnalysis),
            (
                KeyChord::primary_shift(Key::char('a')),
                Action::OpenGameAnalysis,
            ),
            (KeyChord::unmodified(Key::F(1)), Action::PlayEngineLine(0)),
            (KeyChord::unmodified(Key::F(2)), Action::PlayEngineLine(1)),
            (KeyChord::unmodified(Key::F(3)), Action::PlayEngineLine(2)),
            (KeyChord::unmodified(Key::F(4)), Action::PlayEngineLine(3)),
            (
                KeyChord::alt(Key::char('1')),
                Action::SetMoveNag(Some(Nag::GOOD)),
            ),
            (
                KeyChord::alt(Key::char('2')),
                Action::SetMoveNag(Some(Nag::MISTAKE)),
            ),
            (
                KeyChord::alt(Key::char('3')),
                Action::SetMoveNag(Some(Nag::BRILLIANT)),
            ),
            (
                KeyChord::alt(Key::char('4')),
                Action::SetMoveNag(Some(Nag::BLUNDER)),
            ),
            (
                KeyChord::alt(Key::char('5')),
                Action::SetMoveNag(Some(Nag::INTERESTING)),
            ),
            (
                KeyChord::alt(Key::char('6')),
                Action::SetMoveNag(Some(Nag::DUBIOUS)),
            ),
        ];

        for (chord, action) in expected {
            assert_eq!(keymap.lookup(chord, false), Some(&action));
            assert_eq!(keymap.chord_for(&action), Some(chord));
        }
    }

    #[test]
    fn text_input_focus_suppresses_single_keys_and_word_delete_only() {
        let keymap = Keymap::default();

        // Suppressed while typing in a text field.
        for chord in [
            KeyChord::unmodified(Key::char('f')),
            KeyChord::unmodified(Key::char('c')),
            KeyChord::unmodified(Key::char('a')),
            KeyChord::unmodified(Key::char('b')),
            KeyChord::unmodified(Key::Left),
            KeyChord::unmodified(Key::Right),
            KeyChord::unmodified(Key::Up),
            KeyChord::unmodified(Key::Down),
            KeyChord::unmodified(Key::Home),
            KeyChord::unmodified(Key::End),
            KeyChord::unmodified(Key::Backspace),
            KeyChord::primary(Key::Backspace),
            KeyChord::primary(Key::char('c')),
            KeyChord::primary(Key::char('v')),
        ] {
            assert_eq!(
                keymap.lookup(chord, true),
                None,
                "chord {chord:?} must not fire while text input is focused"
            );
        }

        // Still allowed while typing in a text field.
        assert_eq!(
            keymap.lookup(KeyChord::unmodified(Key::Escape), true),
            Some(&Action::CancelInteraction)
        );
        assert_eq!(
            keymap.lookup(KeyChord::primary(Key::char('n')), true),
            Some(&Action::NewGame)
        );
        assert_eq!(
            keymap.lookup(KeyChord::primary(Key::char('o')), true),
            Some(&Action::OpenPgn)
        );
        assert_eq!(
            keymap.lookup(KeyChord::primary(Key::char('s')), true),
            Some(&Action::SavePgn)
        );
        assert_eq!(
            keymap.lookup(KeyChord::primary_shift(Key::char('c')), true),
            Some(&Action::CopyPgn)
        );
        assert_eq!(
            keymap.lookup(KeyChord::primary(Key::Up), true),
            Some(&Action::PromoteVariation)
        );
        assert_eq!(
            keymap.lookup(KeyChord::primary(Key::char('l')), true),
            Some(&Action::PromoteToMainLine)
        );
        assert_eq!(
            keymap.lookup(KeyChord::primary(Key::char('r')), true),
            Some(&Action::ReturnToMainLine)
        );
        assert_eq!(
            keymap.lookup(KeyChord::primary(Key::char(',')), true),
            Some(&Action::OpenPreferences)
        );
        assert_eq!(
            keymap.lookup(KeyChord::primary_shift(Key::char('a')), true),
            Some(&Action::OpenGameAnalysis)
        );
        assert_eq!(
            keymap.lookup(KeyChord::alt(Key::char('1')), true),
            Some(&Action::SetMoveNag(Some(Nag::GOOD)))
        );
    }

    #[test]
    fn platform_modifier_normalization_and_display_labels() {
        // Linux / Windows: Ctrl -> primary, Meta -> ignored for primary.
        assert_eq!(
            Modifiers::from_raw(true, false, false, false, false),
            Modifiers::PRIMARY
        );
        assert_eq!(
            Modifiers::from_raw(false, true, false, false, false),
            Modifiers::NONE
        );

        // macOS: Meta (Cmd) -> primary, Ctrl -> ignored for primary.
        assert_eq!(
            Modifiers::from_raw(false, true, false, false, true),
            Modifiers::PRIMARY
        );
        assert_eq!(
            Modifiers::from_raw(true, false, false, false, true),
            Modifiers::NONE
        );

        // Case-insensitive char normalization.
        assert_eq!(Key::char('F'), Key::char('f'));
        assert_eq!(Key::char('R'), Key::char('r'));

        // Display labels for menus and cheat sheet.
        assert_eq!(KeyChord::primary(Key::Up).display_label(false), "Ctrl+Up");
        assert_eq!(KeyChord::primary(Key::Up).display_label(true), "Cmd+Up");
        assert_eq!(
            KeyChord::primary(Key::char('l')).display_label(false),
            "Ctrl+L"
        );
        assert_eq!(
            KeyChord::primary(Key::char('l')).display_label(true),
            "Cmd+L"
        );
        assert_eq!(
            KeyChord::primary_shift(Key::char('c')).display_label(false),
            "Ctrl+Shift+C"
        );
        assert_eq!(
            KeyChord::primary_shift(Key::char('c')).display_label(true),
            "Cmd+Shift+C"
        );
        assert_eq!(KeyChord::alt(Key::char('3')).display_label(false), "Alt+3");
        assert_eq!(
            KeyChord::unmodified(Key::char('f')).display_label(false),
            "F"
        );
        assert_eq!(
            KeyChord::unmodified(Key::Escape).display_label(false),
            "Esc"
        );
    }

    #[test]
    fn bind_rebind_and_unbind_update_keymap() {
        let mut keymap = Keymap::default();
        let chord = KeyChord::unmodified(Key::char('f'));
        assert_eq!(keymap.lookup(chord, false), Some(&Action::FlipBoard));

        keymap.bind(chord, Action::ToggleArrows, ShortcutScope::NoTextInput);
        assert_eq!(keymap.lookup(chord, false), Some(&Action::ToggleArrows));

        assert!(keymap.unbind_chord(chord));
        assert_eq!(keymap.lookup(chord, false), None);
        assert!(!keymap.unbind_chord(chord));
    }
}

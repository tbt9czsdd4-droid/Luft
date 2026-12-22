//! Platform-neutral keyboard shortcuts, action catalog, and remappable keymap.
//!
//! Maps [`KeyChord`]s to [`Action`]s while respecting `Ctrl` = `Cmd` on macOS,
//! suppressing text-editing / single-key shortcuts when a text input has focus,
//! and persisting only overrides from defaults in `[shortcuts]` in `config.toml`.

use std::collections::BTreeMap;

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
    /// Printable character normalized to lowercase for ASCII letters (e.g. `'f'`, `'1'`, `','`, `'?'`).
    Char(char),
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    Backspace,
    Delete,
    Tab,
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
            Self::PageUp => "PageUp".to_string(),
            Self::PageDown => "PageDown".to_string(),
            Self::Backspace => "Backspace".to_string(),
            Self::Delete => "Delete".to_string(),
            Self::Tab => "Tab".to_string(),
            Self::Enter => "Enter".to_string(),
            Self::Escape => "Esc".to_string(),
            Self::Space => "Space".to_string(),
            Self::F(n) => format!("F{n}"),
        }
    }

    /// Canonical token written into `config.toml` `[shortcuts]`.
    pub fn config_token(self) -> String {
        match self {
            Self::Char('+') => "Plus".to_string(),
            Self::Char(ch) if ch.is_ascii_alphabetic() => ch.to_ascii_uppercase().to_string(),
            Self::Char(ch) => ch.to_string(),
            Self::Left => "Left".to_string(),
            Self::Right => "Right".to_string(),
            Self::Up => "Up".to_string(),
            Self::Down => "Down".to_string(),
            Self::Home => "Home".to_string(),
            Self::End => "End".to_string(),
            Self::PageUp => "PageUp".to_string(),
            Self::PageDown => "PageDown".to_string(),
            Self::Backspace => "Backspace".to_string(),
            Self::Delete => "Delete".to_string(),
            Self::Tab => "Tab".to_string(),
            Self::Enter => "Enter".to_string(),
            Self::Escape => "Escape".to_string(),
            Self::Space => "Space".to_string(),
            Self::F(n) => format!("F{n}"),
        }
    }

    /// Parse a key token from `config.toml` `[shortcuts]`.
    fn parse_config_token(token: &str) -> Result<Self, String> {
        let lower = token.to_ascii_lowercase();
        match lower.as_str() {
            "left" | "leftarrow" => return Ok(Self::Left),
            "right" | "rightarrow" => return Ok(Self::Right),
            "up" | "uparrow" => return Ok(Self::Up),
            "down" | "downarrow" => return Ok(Self::Down),
            "home" => return Ok(Self::Home),
            "end" => return Ok(Self::End),
            "pageup" | "pgup" => return Ok(Self::PageUp),
            "pagedown" | "pgdn" | "pgdown" => return Ok(Self::PageDown),
            "backspace" | "bksp" => return Ok(Self::Backspace),
            "delete" | "del" => return Ok(Self::Delete),
            "tab" => return Ok(Self::Tab),
            "enter" | "return" => return Ok(Self::Enter),
            "esc" | "escape" => return Ok(Self::Escape),
            "space" => return Ok(Self::Space),
            "plus" => return Ok(Self::Char('+')),
            "minus" => return Ok(Self::Char('-')),
            "comma" => return Ok(Self::Char(',')),
            "period" => return Ok(Self::Char('.')),
            "slash" => return Ok(Self::Char('/')),
            _ => {}
        }

        if let Some(num) = lower.strip_prefix('f')
            && let Ok(n) = num.parse::<u8>()
            && (1..=12).contains(&n)
        {
            return Ok(Self::F(n));
        }

        let mut chars = token.chars();
        if let Some(ch) = chars.next()
            && chars.next().is_none()
            && !ch.is_control()
            && !ch.is_whitespace()
        {
            return Ok(Self::char(ch));
        }

        Err(format!("unknown key `{token}`"))
    }
}

/// A key plus its normalized modifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct KeyChord {
    pub modifiers: Modifiers,
    pub key: Key,
}

impl KeyChord {
    /// Construct a normalized [`KeyChord`].
    ///
    /// For non-alphabetic printable characters (such as `'?'`, `','`, `'1'`), `Shift` is stripped
    /// because the character itself already reflects the keyboard layout's shifted glyph.
    pub const fn new(mut modifiers: Modifiers, key: Key) -> Self {
        if let Key::Char(ch) = key
            && !ch.is_ascii_alphabetic()
        {
            modifiers.shift = false;
        }
        Self { modifiers, key }
    }

    pub const fn unmodified(key: Key) -> Self {
        Self::new(Modifiers::NONE, key)
    }

    pub const fn shift(key: Key) -> Self {
        Self::new(Modifiers::SHIFT, key)
    }

    pub const fn primary(key: Key) -> Self {
        Self::new(Modifiers::PRIMARY, key)
    }

    pub const fn primary_shift(key: Key) -> Self {
        Self::new(Modifiers::PRIMARY_SHIFT, key)
    }

    pub const fn alt(key: Key) -> Self {
        Self::new(Modifiers::ALT, key)
    }

    /// Derive the safe [`ShortcutScope`] for this chord so single keys, shift-only keys,
    /// and standard text-editing shortcuts never steal input from focused text fields.
    pub const fn default_scope(self) -> ShortcutScope {
        if matches!(self.key, Key::Escape) && self.modifiers.is_empty() {
            return ShortcutScope::Global;
        }
        if !self.modifiers.primary && !self.modifiers.alt {
            return ShortcutScope::NoTextInput;
        }
        if self.modifiers.primary && !self.modifiers.alt && !self.modifiers.shift {
            let is_text_edit = matches!(
                self.key,
                Key::Char('a' | 'c' | 'v' | 'x' | 'y' | 'z')
                    | Key::Backspace
                    | Key::Delete
                    | Key::Left
                    | Key::Right
                    | Key::Home
                    | Key::End
            );
            if is_text_edit {
                return ShortcutScope::NoTextInput;
            }
        }
        ShortcutScope::Global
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

    /// Format this chord in canonical cross-platform `config.toml` syntax (e.g. `"Primary+Shift+C"`).
    pub fn to_config_string(self) -> String {
        let mut parts = Vec::with_capacity(4);
        if self.modifiers.primary {
            parts.push("Primary".to_string());
        }
        if self.modifiers.alt {
            parts.push("Alt".to_string());
        }
        if self.modifiers.shift {
            parts.push("Shift".to_string());
        }
        parts.push(self.key.config_token());
        parts.join("+")
    }

    /// Parse a chord from `config.toml` `[shortcuts]`.
    ///
    /// Accepts `Primary`, `Ctrl`/`Control`, `Cmd`/`Command`/`Meta`/`Super`, `Alt`/`Option`,
    /// and `Shift` modifiers joined by `+` (case-insensitive).
    pub fn parse_config(input: &str) -> Result<Self, String> {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return Err("empty shortcut".to_string());
        }
        if trimmed == "+" {
            return Ok(Self::unmodified(Key::Char('+')));
        }

        // Split on `+` while still handling a trailing literal `+` (e.g. `Primary++`).
        let mut tokens: Vec<&str> = Vec::new();
        if let Some(prefix) = trimmed.strip_suffix("++") {
            tokens.extend(prefix.split('+').map(str::trim));
            tokens.push("+");
        } else {
            tokens.extend(trimmed.split('+').map(str::trim));
        }

        if tokens.is_empty() || tokens.iter().any(|t| t.is_empty()) {
            return Err(format!("invalid shortcut `{input}`"));
        }

        let mut modifiers = Modifiers::NONE;
        let mut key: Option<Key> = None;

        for (idx, token) in tokens.iter().enumerate() {
            let is_last = idx + 1 == tokens.len();
            if !is_last {
                match token.to_ascii_lowercase().as_str() {
                    "primary" | "ctrl" | "control" | "cmd" | "command" | "meta" | "super" => {
                        modifiers.primary = true;
                    }
                    "alt" | "option" => {
                        modifiers.alt = true;
                    }
                    "shift" => {
                        modifiers.shift = true;
                    }
                    _ => {
                        return Err(format!("unknown modifier `{token}` in `{input}`"));
                    }
                }
            } else {
                key = Some(Key::parse_config_token(token)?);
            }
        }

        let key = key.ok_or_else(|| format!("missing key in `{input}`"))?;
        Ok(Self::new(modifiers, key))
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

/// Section order in Preferences → Shortcuts and the `?` cheat-sheet overlay.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ShortcutCategory {
    Navigation,
    Variations,
    Engine,
    BoardAndView,
    FileAndEdit,
    Annotations,
}

impl ShortcutCategory {
    pub const ALL: [Self; 6] = [
        Self::Navigation,
        Self::Variations,
        Self::Engine,
        Self::BoardAndView,
        Self::FileAndEdit,
        Self::Annotations,
    ];

    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::Navigation => "Navigation",
            Self::Variations => "Variations",
            Self::Engine => "Engine & Analysis",
            Self::BoardAndView => "Board & View",
            Self::FileAndEdit => "File, Clipboard & App",
            Self::Annotations => "Annotations",
        }
    }
}

/// Static specification of one shortcut-eligible action in Luft.
#[derive(Debug, Clone, PartialEq)]
pub struct ShortcutSpec {
    /// Stable `snake_case` key persisted under `[shortcuts]` in `config.toml`.
    pub id: &'static str,
    pub category: ShortcutCategory,
    pub label: &'static str,
    pub action: Action,
    pub default_chord: Option<KeyChord>,
    /// `false` for fixed safety bindings like `Esc` (`CancelInteraction`).
    pub editable: bool,
}

/// Build the canonical ordered catalog of every shortcut-eligible action in Luft.
#[must_use]
pub fn shortcut_catalog() -> Vec<ShortcutSpec> {
    use Action::*;
    use ShortcutCategory::*;

    vec![
        // Navigation
        ShortcutSpec {
            id: "prev_move",
            category: Navigation,
            label: "Previous move",
            action: PrevMove,
            default_chord: Some(KeyChord::unmodified(Key::Left)),
            editable: true,
        },
        ShortcutSpec {
            id: "next_move",
            category: Navigation,
            label: "Next move",
            action: NextMove,
            default_chord: Some(KeyChord::unmodified(Key::Right)),
            editable: true,
        },
        ShortcutSpec {
            id: "first_move",
            category: Navigation,
            label: "First move",
            action: FirstMove,
            default_chord: Some(KeyChord::shift(Key::Left)),
            editable: true,
        },
        ShortcutSpec {
            id: "last_move",
            category: Navigation,
            label: "Last move",
            action: LastMove,
            default_chord: Some(KeyChord::shift(Key::Right)),
            editable: true,
        },
        ShortcutSpec {
            id: "prev_variation",
            category: Navigation,
            label: "Previous variation",
            action: PrevVariation,
            default_chord: Some(KeyChord::unmodified(Key::Up)),
            editable: true,
        },
        ShortcutSpec {
            id: "next_variation",
            category: Navigation,
            label: "Next variation",
            action: NextVariation,
            default_chord: Some(KeyChord::unmodified(Key::Down)),
            editable: true,
        },
        ShortcutSpec {
            id: "variation_branch_point",
            category: Navigation,
            label: "Variation branch point",
            action: VariationBranchPoint,
            default_chord: Some(KeyChord::unmodified(Key::Backspace)),
            editable: true,
        },
        ShortcutSpec {
            id: "return_to_main_line",
            category: Navigation,
            label: "Return to main line",
            action: ReturnToMainLine,
            default_chord: Some(KeyChord::primary(Key::char('r'))),
            editable: true,
        },
        ShortcutSpec {
            id: "prev_mistake",
            category: Navigation,
            label: "Previous mistake",
            action: PrevMistake,
            default_chord: Some(KeyChord::shift(Key::char('m'))),
            editable: true,
        },
        ShortcutSpec {
            id: "next_mistake",
            category: Navigation,
            label: "Next mistake",
            action: NextMistake,
            default_chord: Some(KeyChord::unmodified(Key::char('m'))),
            editable: true,
        },
        ShortcutSpec {
            id: "retry_mistakes",
            category: Navigation,
            label: "Retry mistakes (side at the bottom)",
            action: RetryBottomSide,
            default_chord: Some(KeyChord::unmodified(Key::char('r'))),
            editable: true,
        },
        ShortcutSpec {
            id: "prev_game",
            category: Navigation,
            label: "Previous game",
            action: PrevGame,
            default_chord: Some(KeyChord::primary(Key::Left)),
            editable: true,
        },
        ShortcutSpec {
            id: "next_game",
            category: Navigation,
            label: "Next game",
            action: NextGame,
            default_chord: Some(KeyChord::primary(Key::Right)),
            editable: true,
        },
        // Variations
        ShortcutSpec {
            id: "promote_variation",
            category: Variations,
            label: "Promote variation",
            action: PromoteVariation,
            default_chord: Some(KeyChord::primary(Key::Up)),
            editable: true,
        },
        ShortcutSpec {
            id: "promote_to_main_line",
            category: Variations,
            label: "Promote to main line",
            action: PromoteToMainLine,
            default_chord: Some(KeyChord::primary(Key::char('l'))),
            editable: true,
        },
        ShortcutSpec {
            id: "delete_from_here",
            category: Variations,
            label: "Delete from here",
            action: DeleteFromHere,
            default_chord: Some(KeyChord::primary(Key::Backspace)),
            editable: true,
        },
        // Engine & Analysis
        ShortcutSpec {
            id: "toggle_analysis",
            category: Engine,
            label: "Start / stop analysis",
            action: ToggleAnalysis,
            default_chord: Some(KeyChord::unmodified(Key::Space)),
            editable: true,
        },
        ShortcutSpec {
            id: "increase_multi_pv",
            category: Engine,
            label: "Increase MultiPV (more lines)",
            action: IncreaseMultiPv,
            default_chord: Some(KeyChord::unmodified(Key::char('+'))),
            editable: true,
        },
        ShortcutSpec {
            id: "decrease_multi_pv",
            category: Engine,
            label: "Decrease MultiPV (fewer lines)",
            action: DecreaseMultiPv,
            default_chord: Some(KeyChord::unmodified(Key::char('-'))),
            editable: true,
        },
        ShortcutSpec {
            id: "open_game_analysis",
            category: Engine,
            label: "Whole-game analysis",
            action: OpenGameAnalysis,
            default_chord: Some(KeyChord::primary_shift(Key::char('a'))),
            editable: true,
        },
        ShortcutSpec {
            id: "remove_auto_annotations",
            category: Engine,
            label: "Remove auto-annotations",
            action: RemoveAutoAnnotations,
            default_chord: None,
            editable: true,
        },
        ShortcutSpec {
            id: "play_engine_line_1",
            category: Engine,
            label: "Play best engine move",
            action: PlayEngineLine(0),
            default_chord: Some(KeyChord::unmodified(Key::F(1))),
            editable: true,
        },
        ShortcutSpec {
            id: "play_engine_line_2",
            category: Engine,
            label: "Play 2nd engine line",
            action: PlayEngineLine(1),
            default_chord: Some(KeyChord::unmodified(Key::F(2))),
            editable: true,
        },
        ShortcutSpec {
            id: "play_engine_line_3",
            category: Engine,
            label: "Play 3rd engine line",
            action: PlayEngineLine(2),
            default_chord: Some(KeyChord::unmodified(Key::F(3))),
            editable: true,
        },
        ShortcutSpec {
            id: "play_engine_line_4",
            category: Engine,
            label: "Play 4th engine line",
            action: PlayEngineLine(3),
            default_chord: Some(KeyChord::unmodified(Key::F(4))),
            editable: true,
        },
        ShortcutSpec {
            id: "toggle_threat",
            category: Engine,
            label: "Show / hide opponent threat",
            action: ToggleThreat,
            default_chord: Some(KeyChord::unmodified(Key::char('t'))),
            editable: true,
        },
        ShortcutSpec {
            id: "exclude_top_search_move",
            category: Engine,
            label: "Exclude top engine move",
            action: ExcludeTopSearchMove,
            default_chord: Some(KeyChord::unmodified(Key::char('x'))),
            editable: true,
        },
        ShortcutSpec {
            id: "clear_search_focus",
            category: Engine,
            label: "Clear move filter (Focus / Exclude)",
            action: ClearSearchFocus,
            default_chord: Some(KeyChord::shift(Key::char('x'))),
            editable: true,
        },
        // Board & View
        ShortcutSpec {
            id: "flip_board",
            category: BoardAndView,
            label: "Flip board",
            action: FlipBoard,
            default_chord: Some(KeyChord::unmodified(Key::char('f'))),
            editable: true,
        },
        ShortcutSpec {
            id: "toggle_arrows",
            category: BoardAndView,
            label: "Toggle engine arrows",
            action: ToggleArrows,
            default_chord: Some(KeyChord::unmodified(Key::char('a'))),
            editable: true,
        },
        ShortcutSpec {
            id: "toggle_eval_bar",
            category: BoardAndView,
            label: "Toggle evaluation bar",
            action: ToggleEvalBar,
            default_chord: Some(KeyChord::unmodified(Key::char('b'))),
            editable: true,
        },
        ShortcutSpec {
            id: "clear_drawings",
            category: BoardAndView,
            label: "Clear board drawings",
            action: ClearDrawings,
            default_chord: Some(KeyChord::unmodified(Key::char('c'))),
            editable: true,
        },
        ShortcutSpec {
            id: "toggle_shortcut_help",
            category: BoardAndView,
            label: "Keyboard shortcuts",
            action: ToggleShortcutHelp,
            default_chord: Some(KeyChord::unmodified(Key::char('?'))),
            editable: true,
        },
        ShortcutSpec {
            id: "cancel_interaction",
            category: BoardAndView,
            label: "Cancel selection / close dialog",
            action: CancelInteraction,
            default_chord: Some(KeyChord::unmodified(Key::Escape)),
            editable: false,
        },
        // File, Clipboard & App
        ShortcutSpec {
            id: "new_game",
            category: FileAndEdit,
            label: "New game",
            action: NewGame,
            default_chord: Some(KeyChord::primary(Key::char('n'))),
            editable: true,
        },
        ShortcutSpec {
            id: "setup_position",
            category: FileAndEdit,
            label: "Setup position (Board editor)",
            action: OpenBoardEditor,
            default_chord: Some(KeyChord::primary(Key::char('e'))),
            editable: true,
        },
        ShortcutSpec {
            id: "open_pgn",
            category: FileAndEdit,
            label: "Open PGN",
            action: OpenPgn,
            default_chord: Some(KeyChord::primary(Key::char('o'))),
            editable: true,
        },
        ShortcutSpec {
            id: "import_link",
            category: FileAndEdit,
            label: "Import from link",
            action: OpenLinkImport,
            default_chord: None,
            editable: true,
        },
        ShortcutSpec {
            id: "import_image",
            category: FileAndEdit,
            label: "Import position from image",
            action: ImportImage,
            default_chord: None,
            editable: true,
        },
        ShortcutSpec {
            id: "save_pgn",
            category: FileAndEdit,
            label: "Save PGN",
            action: SavePgn,
            default_chord: Some(KeyChord::primary(Key::char('s'))),
            editable: true,
        },
        ShortcutSpec {
            id: "save_pgn_as",
            category: FileAndEdit,
            label: "Save PGN As",
            action: SavePgnAs,
            default_chord: Some(KeyChord::primary_shift(Key::char('s'))),
            editable: true,
        },
        ShortcutSpec {
            id: "undo",
            category: FileAndEdit,
            label: "Undo game edit",
            action: Undo,
            default_chord: Some(KeyChord::primary(Key::char('z'))),
            editable: true,
        },
        ShortcutSpec {
            id: "redo",
            category: FileAndEdit,
            label: "Redo game edit",
            action: Redo,
            default_chord: Some(KeyChord::primary(Key::char('y'))),
            editable: true,
        },
        ShortcutSpec {
            id: "copy_fen",
            category: FileAndEdit,
            label: "Copy FEN",
            action: CopyFen,
            default_chord: Some(KeyChord::primary(Key::char('c'))),
            editable: true,
        },
        ShortcutSpec {
            id: "copy_pgn",
            category: FileAndEdit,
            label: "Copy PGN",
            action: CopyPgn,
            default_chord: Some(KeyChord::primary_shift(Key::char('c'))),
            editable: true,
        },
        ShortcutSpec {
            id: "smart_paste",
            category: FileAndEdit,
            label: "Smart paste (FEN / PGN / URL / image)",
            action: SmartPaste,
            default_chord: Some(KeyChord::primary(Key::char('v'))),
            editable: true,
        },
        ShortcutSpec {
            id: "open_preferences",
            category: FileAndEdit,
            label: "Preferences",
            action: OpenPreferences,
            default_chord: Some(KeyChord::primary(Key::char(','))),
            editable: true,
        },
        // Annotations
        ShortcutSpec {
            id: "nag_good",
            category: Annotations,
            label: "Mark good move (!)",
            action: SetMoveNag(Some(Nag::GOOD)),
            default_chord: Some(KeyChord::alt(Key::char('1'))),
            editable: true,
        },
        ShortcutSpec {
            id: "nag_mistake",
            category: Annotations,
            label: "Mark mistake (?)",
            action: SetMoveNag(Some(Nag::MISTAKE)),
            default_chord: Some(KeyChord::alt(Key::char('2'))),
            editable: true,
        },
        ShortcutSpec {
            id: "nag_brilliant",
            category: Annotations,
            label: "Mark brilliant move (!!)",
            action: SetMoveNag(Some(Nag::BRILLIANT)),
            default_chord: Some(KeyChord::alt(Key::char('3'))),
            editable: true,
        },
        ShortcutSpec {
            id: "nag_blunder",
            category: Annotations,
            label: "Mark blunder (??)",
            action: SetMoveNag(Some(Nag::BLUNDER)),
            default_chord: Some(KeyChord::alt(Key::char('4'))),
            editable: true,
        },
        ShortcutSpec {
            id: "nag_interesting",
            category: Annotations,
            label: "Mark interesting move (!?)",
            action: SetMoveNag(Some(Nag::INTERESTING)),
            default_chord: Some(KeyChord::alt(Key::char('5'))),
            editable: true,
        },
        ShortcutSpec {
            id: "nag_dubious",
            category: Annotations,
            label: "Mark dubious move (?!)",
            action: SetMoveNag(Some(Nag::DUBIOUS)),
            default_chord: Some(KeyChord::alt(Key::char('6'))),
            editable: true,
        },
        ShortcutSpec {
            id: "nag_clear",
            category: Annotations,
            label: "Clear move annotation",
            action: SetMoveNag(None),
            default_chord: Some(KeyChord::alt(Key::char('0'))),
            editable: true,
        },
    ]
}

/// Look up a shortcut specification by its stable `snake_case` TOML id.
#[must_use]
pub fn shortcut_spec_by_id(id: &str) -> Option<ShortcutSpec> {
    shortcut_catalog().into_iter().find(|spec| spec.id == id)
}

/// Outcome of rebinding or resetting one shortcut action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RebindOutcome {
    /// Human-readable label of the target action.
    pub action_label: &'static str,
    /// If another action previously owned the chord and was cleared, its human-readable label.
    pub displaced_action_label: Option<&'static str>,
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
    /// Default navigation, variation, board, engine, and annotation shortcuts.
    pub fn default_navigation_and_board() -> Self {
        let bindings = shortcut_catalog()
            .into_iter()
            .filter_map(|spec| {
                let chord = spec.default_chord?;
                Some(KeyBinding {
                    chord,
                    action: spec.action,
                    scope: chord.default_scope(),
                })
            })
            .collect();

        Self { bindings }
    }

    /// Build a [`Keymap`] by applying `[shortcuts]` TOML overrides on top of defaults.
    ///
    /// Invalid or unknown entries are skipped with non-fatal warning strings so broken configs
    /// never prevent startup.
    pub fn from_overrides(overrides: &BTreeMap<String, String>) -> (Self, Vec<String>) {
        let mut keymap = Self::default();
        let mut warnings = Vec::new();
        let catalog = shortcut_catalog();

        for (id, raw) in overrides {
            let Some(spec) = catalog.iter().find(|s| s.id == id.as_str()) else {
                warnings.push(format!("unknown shortcut action `{id}`; ignored"));
                continue;
            };
            if !spec.editable {
                warnings.push(format!("shortcut `{id}` is fixed and cannot be remapped"));
                continue;
            }
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                keymap.unbind_action(&spec.action);
                continue;
            }
            match KeyChord::parse_config(trimmed) {
                Ok(chord) => {
                    if let Err(err) = keymap.set_action_chord(spec.id, Some(chord)) {
                        warnings.push(format!("shortcut `{id} = \"{raw}\"`: {err}"));
                    }
                }
                Err(err) => {
                    warnings.push(format!("invalid shortcut `{id} = \"{raw}\"` ({err})"));
                }
            }
        }

        (keymap, warnings)
    }

    /// Export ONLY entries that differ from defaults, ready to persist under `[shortcuts]`.
    ///
    /// An action bound by default that is now unbound is emitted as `""`.
    #[must_use]
    pub fn to_overrides(&self) -> BTreeMap<String, String> {
        let mut overrides = BTreeMap::new();
        for spec in shortcut_catalog() {
            if !spec.editable {
                continue;
            }
            let current = self.chord_for(&spec.action);
            if current != spec.default_chord {
                let value = match current {
                    Some(chord) => chord.to_config_string(),
                    None => String::new(),
                };
                overrides.insert(spec.id.to_owned(), value);
            }
        }
        overrides
    }

    /// True if any editable shortcut differs from its default binding.
    #[must_use]
    pub fn has_overrides(&self) -> bool {
        !self.to_overrides().is_empty()
    }

    /// Rebind (or unbind with `None`) the catalog action `action_id`.
    ///
    /// If another editable action already uses `chord`, that conflicting action is unbound and
    /// reported in [`RebindOutcome::displaced_action_label`]. Fixed bindings (e.g. `Esc`) cannot
    /// be overwritten or edited.
    pub fn set_action_chord(
        &mut self,
        action_id: &str,
        chord: Option<KeyChord>,
    ) -> Result<RebindOutcome, String> {
        let catalog = shortcut_catalog();
        let spec = catalog
            .iter()
            .find(|s| s.id == action_id)
            .ok_or_else(|| format!("unknown shortcut action `{action_id}`"))?;
        if !spec.editable {
            return Err(format!("`{}` cannot be remapped", spec.label));
        }

        let mut displaced_action_label = None;
        if let Some(new_chord) = chord {
            if let Some(existing) = self.bindings.iter().find(|b| b.chord == new_chord)
                && existing.action != spec.action
            {
                if let Some(conflict_spec) = catalog.iter().find(|s| s.action == existing.action) {
                    if !conflict_spec.editable {
                        return Err(format!(
                            "`{}` is reserved for {}",
                            new_chord.display_label(false),
                            conflict_spec.label
                        ));
                    }
                    displaced_action_label = Some(conflict_spec.label);
                }
                self.unbind_chord(new_chord);
            }

            self.unbind_action(&spec.action);
            self.bindings.push(KeyBinding {
                chord: new_chord,
                action: spec.action.clone(),
                scope: new_chord.default_scope(),
            });
        } else {
            self.unbind_action(&spec.action);
        }

        Ok(RebindOutcome {
            action_label: spec.label,
            displaced_action_label,
        })
    }

    /// Reset one catalog action back to its default chord, clearing any conflicting action.
    pub fn reset_action(&mut self, action_id: &str) -> Result<RebindOutcome, String> {
        let spec = shortcut_spec_by_id(action_id)
            .ok_or_else(|| format!("unknown shortcut action `{action_id}`"))?;
        self.set_action_chord(action_id, spec.default_chord)
    }

    /// Reset every shortcut back to its default binding.
    pub fn reset_all(&mut self) {
        *self = Self::default();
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

    /// Return the full [`KeyBinding`] bound to `action`, if any.
    pub fn binding_for(&self, action: &Action) -> Option<&KeyBinding> {
        self.bindings
            .iter()
            .find(|binding| &binding.action == action)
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

    /// Remove any bindings for `action`. Returns `true` if at least one binding was removed.
    pub fn unbind_action(&mut self, action: &Action) -> bool {
        let before = self.bindings.len();
        self.bindings.retain(|b| &b.action != action);
        self.bindings.len() != before
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn default_keymap_has_no_duplicate_chords_or_ids_and_covers_roadmap_shortcuts() {
        let catalog = shortcut_catalog();
        let mut seen_ids = HashSet::new();
        for spec in &catalog {
            assert!(
                seen_ids.insert(spec.id),
                "duplicate shortcut id in catalog: {}",
                spec.id
            );
        }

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
            (KeyChord::shift(Key::Left), Action::FirstMove),
            (KeyChord::shift(Key::Right), Action::LastMove),
            (KeyChord::unmodified(Key::Up), Action::PrevVariation),
            (KeyChord::unmodified(Key::Down), Action::NextVariation),
            (
                KeyChord::unmodified(Key::Backspace),
                Action::VariationBranchPoint,
            ),
            (KeyChord::primary(Key::char('r')), Action::ReturnToMainLine),
            (KeyChord::shift(Key::char('m')), Action::PrevMistake),
            (KeyChord::unmodified(Key::char('m')), Action::NextMistake),
            (
                KeyChord::unmodified(Key::char('r')),
                Action::RetryBottomSide,
            ),
            (KeyChord::primary(Key::Left), Action::PrevGame),
            (KeyChord::primary(Key::Right), Action::NextGame),
            (KeyChord::primary(Key::Up), Action::PromoteVariation),
            (KeyChord::primary(Key::char('l')), Action::PromoteToMainLine),
            (KeyChord::primary(Key::Backspace), Action::DeleteFromHere),
            (KeyChord::primary(Key::char('n')), Action::NewGame),
            (KeyChord::primary(Key::char('e')), Action::OpenBoardEditor),
            (KeyChord::primary(Key::char('o')), Action::OpenPgn),
            (KeyChord::primary(Key::char('s')), Action::SavePgn),
            (KeyChord::primary_shift(Key::char('s')), Action::SavePgnAs),
            (KeyChord::primary(Key::char('c')), Action::CopyFen),
            (KeyChord::primary_shift(Key::char('c')), Action::CopyPgn),
            (KeyChord::primary(Key::char('v')), Action::SmartPaste),
            (KeyChord::primary(Key::char(',')), Action::OpenPreferences),
            (KeyChord::unmodified(Key::char('f')), Action::FlipBoard),
            (KeyChord::unmodified(Key::char('c')), Action::ClearDrawings),
            (KeyChord::unmodified(Key::char('a')), Action::ToggleArrows),
            (KeyChord::unmodified(Key::char('b')), Action::ToggleEvalBar),
            (
                KeyChord::unmodified(Key::char('?')),
                Action::ToggleShortcutHelp,
            ),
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
            (KeyChord::unmodified(Key::char('t')), Action::ToggleThreat),
            (
                KeyChord::unmodified(Key::char('x')),
                Action::ExcludeTopSearchMove,
            ),
            (KeyChord::shift(Key::char('x')), Action::ClearSearchFocus),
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
            (KeyChord::alt(Key::char('0')), Action::SetMoveNag(None)),
        ];

        for (chord, action) in expected {
            assert_eq!(keymap.lookup(chord, false), Some(&action));
            assert_eq!(keymap.chord_for(&action), Some(chord));
        }

        // Shift+? produced by US/DE keyboard layouts normalizes to unmodified '?'.
        assert_eq!(
            keymap.lookup(KeyChord::new(Modifiers::SHIFT, Key::char('?')), false),
            Some(&Action::ToggleShortcutHelp)
        );

        // Shift+X arrives as an uppercase glyph and still resolves to "Clear move filter",
        // while plain X keeps excluding the top move.
        assert_eq!(
            keymap.lookup(KeyChord::new(Modifiers::SHIFT, Key::char('X')), false),
            Some(&Action::ClearSearchFocus)
        );
        assert_eq!(
            keymap.lookup(KeyChord::unmodified(Key::char('X')), false),
            Some(&Action::ExcludeTopSearchMove)
        );
        // Single-key search controls never steal input from focused text fields.
        assert_eq!(
            keymap.lookup(KeyChord::unmodified(Key::char('t')), true),
            None
        );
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
            KeyChord::unmodified(Key::char('?')),
            KeyChord::unmodified(Key::Left),
            KeyChord::unmodified(Key::Right),
            KeyChord::shift(Key::Left),
            KeyChord::shift(Key::Right),
            KeyChord::unmodified(Key::Up),
            KeyChord::unmodified(Key::Down),
            KeyChord::unmodified(Key::Backspace),
            KeyChord::primary(Key::Left),
            KeyChord::primary(Key::Right),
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
            keymap.lookup(KeyChord::primary_shift(Key::char('s')), true),
            Some(&Action::SavePgnAs)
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
        assert_eq!(
            keymap.lookup(KeyChord::alt(Key::char('0')), true),
            Some(&Action::SetMoveNag(None))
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
            KeyChord::shift(Key::Left).display_label(false),
            "Shift+Left"
        );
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
            KeyChord::unmodified(Key::char('?')).display_label(false),
            "?"
        );
        assert_eq!(
            KeyChord::unmodified(Key::Escape).display_label(false),
            "Esc"
        );
    }

    #[test]
    fn config_chord_parse_and_round_trip() {
        let chords = [
            KeyChord::unmodified(Key::char('f')),
            KeyChord::unmodified(Key::char('?')),
            KeyChord::unmodified(Key::char('+')),
            KeyChord::shift(Key::Left),
            KeyChord::shift(Key::Right),
            KeyChord::primary(Key::char('s')),
            KeyChord::primary_shift(Key::char('c')),
            KeyChord::primary(Key::char(',')),
            KeyChord::primary(Key::char('+')),
            KeyChord::alt(Key::char('0')),
            KeyChord::unmodified(Key::Space),
            KeyChord::unmodified(Key::Delete),
            KeyChord::unmodified(Key::PageUp),
            KeyChord::unmodified(Key::PageDown),
            KeyChord::unmodified(Key::Tab),
            KeyChord::unmodified(Key::F(12)),
        ];

        for chord in chords {
            let encoded = chord.to_config_string();
            let decoded = KeyChord::parse_config(&encoded)
                .unwrap_or_else(|e| panic!("failed to parse `{encoded}`: {e}"));
            assert_eq!(decoded, chord, "round-trip mismatch for `{encoded}`");
        }

        // Cross-platform aliases parse cleanly into Primary.
        assert_eq!(
            KeyChord::parse_config("Ctrl+Shift+C"),
            Ok(KeyChord::primary_shift(Key::char('c')))
        );
        assert_eq!(
            KeyChord::parse_config("Cmd+L"),
            Ok(KeyChord::primary(Key::char('l')))
        );
        assert_eq!(
            KeyChord::parse_config("Primary++"),
            Ok(KeyChord::primary(Key::Char('+')))
        );
        assert_eq!(
            KeyChord::parse_config("PgUp"),
            Ok(KeyChord::unmodified(Key::PageUp))
        );
        assert!(KeyChord::parse_config("").is_err());
        assert!(KeyChord::parse_config("Ctrl+").is_err());
        assert!(KeyChord::parse_config("Bogus+F").is_err());
    }

    #[test]
    fn rebind_conflict_override_diff_and_reset_round_trip() {
        let mut keymap = Keymap::default();
        assert!(!keymap.has_overrides());
        assert!(keymap.to_overrides().is_empty());

        // Rebind Flip board to `A` (which conflicts with Toggle engine arrows).
        let outcome = keymap
            .set_action_chord("flip_board", Some(KeyChord::unmodified(Key::char('a'))))
            .expect("rebind succeeds");
        assert_eq!(outcome.action_label, "Flip board");
        assert_eq!(outcome.displaced_action_label, Some("Toggle engine arrows"));
        assert_eq!(
            keymap.chord_for(&Action::FlipBoard),
            Some(KeyChord::unmodified(Key::char('a')))
        );
        assert_eq!(keymap.chord_for(&Action::ToggleArrows), None);

        // Bind a previously unbound action (`import_link`).
        keymap
            .set_action_chord("import_link", Some(KeyChord::primary(Key::char('u'))))
            .expect("bind import_link");

        // Overrides diff stores ONLY the three changed entries.
        let overrides = keymap.to_overrides();
        assert_eq!(overrides.len(), 3);
        assert_eq!(overrides.get("flip_board").map(String::as_str), Some("A"));
        assert_eq!(overrides.get("toggle_arrows").map(String::as_str), Some(""));
        assert_eq!(
            overrides.get("import_link").map(String::as_str),
            Some("Primary+U")
        );

        // Reloading from overrides reproduces the exact keymap with zero warnings.
        let (reloaded, warnings) = Keymap::from_overrides(&overrides);
        assert!(warnings.is_empty(), "unexpected warnings: {warnings:?}");
        assert_eq!(
            reloaded.chord_for(&Action::FlipBoard),
            Some(KeyChord::unmodified(Key::char('a')))
        );
        assert_eq!(reloaded.chord_for(&Action::ToggleArrows), None);
        assert_eq!(
            reloaded.chord_for(&Action::OpenLinkImport),
            Some(KeyChord::primary(Key::char('u')))
        );

        // Fixed Esc binding cannot be edited or stolen.
        assert!(keymap.set_action_chord("cancel_interaction", None).is_err());
        assert!(
            keymap
                .set_action_chord("flip_board", Some(KeyChord::unmodified(Key::Escape)))
                .is_err()
        );

        // Resetting `toggle_arrows` restores `A` and displaces `flip_board`.
        let reset_outcome = keymap.reset_action("toggle_arrows").expect("reset");
        assert_eq!(reset_outcome.displaced_action_label, Some("Flip board"));
        assert_eq!(
            keymap.chord_for(&Action::ToggleArrows),
            Some(KeyChord::unmodified(Key::char('a')))
        );
        assert_eq!(keymap.chord_for(&Action::FlipBoard), None);

        // Reset all restores clean defaults.
        keymap.reset_all();
        assert!(!keymap.has_overrides());
        assert_eq!(
            keymap.chord_for(&Action::FlipBoard),
            Some(KeyChord::unmodified(Key::char('f')))
        );
        assert_eq!(keymap.chord_for(&Action::OpenLinkImport), None);
    }

    #[test]
    fn from_overrides_warns_on_invalid_entries_without_panicking() {
        let mut overrides = BTreeMap::new();
        overrides.insert("nonexistent_action".to_string(), "F".to_string());
        overrides.insert("flip_board".to_string(), "BadMod+Z".to_string());
        overrides.insert("cancel_interaction".to_string(), "Q".to_string());
        overrides.insert("first_move".to_string(), "Home".to_string());

        let (keymap, warnings) = Keymap::from_overrides(&overrides);
        assert_eq!(warnings.len(), 3);
        assert_eq!(
            keymap.chord_for(&Action::FirstMove),
            Some(KeyChord::unmodified(Key::Home))
        );
        assert_eq!(
            keymap.chord_for(&Action::FlipBoard),
            Some(KeyChord::unmodified(Key::char('f')))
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

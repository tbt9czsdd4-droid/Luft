//! Menu bar state, shortcut display, and key translation.

use luft::{
    Action, EngineProfile, Key, KeyChord, Menu, MenuEntry, ShortcutCategory, ShortcutScope,
    menu_bar, project_shortcut_cheat_sheet, project_shortcuts_overview,
};
use slint::platform::Key as SlintKey;
use slint::{Keys, Model, ModelRc, SharedString, VecModel};

use crate::UiController;
use crate::ui::{
    EngineMenuItem, MainWindow, MenuBarGroup, MenuBarMenu, MenuBarRow, MenuBarSubmenu,
    PreferencesWindow, ShortcutHelpRow, ShortcutItem,
};

use super::update_model_in_place;

/// Translate Slint's `KeyEvent.text` into our platform-neutral [`Key`].
///
/// Checks special keys before printable chars and falls back to ASCII control-letter
/// decoding (`0x01`..=`0x1a`) when `ctrl_or_meta` is held (for X11/Wayland/Qt backends).
pub(crate) fn slint_text_to_key(text: &str, ctrl_or_meta: bool) -> Option<Key> {
    let mut chars = text.chars();
    let ch = chars.next()?;
    if chars.next().is_some() {
        return None;
    }

    if ch == char::from(SlintKey::LeftArrow) {
        Some(Key::Left)
    } else if ch == char::from(SlintKey::RightArrow) {
        Some(Key::Right)
    } else if ch == char::from(SlintKey::UpArrow) {
        Some(Key::Up)
    } else if ch == char::from(SlintKey::DownArrow) {
        Some(Key::Down)
    } else if ch == char::from(SlintKey::Home) {
        Some(Key::Home)
    } else if ch == char::from(SlintKey::End) {
        Some(Key::End)
    } else if ch == char::from(SlintKey::PageUp) {
        Some(Key::PageUp)
    } else if ch == char::from(SlintKey::PageDown) {
        Some(Key::PageDown)
    } else if ch == char::from(SlintKey::Backspace) {
        Some(Key::Backspace)
    } else if ch == char::from(SlintKey::Delete) {
        Some(Key::Delete)
    } else if ch == char::from(SlintKey::Tab) || ch == char::from(SlintKey::Backtab) {
        Some(Key::Tab)
    } else if ch == char::from(SlintKey::Return) {
        Some(Key::Enter)
    } else if ch == char::from(SlintKey::Escape) {
        Some(Key::Escape)
    } else if ch == char::from(SlintKey::Space) || ch == ' ' {
        Some(Key::Space)
    } else if ch == char::from(SlintKey::F1) {
        Some(Key::F(1))
    } else if ch == char::from(SlintKey::F2) {
        Some(Key::F(2))
    } else if ch == char::from(SlintKey::F3) {
        Some(Key::F(3))
    } else if ch == char::from(SlintKey::F4) {
        Some(Key::F(4))
    } else if ch == char::from(SlintKey::F5) {
        Some(Key::F(5))
    } else if ch == char::from(SlintKey::F6) {
        Some(Key::F(6))
    } else if ch == char::from(SlintKey::F7) {
        Some(Key::F(7))
    } else if ch == char::from(SlintKey::F8) {
        Some(Key::F(8))
    } else if ch == char::from(SlintKey::F9) {
        Some(Key::F(9))
    } else if ch == char::from(SlintKey::F10) {
        Some(Key::F(10))
    } else if ch == char::from(SlintKey::F11) {
        Some(Key::F(11))
    } else if ch == char::from(SlintKey::F12) {
        Some(Key::F(12))
    } else if !ch.is_control() && !('\u{E000}'..='\u{F8FF}').contains(&ch) {
        Some(Key::char(ch))
    } else if ctrl_or_meta && (1..=26).contains(&(ch as u32)) {
        Some(Key::char((b'a' + (ch as u8) - 1) as char))
    } else {
        None
    }
}

pub(crate) fn key_chord_to_slint_keys(chord: Option<KeyChord>) -> Keys {
    let Some(chord) = chord else {
        return Keys::default();
    };
    let mut parts: Vec<String> = Vec::with_capacity(4);
    if chord.modifiers.primary {
        parts.push(if cfg!(target_os = "macos") {
            "Meta".to_owned()
        } else {
            "Control".to_owned()
        });
    }
    if chord.modifiers.alt {
        parts.push("Alt".to_owned());
    }
    if chord.modifiers.shift {
        parts.push("Shift".to_owned());
    }
    let key_part = match chord.key {
        Key::Left => "LeftArrow".to_owned(),
        Key::Right => "RightArrow".to_owned(),
        Key::Up => "UpArrow".to_owned(),
        Key::Down => "DownArrow".to_owned(),
        Key::Home => "Home".to_owned(),
        Key::End => "End".to_owned(),
        Key::PageUp => "PageUp".to_owned(),
        Key::PageDown => "PageDown".to_owned(),
        Key::Backspace => "Backspace".to_owned(),
        Key::Delete => "Delete".to_owned(),
        Key::Tab => "Tab".to_owned(),
        Key::Enter => "Return".to_owned(),
        Key::Escape => "Escape".to_owned(),
        Key::Space => "Space".to_owned(),
        Key::F(n) => format!("F{n}"),
        Key::Char(ch) if ch.is_ascii_alphabetic() => ch.to_ascii_uppercase().to_string(),
        Key::Char(ch) => ch.to_lowercase().to_string(),
    };
    parts.push(match open_menu_key(chord) {
        // Slint reads only the first character for the label and for native menus, but compares
        // all of them with a pressed key. The invisible second one keeps it from matching.
        Some(key) => format!("{}\u{FE0F}", char::from(key)),
        None => key_part,
    });
    Keys::from_parts(parts.iter().map(String::as_str)).unwrap_or_default()
}

/// The Slint key of `chord` if an open menu needs it to move around.
///
/// Slint 1.19 offers a pressed key to the shortcuts of the menu bar before the open menu sees it,
/// so these must not match there. `key-handler` in `main.slint` runs their actions instead.
fn open_menu_key(chord: KeyChord) -> Option<SlintKey> {
    if !chord.modifiers.is_empty() {
        return None;
    }
    match chord.key {
        Key::Left => Some(SlintKey::LeftArrow),
        Key::Right => Some(SlintKey::RightArrow),
        Key::Up => Some(SlintKey::UpArrow),
        Key::Down => Some(SlintKey::DownArrow),
        // Enter needs this too, but Slint refuses a line break with a second character. It matters
        // only if the user gives Enter to a menu command; no command has it by default.
        _ => None,
    }
}

fn menu_row(entry: &MenuEntry) -> MenuBarRow {
    let shortcut = entry.shortcut.as_ref();
    MenuBarRow {
        id: SharedString::from(&entry.id),
        title: SharedString::from(&entry.title),
        enabled: entry.enabled,
        checkable: entry.checked.is_some(),
        checked: entry.checked == Some(true),
        shortcut: key_chord_to_slint_keys(shortcut.map(|binding| binding.chord)),
        pauses_while_typing: shortcut
            .is_some_and(|binding| binding.scope == ShortcutScope::NoTextInput),
    }
}

fn menu_rows(entries: &[MenuEntry]) -> ModelRc<MenuBarRow> {
    ModelRc::new(entries.iter().map(menu_row).collect::<VecModel<_>>())
}

fn update_menu_rows(shown: &ModelRc<MenuBarRow>, entries: &[MenuEntry]) {
    // INVARIANT: `menu_rows` made this model.
    if let Some(rows) = shown.as_any().downcast_ref::<VecModel<MenuBarRow>>() {
        update_model_in_place(rows, entries.iter().map(menu_row));
    }
}

fn menu_model(menu: &Menu) -> MenuBarMenu {
    let groups = menu.groups.iter().map(|group| {
        let submenus = group.submenus.iter().map(|submenu| MenuBarSubmenu {
            title: SharedString::from(submenu.title),
            rows: menu_rows(&submenu.entries),
        });
        MenuBarGroup {
            rows: menu_rows(&group.entries),
            submenus: ModelRc::new(submenus.collect::<VecModel<_>>()),
        }
    });
    MenuBarMenu {
        title: SharedString::from(menu.title),
        groups: ModelRc::new(groups.collect::<VecModel<_>>()),
    }
}

impl UiController {
    fn menu_bar(&self) -> Vec<Menu> {
        let can_exclude_top_move = self.active_batch.is_none() && !self.analysis_rows.is_empty();
        menu_bar(
            &self.state,
            &self.keymap,
            self.config.config(),
            can_exclude_top_move,
        )
    }

    /// Action of the menu entry `id`.
    pub(crate) fn menu_action(&self, id: &str) -> Option<Action> {
        let mut entries = self.menu_bar().into_iter().flat_map(Menu::into_entries);
        entries.find(|entry| entry.id == id)?.action
    }

    pub(super) fn sync_menu_shortcuts(&self, window: &MainWindow) {
        self.sync_menu(window);
        window.set_analysis_key(self.analysis_key_label());
        // The card names the analysis key.
        self.sync_retry_card(window);
    }

    pub(super) fn sync_shortcut_help(&self, window: &MainWindow) {
        let is_macos = cfg!(target_os = "macos");
        let open = self.state.shortcut_help_open();
        window.set_shortcut_help_open(open);
        if !open {
            return;
        }

        let all_rows = project_shortcut_cheat_sheet(&self.keymap, is_macos);
        let mut left = Vec::new();
        let mut right = Vec::new();
        let mut in_right = false;
        for row in all_rows {
            if row.is_header
                && (row.label == ShortcutCategory::BoardAndView.title()
                    || row.label == ShortcutCategory::FileAndEdit.title()
                    || row.label == ShortcutCategory::Annotations.title())
            {
                in_right = true;
            }
            let item = ShortcutHelpRow {
                is_header: row.is_header,
                label: SharedString::from(row.label),
                shortcut: SharedString::from(row.shortcut),
            };
            if in_right {
                right.push(item);
            } else {
                left.push(item);
            }
        }
        window.set_shortcut_help_left(ModelRc::new(VecModel::from(left)));
        window.set_shortcut_help_right(ModelRc::new(VecModel::from(right)));

        let tip = match self.keymap.chord_for(&Action::ToggleShortcutHelp) {
            Some(chord) => format!("Press {} or Esc to close", chord.display_label(is_macos)),
            None => "Press Esc to close".to_owned(),
        };
        window.set_shortcut_help_tip(SharedString::from(tip));
    }

    /// Shows the current state in the menu bar. Menus and groups never change, and only rows that
    /// differ are updated, so this is cheap to call.
    pub(crate) fn sync_menu(&self, window: &MainWindow) {
        window.set_menu_analysis_enabled(self.state.analysis_enabled());
        window.set_menu_show_engine_stats(self.state.analysis_config().show_lc0_stats);

        let menus = self.menu_bar();
        let shown = window.get_menu_bar();
        if shown.row_count() == 0 {
            let menus = menus.iter().map(menu_model);
            window.set_menu_bar(ModelRc::new(menus.collect::<VecModel<_>>()));
            return;
        }
        for (menu, shown) in menus.iter().zip(shown.iter()) {
            for (group, shown) in menu.groups.iter().zip(shown.groups.iter()) {
                update_menu_rows(&shown.rows, &group.entries);
                for (submenu, shown) in group.submenus.iter().zip(shown.submenus.iter()) {
                    update_menu_rows(&shown.rows, &submenu.entries);
                }
            }
        }
    }

    pub(crate) fn sync_engine_menu(&self, window: &MainWindow) {
        let config = self.config.config();
        let active_profile = config.active_engine_profile();
        let active = active_profile.map(|p| p.id.as_str());
        let active_name = active_profile.map_or("", EngineProfile::display_name);
        let items: Vec<EngineMenuItem> = config
            .engines
            .iter()
            .map(|profile| EngineMenuItem {
                id: SharedString::from(profile.id.as_str()),
                title: SharedString::from(profile.display_name()),
                active: Some(profile.id.as_str()) == active,
            })
            .collect();
        window.set_engine_profiles(ModelRc::new(VecModel::from(items)));
        window.set_active_engine_name(SharedString::from(active_name));
        self.sync_menu(window);
    }

    pub(crate) fn sync_shortcuts_preferences(&self, pref: &PreferencesWindow) {
        let shortcuts: Vec<ShortcutItem> = project_shortcuts_overview(
            &self.keymap,
            cfg!(target_os = "macos"),
            self.shortcut_recording_id.as_deref(),
        )
        .into_iter()
        .map(|row| ShortcutItem {
            is_header: row.is_header,
            action_id: SharedString::from(row.action_id),
            label: SharedString::from(row.label),
            shortcut: SharedString::from(row.shortcut),
            editable: row.editable,
            modified: row.modified,
            unbound: row.unbound,
            recording: row.recording,
        })
        .collect();
        pref.set_shortcuts(ModelRc::new(VecModel::from(shortcuts)));
        pref.set_shortcuts_has_overrides(self.keymap.has_overrides());
        pref.set_shortcut_recording_id(
            self.shortcut_recording_id
                .as_deref()
                .map(SharedString::from)
                .unwrap_or_default(),
        );
        match &self.shortcut_notice {
            Some((msg, is_error)) => {
                pref.set_shortcut_notice(SharedString::from(msg.as_str()));
                pref.set_shortcut_notice_is_error(*is_error);
            }
            None => {
                pref.set_shortcut_notice(SharedString::new());
                pref.set_shortcut_notice_is_error(false);
            }
        }
    }
}

//! Menu bar state, shortcut display, and key translation.

use luft::{
    Action, ArrowLabel, ArrowStyle, EngineProfile, EvalBarSide, Key, KeyChord, Keymap, MenuCommand,
    OpeningNamePosition, ShortcutCategory, ShortcutScope, project_menu_state,
    project_shortcut_cheat_sheet, project_shortcuts_overview,
};
use slint::platform::Key as SlintKey;
use slint::{Keys, ModelRc, SharedString, VecModel};

use crate::UiController;
use crate::ui::{
    EngineMenuItem, MainWindow, MenuChoice, MenuShortcut, MenuShortcuts, PreferencesWindow,
    ShortcutHelpRow, ShortcutItem,
};

/// Prefix of `menu-action` ids that select an engine profile (`engine:<id>`).
pub(crate) const ENGINE_MENU_PREFIX: &str = "engine:";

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
    parts.push(key_part);
    Keys::from_parts(parts.iter().map(String::as_str)).unwrap_or_default()
}

fn menu_shortcut_for(keymap: &Keymap, action: &Action) -> MenuShortcut {
    match keymap.binding_for(action) {
        Some(binding) => MenuShortcut {
            keys: key_chord_to_slint_keys(Some(binding.chord)),
            no_text_input: binding.scope == ShortcutScope::NoTextInput,
        },
        None => MenuShortcut {
            keys: Keys::default(),
            no_text_input: false,
        },
    }
}

impl UiController {
    pub(super) fn sync_menu_shortcuts(&self, window: &MainWindow) {
        let bind = |action: Action| menu_shortcut_for(&self.keymap, &action);
        window.set_menu_shortcuts(MenuShortcuts {
            new_game: bind(Action::NewGame),
            setup_position: bind(Action::OpenBoardEditor),
            open_pgn: bind(Action::OpenPgn),
            import_link: bind(Action::OpenLinkImport),
            import_image: bind(Action::ImportImage),
            save_pgn: bind(Action::SavePgn),
            save_pgn_as: bind(Action::SavePgnAs),
            undo: bind(Action::Undo),
            redo: bind(Action::Redo),
            copy_fen: bind(Action::CopyFen),
            copy_pgn: bind(Action::CopyPgn),
            smart_paste: bind(Action::SmartPaste),
            preferences: bind(Action::OpenPreferences),
            flip_board: bind(Action::FlipBoard),
            clear_drawings: bind(Action::ClearDrawings),
            show_engine_arrows: bind(Action::ToggleArrows),
            show_eval_bar: bind(Action::ToggleEvalBar),
            toggle_analysis: bind(Action::ToggleAnalysis),
            whole_game_analysis: bind(Action::OpenGameAnalysis),
            remove_auto_annotations: bind(Action::RemoveAutoAnnotations),
            play_engine_line_1: bind(Action::PlayEngineLine(0)),
            play_engine_line_2: bind(Action::PlayEngineLine(1)),
            play_engine_line_3: bind(Action::PlayEngineLine(2)),
            play_engine_line_4: bind(Action::PlayEngineLine(3)),
            exclude_top_search_move: bind(Action::ExcludeTopSearchMove),
            clear_search_focus: bind(Action::ClearSearchFocus),
            show_threat: bind(Action::ToggleThreat),
            first_move: bind(Action::FirstMove),
            prev_move: bind(Action::PrevMove),
            next_move: bind(Action::NextMove),
            last_move: bind(Action::LastMove),
            prev_variation: bind(Action::PrevVariation),
            next_variation: bind(Action::NextVariation),
            variation_branch_point: bind(Action::VariationBranchPoint),
            return_to_main_line: bind(Action::ReturnToMainLine),
            prev_mistake: bind(Action::PrevMistake),
            next_mistake: bind(Action::NextMistake),
            prev_game: bind(Action::PrevGame),
            next_game: bind(Action::NextGame),
            promote_variation: bind(Action::PromoteVariation),
            promote_to_main_line: bind(Action::PromoteToMainLine),
            delete_from_here: bind(Action::DeleteFromHere),
            shortcut_help: bind(Action::ToggleShortcutHelp),
        });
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

    pub(crate) fn sync_menu(&self, window: &MainWindow) {
        let menu = project_menu_state(&self.state);
        window.set_menu_has_multiple_games(menu.has_multiple_games);
        window.set_menu_board_flipped(menu.board_flipped);
        window.set_menu_can_undo(menu.can_undo);
        window.set_menu_can_redo(menu.can_redo);
        window.set_menu_has_drawings(menu.has_drawings);
        window.set_menu_has_auto_annotations(menu.has_auto_annotations);
        window.set_menu_can_go_back(menu.can_go_back);
        window.set_menu_can_go_forward(menu.can_go_forward);
        window.set_menu_can_prev_variation(menu.can_prev_variation);
        window.set_menu_can_next_variation(menu.can_next_variation);
        window.set_menu_is_in_variation(menu.is_in_variation);
        window.set_menu_can_delete_from_here(menu.can_delete_from_here);
        window.set_menu_analysis_enabled(menu.analysis_enabled);
        window.set_menu_retrying(menu.retrying);
        window.set_menu_has_search_focus(menu.has_search_focus);
        window.set_menu_show_threat(menu.show_threat);
        window.set_menu_engine_io_logging(menu.engine_io_logging);
        window.set_menu_show_engine_stats(menu.show_engine_stats);
        window.set_menu_show_engine_arrows(menu.show_engine_arrows);
        window.set_menu_show_next_move_arrow(menu.show_next_move_arrow);
        // Rebuilt every time so a clicked radio item never keeps a stale check mark.
        let style_choices: Vec<MenuChoice> = ArrowStyle::ALL
            .into_iter()
            .map(|style| MenuChoice {
                id: SharedString::from(MenuCommand::ArrowStyle(style).as_id()),
                title: SharedString::from(style.title()),
                active: style == menu.arrow_style,
            })
            .collect();
        window.set_arrow_style_choices(ModelRc::new(VecModel::from(style_choices)));
        let choices: Vec<MenuChoice> = ArrowLabel::ALL
            .into_iter()
            .map(|label| MenuChoice {
                id: SharedString::from(MenuCommand::ArrowLabel(label).as_id()),
                title: SharedString::from(label.title()),
                active: label == menu.arrow_label,
            })
            .collect();
        window.set_arrow_label_choices(ModelRc::new(VecModel::from(choices)));
        window.set_menu_show_eval_bar(menu.show_eval_bar);
        let sides: Vec<MenuChoice> = EvalBarSide::ALL
            .into_iter()
            .map(|side| MenuChoice {
                id: SharedString::from(MenuCommand::EvalBarSide(side).as_id()),
                title: SharedString::from(side.title()),
                active: side == menu.eval_bar_side,
            })
            .collect();
        window.set_eval_bar_side_choices(ModelRc::new(VecModel::from(sides)));
        window.set_menu_show_players(menu.show_players);
        window.set_menu_show_opening_name(menu.show_opening_name);
        let opening_positions: Vec<MenuChoice> = OpeningNamePosition::ALL
            .into_iter()
            .map(|pos| MenuChoice {
                id: SharedString::from(MenuCommand::OpeningNamePosition(pos).as_id()),
                title: SharedString::from(pos.title()),
                active: pos == menu.opening_name_position,
            })
            .collect();
        window.set_opening_name_position_choices(ModelRc::new(VecModel::from(opening_positions)));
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

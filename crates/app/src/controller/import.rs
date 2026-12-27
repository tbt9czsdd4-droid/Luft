//! Clipboard paste, link import, file I/O results, and the game picker.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use luft::{
    Action, ChessLink, FileIoEvent, GamePicker, LinkImportEvent, LinkList, ParsedLink, ParsedPaste,
    PathPickTarget, PictureLink, PictureList, PreferenceUpdate, UciOptionValue, VisionImageSource,
    VisionRequest, parse_link, parse_smart_paste,
};
use slint::{ComponentHandle, Model, SharedString};

use super::board_editor::rgba_image_region_to_slint;
use super::engine_options::set_engine_path;
use crate::ui::{GamePickerItem, MainWindow};
use crate::{ActiveLinkImport, UiController};

/// Side of a board in the game picker, as in `main.slint`.
const PICKER_PICTURE_SIDE: f32 = 70.0;

impl UiController {
    pub(super) fn sync_game_picker(&mut self, window: &MainWindow) {
        let open = self.state.game_picker_open();
        let was_open = window.get_game_picker_open();
        window.set_game_picker_open(open);
        window.set_game_badge_label(SharedString::from(self.state.store().game_badge_label()));

        if !open {
            self.game_picker = None;
            self.game_picker_pictures.clear();
            if self.game_picker_items_model.row_count() > 0 {
                self.game_picker_items_model.set_vec(Vec::new());
            }
            if was_open {
                window.invoke_focus_main_keys();
            }
            return;
        }

        if self.game_picker.is_none() {
            let store = self.state.store();
            // Drawn pixel by pixel, because thin lines look ragged when the window scales them.
            let side = (PICKER_PICTURE_SIDE * window.window().scale_factor()).round() as u32;
            self.game_picker = Some(GamePicker::new(store));
            self.game_picker_pictures = store.pictures().map_or_else(Vec::new, |pictures| {
                (0..store.len())
                    .map(|index| {
                        let rect = pictures.board_rect(index);
                        rgba_image_region_to_slint(pictures.image(), rect, side)
                    })
                    .collect()
            });
            window.set_game_picker_pictures(
                i32::try_from(self.game_picker_pictures.len()).unwrap_or(i32::MAX),
            );
            window.set_game_picker_filter(SharedString::new());
            self.sync_game_picker_items(window);
        }
    }

    /// Show the games that match the picker's filter.
    fn sync_game_picker_items(&self, window: &MainWindow) {
        let Some(picker) = &self.game_picker else {
            return;
        };
        let games = picker.visible_games();
        let pictures = self.state.store().pictures();
        let noun = if pictures.is_some() {
            "positions"
        } else {
            "games"
        };
        let mut count = if games.len() == picker.total() {
            format!("{} {noun}", picker.total())
        } else {
            format!("{} of {} {noun}", games.len(), picker.total())
        };
        if let Some(unchecked @ 1..) = pictures.map(PictureList::unchecked) {
            count.push_str(&format!(" · {unchecked} to check"));
        }
        let subtitle = match self.state.store().file_name() {
            Some(name) => format!("{name} · {count}"),
            None => count,
        };
        window.set_game_picker_subtitle(SharedString::from(subtitle));

        let items: Vec<GamePickerItem> = games
            .map(|summary| GamePickerItem {
                index: i32::try_from(summary.index).unwrap_or(0),
                number_label: SharedString::from(summary.number_label.as_str()),
                title: SharedString::from(summary.title.as_str()),
                subtitle: SharedString::from(summary.subtitle.as_str()),
                result: SharedString::from(summary.result.as_str()),
                is_active: summary.is_active,
                needs_check: summary.needs_check,
                picture: self
                    .game_picker_pictures
                    .get(summary.index)
                    .cloned()
                    .unwrap_or_default(),
            })
            .collect();
        self.game_picker_items_model.set_vec(items);
        self.sync_game_picker_selection(window);
    }

    /// Highlight the picker's selected row and scroll it into view.
    fn sync_game_picker_selection(&self, window: &MainWindow) {
        let row = self
            .game_picker
            .as_ref()
            .and_then(GamePicker::selected_row)
            .and_then(|row| i32::try_from(row).ok())
            .unwrap_or(-1);
        window.set_game_picker_selected_row(row);
        // A new filter often keeps the row number, so the row alone cannot trigger the scroll.
        window.set_game_picker_scroll_gen(window.get_game_picker_scroll_gen().wrapping_add(1));
    }

    pub(crate) fn filter_game_picker(&mut self, filter: &str, window: &MainWindow) {
        if let Some(picker) = &mut self.game_picker {
            picker.set_filter(filter);
            self.sync_game_picker_items(window);
        }
    }

    pub(crate) fn move_game_picker_selection(&mut self, rows: i32, window: &MainWindow) {
        if let Some(picker) = &mut self.game_picker
            && let Ok(rows) = isize::try_from(rows)
        {
            picker.move_selection(rows);
            self.sync_game_picker_selection(window);
        }
    }

    /// Open the selected game; without a match the picker stays open.
    pub(crate) fn accept_game_picker_selection(&mut self, window: &MainWindow) {
        if let Some(index) = self
            .game_picker
            .as_ref()
            .and_then(GamePicker::selected_game)
        {
            self.dispatch(window, Action::SelectGame(index));
        }
    }

    pub(super) fn sync_link_import_dialog(&mut self, window: &MainWindow, opened_or_closed: bool) {
        let open = self.state.link_import_open();
        let was_open = window.get_link_import_open();
        if open && !was_open {
            self.link_import_url_text.clear();
            self.link_import_error.clear();
        }
        window.set_link_import_open(open);
        self.sync_link_import_dialog_fields(window);
        if opened_or_closed && was_open && !open {
            window.invoke_focus_main_keys();
        }
    }

    pub(crate) fn sync_link_import_dialog_fields(&self, window: &MainWindow) {
        if window.get_link_import_url().as_str() != self.link_import_url_text.as_str() {
            window.set_link_import_url(SharedString::from(self.link_import_url_text.as_str()));
        }
        let parsed = parse_link(&self.link_import_url_text).ok();
        let hint = match &parsed {
            Some(ParsedLink::Fetch(link)) => format!("Will import {link}"),
            Some(ParsedLink::Position(_)) => "Will open the position in this link".to_owned(),
            Some(ParsedLink::Picture(link)) => {
                format!(
                    "Will download the picture from {} and read its board",
                    link.host
                )
            }
            None => String::new(),
        };
        window.set_link_import_hint(SharedString::from(hint));
        window.set_link_import_error(SharedString::from(self.link_import_error.as_str()));
        window.set_link_import_can_submit(parsed.is_some());
    }

    pub(super) fn sync_link_import_progress(&self, window: &MainWindow) {
        if let Some(active) = &self.active_link_import {
            window.set_link_import_running(true);
            window.set_link_import_status(SharedString::from(active.status.as_str()));
        } else {
            window.set_link_import_running(false);
            window.set_link_import_status(SharedString::new());
        }
    }

    pub(super) fn start_link_import(
        &mut self,
        link: ChessLink,
        list: Option<LinkList>,
        window: &MainWindow,
    ) {
        let message = format!("Fetching {link}...");
        let status = match &list {
            Some(list) => list.progress(&message),
            None => message,
        };
        let request_id = self.link_import.submit(link);
        self.show_link_import(request_id, status, list, window);
    }

    /// Download the picture behind a pasted link. Its board is recognized once it is here.
    pub(super) fn start_picture_download(&mut self, link: PictureLink, window: &MainWindow) {
        let status = format!("Fetching the picture from {}...", link.host);
        let request_id = self.link_import.submit_picture(link);
        self.show_link_import(request_id, status, None, window);
    }

    fn show_link_import(
        &mut self,
        request_id: u64,
        status: String,
        list: Option<LinkList>,
        window: &MainWindow,
    ) {
        self.active_link_import = Some(ActiveLinkImport {
            request_id,
            status,
            list,
        });
        self.clear_banner(window);
        self.sync_link_import_progress(window);
        self.sync_background_poll_timer();
    }

    /// Fetch the next link of the list, or load the list when there is none left.
    pub(super) fn continue_link_list(&mut self, mut list: LinkList, window: &MainWindow) {
        match list.next_link() {
            Some(link) => self.start_link_import(link, Some(list), window),
            None => self.dispatch(window, Action::LinkListImported(list)),
        }
    }

    /// Take the finished import, unless it was cancelled or replaced meanwhile.
    fn take_link_import(
        &mut self,
        request_id: u64,
        window: &MainWindow,
    ) -> Option<ActiveLinkImport> {
        let finished = self
            .active_link_import
            .take_if(|active| active.request_id == request_id)?;
        self.sync_link_import_progress(window);
        Some(finished)
    }

    pub(super) fn cancel_link_import(&mut self, window: &MainWindow) {
        if self.active_link_import.take().is_some() {
            self.sync_link_import_progress(window);
            self.set_banner(window, "Link import cancelled", false);
            self.sync_background_poll_timer();
        }
    }

    pub(crate) fn poll_link_import(&mut self, window: &MainWindow) {
        let events = self.link_import.drain_events();
        for event in events {
            match event {
                LinkImportEvent::Progress {
                    request_id,
                    message,
                } => {
                    if let Some(active) = &mut self.active_link_import
                        && active.request_id == request_id
                    {
                        active.status = match &active.list {
                            Some(list) => list.progress(&message),
                            None => message,
                        };
                        self.sync_link_import_progress(window);
                    }
                }
                LinkImportEvent::Loaded { request_id, result } => {
                    let Some(finished) = self.take_link_import(request_id, window) else {
                        continue;
                    };
                    if let Some(mut list) = finished.list {
                        list.add(result);
                        self.continue_link_list(list, window);
                    } else {
                        self.dispatch(window, Action::LinkImported(result));
                    }
                }
                LinkImportEvent::PictureLoaded {
                    request_id,
                    host,
                    image,
                } => {
                    if self.take_link_import(request_id, window).is_some() {
                        let source = VisionImageSource::Link { host };
                        let request = VisionRequest::RecognizeImage { source, image };
                        self.start_vision_recognition(request, window, false);
                    }
                }
                LinkImportEvent::Failed {
                    request_id,
                    error,
                    site_unavailable,
                    ..
                } => {
                    let Some(finished) = self.take_link_import(request_id, window) else {
                        continue;
                    };
                    if let Some(mut list) = finished.list {
                        list.fail(error, site_unavailable);
                        self.continue_link_list(list, window);
                    } else {
                        self.dispatch(window, Action::LinkImportFailed(error));
                    }
                }
            }
        }
    }

    /// Files that were copied in the file manager.
    pub(super) fn copied_files(&mut self) -> Vec<PathBuf> {
        self.clipboard.get_files().unwrap_or_else(|err| {
            // Reading the text of the same clipboard comes next and reports its own error.
            eprintln!("luft: {err:#}");
            Vec::new()
        })
    }

    /// What to add to the message about `opened`, if other files were pasted with it.
    pub(super) fn files_left_out_note(&self, opened: &Path) -> Option<String> {
        let (_, count) = self
            .files_left_out
            .as_ref()
            .filter(|(path, _)| path == opened)?;
        Some(match count {
            1 => "the other file was left out".to_owned(),
            count => format!("the other {count} files were left out"),
        })
    }

    /// Add that note to the message on display.
    pub(super) fn show_files_left_out(&mut self, opened: &Path, window: &MainWindow) {
        if let Some(note) = self.files_left_out_note(opened) {
            self.files_left_out = None;
            let text = format!("{} — {note}", window.get_status_banner_text());
            self.set_banner(window, &text, window.get_status_banner_is_error());
        }
    }

    pub(super) fn handle_smart_paste_from_clipboard(&mut self, window: &MainWindow) {
        // Files go first: with them, macOS also offers their names as text and an icon as a
        // picture, and Windows offers nothing else.
        let files = self.copied_files();
        if !files.is_empty() {
            let effects = self.state.apply(Action::OpenPastedFiles(files));
            self.apply_effects(&effects, window);
            return;
        }
        match self.clipboard.get_text() {
            Ok(Some(text)) => {
                // Priority 1: text FEN / PGN / game URL / paths or `file://` URIs of local files.
                if parse_smart_paste(&text)
                    .is_ok_and(|parsed| !matches!(parsed, ParsedPaste::PictureLink(_)))
                {
                    let paste_effects = self.state.apply(Action::ApplySmartPaste(text));
                    self.apply_effects(&paste_effects, window);
                    return;
                }
                // Priority 2: if text was empty/unrecognized/non-chess URL (e.g. browser
                // "Copy Image" placing alt-text or image URL alongside an RGBA bitmap),
                // prefer the clipboard bitmap when present. So a picture that is already here is
                // not downloaded again.
                if let Ok(Some(image)) = self.clipboard.get_image() {
                    let paste_effects = self
                        .state
                        .apply(Action::RecognizeClipboardImage(Arc::new(image)));
                    self.apply_effects(&paste_effects, window);
                    return;
                }
                // Otherwise download the linked picture, or surface the specific diagnostic.
                let paste_effects = self.state.apply(Action::ApplySmartPaste(text));
                self.apply_effects(&paste_effects, window);
            }
            Ok(None) => match self.clipboard.get_image() {
                Ok(Some(image)) => {
                    let paste_effects = self
                        .state
                        .apply(Action::RecognizeClipboardImage(Arc::new(image)));
                    self.apply_effects(&paste_effects, window);
                }
                Ok(None) => {
                    self.set_banner(
                        window,
                        "Clipboard is empty or does not contain text or an image",
                        true,
                    );
                }
                Err(err) => {
                    eprintln!("luft: {err:#}");
                    self.set_banner(window, "Failed to read image from system clipboard", true);
                }
            },
            Err(text_err) => {
                // Some X11/Wayland clipboards return an error for text when only image MIME
                // types are offered; try reading an RGBA bitmap before failing.
                if let Ok(Some(image)) = self.clipboard.get_image() {
                    let paste_effects = self
                        .state
                        .apply(Action::RecognizeClipboardImage(Arc::new(image)));
                    self.apply_effects(&paste_effects, window);
                } else {
                    eprintln!("luft: {text_err:#}");
                    self.set_banner(window, "Failed to read system clipboard", true);
                }
            }
        }
    }

    /// Open the PGN file given on the command line.
    ///
    /// Its result arrives moments after the window, so a startup warning in the banner is kept
    /// to be shown together with it.
    pub(crate) fn open_startup_file(&mut self, path: PathBuf, window: &MainWindow) {
        if window.get_status_banner_is_error() {
            self.startup_warning = Some(window.get_status_banner_text());
        }
        self.dispatch(window, Action::OpenPgnFile(path));
    }

    /// Put a startup warning back into the banner that the startup file's result replaced.
    fn restore_startup_warning(&mut self, window: &MainWindow) {
        if let Some(warning) = self.startup_warning.take() {
            let text = format!("{warning} | {}", window.get_status_banner_text());
            self.set_banner(window, &text, true);
        }
    }

    pub(super) fn remember_recent_file(&mut self, path: &Path, window: &MainWindow) {
        let latest = self.config.config().recent_files.first();
        if latest.is_some_and(|latest| latest == path) {
            return;
        }
        let saved = self
            .config
            .update_recent_files(|config| config.add_recent_file(path));
        if let Err(err) = saved {
            // The file itself is open, so this deserves no message in the window.
            eprintln!("luft: failed to save the recent files: {err:#}");
        }
        self.sync_menu(window);
    }

    pub(super) fn clear_recent_files(&mut self, window: &MainWindow) {
        let saved = self
            .config
            .update_recent_files(|config| config.recent_files.clear());
        if let Err(err) = saved {
            self.set_banner(window, &format!("Failed to save config: {err:#}"), true);
        }
        self.sync_menu(window);
    }

    pub(crate) fn poll_file_io(&mut self, window: &MainWindow) {
        let events = self.file_io.drain_events();
        self.state.set_save_in_flight(self.file_io.save_in_flight());
        for event in events {
            match event {
                FileIoEvent::Opened {
                    path,
                    games,
                    skipped,
                } => {
                    let opened = path.clone();
                    self.dispatch(
                        window,
                        Action::PgnFileLoaded {
                            path,
                            games,
                            skipped,
                        },
                    );
                    self.show_files_left_out(&opened, window);
                    self.restore_startup_warning(window);
                }
                FileIoEvent::ImagePathPicked { path } => {
                    self.dispatch(window, Action::RecognizeImageFile(path));
                }
                FileIoEvent::Saved { path, token } => {
                    self.dispatch(window, Action::PgnFileSaved { path, token });
                }
                FileIoEvent::PathPicked { target, path } => match target {
                    PathPickTarget::EngineBinary { profile_id } => {
                        if let Some(mut profile) =
                            self.config.config().engine_by_id(&profile_id).cloned()
                        {
                            set_engine_path(&mut profile, path);
                            self.dispatch(
                                window,
                                Action::UpdatePreference(PreferenceUpdate::UpdateEngineProfile(
                                    profile,
                                )),
                            );
                        }
                    }
                    PathPickTarget::EngineWeightsFile { profile_id } => {
                        let value = UciOptionValue::String(path.to_string_lossy().into_owned());
                        self.set_engine_option(profile_id, "WeightsFile", Some(value), window);
                    }
                    PathPickTarget::EngineSyzygyPath { profile_id } => {
                        let value = UciOptionValue::String(path.to_string_lossy().into_owned());
                        self.set_engine_option(profile_id, "SyzygyPath", Some(value), window);
                    }
                },
                FileIoEvent::Cancelled => {
                    self.dispatch(window, Action::FileDialogCancelled);
                }
                FileIoEvent::Failed(msg) => {
                    self.dispatch(window, Action::FileIoFailed(msg));
                    self.restore_startup_warning(window);
                }
            }
        }
    }
}

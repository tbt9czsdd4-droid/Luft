//! Clipboard paste, link import, file I/O results, and the game picker.

use std::path::Path;
use std::sync::Arc;

use luft::{
    Action, ChessLink, FileIoEvent, LinkImportEvent, PathPickTarget, PreferenceUpdate,
    UciOptionValue, infer_engine_name_from_path, parse_chess_url, parse_smart_paste,
};
use slint::{Model, SharedString};

use crate::ui::{GamePickerItem, MainWindow};
use crate::{ActiveLinkImport, UiController};

impl UiController {
    pub(super) fn sync_game_picker(&self, window: &MainWindow) {
        let store = self.state.store();
        let open = self.state.game_picker_open();
        window.set_game_picker_open(open);
        window.set_game_badge_label(SharedString::from(store.game_badge_label()));

        if !open {
            if self.game_picker_items_model.row_count() > 0 {
                self.game_picker_items_model.set_vec(Vec::new());
            }
            return;
        }

        let subtitle = match store
            .file_path()
            .and_then(Path::file_name)
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
        {
            Some(name) => format!("{name} · {} games", store.len()),
            None => format!("{} games", store.len()),
        };
        window.set_game_picker_subtitle(SharedString::from(subtitle));

        let items: Vec<GamePickerItem> = store
            .summaries()
            .into_iter()
            .map(|summary| GamePickerItem {
                index: i32::try_from(summary.index).unwrap_or(0),
                number_label: SharedString::from(summary.number_label),
                title: SharedString::from(summary.title),
                subtitle: SharedString::from(summary.subtitle),
                result: SharedString::from(summary.result),
                is_active: summary.is_active,
            })
            .collect();
        self.game_picker_items_model.set_vec(items);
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
        let parsed = parse_chess_url(&self.link_import_url_text).ok();
        let hint = parsed
            .as_ref()
            .map(|link| format!("Will import {link}"))
            .unwrap_or_default();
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

    pub(super) fn start_link_import(&mut self, link: ChessLink, window: &MainWindow) {
        let initial_status = format!("Fetching {link}...");
        let request_id = self.link_import.submit(link);
        self.active_link_import = Some(ActiveLinkImport {
            request_id,
            status: initial_status,
        });
        Self::clear_status_banner(window);
        self.sync_link_import_progress(window);
        self.sync_background_poll_timer();
    }

    pub(super) fn cancel_link_import(&mut self, window: &MainWindow) {
        if self.active_link_import.take().is_some() {
            self.sync_link_import_progress(window);
            Self::set_status_banner(window, "Link import cancelled", false);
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
                        active.status = message;
                        self.sync_link_import_progress(window);
                    }
                }
                LinkImportEvent::Loaded { request_id, result } => {
                    if self
                        .active_link_import
                        .as_ref()
                        .is_some_and(|active| active.request_id == request_id)
                    {
                        self.active_link_import = None;
                        self.sync_link_import_progress(window);
                        self.dispatch(window, Action::LinkImported(result));
                    }
                }
                LinkImportEvent::Failed {
                    request_id, error, ..
                } => {
                    if self
                        .active_link_import
                        .as_ref()
                        .is_some_and(|active| active.request_id == request_id)
                    {
                        self.active_link_import = None;
                        self.sync_link_import_progress(window);
                        self.dispatch(window, Action::LinkImportFailed(error));
                    }
                }
            }
        }
    }

    pub(super) fn handle_smart_paste_from_clipboard(&mut self, window: &MainWindow) {
        match self.clipboard.get_text() {
            Ok(Some(text)) => {
                // Priority 1: text FEN / PGN / game URL / local image path or `file://` URI.
                if parse_smart_paste(&text).is_ok() {
                    let paste_effects = self.state.apply(Action::ApplySmartPaste(text));
                    self.apply_effects(&paste_effects, window);
                    return;
                }
                // Priority 2: if text was empty/unrecognized/non-chess URL (e.g. browser
                // "Copy Image" placing alt-text or image URL alongside an RGBA bitmap),
                // prefer the clipboard bitmap when present.
                if let Ok(Some(image)) = self.clipboard.get_image() {
                    let paste_effects = self
                        .state
                        .apply(Action::RecognizeClipboardImage(Arc::new(image)));
                    self.apply_effects(&paste_effects, window);
                    return;
                }
                // Otherwise surface the specific text Smart Paste diagnostic.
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

    pub(crate) fn poll_file_io(&mut self, window: &MainWindow) {
        let events = self.file_io.drain_events();
        self.state.set_save_in_flight(self.file_io.save_in_flight());
        for event in events {
            match event {
                FileIoEvent::Opened { path, games } => {
                    self.dispatch(window, Action::PgnFileLoaded { path, games });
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
                            profile.path = path.clone();
                            if (profile.name.trim().is_empty()
                                || profile.name.trim() == "New Engine")
                                && let Some(inferred) = infer_engine_name_from_path(&path)
                            {
                                profile.name = inferred;
                            }
                            self.dispatch(
                                window,
                                Action::UpdatePreference(PreferenceUpdate::UpdateEngineProfile(
                                    profile,
                                )),
                            );
                        }
                    }
                    PathPickTarget::EngineWeightsFile { profile_id } => {
                        self.dispatch(
                            window,
                            Action::UpdatePreference(PreferenceUpdate::SetEngineUciOption {
                                profile_id,
                                name: "WeightsFile".to_owned(),
                                value: Some(UciOptionValue::String(
                                    path.to_string_lossy().into_owned(),
                                )),
                            }),
                        );
                    }
                    PathPickTarget::EngineSyzygyPath { profile_id } => {
                        self.dispatch(
                            window,
                            Action::UpdatePreference(PreferenceUpdate::SetEngineUciOption {
                                profile_id,
                                name: "SyzygyPath".to_owned(),
                                value: Some(UciOptionValue::String(
                                    path.to_string_lossy().into_owned(),
                                )),
                            }),
                        );
                    }
                },
                FileIoEvent::Cancelled => {
                    self.dispatch(window, Action::FileDialogCancelled);
                }
                FileIoEvent::Failed(msg) => {
                    self.dispatch(window, Action::FileIoFailed(msg));
                }
            }
        }
    }
}

//! One-click engine setup: offers installed engines and suggested settings.
//!
//! Nothing is added or launched without a click.

use luft::{
    Action, EngineProfile, FoundEngine, KnownEngine, PreferenceUpdate, SuggestedSettings,
    UciOptionValue,
};
use luft_core::EngineKind;
use slint::SharedString;

use super::preferences::find_uci_option;
use crate::ui::{FoundEngineItem, MainWindow};
use crate::{BannerAction, EngineOffer, UiController};

const NO_ENGINE_MESSAGE: &str =
    "No engine configured — open Preferences → Engines to add Stockfish or Lc0.";

impl UiController {
    /// Looks for installed engines at startup and offers them in the banner.
    pub(crate) fn offer_engines_if_none(&mut self) {
        if self.config.config().engines.is_empty() {
            self.engine_setup.offer_on_result = true;
            self.search_for_engines_if_none();
        }
    }

    /// Looks for installed engines in the background unless one is configured.
    pub(super) fn search_for_engines_if_none(&mut self) {
        if self.config.config().engines.is_empty() {
            self.start_engine_search(true);
        }
    }

    fn start_engine_search(&mut self, find_engines: bool) {
        let setup = &mut self.engine_setup;
        // A full search in progress also delivers the suggested settings.
        if setup.searching == Some(true) || setup.searching == Some(find_engines) {
            return;
        }
        if setup.finder.start(find_engines) {
            setup.searching = Some(find_engines);
        }
        self.sync_background_poll_timer();
    }

    pub(crate) fn poll_engine_search(&mut self, window: &MainWindow) {
        let results = self.engine_setup.finder.drain();
        if results.is_empty() {
            return;
        }
        for result in results {
            let setup = &mut self.engine_setup;
            setup.suggested = Some(result.suggested);
            if result.engines.is_some() || setup.searching == Some(false) {
                setup.searching = None;
            }
            if let Some(engines) = result.engines {
                setup.found = engines;
                if std::mem::take(&mut setup.offer_on_result) {
                    let analyse = std::mem::take(&mut setup.analysis_requested);
                    // Other messages must not be replaced; the offer returns with the next start.
                    let banner = window.get_status_banner_text();
                    if self.config.config().engines.is_empty()
                        && (banner.is_empty() || banner == NO_ENGINE_MESSAGE)
                    {
                        self.show_engine_offer(window, analyse);
                    }
                }
            }
        }
        if let Some(pref) = self.preferences.as_ref().and_then(slint::Weak::upgrade) {
            self.sync_engine_preferences(&pref, false);
        }
    }

    /// Analysis or the threat search was started without any engine: offers what was found, or
    /// explains how to add one and searches again.
    pub(super) fn report_missing_engine(&mut self, window: &MainWindow) {
        let analyse = self.state.analysis_enabled();
        self.state.apply(Action::SetAnalysis(false));
        self.sync_menu(window);
        if self.show_engine_offer(window, analyse) {
            return;
        }
        eprintln!("luft: {NO_ENGINE_MESSAGE}");
        self.set_banner_with_action(
            window,
            NO_ENGINE_MESSAGE,
            true,
            BannerAction::OpenEnginesPreferences,
        );
        self.engine_setup.offer_on_result = true;
        self.engine_setup.analysis_requested = analyse;
        self.start_engine_search(true);
    }

    /// Offers the engines found on this computer in the banner; `false` if there are none.
    fn show_engine_offer(&mut self, window: &MainWindow, analyse: bool) -> bool {
        let Some(suggested) = self.engine_setup.suggested else {
            return false;
        };
        let (message, action) = match self.engine_setup.found.as_slice() {
            [] => return false,
            [found] => {
                let settings = match found.engine {
                    KnownEngine::Stockfish => suggested.describe(),
                    KnownEngine::Lc0 => "its default settings".to_owned(),
                };
                let message = format!(
                    "{} found at {}. Add it with {settings}?",
                    found.engine.name(),
                    found.path.display()
                );
                let action = BannerAction::AddFoundEngine(found.engine);
                self.engine_setup.offer = Some(EngineOffer {
                    profile: found.profile(suggested),
                    analyse,
                });
                (message, action)
            }
            _ => (
                "Several engines found on this computer. Choose one in Preferences → Engines."
                    .to_owned(),
                BannerAction::OpenEnginesPreferences,
            ),
        };
        self.set_banner_with_action(window, &message, false, action);
        true
    }

    /// Adds the engine offered in the banner and starts analysis if that was asked for before.
    pub(super) fn accept_engine_offer(&mut self, window: &MainWindow) {
        let Some(offer) = self.engine_setup.offer.take() else {
            return;
        };
        self.dispatch(
            window,
            Action::UpdatePreference(PreferenceUpdate::AddFoundEngine(offer.profile)),
        );
        if offer.analyse {
            // Keep a message about a failed save, but not the hint how to start analysis.
            if !window.get_status_banner_is_error() {
                self.clear_banner(window);
            }
            self.dispatch(window, Action::SetAnalysis(true));
        }
    }

    /// Adds entry `index` of the "Found on this computer" card.
    pub(crate) fn add_found_engine(&mut self, index: usize, window: &MainWindow) {
        let setup = &self.engine_setup;
        let (Some(found), Some(suggested)) = (setup.found.get(index), setup.suggested) else {
            return;
        };
        let profile = found.profile(suggested);
        self.dispatch(
            window,
            Action::UpdatePreference(PreferenceUpdate::AddFoundEngine(profile)),
        );
    }

    /// Message shown after an engine was added.
    pub(super) fn engine_added_message(&self, profile: &EngineProfile) -> String {
        let name = profile.display_name();
        match self.keymap.chord_for(&Action::ToggleAnalysis) {
            Some(chord) if !self.state.analysis_enabled() => format!(
                "{name} added. Press {} to start analysing.",
                chord.display_label(cfg!(target_os = "macos"))
            ),
            _ => format!("{name} added."),
        }
    }

    /// Remembers a profile created with "+ Add Engine", for which settings are suggested.
    pub(super) fn track_new_engine_profile(&mut self, id: String) {
        self.engine_setup.new_profile_ids.push(id);
        if self.engine_setup.suggested.is_none() {
            self.start_engine_search(false);
        }
    }

    /// Entries of the "Found on this computer" card: found engines without a profile.
    pub(super) fn found_engine_items(&self) -> Vec<FoundEngineItem> {
        let Some(suggested) = self.engine_setup.suggested else {
            return Vec::new();
        };
        let engines = &self.config.config().engines;
        let is_configured =
            |found: &FoundEngine| engines.iter().any(|profile| profile.path == found.path);
        self.engine_setup
            .found
            .iter()
            .enumerate()
            .filter(|(_, found)| !is_configured(found))
            .filter_map(|(index, found)| {
                let settings = match found.engine {
                    KnownEngine::Stockfish => format!("Adds it with {}.", suggested.describe()),
                    KnownEngine::Lc0 => "Adds it with its default settings. Lc0 needs a network: \
                        set WeightsFile afterwards if it does not find one itself."
                        .to_owned(),
                };
                Some(FoundEngineItem {
                    index: i32::try_from(index).ok()?,
                    name: SharedString::from(found.engine.name()),
                    path: SharedString::from(found.path.display().to_string()),
                    settings: SharedString::from(settings),
                })
            })
            .collect()
    }

    /// Settings to suggest for `profile`: only for a new alpha-beta engine without own values.
    pub(super) fn suggestion_for_profile(
        &self,
        profile: &EngineProfile,
    ) -> Option<SuggestedSettings> {
        let suggested = self.engine_setup.suggested?;
        let is_new = self.engine_setup.new_profile_ids.contains(&profile.id);
        let has_own_values = ["Threads", "Hash"]
            .iter()
            .any(|name| find_uci_option(&profile.uci_options, name).is_some());
        if !is_new
            || has_own_values
            || profile.path.as_os_str().is_empty()
            || self.known_kind_for_profile(profile) != Some(EngineKind::AlphaBeta)
        {
            return None;
        }
        let (_, threads_min, threads_max) = self.spin_bounds_for(profile, "Threads", 1, 512);
        let (_, hash_min, hash_max) = self.spin_bounds_for(profile, "Hash", 1, 65536);
        Some(SuggestedSettings {
            threads: suggested.threads.clamp(threads_min, threads_max),
            hash_mb: suggested.hash_mb.clamp(hash_min, hash_max),
        })
    }

    /// Applies the suggested settings to the profile selected in Preferences.
    pub(crate) fn apply_suggested_settings(&mut self, window: &MainWindow) {
        let Some(profile) = self.selected_engine_profile() else {
            return;
        };
        let Some(suggested) = self.suggestion_for_profile(&profile) else {
            return;
        };
        for (name, value) in [("Threads", suggested.threads), ("Hash", suggested.hash_mb)] {
            self.dispatch(
                window,
                Action::UpdatePreference(PreferenceUpdate::SetEngineUciOption {
                    profile_id: profile.id.clone(),
                    name: name.to_owned(),
                    value: Some(UciOptionValue::Int(value)),
                }),
            );
        }
    }
}

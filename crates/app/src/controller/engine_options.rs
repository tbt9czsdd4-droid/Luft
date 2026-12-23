//! UCI options of an engine profile, as edited in Preferences -> Engines.
//!
//! An option can be edited in two places with their own rules. The rows for common options
//! (Threads, Hash, MultiPV, paths) save what was entered, even if it is the engine's default. The
//! list of all options drops a value that is the default anyway.

use std::collections::BTreeMap;
use std::path::PathBuf;

use luft::{
    Action, EngineProfile, PreferenceUpdate, UciOptionValue, infer_engine_name_from_path,
    nibbler_default_for_option, normalize_uci_option_override, parse_spin_input,
    step_hash_mb_bounded, step_spin_option,
};
use luft_engine::{UciOption, UciOptionKind};

use crate::UiController;
use crate::ui::{MainWindow, PreferencesWindow};

pub(super) fn find_uci_option<'a>(
    options: &'a BTreeMap<String, UciOptionValue>,
    name: &str,
) -> Option<&'a UciOptionValue> {
    options
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v)
}

pub(super) fn uci_option_i64(
    options: &BTreeMap<String, UciOptionValue>,
    name: &str,
) -> Option<i64> {
    match find_uci_option(options, name)? {
        UciOptionValue::Int(n) => Some(*n),
        UciOptionValue::String(s) => s.trim().parse::<i64>().ok(),
        UciOptionValue::Bool(_) => None,
    }
}

pub(crate) fn uci_option_string(
    options: &BTreeMap<String, UciOptionValue>,
    name: &str,
) -> Option<String> {
    find_uci_option(options, name).map(ToString::to_string)
}

pub(super) fn set_uci_option_case_insensitive(
    options: &mut BTreeMap<String, UciOptionValue>,
    name: &str,
    value: Option<UciOptionValue>,
) {
    options.retain(|key, _| !key.eq_ignore_ascii_case(name));
    if let Some(value) = value {
        options.insert(name.to_owned(), value);
    }
}

/// Sets the executable of `profile`, and its name if it does not have one yet.
pub(crate) fn set_engine_path(profile: &mut EngineProfile, path: PathBuf) {
    if matches!(profile.name.trim(), "" | "New Engine")
        && let Some(inferred) = infer_engine_name_from_path(&path)
    {
        profile.name = inferred;
    }
    profile.path = path;
}

/// Typed text as an option value; blank stands for the default.
fn text_value(text: &str) -> Option<UciOptionValue> {
    let text = text.trim();
    (!text.is_empty()).then(|| UciOptionValue::String(text.to_owned()))
}

/// An option of the engine selected in Preferences.
struct SelectedOption {
    profile: EngineProfile,
    /// As the engine describes it; `None` while that is not known.
    advertised: Option<UciOption>,
    /// Default that Luft sets for analysis, unless the profile turns that off.
    nibbler_default: Option<String>,
}

impl SelectedOption {
    /// Default, smallest, and largest value of a number option, as far as they are known.
    fn spin_limits(&self) -> (Option<i64>, Option<i64>, Option<i64>) {
        match self.advertised.as_ref().map(|option| &option.kind) {
            Some(&UciOptionKind::Spin { default, min, max }) => (default, min, max),
            _ => (None, None, None),
        }
    }

    fn normalize(&self, value: Option<UciOptionValue>) -> Option<UciOptionValue> {
        match &self.advertised {
            Some(option) => {
                normalize_uci_option_override(option, self.nibbler_default.as_deref(), value)
            }
            None => value,
        }
    }
}

impl UiController {
    fn selected_option(&self, name: &str) -> Option<SelectedOption> {
        let profile = self.selected_engine_profile()?;
        let identity = self.discovered_identity_for_profile(&profile);
        Some(SelectedOption {
            advertised: identity.as_ref().and_then(|id| id.option(name)).cloned(),
            nibbler_default: identity
                .and_then(|id| nibbler_default_for_option(&id, &profile, name)),
            profile,
        })
    }

    /// Default, smallest, and largest value of a common number option. While the engine's own
    /// limits are not known, generous ones apply.
    pub(super) fn spin_bounds_for(
        &self,
        profile: &EngineProfile,
        name: &str,
    ) -> (Option<i64>, i64, i64) {
        let fallback_max = match name {
            "Hash" => 65536,
            "MultiPV" => 256,
            _ => 512,
        };
        if let Some(identity) = self.discovered_identity_for_profile(profile)
            && let Some(option) = identity.option(name)
            && let UciOptionKind::Spin { default, min, max } = option.kind
        {
            let lo = min.unwrap_or(1);
            return (default, lo, max.unwrap_or(fallback_max).max(lo));
        }
        (None, 1, fallback_max)
    }

    /// Saves an option and passes it to the engine if it is running. `None` removes the value, so
    /// that the default applies again.
    pub(crate) fn set_engine_option(
        &mut self,
        profile_id: String,
        name: &str,
        value: Option<UciOptionValue>,
        window: &MainWindow,
    ) {
        self.dispatch(
            window,
            Action::UpdatePreference(PreferenceUpdate::SetEngineUciOption {
                profile_id,
                name: name.to_owned(),
                value,
            }),
        );
    }

    /// Sets an option of the selected engine to `value` as it is.
    pub(crate) fn set_selected_option(
        &mut self,
        name: &str,
        value: Option<UciOptionValue>,
        window: &MainWindow,
    ) {
        if let Some(profile) = self.selected_engine_profile() {
            self.set_engine_option(profile.id, name, value, window);
        }
    }

    // --- Rows for common options ---

    /// One step below the smallest value leads back to the default.
    pub(crate) fn step_common_number(&mut self, name: &str, delta: i32, window: &MainWindow) {
        let Some(option) = self.selected_option(name) else {
            return;
        };
        let (default, lo, hi) = self.spin_bounds_for(&option.profile, name);
        let current = uci_option_i64(&option.profile.uci_options, name);
        let next = if name == "Hash" {
            step_hash_mb_bounded(current, delta, Some(lo), Some(hi))
        } else {
            let nibbler_default = option.nibbler_default.and_then(|text| text.parse().ok());
            step_spin_option(current, nibbler_default.or(default), delta, lo, hi)
        };
        let value = next.map(UciOptionValue::Int);
        self.set_engine_option(option.profile.id, name, value, window);
    }

    pub(crate) fn submit_common_number(
        &mut self,
        name: &str,
        text: &str,
        window: &MainWindow,
        pref: &PreferencesWindow,
    ) {
        let Some(profile) = self.selected_engine_profile() else {
            return;
        };
        let (_, lo, hi) = self.spin_bounds_for(&profile, name);
        let typed = parse_spin_input(text, Some(lo), Some(hi), name == "Hash");
        match typed.map(|number| number.map(UciOptionValue::Int)) {
            Ok(value) if value.as_ref() != find_uci_option(&profile.uci_options, name) => {
                self.set_engine_option(profile.id, name, value, window);
            }
            // Nothing to save: show the current value instead of the typed text.
            _ => self.sync_engine_preferences(pref, false),
        }
    }

    pub(crate) fn submit_common_text(&mut self, name: &str, text: &str, window: &MainWindow) {
        self.set_selected_option(name, text_value(text), window);
    }

    // --- List of all options ---

    pub(crate) fn set_listed_option(
        &mut self,
        name: &str,
        value: UciOptionValue,
        window: &MainWindow,
    ) {
        if let Some(option) = self.selected_option(name) {
            let value = option.normalize(Some(value));
            self.set_engine_option(option.profile.id, name, value, window);
        }
    }

    pub(crate) fn step_listed_number(&mut self, name: &str, delta: i32, window: &MainWindow) {
        let Some(option) = self.selected_option(name) else {
            return;
        };
        let (default, min, _) = option.spin_limits();
        let nibbler_default = option.nibbler_default.and_then(|text| text.parse().ok());
        let current = uci_option_i64(&option.profile.uci_options, name)
            .or(nibbler_default)
            .or(default)
            .or(min)
            .unwrap_or(0);
        // Kept within the limits by `SelectedOption::normalize`.
        let next = current.saturating_add(i64::from(delta));
        self.set_listed_option(name, UciOptionValue::Int(next), window);
    }

    pub(crate) fn submit_listed_number(
        &mut self,
        name: &str,
        text: &str,
        window: &MainWindow,
        pref: &PreferencesWindow,
    ) {
        if let Some(option) = self.selected_option(name) {
            let (_, min, max) = option.spin_limits();
            let is_hash = name.eq_ignore_ascii_case("Hash");
            if let Ok(typed) = parse_spin_input(text, min, max, is_hash) {
                self.save_listed_option(&option, name, typed.map(UciOptionValue::Int), window);
            }
            self.show_listed_options(pref);
        }
    }

    pub(crate) fn submit_listed_text(
        &mut self,
        name: &str,
        text: &str,
        window: &MainWindow,
        pref: &PreferencesWindow,
    ) {
        if let Some(option) = self.selected_option(name) {
            self.save_listed_option(&option, name, text_value(text), window);
            self.show_listed_options(pref);
        }
    }

    fn save_listed_option(
        &mut self,
        option: &SelectedOption,
        name: &str,
        value: Option<UciOptionValue>,
        window: &MainWindow,
    ) {
        let value = option.normalize(value);
        if value.as_ref() != find_uci_option(&option.profile.uci_options, name) {
            self.set_engine_option(option.profile.id.clone(), name, value, window);
        }
    }

    /// Replaces the typed text in the list with the saved values.
    fn show_listed_options(&mut self, pref: &PreferencesWindow) {
        if let Some(profile) = self.selected_engine_profile() {
            self.sync_uci_options_list(pref, &profile, true);
        }
    }
}

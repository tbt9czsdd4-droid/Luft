//! One-click engine setup: offers, the Preferences card, and suggested settings.

use std::sync::mpsc;

use luft_engine::{EngineEvent, UciOption};

use super::*;

/// Finder whose searches finish only when the test delivers a result.
#[derive(Clone, Default)]
struct ScriptedFinder {
    searches: Rc<RefCell<Vec<bool>>>,
    results: Rc<RefCell<Vec<EngineSearchResult>>>,
}

impl EngineFinderSink for ScriptedFinder {
    fn start(&mut self, find_engines: bool) -> bool {
        self.searches.borrow_mut().push(find_engines);
        true
    }

    fn drain(&mut self) -> Vec<EngineSearchResult> {
        std::mem::take(&mut *self.results.borrow_mut())
    }
}

type Launched = Rc<RefCell<Vec<(EngineProfile, mpsc::Sender<EngineEvent>)>>>;

struct Fixture {
    controller: Rc<RefCell<UiController>>,
    window: MainWindow,
    pref: PreferencesWindow,
    finder: ScriptedFinder,
    launched: Launched,
    dir: PathBuf,
}

impl Fixture {
    fn new(name: &str) -> Self {
        init_headless_slint_platform();
        let dir = make_temp_test_dir(name);
        let finder = ScriptedFinder::default();
        let launched = Launched::default();
        let factory: EngineFactory = {
            let launched = Rc::clone(&launched);
            Box::new(move |profile| {
                let (tx, rx) = mpsc::channel();
                launched.borrow_mut().push((profile.clone(), tx));
                Ok(EngineSession::with_link(
                    profile,
                    Box::new(RecordingLink::default()),
                    rx,
                ))
            })
        };
        let pieces = locate_piece_set_dir(DEFAULT_PIECE_SET).expect("bundled pieces");
        let controller = Rc::new(RefCell::new(
            UiController::with_sinks(
                load_piece_images(&pieces).expect("pieces load"),
                ConfigStore::load_from_path(dir.join("config.toml")),
                Box::new(RecordingClipboard::default()),
                Box::new(RecordingFileIo {
                    requests: Rc::default(),
                    events: Rc::default(),
                }),
            )
            .with_engine_factory(factory)
            .with_engine_finder(Box::new(finder.clone())),
        ));
        let window = MainWindow::new().expect("MainWindow");
        let pref = PreferencesWindow::new().expect("PreferencesWindow");
        controller.borrow_mut().sync_all(&window);
        wire_ui_callbacks(&window, Rc::clone(&controller));
        wire_preferences_callbacks(&window, &pref, Rc::clone(&controller));
        Self {
            controller,
            window,
            pref,
            finder,
            launched,
            dir,
        }
    }

    fn start_up(&self) {
        self.controller.borrow_mut().offer_engines_if_none();
    }

    fn deliver(&self, engines: Option<&[(KnownEngine, &str)]>) {
        self.finder.results.borrow_mut().push(EngineSearchResult {
            suggested: SuggestedSettings {
                threads: 8,
                hash_mb: 1024,
            },
            engines: engines.map(|engines| {
                engines
                    .iter()
                    .map(|&(engine, path)| FoundEngine {
                        engine,
                        path: path.into(),
                    })
                    .collect()
            }),
        });
        self.controller.borrow_mut().poll_background(&self.window);
    }

    fn dispatch(&self, action: Action) {
        self.controller.borrow_mut().dispatch(&self.window, action);
    }

    fn banner(&self) -> (String, String) {
        (
            self.window.get_status_banner_text().to_string(),
            self.window.get_status_banner_action_label().to_string(),
        )
    }

    /// Profiles as saved on disk.
    fn saved_engines(&self) -> Vec<EngineProfile> {
        ConfigStore::load_from_path(self.dir.join("config.toml"))
            .config()
            .engines
            .clone()
    }

    fn found_paths(&self) -> Vec<String> {
        self.pref
            .get_found_engines()
            .iter()
            .map(|item| item.path.to_string())
            .collect()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

const STOCKFISH: (KnownEngine, &str) = (KnownEngine::Stockfish, "/usr/bin/stockfish");
const LC0: (KnownEngine, &str) = (KnownEngine::Lc0, "/opt/lc0/lc0");

fn threads_and_hash(profile: &EngineProfile) -> (Option<i64>, Option<i64>) {
    let get = |name: &str| match profile.uci_options.get(name) {
        Some(UciOptionValue::Int(n)) => Some(*n),
        _ => None,
    };
    (get("Threads"), get("Hash"))
}

#[test]
fn startup_offer_adds_the_only_engine_after_one_click() {
    let f = Fixture::new("setup_startup");
    f.start_up();
    assert_eq!(*f.finder.searches.borrow(), [true]);
    assert!(f.controller.borrow().is_background_poll_timer_running());
    assert_eq!(f.banner().0, "");

    f.deliver(Some(&[STOCKFISH]));
    assert!(!f.controller.borrow().is_background_poll_timer_running());
    let (text, button) = f.banner();
    assert_eq!(
        text,
        "Stockfish found at /usr/bin/stockfish. Add it with 8 threads and 1024 MB hash?"
    );
    assert_eq!(button, "Add Stockfish");
    assert!(!f.window.get_status_banner_is_error());
    // Nothing is added or launched by the offer itself.
    assert!(f.saved_engines().is_empty());
    assert!(f.launched.borrow().is_empty());

    f.window.invoke_status_banner_action_clicked();
    let saved = f.saved_engines();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].id, "stockfish");
    assert_eq!(saved[0].path, Path::new("/usr/bin/stockfish"));
    assert_eq!(threads_and_hash(&saved[0]), (Some(8), Some(1024)));
    assert_eq!(
        f.banner(),
        (
            "Stockfish added. Press Space to start analysing.".to_owned(),
            String::new()
        )
    );
    // Analysis was off, so the engine waits for Space.
    assert!(f.launched.borrow().is_empty());
    f.dispatch(Action::ToggleAnalysis);
    assert_eq!(f.launched.borrow().len(), 1);
}

#[test]
fn starting_analysis_without_an_engine_offers_one_and_continues_after_the_click() {
    let f = Fixture::new("setup_analyse");
    f.dispatch(Action::ToggleAnalysis);
    assert!(f.window.get_status_banner_is_error());
    assert_eq!(f.banner().1, "Open Engines");
    assert!(!f.window.get_menu_analysis_enabled());
    assert_eq!(*f.finder.searches.borrow(), [true]);

    f.deliver(Some(&[STOCKFISH]));
    assert_eq!(f.banner().1, "Add Stockfish");
    assert!(!f.window.get_status_banner_is_error());
    assert!(f.launched.borrow().is_empty());

    f.window.invoke_status_banner_action_clicked();
    assert_eq!(f.launched.borrow().len(), 1);
    assert!(f.window.get_menu_analysis_enabled());
    assert_eq!(f.banner().0, "");

    // A dismissed offer returns with the next start, without another search.
    let g = Fixture::new("setup_dismissed");
    g.start_up();
    g.deliver(Some(&[LC0]));
    assert_eq!(
        g.banner().0,
        "Lc0 found at /opt/lc0/lc0. Add it with its default settings?"
    );
    g.window.invoke_status_banner_dismissed();
    assert_eq!(g.banner().0, "");
    g.dispatch(Action::ToggleAnalysis);
    assert_eq!(g.banner().1, "Add Lc0");
    assert_eq!(g.finder.searches.borrow().len(), 1);
    g.window.invoke_status_banner_action_clicked();
    assert!(g.saved_engines()[0].uci_options.is_empty());
    assert_eq!(g.launched.borrow().len(), 1);
}

#[test]
fn offer_stays_away_when_nothing_is_found_or_another_message_is_shown() {
    let f = Fixture::new("setup_nothing");
    f.start_up();
    f.deliver(Some(&[]));
    assert_eq!(f.banner().0, "");
    f.dispatch(Action::ToggleAnalysis);
    f.deliver(Some(&[]));
    assert!(f.banner().0.contains("No engine configured"));

    let g = Fixture::new("setup_busy_banner");
    g.start_up();
    let mut ctrl = g.controller.borrow_mut();
    ctrl.set_banner(&g.window, "Broken config", true);
    drop(ctrl);
    g.deliver(Some(&[STOCKFISH]));
    assert_eq!(g.banner(), ("Broken config".to_owned(), String::new()));
}

#[test]
fn several_engines_are_added_from_the_preferences_card() {
    let f = Fixture::new("setup_card");
    f.start_up();
    f.deliver(Some(&[STOCKFISH, LC0]));
    assert_eq!(
        f.banner(),
        (
            "Several engines found on this computer. Choose one in Preferences → Engines."
                .to_owned(),
            "Open Engines".to_owned()
        )
    );
    assert_eq!(f.found_paths(), [STOCKFISH.1, LC0.1]);
    let first = f.pref.get_found_engines().row_data(0).expect("row");
    assert_eq!(
        first.settings.as_str(),
        "Adds it with 8 threads and 1024 MB hash."
    );

    f.pref.invoke_found_engine_add_requested(0);
    assert_eq!(f.found_paths(), [LC0.1]);
    assert_eq!(f.pref.get_selected_engine_id().as_str(), "stockfish");
    // The remaining entry keeps its number, and adding it makes it the active engine.
    let index = f.pref.get_found_engines().row_data(0).expect("row").index;
    f.pref.invoke_found_engine_add_requested(index);
    assert!(f.found_paths().is_empty());
    let saved = f.saved_engines();
    assert_eq!(saved.len(), 2);
    assert_eq!(threads_and_hash(&saved[1]), (None, None));
    let ctrl = f.controller.borrow();
    let active = ctrl.config.config().active_engine_profile();
    assert_eq!(active.map(|p| p.id.as_str()), Some("lc0"));
    drop(ctrl);

    // Removing the last engine searches again but does not push an offer into the banner.
    f.controller.borrow_mut().clear_banner(&f.window);
    f.pref.invoke_engine_remove_requested("lc0".into());
    assert_eq!(f.finder.searches.borrow().len(), 1);
    f.pref.invoke_engine_remove_requested("stockfish".into());
    assert_eq!(f.finder.searches.borrow().len(), 2);
    f.deliver(Some(&[STOCKFISH]));
    assert_eq!(f.found_paths(), [STOCKFISH.1]);
    assert_eq!(f.banner().0, "");
}

#[test]
fn new_alpha_beta_profiles_get_suggested_settings_to_apply() {
    let f = Fixture::new("setup_suggest");
    let add_existing = EngineProfile {
        id: "old".to_owned(),
        path: "/opt/old".into(),
        kind: EngineKindOverride::AlphaBeta,
        ..EngineProfile::default()
    };
    f.dispatch(Action::UpdatePreference(
        PreferenceUpdate::UpdateEngineProfile(add_existing),
    ));
    f.start_up();
    assert!(f.finder.searches.borrow().is_empty());

    // With an engine configured, only the settings are worked out, not other engines.
    f.pref.invoke_engine_add_requested();
    assert_eq!(*f.finder.searches.borrow(), [false]);
    f.deliver(None);
    assert!(f.found_paths().is_empty());
    assert_eq!(f.pref.get_engine_suggestion_text().as_str(), "");

    f.pref.invoke_engine_path_submitted("/opt/berserk".into());
    f.controller.borrow_mut().probe_cache.insert(
        EngineProbeKey {
            path: "/opt/berserk".into(),
            args: Vec::new(),
        },
        EngineProbeState::Ready(EngineIdentity {
            pid: 1,
            name: Some("Berserk".to_owned()),
            author: None,
            kind: EngineKind::AlphaBeta,
            options: ["Threads", "Hash"]
                .map(|name| UciOption {
                    name: name.to_owned(),
                    kind: UciOptionKind::Spin {
                        default: Some(1),
                        min: Some(1),
                        max: Some(512),
                    },
                })
                .to_vec(),
            show_hidden: false,
            skipped_options: Vec::new(),
        }),
    );
    f.controller
        .borrow_mut()
        .sync_engine_preferences(&f.pref, false);
    // The engine allows at most 512 MB.
    assert_eq!(
        f.pref.get_engine_suggestion_text().as_str(),
        "Suggested for this computer: 8 threads and 512 MB hash"
    );
    assert_eq!(threads_and_hash(&f.saved_engines()[1]), (None, None));

    f.pref.invoke_engine_suggestion_apply_requested();
    assert_eq!(
        threads_and_hash(&f.saved_engines()[1]),
        (Some(8), Some(512))
    );
    assert_eq!(f.pref.get_engine_suggestion_text().as_str(), "");

    // Profiles that were there before are left alone.
    f.pref.invoke_engine_selected("old".into());
    assert_eq!(f.pref.get_engine_suggestion_text().as_str(), "");
}

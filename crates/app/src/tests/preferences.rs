//! Preferences window pages and their persistence.

use super::*;

#[test]
fn preferences_window_persists_general_and_analysis_settings_and_updates_live_views() {
    use std::sync::mpsc::{self, Sender};

    use luft_core::EngineKind;
    use luft_engine::{EngineEvent, EngineIdentity, parse_line};
    use slint::Model;
    use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};

    struct MultiWindowPlatform;
    impl slint::platform::Platform for MultiWindowPlatform {
        fn create_window_adapter(
            &self,
        ) -> std::result::Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError>
        {
            let win = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
            win.set_size(slint::PhysicalSize::new(1020, 700));
            Ok(win as Rc<dyn slint::platform::WindowAdapter>)
        }
    }
    let _ = slint::platform::set_platform(Box::new(MultiWindowPlatform));

    let config_path =
        std::env::temp_dir().join(format!("luft_m52_prefs_{}.toml", std::process::id()));
    std::fs::write(
        &config_path,
        "# user comment\nversion = 1\n\n[[engines]]\nid = \"sf\"\nname = \"Stockfish\"\npath = \"/opt/stockfish\"\n",
    )
    .expect("write initial config");

    let link = RecordingLink::default();
    let launched: Rc<RefCell<Vec<Sender<EngineEvent>>>> = Rc::default();
    let factory: EngineFactory = {
        let link = link.clone();
        let launched = Rc::clone(&launched);
        Box::new(move |profile: &EngineProfile| {
            let (tx, rx) = mpsc::channel();
            launched.borrow_mut().push(tx);
            Ok(EngineSession::with_link(
                profile,
                Box::new(link.clone()),
                rx,
            ))
        })
    };

    let dir = locate_piece_set_dir(DEFAULT_PIECE_SET).expect("cburnett directory must exist");
    let config = ConfigStore::load_from_path(config_path.clone());
    let controller = Rc::new(RefCell::new(
        UiController::with_sinks(
            load_piece_images(&dir).expect("cburnett SVGs must load"),
            config,
            Box::new(RecordingClipboard {
                writes: Rc::default(),
                next_read: Rc::default(),
                read_count: Rc::default(),
                ..RecordingClipboard::default()
            }),
            Box::new(RecordingFileIo {
                requests: Rc::default(),
                events: Rc::default(),
            }),
        )
        .with_engine_factory(factory),
    ));

    let window = MainWindow::new().expect("MainWindow");
    let pref = PreferencesWindow::new().expect("PreferencesWindow");
    controller.borrow_mut().sync_all(&window);
    wire_ui_callbacks(&window, Rc::clone(&controller));
    wire_preferences_callbacks(&window, &pref, Rc::clone(&controller));

    // Shortcuts tab is populated read-only and includes Ctrl+,.
    assert!(
        pref.get_shortcuts()
            .iter()
            .any(|s| !s.is_header && s.label.as_str() == "Preferences")
    );

    // Move to 1. e4 (Black to move) and start analysis.
    controller
        .borrow_mut()
        .dispatch(&window, Action::PlaySanMove("e4".to_owned()));
    controller
        .borrow_mut()
        .dispatch(&window, Action::SetAnalysis(true));
    let send = |event: EngineEvent| {
        launched.borrow()[0].send(event).expect("send");
        controller.borrow_mut().poll_engine(&window);
    };
    send(EngineEvent::Ready {
        identity: EngineIdentity {
            pid: 9,
            name: Some("Stockfish 19".to_owned()),
            author: None,
            kind: EngineKind::AlphaBeta,
            options: Vec::new(),
            show_hidden: false,
            skipped_options: Vec::new(),
        },
        restarts: 0,
    });
    assert_eq!(link.take(), ["position startpos moves e2e4", "go infinite"]);
    // Black to move: UCI score cp -30 => White +0.30, Black -0.30.
    // Second line UCI score cp -200 => White +2.00 (loss ~0.15): alpha-beta still shows all
    // MultiPV arrows instead of hiding big-loss lines.
    send(EngineEvent::Line(parse_line(
        "info depth 10 multipv 1 score cp -30 pv e7e5 g1f3",
    )));
    send(EngineEvent::Line(parse_line(
        "info depth 10 multipv 2 score cp -200 pv c7c5",
    )));
    let panel_score = || {
        window
            .get_analysis_rows()
            .row_data(0)
            .expect("row 0")
            .score
            .to_string()
    };
    let arrow_labels = || -> Vec<String> {
        window
            .get_engine_arrow_labels()
            .iter()
            .map(|l| l.text.to_string())
            .collect()
    };
    assert_eq!(panel_score(), "+0.30");
    assert_eq!(window.get_engine_arrows().row_count(), 2);
    assert_eq!(arrow_labels(), ["+0.3", "+2.0"]);
    assert_eq!(window.get_eval_bar().text.as_str(), "+0.3");

    // Switch Score POV to Side to move: panel & arrows flip to Black POV; eval bar stays White POV.
    pref.invoke_score_pov_selected(1);
    assert_eq!(pref.get_score_pov_index(), 1);
    assert_eq!(panel_score(), "-0.30");
    assert_eq!(arrow_labels(), ["-0.3", "-2.0"]);
    assert_eq!(window.get_eval_bar().text.as_str(), "+0.3");

    // Eval bar placement updates live (Right, then Hidden).
    pref.invoke_eval_bar_selected(1);
    assert!(window.get_eval_bar().visible && !window.get_eval_bar().left);
    pref.invoke_eval_bar_selected(2);
    assert!(!window.get_eval_bar().visible);

    // Adjusting and resetting arrow colour thresholds persists live.
    pref.invoke_step_bad_loss(2);
    assert_eq!(pref.get_bad_loss_text().as_str(), "0.05");
    pref.invoke_reset_arrow_thresholds();
    assert_eq!(pref.get_bad_loss_text().as_str(), "0.04");
    assert_eq!(window.get_engine_arrows().row_count(), 2);

    // Invalid node limit reports an error without changing config; valid limit updates engine search.
    pref.invoke_node_limit_submitted(SharedString::from("not-a-number"));
    assert!(!pref.get_node_limit_error().is_empty());
    assert!(link.take().is_empty());

    pref.invoke_node_limit_submitted(SharedString::from("500k"));
    assert_eq!(pref.get_node_limit_error().as_str(), "");
    assert_eq!(pref.get_node_limit_text().as_str(), "500k");
    assert_eq!(link.take(), ["stop"]);
    send(EngineEvent::Line(parse_line("bestmove e7e5")));
    assert_eq!(
        link.take(),
        ["position startpos moves e2e4", "go nodes 500000"]
    );

    // Arrow style & knight routing selectors update the live 4x4 preview, board, and TOML.
    assert_eq!(pref.get_arrow_preview_squares().row_count(), 16);
    assert_eq!(pref.get_arrow_preview_paths().row_count(), 4);
    assert_eq!(pref.get_arrow_preview_labels().row_count(), 4);
    assert_eq!(pref.get_arrow_style_index(), 0);
    assert_eq!(pref.get_knight_arrows_index(), 0);
    pref.invoke_arrow_style_selected(1); // Nibbler Pins
    assert_eq!(pref.get_arrow_style_index(), 1);
    assert!(
        pref.get_arrow_preview_labels()
            .iter()
            .all(|label| label.bare)
    );
    assert!(
        window
            .get_engine_arrow_labels()
            .iter()
            .all(|label| label.bare)
    );
    pref.invoke_knight_arrows_selected(1); // L-Elbow
    assert_eq!(pref.get_knight_arrows_index(), 1);

    // Verify persisted TOML kept the original comment and wrote the updated keys.
    let on_disk = std::fs::read_to_string(&config_path).expect("read config");
    assert!(on_disk.contains("# user comment"), "{on_disk}");
    assert!(on_disk.contains("arrow_style = \"nibbler\""), "{on_disk}");
    assert!(on_disk.contains("knight_arrows = \"elbow\""), "{on_disk}");
    assert!(
        on_disk.contains("score_pov = \"side_to_move\""),
        "{on_disk}"
    );
    assert!(on_disk.contains("eval_bar = \"hidden\""), "{on_disk}");
    assert!(on_disk.contains("default_node_limit = 500000"), "{on_disk}");

    let _ = std::fs::remove_file(&config_path);
}

#[test]
fn board_and_pieces_preferences_switch_live_and_persist_board_section() {
    use slint::Model;
    use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};

    struct MultiWindowPlatform;
    impl slint::platform::Platform for MultiWindowPlatform {
        fn create_window_adapter(
            &self,
        ) -> std::result::Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError>
        {
            let win = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
            win.set_size(slint::PhysicalSize::new(1020, 700));
            Ok(win as Rc<dyn slint::platform::WindowAdapter>)
        }
    }
    let _ = slint::platform::set_platform(Box::new(MultiWindowPlatform));

    let config_path =
        std::env::temp_dir().join(format!("luft_m53_board_prefs_{}.toml", std::process::id()));
    std::fs::write(
        &config_path,
        "# keep comment\nversion = 1\n\n[board]\npieces = \"cburnett\"\ntheme = \"brown\"\n",
    )
    .expect("write initial config");

    let dir = locate_piece_set_dir(DEFAULT_PIECE_SET).expect("cburnett directory must exist");
    let config = ConfigStore::load_from_path(config_path.clone());
    let controller = Rc::new(RefCell::new(UiController::with_sinks(
        load_piece_images(&dir).expect("cburnett SVGs must load"),
        config,
        Box::new(RecordingClipboard {
            writes: Rc::default(),
            next_read: Rc::default(),
            read_count: Rc::default(),
            ..RecordingClipboard::default()
        }),
        Box::new(RecordingFileIo {
            requests: Rc::default(),
            events: Rc::default(),
        }),
    )));

    let window = MainWindow::new().expect("MainWindow");
    let pref = PreferencesWindow::new().expect("PreferencesWindow");
    controller.borrow_mut().sync_all(&window);
    wire_ui_callbacks(&window, Rc::clone(&controller));
    wire_preferences_callbacks(&window, &pref, Rc::clone(&controller));

    // Opening Preferences shows immediately without blocking on board texture decoding;
    // the background asset catalog worker finishes off-thread and populates swatch grids.
    controller.borrow_mut().open_preferences();
    // Generous upper bound: debug-build texture decoding on small shared CI runners (running
    // all tests in parallel) can exceed 10 s; the loop exits as soon as the catalog arrives.
    let deadline = Instant::now() + Duration::from_secs(60);
    while controller.borrow().asset_catalog.is_none() {
        controller.borrow_mut().poll_asset_catalog();
        assert!(
            Instant::now() < deadline,
            "background asset catalog load timed out"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(pref.get_piece_set_rows().row_count() >= 3);
    assert_eq!(pref.get_featured_theme_rows().row_count(), 1);
    assert!(pref.get_more_theme_rows().row_count() >= 4);
    assert_eq!(pref.get_preview_squares().row_count(), 16);

    // Select a different piece set (`merida`) and textured theme (`wood4`) live.
    pref.invoke_piece_set_selected(SharedString::from("merida"));
    assert_eq!(pref.get_current_pieces_name().as_str(), "Merida");
    assert_eq!(pref.get_save_error().as_str(), "");

    pref.invoke_board_theme_selected(SharedString::from("wood4"));
    assert_eq!(pref.get_current_theme_name().as_str(), "Wood 4");
    assert!(window.get_board_textured());
    assert!(pref.get_preview_textured());

    // Switching to a solid colour theme (`blue`) clears the texture flag live.
    pref.invoke_board_theme_selected(SharedString::from("blue"));
    assert_eq!(pref.get_current_theme_name().as_str(), "Blue");
    assert!(!window.get_board_textured());
    assert!(!pref.get_preview_textured());

    // Coordinates: Outside updates both MainWindow rim and Preferences preview.
    pref.invoke_board_coordinates_selected(1);
    assert_eq!(pref.get_board_coordinates_index(), 1);
    assert!(window.get_show_outside_coords());
    assert!(
        window
            .get_squares()
            .iter()
            .all(|sq| sq.rank_label.is_empty() && sq.file_label.is_empty())
    );
    let ranks: Vec<String> = window
        .get_outside_rank_labels()
        .iter()
        .map(|s| s.to_string())
        .collect();
    assert_eq!(ranks, ["8", "7", "6", "5", "4", "3", "2", "1"]);

    // Flipping the board flips outside coordinate labels live.
    controller.borrow_mut().dispatch(&window, Action::FlipBoard);
    let flipped_ranks: Vec<String> = window
        .get_outside_rank_labels()
        .iter()
        .map(|s| s.to_string())
        .collect();
    assert_eq!(flipped_ranks, ["1", "2", "3", "4", "5", "6", "7", "8"]);

    // Toggle highlights off and verify live reflection in preview and config.
    pref.invoke_highlight_last_move_toggled(false);
    pref.invoke_highlight_check_toggled(false);
    pref.invoke_show_legal_moves_toggled(false);
    assert!(
        pref.get_preview_squares()
            .iter()
            .all(|sq| { !sq.is_last_move && !sq.is_check && !sq.is_legal_target })
    );

    // Move animation preset defaults to Normal (index 2), applies live, and persists.
    assert_eq!(pref.get_move_animation_index(), 2);
    assert_eq!(
        controller.borrow().state.board_config().move_animation,
        MoveAnimation::Normal
    );
    // Off (0): 1-ply moves snap immediately with zero animation/timer activity.
    pref.invoke_move_animation_selected(0);
    assert_eq!(pref.get_move_animation_index(), 0);
    controller
        .borrow_mut()
        .dispatch(&window, Action::PlaySanMove("e4".to_owned()));
    assert!(!window.get_anim_0_active());
    assert!(!controller.borrow().is_board_animation_timer_running());

    // Fast (1 = 70 ms): 1-ply step finishes by +85 ms.
    pref.invoke_move_animation_selected(1);
    assert_eq!(pref.get_move_animation_index(), 1);
    window.invoke_nav_prev();
    assert!(window.get_anim_0_active());
    assert_eq!(
        controller
            .borrow_mut()
            .tick_board_animation(&window, Instant::now() + Duration::from_millis(85)),
        AnimationTick::Finished
    );

    // Smooth (3 = 150 ms): 1-ply step is still in flight at +110 ms and finishes by +180 ms.
    pref.invoke_move_animation_selected(3);
    assert_eq!(pref.get_move_animation_index(), 3);
    window.invoke_nav_next();
    assert!(window.get_anim_0_active());
    assert_eq!(
        controller
            .borrow_mut()
            .tick_board_animation(&window, Instant::now() + Duration::from_millis(110)),
        AnimationTick::InFlight
    );
    assert_eq!(
        controller
            .borrow_mut()
            .tick_board_animation(&window, Instant::now() + Duration::from_millis(180)),
        AnimationTick::Finished
    );

    // Unknown piece set reports an error without overwriting the valid config.
    pref.invoke_piece_set_selected(SharedString::from("does-not-exist"));
    assert!(pref.get_save_error().as_str().contains("does-not-exist"));
    assert_eq!(controller.borrow().config.config().board.pieces, "merida");

    let on_disk = std::fs::read_to_string(&config_path).expect("read config");
    assert!(on_disk.contains("# keep comment"), "{on_disk}");
    assert!(on_disk.contains("pieces = \"merida\""), "{on_disk}");
    assert!(on_disk.contains("theme = \"blue\""), "{on_disk}");
    assert!(on_disk.contains("coordinates = \"outside\""), "{on_disk}");
    assert!(on_disk.contains("highlight_last_move = false"), "{on_disk}");
    assert!(on_disk.contains("highlight_check = false"), "{on_disk}");
    assert!(on_disk.contains("show_legal_moves = false"), "{on_disk}");
    assert!(on_disk.contains("move_animation = \"smooth\""), "{on_disk}");

    let _ = std::fs::remove_file(&config_path);
}

#[test]
fn engines_preferences_manage_profiles_send_live_options_and_invalidate_cache() {
    use std::sync::mpsc::{self, Sender};

    use luft_core::EngineKind;
    use luft_engine::{EngineEvent, EngineIdentity, UciOption, UciOptionKind, parse_line};
    use slint::Model;
    use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};

    struct MultiWindowPlatform;
    impl slint::platform::Platform for MultiWindowPlatform {
        fn create_window_adapter(
            &self,
        ) -> std::result::Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError>
        {
            let win = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
            win.set_size(slint::PhysicalSize::new(1020, 700));
            Ok(win as Rc<dyn slint::platform::WindowAdapter>)
        }
    }
    let _ = slint::platform::set_platform(Box::new(MultiWindowPlatform));

    let config_path =
        std::env::temp_dir().join(format!("luft_m54_engines_{}.toml", std::process::id()));
    std::fs::write(&config_path, "# engines comment\nversion = 1\n").expect("write initial config");

    let link = RecordingLink::default();
    type LaunchedEngines = Rc<RefCell<Vec<(String, Sender<EngineEvent>)>>>;
    let launched: LaunchedEngines = Rc::default();
    let factory: EngineFactory = {
        let link = link.clone();
        let launched = Rc::clone(&launched);
        Box::new(move |profile: &EngineProfile| {
            let (tx, rx) = mpsc::channel();
            launched.borrow_mut().push((profile.id.clone(), tx));
            Ok(EngineSession::with_link(
                profile,
                Box::new(link.clone()),
                rx,
            ))
        })
    };

    let file_requests: Rc<RefCell<Vec<FileIoRequest>>> = Rc::default();
    let file_events: Rc<RefCell<Vec<FileIoEvent>>> = Rc::default();
    let probe_requests: Rc<RefCell<Vec<EngineProbeKey>>> = Rc::default();
    let probe_events: Rc<RefCell<Vec<EngineProbeEvent>>> = Rc::default();

    struct RecordingProbes {
        requests: Rc<RefCell<Vec<EngineProbeKey>>>,
        events: Rc<RefCell<Vec<EngineProbeEvent>>>,
    }
    impl EngineProbeSink for RecordingProbes {
        fn start_probe(&mut self, key: EngineProbeKey) {
            self.requests.borrow_mut().push(key);
        }
        fn drain_events(&mut self) -> Vec<EngineProbeEvent> {
            std::mem::take(&mut *self.events.borrow_mut())
        }
    }

    let dir = locate_piece_set_dir(DEFAULT_PIECE_SET).expect("cburnett directory must exist");
    let config = ConfigStore::load_from_path(config_path.clone());
    let controller = Rc::new(RefCell::new(
        UiController::with_sinks(
            load_piece_images(&dir).expect("cburnett SVGs must load"),
            config,
            Box::new(RecordingClipboard {
                writes: Rc::default(),
                next_read: Rc::default(),
                read_count: Rc::default(),
                ..RecordingClipboard::default()
            }),
            Box::new(RecordingFileIo {
                requests: Rc::clone(&file_requests),
                events: Rc::clone(&file_events),
            }),
        )
        .with_engine_factory(factory)
        .with_engine_probes(Box::new(RecordingProbes {
            requests: Rc::clone(&probe_requests),
            events: Rc::clone(&probe_events),
        })),
    ));

    let window = MainWindow::new().expect("MainWindow");
    let pref = PreferencesWindow::new().expect("PreferencesWindow");
    controller.borrow_mut().sync_all(&window);
    wire_ui_callbacks(&window, Rc::clone(&controller));
    wire_preferences_callbacks(&window, &pref, Rc::clone(&controller));

    // Starts with zero engines.
    assert_eq!(pref.get_engine_profiles().row_count(), 0);
    assert!(!pref.get_has_selected_engine());

    // Add first engine and pick its binary via the non-blocking file picker.
    pref.invoke_engine_add_requested();
    assert_eq!(pref.get_engine_profiles().row_count(), 1);
    assert!(pref.get_has_selected_engine());
    let sf_id = pref.get_selected_engine_id().to_string();

    pref.invoke_engine_browse_binary_requested();
    assert_eq!(file_requests.borrow().len(), 1);
    file_events.borrow_mut().push(FileIoEvent::PathPicked {
        target: PathPickTarget::EngineBinary {
            profile_id: sf_id.clone(),
        },
        path: PathBuf::from("/usr/bin/stockfish"),
    });
    controller.borrow_mut().poll_file_io(&window);
    assert_eq!(pref.get_engine_name_text().as_str(), "Stockfish");
    assert_eq!(pref.get_engine_path_text().as_str(), "/usr/bin/stockfish");
    assert_eq!(window.get_engine_profiles().row_count(), 1);

    // Start analysis and feed an initial Stockfish evaluation so the cache is populated.
    controller
        .borrow_mut()
        .dispatch(&window, Action::SetAnalysis(true));
    assert_eq!(launched.borrow().len(), 1);

    let spin = |name: &str| UciOption {
        name: name.to_owned(),
        kind: UciOptionKind::Spin {
            default: Some(1),
            min: Some(1),
            max: Some(1024),
        },
    };
    let string_opt = |name: &str| UciOption {
        name: name.to_owned(),
        kind: UciOptionKind::String {
            default: String::new(),
        },
    };
    let send = |idx: usize, event: EngineEvent| {
        launched.borrow()[idx].1.send(event).expect("send");
        controller.borrow_mut().poll_engine(&window);
    };
    send(
        0,
        EngineEvent::Ready {
            identity: EngineIdentity {
                pid: 10,
                name: Some("Stockfish 19".to_owned()),
                author: None,
                kind: EngineKind::AlphaBeta,
                options: vec![
                    spin("Threads"),
                    spin("Hash"),
                    spin("MultiPV"),
                    string_opt("SyzygyPath"),
                ],
                show_hidden: false,
                skipped_options: Vec::new(),
            },
            restarts: 0,
        },
    );
    let _ = link.take();
    send(
        0,
        EngineEvent::Line(parse_line(
            "info depth 12 multipv 1 score cp 35 pv e2e4 e7e5",
        )),
    );
    let root_id = controller.borrow().state.current_node_id();
    assert!(controller.borrow().analysis.get(root_id).is_some());

    // Performance option (`Threads` default 1 -> stepped to 2): sends stop + deferred setoption, keeps cache intact.
    pref.invoke_engine_number_stepped("Threads".into(), 1);
    assert_eq!(pref.get_engine_threads_text().as_str(), "2");
    assert!(
        controller.borrow().analysis.get(root_id).is_some(),
        "Threads change must not invalidate cached analysis"
    );
    assert_eq!(link.take(), ["stop"]);
    send(0, EngineEvent::Line(parse_line("bestmove e2e4")));
    assert_eq!(
        link.take(),
        [
            "setoption name Threads value 2",
            "position startpos",
            "go infinite"
        ]
    );

    // Eval-affecting option (`MultiPV` Nibbler default 3 -> stepped to 4): clears cache and sends live setoption.
    pref.invoke_engine_number_stepped("MultiPV".into(), 1);
    assert_eq!(pref.get_engine_multipv_text().as_str(), "4");
    assert!(
        controller.borrow().analysis.get(root_id).is_none(),
        "MultiPV change must invalidate cached analysis"
    );
    assert_eq!(link.take(), ["stop"]);
    send(0, EngineEvent::Line(parse_line("bestmove e2e4")));
    assert_eq!(
        link.take(),
        [
            "setoption name MultiPV value 4",
            "position startpos",
            "go infinite"
        ]
    );

    // Toggling Nibbler defaults restarts the running engine cleanly.
    pref.invoke_engine_nibbler_defaults_toggled(false);
    assert!(!pref.get_engine_nibbler_defaults());
    assert_eq!(launched.borrow().len(), 2);

    // Add a second profile for Lc0 (MCTS), set WeightsFile & Backend preset, and switch active.
    pref.invoke_engine_add_requested();
    let lc0_id = pref.get_selected_engine_id().to_string();
    assert_ne!(lc0_id, sf_id);
    pref.invoke_engine_name_submitted(SharedString::from("Lc0 BT4"));
    pref.invoke_engine_path_submitted(SharedString::from("/usr/bin/lc0"));
    pref.invoke_engine_kind_selected(2); // MCTS
    assert!(!pref.get_engine_show_hash_shortcut());
    assert!(!pref.get_engine_show_multipv_shortcut());
    assert!(pref.get_engine_show_lc0_shortcuts());
    pref.invoke_engine_text_submitted("WeightsFile".into(), SharedString::from("/nets/bt4.pb.gz"));
    pref.invoke_engine_backend_preset_selected(1); // cuda-auto
    assert_eq!(pref.get_engine_backend_text().as_str(), "cuda-auto");
    pref.invoke_engine_node_limit_preset_selected(4); // 10M
    assert_eq!(pref.get_engine_node_limit_text().as_str(), "10M");

    // Switch active engine to Lc0, then remove it -> Stockfish becomes active again.
    pref.invoke_engine_set_active_requested(SharedString::from(lc0_id.as_str()));
    assert_eq!(
        controller.borrow().config.config().active_engine.as_deref(),
        Some(lc0_id.as_str())
    );
    pref.invoke_engine_remove_requested(SharedString::from(lc0_id.as_str()));
    assert_eq!(pref.get_engine_profiles().row_count(), 1);
    assert_eq!(
        controller.borrow().config.config().active_engine.as_deref(),
        Some(sf_id.as_str())
    );

    // Verify config.toml preserved top comments and saved Stockfish's options.
    let on_disk = std::fs::read_to_string(&config_path).expect("read config");
    assert!(on_disk.contains("# engines comment"), "{on_disk}");
    assert!(on_disk.contains("Threads = 2"), "{on_disk}");
    assert!(on_disk.contains("MultiPV = 4"), "{on_disk}");
    assert!(on_disk.contains("nibbler_defaults = false"), "{on_disk}");

    let _ = std::fs::remove_file(&config_path);
}

#[test]
fn dynamic_uci_options_probe_widgets_filter_reset_and_direct_keyboard_entry() {
    use std::sync::mpsc::{self, Sender};

    use luft_engine::{EngineEvent, EngineIdentity, EngineLine, parse_line};
    use slint::Model;
    use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};

    struct MultiWindowPlatform;
    impl slint::platform::Platform for MultiWindowPlatform {
        fn create_window_adapter(
            &self,
        ) -> std::result::Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError>
        {
            let win = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
            win.set_size(slint::PhysicalSize::new(1020, 700));
            Ok(win as Rc<dyn slint::platform::WindowAdapter>)
        }
    }
    let _ = slint::platform::set_platform(Box::new(MultiWindowPlatform));

    struct RecordingProbes {
        requests: Rc<RefCell<Vec<EngineProbeKey>>>,
        events: Rc<RefCell<Vec<EngineProbeEvent>>>,
    }
    impl EngineProbeSink for RecordingProbes {
        fn start_probe(&mut self, key: EngineProbeKey) {
            self.requests.borrow_mut().push(key);
        }
        fn drain_events(&mut self) -> Vec<EngineProbeEvent> {
            std::mem::take(&mut *self.events.borrow_mut())
        }
    }

    let parse_identity = |fixture: &str, kind: EngineKind| {
        let mut identity = EngineIdentity {
            pid: 42,
            name: None,
            author: None,
            kind,
            options: Vec::new(),
            show_hidden: kind == EngineKind::Mcts,
            skipped_options: Vec::new(),
        };
        for line in fixture.lines() {
            match parse_line(line) {
                EngineLine::IdName(name) => identity.name = Some(name),
                EngineLine::Option(opt) => identity.options.push(opt),
                EngineLine::UciOk => break,
                _ => {}
            }
        }
        identity
    };

    let sf_identity = parse_identity(
        include_str!("../../../../tests/fixtures/uci/stockfish19_multipv.txt"),
        EngineKind::AlphaBeta,
    );
    let lc0_identity = parse_identity(
        include_str!("../../../../tests/fixtures/uci/lc0_v033_verbose.txt"),
        EngineKind::Mcts,
    );

    let config_path =
        std::env::temp_dir().join(format!("luft_m55_uci_opts_{}.toml", std::process::id()));
    std::fs::write(
        &config_path,
        "# m55 test\nversion = 1\nactive_engine = \"sf\"\n\n[[engines]]\nid = \"sf\"\nname = \"Stockfish\"\npath = \"/opt/sf\"\n\n[[engines]]\nid = \"lc0\"\nname = \"Lc0\"\npath = \"/opt/lc0\"\n",
    )
    .expect("write initial config");

    let link = RecordingLink::default();
    type LaunchedEngines = Rc<RefCell<Vec<(String, Sender<EngineEvent>)>>>;
    let launched: LaunchedEngines = Rc::default();
    let factory: EngineFactory = {
        let link = link.clone();
        let launched = Rc::clone(&launched);
        Box::new(move |profile: &EngineProfile| {
            let (tx, rx) = mpsc::channel();
            launched.borrow_mut().push((profile.id.clone(), tx));
            Ok(EngineSession::with_link(
                profile,
                Box::new(link.clone()),
                rx,
            ))
        })
    };

    let probe_requests: Rc<RefCell<Vec<EngineProbeKey>>> = Rc::default();
    let probe_events: Rc<RefCell<Vec<EngineProbeEvent>>> = Rc::default();

    let dir = locate_piece_set_dir(DEFAULT_PIECE_SET).expect("cburnett directory must exist");
    let config = ConfigStore::load_from_path(config_path.clone());
    let controller = Rc::new(RefCell::new(
        UiController::with_sinks(
            load_piece_images(&dir).expect("cburnett SVGs must load"),
            config,
            Box::new(RecordingClipboard {
                writes: Rc::default(),
                next_read: Rc::default(),
                read_count: Rc::default(),
                ..RecordingClipboard::default()
            }),
            Box::new(RecordingFileIo {
                requests: Rc::default(),
                events: Rc::default(),
            }),
        )
        .with_engine_factory(factory)
        .with_engine_probes(Box::new(RecordingProbes {
            requests: Rc::clone(&probe_requests),
            events: Rc::clone(&probe_events),
        })),
    ));

    let window = MainWindow::new().expect("MainWindow");
    let pref = PreferencesWindow::new().expect("PreferencesWindow");
    controller.borrow_mut().sync_all(&window);
    wire_ui_callbacks(&window, Rc::clone(&controller));
    wire_preferences_callbacks(&window, &pref, Rc::clone(&controller));

    // Startup must not probe engines until Preferences is opened.
    assert!(probe_requests.borrow().is_empty());

    // Opening Preferences triggers a background probe for the selected engine (Stockfish).
    controller
        .borrow_mut()
        .dispatch(&window, Action::OpenPreferences);
    assert_eq!(probe_requests.borrow().len(), 1);
    assert_eq!(pref.get_engine_uci_probe_status(), 1); // Probing

    // Complete the Stockfish probe.
    let sf_key = probe_requests.borrow()[0].clone();
    probe_events.borrow_mut().push(EngineProbeEvent {
        key: sf_key,
        result: Ok(sf_identity.clone()),
    });
    controller.borrow_mut().poll_engine_probes(&window);
    assert_eq!(pref.get_engine_uci_probe_status(), 2); // Ready
    assert!(pref.get_engine_show_hash_shortcut());
    assert!(pref.get_engine_show_multipv_shortcut());
    assert!(!pref.get_engine_show_lc0_shortcuts());
    assert_eq!(pref.get_engine_uci_total_count(), 15); // 19 total - 4 UCI_*
    for row in pref.get_engine_uci_options().iter() {
        assert!(
            !row.name.as_str().to_ascii_lowercase().starts_with("uci_"),
            "UCI_* option leaked: {}",
            row.name
        );
    }

    // Direct keyboard entry on pinned shortcuts (with suffix and bounds clamping).
    pref.invoke_engine_number_submitted("Threads".into(), SharedString::from("9999"));
    assert_eq!(pref.get_engine_threads_text().as_str(), "1024");
    pref.invoke_engine_number_submitted("Hash".into(), SharedString::from("512 MB"));
    assert_eq!(pref.get_engine_hash_text().as_str(), "512");
    pref.invoke_engine_number_submitted("MultiPV".into(), SharedString::from("5"));
    assert_eq!(pref.get_engine_multipv_text().as_str(), "5");
    // Invalid input snaps back to the current valid value.
    pref.invoke_engine_number_submitted("Threads".into(), SharedString::from("nope"));
    assert_eq!(pref.get_engine_threads_text().as_str(), "1024");

    // Dynamic typed widgets: check, spin (direct typing), string.
    pref.invoke_engine_uci_check_toggled(SharedString::from("Ponder"), true);
    pref.invoke_engine_uci_spin_submitted(
        SharedString::from("Skill Level"),
        SharedString::from("15"),
    );
    pref.invoke_engine_uci_string_submitted(
        SharedString::from("NumaPolicy"),
        SharedString::from("none"),
    );
    assert_eq!(pref.get_engine_uci_modified_count(), 6);

    // Filter and Modified-only toggle.
    pref.invoke_engine_uci_filter_changed(SharedString::from("skill"));
    assert_eq!(pref.get_engine_uci_options().row_count(), 1);
    assert_eq!(
        pref.get_engine_uci_options()
            .row_data(0)
            .expect("row")
            .name
            .as_str(),
        "Skill Level"
    );
    pref.invoke_engine_uci_filter_changed(SharedString::new());
    pref.invoke_engine_uci_modified_only_toggled(true);
    assert_eq!(pref.get_engine_uci_options().row_count(), 6);

    // Per-option Reset and Reset All.
    pref.invoke_engine_uci_option_reset(SharedString::from("Ponder"));
    assert_eq!(pref.get_engine_uci_modified_count(), 5);
    pref.invoke_engine_uci_reset_all_requested();
    assert_eq!(pref.get_engine_uci_modified_count(), 0);
    pref.invoke_engine_uci_modified_only_toggled(false);

    // Start Stockfish and press the `Clear Hash` button option: sends setoption without saving to TOML.
    controller
        .borrow_mut()
        .dispatch(&window, Action::SetAnalysis(true));
    launched.borrow()[0]
        .1
        .send(EngineEvent::Ready {
            identity: sf_identity,
            restarts: 0,
        })
        .expect("send ready");
    controller.borrow_mut().poll_engine(&window);
    let _ = link.take();
    pref.invoke_engine_uci_button_pressed(SharedString::from("Clear Hash"));
    assert_eq!(link.take(), ["stop"]);
    launched.borrow()[0]
        .1
        .send(EngineEvent::Line(parse_line("bestmove e2e4")))
        .expect("send bestmove");
    controller.borrow_mut().poll_engine(&window);
    assert_eq!(
        link.take(),
        [
            "setoption name Clear Hash",
            "position startpos",
            "go infinite"
        ]
    );
    assert!(
        controller
            .borrow()
            .config
            .config()
            .engine_by_id("sf")
            .expect("sf")
            .uci_options
            .is_empty(),
        "button press must not be persisted into uci_options"
    );

    // Switch selection to Lc0: triggers probe, shows combo widget, hides Hash/MultiPV shortcuts.
    pref.invoke_engine_selected(SharedString::from("lc0"));
    assert_eq!(probe_requests.borrow().len(), 2);
    let lc0_key = probe_requests.borrow()[1].clone();
    probe_events.borrow_mut().push(EngineProbeEvent {
        key: lc0_key,
        result: Ok(lc0_identity),
    });
    controller.borrow_mut().poll_engine_probes(&window);
    assert!(!pref.get_engine_show_hash_shortcut());
    assert!(!pref.get_engine_show_multipv_shortcut());
    assert!(pref.get_engine_show_lc0_shortcuts());
    pref.invoke_engine_uci_combo_selected(
        SharedString::from("ScoreType"),
        SharedString::from("centipawn"),
    );
    assert_eq!(
        controller
            .borrow()
            .config
            .config()
            .engine_by_id("lc0")
            .expect("lc0")
            .uci_options
            .get("ScoreType"),
        Some(&UciOptionValue::String("centipawn".to_owned()))
    );

    // Direct keyboard entry on Analysis thresholds with clamping & snap-back.
    pref.invoke_good_loss_submitted(SharedString::from("0.015"));
    assert_eq!(pref.get_good_loss_text().as_str(), "0.015");
    pref.invoke_bad_loss_submitted(SharedString::from("0.05"));
    assert_eq!(pref.get_bad_loss_text().as_str(), "0.05");
    pref.invoke_min_visit_submitted(SharedString::from("2.5%"));
    assert_eq!(pref.get_min_visit_text().as_str(), "2.5%");
    pref.invoke_min_visit_submitted(SharedString::from("bad"));
    assert_eq!(pref.get_min_visit_text().as_str(), "2.5%");

    let _ = std::fs::remove_file(&config_path);
}

/// Controller and both windows, using a `config.toml` with this text in `dir`.
fn open_preferences(
    dir: &Path,
    config: &str,
) -> (Rc<RefCell<UiController>>, MainWindow, PreferencesWindow) {
    init_headless_slint_platform();
    let config_path = dir.join("config.toml");
    std::fs::write(&config_path, config).expect("write config");
    let controller = Rc::new(RefCell::new(UiController::with_sinks(
        HashMap::new(),
        ConfigStore::load_from_path(config_path),
        Box::new(RecordingClipboard::default()),
        Box::new(RecordingFileIo {
            requests: Rc::default(),
            events: Rc::default(),
        }),
    )));
    let window = MainWindow::new().expect("MainWindow");
    let pref = PreferencesWindow::new().expect("PreferencesWindow");
    controller.borrow_mut().sync_all(&window);
    wire_ui_callbacks(&window, Rc::clone(&controller));
    wire_preferences_callbacks(&window, &pref, Rc::clone(&controller));
    (controller, window, pref)
}

/// The View menu changes the look for this session only, and Preferences shows what is saved.
#[test]
fn choices_from_the_view_menu_are_not_saved_with_the_next_preference() {
    let dir = make_temp_test_dir("session-look");
    let (controller, window, pref) = open_preferences(&dir, "version = 1\n");
    let dispatch = |action| controller.borrow_mut().dispatch(&window, action);

    dispatch(Action::ToggleArrows);
    dispatch(Action::SetArrowStyle(luft::ArrowStyle::Nibbler));
    dispatch(Action::SetEvalBarSide(luft::EvalBarSide::Right));
    dispatch(Action::ToggleOpeningName);
    dispatch(Action::ToggleEngineStats);
    pref.invoke_highlight_check_toggled(false);

    let on_disk = std::fs::read_to_string(dir.join("config.toml")).expect("read config");
    assert_eq!(on_disk, "version = 1\n\n[board]\nhighlight_check = false\n");
    assert!(pref.get_show_arrows());
    assert_eq!(pref.get_eval_bar_index(), 0);
    let controller = controller.borrow();
    assert!(!controller.state.analysis_config().show_arrows);
    assert!(!controller.state.board_config().highlight_check);
    assert_eq!(controller.state.eval_bar_side(), luft::EvalBarSide::Right);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn engine_options_with_names_in_any_script_are_listed() {
    let dir = make_temp_test_dir("option_names");
    let (controller, _window, pref) = open_preferences(
        &dir,
        "version = 1\n\n[[engines]]\nid = \"a\"\npath = \"/opt/engine\"\n",
    );
    controller.borrow_mut().probe_cache.insert(
        EngineProbeKey {
            path: "/opt/engine".into(),
            args: Vec::new(),
        },
        EngineProbeState::Ready(EngineIdentity {
            pid: 1,
            name: Some("Engine".to_owned()),
            author: None,
            kind: EngineKind::AlphaBeta,
            options: ["线程数量", "UCI_Elo"]
                .map(|name| luft_engine::UciOption {
                    name: name.to_owned(),
                    kind: UciOptionKind::Check {
                        default: Some(false),
                    },
                })
                .to_vec(),
            show_hidden: false,
            skipped_options: Vec::new(),
        }),
    );
    controller
        .borrow_mut()
        .sync_engine_preferences(&pref, false);
    let names: Vec<_> = pref
        .get_engine_uci_options()
        .iter()
        .map(|row| row.name)
        .collect();
    assert_eq!(names, ["线程数量"]);

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn common_option_rows_keep_a_default_value_and_the_list_drops_it() {
    let dir = make_temp_test_dir("option_rows");
    let (controller, _window, pref) = open_preferences(
        &dir,
        "version = 1\n\n[[engines]]\nid = \"a\"\npath = \"/opt/engine\"\n",
    );
    let threads = luft_engine::UciOption {
        name: "Threads".to_owned(),
        kind: UciOptionKind::Spin {
            default: Some(2),
            min: Some(1),
            max: Some(8),
        },
    };
    controller.borrow_mut().probe_cache.insert(
        EngineProbeKey {
            path: "/opt/engine".into(),
            args: Vec::new(),
        },
        EngineProbeState::Ready(EngineIdentity {
            pid: 1,
            name: Some("Engine".to_owned()),
            author: None,
            kind: EngineKind::AlphaBeta,
            options: vec![threads],
            show_hidden: false,
            skipped_options: Vec::new(),
        }),
    );
    let saved = || {
        let ctrl = controller.borrow();
        let options = &ctrl.config.config().engines[0].uci_options;
        options.get("Threads").map(ToString::to_string)
    };
    let threads = || SharedString::from("Threads");

    // Row for the common option: the default is saved like any other value, and a step below the
    // smallest value removes it.
    pref.invoke_engine_number_submitted(threads(), "2".into());
    assert_eq!(saved().as_deref(), Some("2"));
    pref.invoke_engine_number_stepped(threads(), -1);
    assert_eq!(saved().as_deref(), Some("1"));
    pref.invoke_engine_number_stepped(threads(), -1);
    assert_eq!(saved(), None);

    // List of all options: the smallest value is the end, and the default is not saved.
    pref.invoke_engine_uci_spin_stepped(threads(), -1);
    assert_eq!(saved().as_deref(), Some("1"));
    pref.invoke_engine_uci_spin_stepped(threads(), -1);
    assert_eq!(saved().as_deref(), Some("1"));
    pref.invoke_engine_uci_spin_submitted(threads(), "2".into());
    assert_eq!(saved(), None);

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn engine_arguments_change_only_when_they_are_edited() {
    let dir = make_temp_test_dir("engine_args");
    let config = r#"version = 1

[[engines]]
id = "lc0"
name = "Lc0"
args = ['--weights=C:\lc0\nets\big.pb.gz', '\\server\my nets', 'C:\tb\', 'say "hi"', "it's"]
"#;
    let (controller, _window, pref) = open_preferences(&dir, config);
    let on_disk = || std::fs::read_to_string(dir.join("config.toml")).expect("read config");
    let args = || controller.borrow().config.config().engines[0].args.clone();
    assert_eq!(args().len(), 5);

    // Leaving the field submits the text that it shows.
    pref.invoke_engine_args_submitted(pref.get_engine_args_text());
    assert_eq!(pref.get_engine_args_error().as_str(), "");
    assert_eq!(on_disk(), config);

    // A typed network path is saved and shown as typed, also after leaving the field again.
    let typed = r"--weights=\\server\nets\big.pb.gz";
    pref.invoke_engine_args_submitted(typed.into());
    assert_eq!(pref.get_engine_args_text().as_str(), typed);
    let saved = on_disk();
    pref.invoke_engine_args_submitted(pref.get_engine_args_text());
    assert_eq!(args(), [typed]);
    assert_eq!(on_disk(), saved);

    let _ = std::fs::remove_dir_all(dir);
}

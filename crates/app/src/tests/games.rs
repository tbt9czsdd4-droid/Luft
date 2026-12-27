//! Game import, the game picker, and the opening strip.

use super::*;

#[test]
fn headless_link_import_via_smart_paste_and_file_menu_dialog() {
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

    let dir = locate_piece_set_dir(DEFAULT_PIECE_SET).expect("cburnett directory must exist");
    let pieces = load_piece_images(&dir).expect("cburnett SVGs must load");
    let clipboard_content = Rc::new(RefCell::new(None));
    let link_requests = Rc::new(RefCell::new(Vec::new()));
    let link_events = Rc::new(RefCell::new(Vec::new()));
    let controller = Rc::new(RefCell::new(
        UiController::with_sinks(
            pieces,
            ConfigStore::load_from_path(PathBuf::from("test-link-import.toml")),
            Box::new(RecordingClipboard {
                writes: Rc::new(RefCell::new(Vec::new())),
                next_read: Rc::clone(&clipboard_content),
                read_count: Rc::new(RefCell::new(0)),
                ..RecordingClipboard::default()
            }),
            Box::new(RecordingFileIo {
                requests: Rc::new(RefCell::new(Vec::new())),
                events: Rc::new(RefCell::new(Vec::new())),
            }),
        )
        .with_link_import(Box::new(RecordingLinkImport::new(
            Rc::clone(&link_requests),
            Rc::clone(&link_events),
        ))),
    ));

    let window = MainWindow::new().expect("MainWindow must instantiate headlessly");
    controller.borrow_mut().sync_all(&window);
    wire_ui_callbacks(&window, Rc::clone(&controller));

    // 1. Smart Paste of a Chess.com URL submits off-UI fetch, streams progress, and loads game.
    *clipboard_content.borrow_mut() =
        Some("https://www.chess.com/game/live/123456789012".to_string());
    window.invoke_menu_action("smart-paste".into());
    assert!(window.get_link_import_running());
    assert_eq!(link_requests.borrow().len(), 1);
    let (req1, link1) = link_requests.borrow()[0].clone();
    assert_eq!(
        link1,
        ChessLink::ChessComGame {
            kind: luft::ChessComGameKind::Live,
            id: "123456789012".to_string(),
        }
    );

    link_events.borrow_mut().push(LinkImportEvent::Progress {
        request_id: req1,
        message: "Fetching Chess.com archive for hikaru (2024-06)...".to_string(),
    });
    controller.borrow_mut().poll_link_import(&window);
    assert!(window.get_link_import_running());
    assert_eq!(
        window.get_link_import_status().as_str(),
        "Fetching Chess.com archive for hikaru (2024-06)..."
    );

    let chesscom_games =
        luft_core::parse_pgn_games("[White \"Hikaru\"]\n[Black \"Magnus\"]\n\n1. e4 e5 *\n")
            .expect("valid game");
    link_events.borrow_mut().push(LinkImportEvent::Loaded {
        request_id: req1,
        result: luft::FetchedLink {
            link: link1,
            games: chesscom_games,
            skipped: None,
            initial_game_index: 0,
            initial_node: None,
        },
    });
    controller.borrow_mut().poll_link_import(&window);
    assert!(!window.get_link_import_running());
    assert!(!window.get_game_picker_open());
    assert!(!window.get_status_banner_is_error());
    assert_eq!(
        window.get_status_banner_text().as_str(),
        "Imported Chess.com live game 123456789012"
    );
    assert_eq!(
        controller.borrow().state.tree().header("White"),
        Some("Hikaru")
    );

    // 2. Smart Paste of an unsupported URL shows clear error suggesting PGN paste without network call.
    for (url, named) in [
        ("https://example.org/chess/42", "example.org"),
        ("https://lichess.org/study/éabc", "éabc"),
    ] {
        *clipboard_content.borrow_mut() = Some(url.to_string());
        window.invoke_menu_action("smart-paste".into());
        assert!(!window.get_link_import_running());
        assert_eq!(link_requests.borrow().len(), 1);
        assert!(window.get_status_banner_is_error());
        let message = window.get_status_banner_text();
        assert!(
            message.contains(named) && message.contains("PGN"),
            "{message}"
        );
    }

    // 3. File -> Import from Link... dialog: Paste, invalid URL validation, then valid study chapter link.
    window.invoke_menu_action("import-link".into());
    assert!(window.get_link_import_open());
    assert_eq!(window.get_link_import_url().as_str(), "");
    assert!(!window.get_link_import_can_submit());

    // Invalid link keeps dialog open and displays red error suggesting PGN paste.
    window.invoke_link_import_url_changed(SharedString::from("https://lichess.org/training"));
    assert!(!window.get_link_import_can_submit());
    window.invoke_link_import_submitted();
    assert!(window.get_link_import_open());
    assert!(window.get_link_import_error().as_str().contains("PGN"));

    // Paste button fills clipboard URL, clears error, and displays live recognition hint.
    *clipboard_content.borrow_mut() =
        Some("https://lichess.org/study/XyZ98765/ChApTeR2".to_string());
    window.invoke_link_import_paste_requested();
    assert_eq!(
        window.get_link_import_url().as_str(),
        "https://lichess.org/study/XyZ98765/ChApTeR2"
    );
    assert_eq!(window.get_link_import_error().as_str(), "");
    assert!(window.get_link_import_can_submit());
    assert!(
        window
            .get_link_import_hint()
            .as_str()
            .contains("Lichess study XyZ98765")
    );

    // Submit closes dialog and dispatches background fetch.
    window.invoke_link_import_submitted();
    assert!(!window.get_link_import_open());
    assert!(window.get_link_import_running());
    assert_eq!(link_requests.borrow().len(), 2);
    let (req2, link2) = link_requests.borrow()[1].clone();

    // Linked chapter selects `initial_game_index` directly without opening the picker.
    let study_games = luft_core::parse_pgn_games(
        "[Event \"Chapter 1\"]\n\n1. e4 e5 *\n\n[Event \"Chapter 2\"]\n\n1. d4 d5 *\n",
    )
    .expect("two chapters");
    link_events.borrow_mut().push(LinkImportEvent::Loaded {
        request_id: req2,
        result: luft::FetchedLink {
            link: link2,
            games: study_games,
            skipped: None,
            initial_game_index: 1,
            initial_node: None,
        },
    });
    controller.borrow_mut().poll_link_import(&window);
    assert!(!window.get_link_import_running());
    assert!(!window.get_game_picker_open());
    assert_eq!(controller.borrow().state.store().active_index(), 1);
    assert_eq!(window.get_game_badge_label().as_str(), "Game 2/2");
    assert_eq!(
        window.get_status_banner_text().as_str(),
        "Imported Lichess study XyZ98765 (chapter 2/2)"
    );

    // 4. Whole study URL (without chapter ID) opens the multi-game picker on load.
    window.invoke_menu_action("import-link".into());
    window.invoke_link_import_url_changed(SharedString::from("lichess.org/study/AbCd1234"));
    window.invoke_link_import_submitted();
    let (req3, link3) = link_requests.borrow()[2].clone();
    let whole_study = luft_core::parse_pgn_games("1. c4 e5 *\n\n1. Nf3 d5 *\n").expect("study");
    link_events.borrow_mut().push(LinkImportEvent::Loaded {
        request_id: req3,
        result: luft::FetchedLink {
            link: link3,
            games: whole_study,
            skipped: None,
            initial_game_index: 0,
            initial_node: None,
        },
    });
    controller.borrow_mut().poll_link_import(&window);
    assert!(window.get_game_picker_open());
    assert_eq!(
        window.get_status_banner_text().as_str(),
        "Imported Lichess study AbCd1234 (2 chapters)"
    );
    window.invoke_game_picker_closed();

    // 5. Cancelling an in-flight import hides the progress bar and ignores late events.
    *clipboard_content.borrow_mut() = Some("https://lichess.org/q7ZvsdUF".to_string());
    window.invoke_menu_action("smart-paste".into());
    assert!(window.get_link_import_running());
    let (req4, link4) = link_requests.borrow()[3].clone();
    window.invoke_link_import_cancelled();
    assert!(!window.get_link_import_running());
    assert_eq!(
        window.get_status_banner_text().as_str(),
        "Link import cancelled"
    );
    let late_games = luft_core::parse_pgn_games("[White \"Late\"]\n\n1. g4 *\n").expect("pgn");
    link_events.borrow_mut().push(LinkImportEvent::Loaded {
        request_id: req4,
        result: luft::FetchedLink {
            link: link4,
            games: late_games,
            skipped: None,
            initial_game_index: 0,
            initial_node: None,
        },
    });
    controller.borrow_mut().poll_link_import(&window);
    assert_ne!(
        controller.borrow().state.tree().header("White"),
        Some("Late"),
        "cancelled import must not replace the active game"
    );

    // 6. Failed network fetch hides progress bar, shows clear error suggesting PGN paste, and preserves game.
    *clipboard_content.borrow_mut() = Some("https://lichess.org/Missing1".to_string());
    window.invoke_menu_action("smart-paste".into());
    let (req5, _) = link_requests.borrow()[4].clone();
    link_events.borrow_mut().push(LinkImportEvent::Failed {
        request_id: req5,
        error: "Lichess game Missing1 was not found (it may be private or deleted) — paste the PGN instead".to_string(),
        site_unavailable: false,
    });
    controller.borrow_mut().poll_link_import(&window);
    assert!(!window.get_link_import_running());
    assert!(window.get_status_banner_is_error());
    assert!(
        window
            .get_status_banner_text()
            .as_str()
            .contains("paste the PGN instead")
    );

    // 7. Links and positions in one text: the links are fetched one after the other, and a link
    // that fails is named. Everything else opens as one list in the order of the text.
    let before = controller.borrow().state.tree().to_pgn();
    *clipboard_content.borrow_mut() = Some(
        "1) https://lichess.org/AAAAAAAA\n2) 8/8/8/4k3/8/8/4P3/4K3 b - - 0 1\n\
         3) https://lichess.org/BBBBBBBB\n4) https://lichess.org/study/CCCCCCCC/DDDDDDDD"
            .to_string(),
    );
    window.invoke_menu_action("smart-paste".into());
    let load = |pgn: &str, initial_game_index: usize| {
        let (request_id, link) = link_requests.borrow().last().expect("request").clone();
        link_events.borrow_mut().push(LinkImportEvent::Loaded {
            request_id,
            result: luft::FetchedLink {
                link,
                games: luft_core::parse_pgn_games(pgn).expect("games"),
                skipped: None,
                initial_game_index,
                initial_node: None,
            },
        });
        controller.borrow_mut().poll_link_import(&window);
    };
    let fail = |site_unavailable: bool| {
        let (request_id, _) = link_requests.borrow().last().expect("request").clone();
        link_events.borrow_mut().push(LinkImportEvent::Failed {
            request_id,
            error: "Not found".to_string(),
            site_unavailable,
        });
        controller.borrow_mut().poll_link_import(&window);
    };
    assert_eq!(link_requests.borrow().len(), 6);
    assert_eq!(
        window.get_link_import_status().as_str(),
        "Link 1 of 3: Fetching Lichess game AAAAAAAA..."
    );
    load("[White \"A\"]\n[Black \"B\"]\n\n1. e4 *", 0);
    assert_eq!(link_requests.borrow().len(), 7);
    assert!(window.get_link_import_running());
    assert_eq!(controller.borrow().state.tree().to_pgn(), before);
    link_events.borrow_mut().push(LinkImportEvent::Progress {
        request_id: link_requests.borrow()[6].0,
        message: "Still waiting...".to_string(),
    });
    controller.borrow_mut().poll_link_import(&window);
    assert_eq!(
        window.get_link_import_status().as_str(),
        "Link 2 of 3: Still waiting..."
    );
    fail(false);
    // Of a study chapter, only this chapter is part of the list.
    load(
        "[Event \"One\"]\n\n1. c4 *\n\n[Event \"Two\"]\n\n1. d4 *",
        1,
    );
    assert!(!window.get_link_import_running());
    assert!(window.get_game_picker_open());
    let titles = || -> Vec<String> {
        let items = window.get_game_picker_items();
        items.iter().map(|item| item.title.to_string()).collect()
    };
    assert_eq!(titles(), ["A vs B", "Position 2, Black to move", "Two"]);
    assert!(window.get_status_banner_is_error());
    assert_eq!(
        window.get_status_banner_text().as_str(),
        "Imported 2 games from 2 links and 1 position — 1 of 3 links failed: Not found"
    );
    window.invoke_game_picker_closed();

    // All of it is one step to undo.
    window.invoke_menu_action("undo".into());
    assert_eq!(controller.borrow().state.tree().to_pgn(), before);

    // 8. When the site does not answer, the other links are not tried, and nothing is replaced
    // without a game. Cancelling stops the whole list.
    let two_links = "https://lichess.org/AAAAAAAA https://lichess.org/BBBBBBBB";
    *clipboard_content.borrow_mut() = Some(two_links.to_string());
    window.invoke_menu_action("smart-paste".into());
    fail(true);
    assert_eq!(link_requests.borrow().len(), 9);
    assert!(!window.get_link_import_running());
    assert_eq!(
        window.get_status_banner_text().as_str(),
        "2 of 2 links failed: Not found"
    );
    window.invoke_menu_action("smart-paste".into());
    window.invoke_link_import_cancelled();
    load("1. g4 *", 0);
    assert_eq!(link_requests.borrow().len(), 10);
    assert!(!window.get_link_import_running());
    assert_eq!(controller.borrow().state.tree().to_pgn(), before);
}

#[test]
fn headless_multi_game_picker_and_incremental_move_list_stay_consistent() {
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

    let config_path = std::env::temp_dir().join(format!(
        "luft_m93_picker_movelist_{}.toml",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&config_path);

    let window = MainWindow::new().expect("create MainWindow");
    let controller = Rc::new(RefCell::new(UiController::with_sinks(
        HashMap::new(),
        ConfigStore::load_from_path(config_path.clone()),
        Box::new(RecordingClipboard {
            writes: Rc::new(RefCell::new(Vec::new())),
            next_read: Rc::new(RefCell::new(None)),
            read_count: Rc::new(RefCell::new(0)),
            ..RecordingClipboard::default()
        }),
        Box::new(RecordingFileIo {
            requests: Rc::new(RefCell::new(Vec::new())),
            events: Rc::new(RefCell::new(Vec::new())),
        }),
    )));
    wire_ui_callbacks(&window, Rc::clone(&controller));
    controller.borrow_mut().sync_all(&window);

    let pgn = generate_thousand_game_pgn(50);
    let games = luft_core::parse_pgn_games(&pgn).expect("parse 50 games");
    controller.borrow_mut().dispatch(
        &window,
        Action::PgnFileLoaded {
            path: PathBuf::from("/tmp/fifty_games.pgn"),
            games,
            skipped: None,
        },
    );

    // Picker opens with all 50 summaries, then frees them once a game is selected.
    assert!(window.get_game_picker_open());
    assert_eq!(window.get_game_picker_items().row_count(), 50);
    assert_eq!(
        window
            .get_game_picker_items()
            .row_data(49)
            .expect("last game")
            .number_label
            .as_str(),
        "50"
    );

    controller
        .borrow_mut()
        .dispatch(&window, Action::SelectGame(37));
    assert!(!window.get_game_picker_open());
    assert_eq!(window.get_game_picker_items().row_count(), 0);
    assert_eq!(window.get_game_badge_label().as_str(), "Game 38/50");

    // Navigate across main line and into a variation, verifying incremental MoveListRow updates
    // match a fresh projection on every step.
    let actions = [
        Action::NextMove,
        Action::NextMove,
        Action::NextMove,
        Action::NextMove,
        Action::NextMove,
        Action::NextMove,
        Action::NextMove,
        Action::NextMove,
        Action::NextMove,
        Action::NextMove, // 5... a6 (has sibling variation 5... Nc6)
        Action::NextVariation,
        Action::NextMove,
        Action::ReturnToMainLine,
        Action::LastMove,
        Action::FirstMove,
    ];
    for action in actions {
        controller.borrow_mut().dispatch(&window, action);
        let expected_view = project_move_list(&controller.borrow().state);
        let model = window.get_move_rows();
        assert_eq!(model.row_count(), expected_view.rows.len());
        let mut main_idx = 0usize;
        for (idx, expected) in expected_view.rows.iter().enumerate() {
            let actual = model.row_data(idx).expect("row");
            match &expected.kind {
                MoveRowKind::MainPair {
                    white_active,
                    black_active,
                    white_text,
                    black_text,
                    ..
                } => {
                    let zebra = main_idx % 2 == 1;
                    main_idx += 1;
                    assert!(!actual.is_variation);
                    assert_eq!(actual.zebra, zebra);
                    assert_eq!(actual.white_active, *white_active);
                    assert_eq!(actual.black_active, *black_active);
                    assert_eq!(actual.white_text.as_str(), white_text.as_str());
                    assert_eq!(actual.black_text.as_str(), black_text.as_str());
                }
                MoveRowKind::VariationLine {
                    indent_level,
                    tokens,
                } => {
                    assert!(actual.is_variation);
                    assert_eq!(actual.indent_level, i32::from(*indent_level));
                    assert_eq!(actual.tokens.row_count(), tokens.len());
                    for (t_idx, expected_tok) in tokens.iter().enumerate() {
                        let actual_tok = actual.tokens.row_data(t_idx).expect("token");
                        assert_eq!(actual_tok.is_active, expected_tok.is_active);
                        assert_eq!(actual_tok.text.as_str(), expected_tok.text.as_str());
                    }
                }
            }
        }
    }
}

#[test]
fn headless_opening_strip_lazy_load_transpositions_view_and_preferences() {
    use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};

    struct OpeningStripPlatform;
    impl slint::platform::Platform for OpeningStripPlatform {
        fn create_window_adapter(
            &self,
        ) -> std::result::Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError>
        {
            let win = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
            win.set_size(slint::PhysicalSize::new(1020, 700));
            Ok(win as Rc<dyn slint::platform::WindowAdapter>)
        }
    }
    let _ = slint::platform::set_platform(Box::new(OpeningStripPlatform));

    let dir = std::env::temp_dir().join(format!("luft-opening-strip-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create test dir");
    let cfg_path = dir.join("config.toml");

    let store = ConfigStore::load_from_path(cfg_path.clone());
    assert!(store.config().general.show_opening_name);
    assert_eq!(
        store.config().general.opening_name_position,
        OpeningNamePosition::AboveMoves
    );

    let controller = Rc::new(RefCell::new(UiController::with_sinks(
        PieceAtlas::new(),
        store,
        Box::new(RecordingClipboard {
            writes: Rc::new(RefCell::new(Vec::new())),
            next_read: Rc::new(RefCell::new(None)),
            read_count: Rc::new(RefCell::new(0)),
            ..RecordingClipboard::default()
        }),
        Box::new(RecordingFileIo {
            requests: Rc::new(RefCell::new(Vec::new())),
            events: Rc::new(RefCell::new(Vec::new())),
        }),
    )));

    let window = MainWindow::new().expect("MainWindow");
    let pref = PreferencesWindow::new().expect("PreferencesWindow");
    wire_ui_callbacks(&window, Rc::clone(&controller));
    wire_preferences_callbacks(&window, &pref, Rc::clone(&controller));
    controller.borrow_mut().sync_all(&window);
    controller
        .borrow_mut()
        .sync_preferences(&pref, false, false);

    // 1. At idle startup on the standard initial position: dataset is NOT loaded yet,
    //    no timers are running, and the opening strip is hidden cleanly.
    assert!(
        controller.borrow().opening_index.is_none(),
        "ECO dataset must load lazily after startup"
    );
    assert!(!controller.borrow().is_background_poll_timer_running());
    assert!(!controller.borrow().is_engine_repaint_timer_running());
    assert_eq!(window.get_opening_eco().as_str(), "");
    assert_eq!(window.get_opening_name().as_str(), "");
    assert!(!window.get_opening_below_moves());
    assert!(menu_row(&window, "show-opening-name").checked);
    assert_eq!(pref.get_opening_name_index(), 0);

    // 2. Playing a standard opening lazily loads the ECO dataset once and displays it,
    //    preserving the deepest match out of book and hiding again at root.
    let ruy =
        luft_core::parse_pgn("1. e4 e5 2. Nf3 Nc6 3. Bb5 a6 4. Ba4 h5 5. h4 *").expect("parse ruy");
    controller.borrow_mut().dispatch(
        &window,
        Action::PgnFileLoaded {
            path: dir.join("ruy.pgn"),
            games: vec![ruy],
            skipped: None,
        },
    );
    // Still at ply 0 (root): strip stays hidden and dataset still not loaded.
    assert!(controller.borrow().opening_index.is_none());
    assert!(controller.borrow().opening_index_rx.is_none());
    assert_eq!(window.get_opening_name().as_str(), "");

    // Jump to the end (out of book after Morphy Defense 3... a6 4. Ba4): kicks off
    // non-blocking off-thread load and updates the strip once ready, then stops the timer.
    controller.borrow_mut().dispatch(&window, Action::LastMove);
    let deadline = Instant::now() + Duration::from_secs(10);
    while controller.borrow().opening_index.is_none() {
        controller.borrow_mut().poll_background(&window);
        assert!(
            Instant::now() < deadline,
            "off-thread ECO opening dataset load timed out"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        controller
            .borrow()
            .opening_index
            .as_ref()
            .and_then(Option::as_ref)
            .is_some(),
        "ECO dataset should now be lazily loaded"
    );
    assert!(window.get_opening_eco().as_str().starts_with('C'));
    assert!(
        window.get_opening_name().as_str().contains("Ruy Lopez"),
        "got: {} · {}",
        window.get_opening_eco(),
        window.get_opening_name()
    );
    assert!(!controller.borrow().is_background_poll_timer_running());
    assert!(!controller.borrow().is_engine_repaint_timer_running());

    // Returning to root hides the strip cleanly.
    controller.borrow_mut().dispatch(&window, Action::FirstMove);
    assert_eq!(window.get_opening_eco().as_str(), "");
    assert_eq!(window.get_opening_name().as_str(), "");

    // 3. Transposition: Bishop's Opening move order reaching Two Knights Defense.
    let transposed =
        luft_core::parse_pgn("1. e4 e5 2. Bc4 Nf6 3. Nf3 Nc6 *").expect("parse transposed");
    controller.borrow_mut().dispatch(
        &window,
        Action::PgnFileLoaded {
            path: dir.join("transposed.pgn"),
            games: vec![transposed],
            skipped: None,
        },
    );
    controller.borrow_mut().dispatch(&window, Action::LastMove);
    assert!(
        window.get_opening_name().as_str().contains("Two Knights"),
        "expected Two Knights transposition match, got: {} · {}",
        window.get_opening_eco(),
        window.get_opening_name()
    );

    // 4. View menu toggles visibility and Above/Below placement live.
    window.invoke_menu_action("opening-name-below".into());
    assert!(window.get_opening_below_moves());
    assert!(!window.get_opening_name().is_empty());

    window.invoke_menu_action("show-opening-name".into());
    assert!(!menu_row(&window, "show-opening-name").checked);
    assert_eq!(window.get_opening_eco().as_str(), "");
    assert_eq!(window.get_opening_name().as_str(), "");

    window.invoke_menu_action("show-opening-name".into());
    assert!(menu_row(&window, "show-opening-name").checked);
    assert!(window.get_opening_below_moves());
    assert!(window.get_opening_name().as_str().contains("Two Knights"));

    // 5. Preferences -> General updates live and persists to config.toml in place.
    pref.invoke_opening_name_selected(1); // Below moves
    assert_eq!(pref.get_opening_name_index(), 1);
    assert!(window.get_opening_below_moves());
    assert!(!window.get_opening_name().is_empty());
    let reloaded = luft::load_config_from_path(&cfg_path);
    assert!(reloaded.config.general.show_opening_name);
    assert_eq!(
        reloaded.config.general.opening_name_position,
        OpeningNamePosition::BelowMoves
    );

    pref.invoke_opening_name_selected(2); // Hidden
    assert_eq!(pref.get_opening_name_index(), 2);
    assert!(!menu_row(&window, "show-opening-name").checked);
    assert_eq!(window.get_opening_name().as_str(), "");
    let reloaded = luft::load_config_from_path(&cfg_path);
    assert!(!reloaded.config.general.show_opening_name);
    assert_eq!(
        reloaded.config.general.opening_name_position,
        OpeningNamePosition::BelowMoves
    );

    pref.invoke_opening_name_selected(0); // Above moves
    assert_eq!(pref.get_opening_name_index(), 0);
    assert!(menu_row(&window, "show-opening-name").checked);
    assert!(!window.get_opening_below_moves());
    assert!(window.get_opening_name().as_str().contains("Two Knights"));
    let reloaded = luft::load_config_from_path(&cfg_path);
    assert!(reloaded.config.general.show_opening_name);
    assert_eq!(
        reloaded.config.general.opening_name_position,
        OpeningNamePosition::AboveMoves
    );

    // 6. Chess960 and unmatched custom FEN hide the opening strip cleanly.
    controller.borrow_mut().dispatch(
        &window,
        Action::ApplySmartPaste("rk2r3/pppppppp/8/8/8/8/PPPPPPPP/RK2R3 w AEae - 0 1".to_owned()),
    );
    controller
        .borrow_mut()
        .dispatch(&window, Action::PlaySanMove("e4".to_owned()));
    assert_eq!(window.get_opening_eco().as_str(), "");
    assert_eq!(window.get_opening_name().as_str(), "");

    controller.borrow_mut().dispatch(
        &window,
        Action::ApplySmartPaste("8/8/4k3/8/8/4K3/3P4/8 w - - 0 1".to_owned()),
    );
    assert_eq!(window.get_opening_eco().as_str(), "");
    assert_eq!(window.get_opening_name().as_str(), "");

    controller.borrow_mut().stop_all_timers();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn headless_player_lines_follow_the_game_and_take_height_only_when_shown() {
    init_headless_slint_platform();
    let dir = make_temp_test_dir("player_lines");
    let cfg_path = dir.join("config.toml");
    let window = MainWindow::new().expect("MainWindow");
    let pref = PreferencesWindow::new().expect("PreferencesWindow");
    let secondary_windows = Rc::new(RefCell::new(SecondaryWindows::default()));
    secondary_windows.borrow_mut().preferences = Some(pref.clone_strong());
    let controller = Rc::new(RefCell::new(UiController::with_sinks(
        HashMap::new(),
        ConfigStore::load_from_path(cfg_path.clone()),
        Box::new(RecordingClipboard::default()),
        Box::new(RecordingFileIo {
            requests: Rc::new(RefCell::new(Vec::new())),
            events: Rc::new(RefCell::new(Vec::new())),
        }),
    )));
    wire_ui_callbacks(&window, Rc::clone(&controller));
    wire_preferences_callbacks(&window, &pref, Rc::clone(&controller));
    controller
        .borrow_mut()
        .attach_secondary_windows(Rc::downgrade(&secondary_windows));
    controller.borrow_mut().sync_all(&window);
    controller
        .borrow_mut()
        .sync_preferences(&pref, false, false);
    window.show().expect("show");
    let size = slint::LogicalSize::new(1400.0, 800.0);
    window.window().set_size(size);
    window
        .window()
        .dispatch_event(slint::platform::WindowEvent::Resized { size });
    let dispatch = |action: Action| controller.borrow_mut().dispatch(&window, action);

    // A game without player data leaves the whole height to the board.
    assert!(!window.get_players_visible());
    let full_size = window.get_board_size();

    let games =
        luft_core::parse_pgn_games(include_str!("../../../../tests/fixtures/lichess_game.pgn"))
            .expect("parse fixture");
    dispatch(Action::PgnFileLoaded {
        path: dir.join("lichess.pgn"),
        games,
        skipped: None,
    });
    assert!(window.get_players_visible());
    let (top, bottom) = (window.get_top_player(), window.get_bottom_player());
    assert_eq!(bottom.name.as_str(), "alice_chess");
    assert_eq!(bottom.rating.as_str(), "1920");
    assert_eq!(bottom.score.as_str(), "1");
    assert_eq!(top.name.as_str(), "bob_tactics");
    assert_eq!(top.score.as_str(), "0");
    let small_size = window.get_board_size();
    assert!(small_size < full_size, "{small_size} < {full_size}");
    assert!(window.get_board_y() >= 24.0, "room for the upper line");

    // Clocks follow the node, the lines follow the board; the board keeps its size.
    dispatch(Action::NextMove);
    dispatch(Action::NextMove);
    dispatch(Action::NextMove);
    dispatch(Action::NextMove);
    assert_eq!(window.get_bottom_player().clock.as_str(), "3:01");
    assert_eq!(window.get_top_player().clock.as_str(), "2:59");
    dispatch(Action::FlipBoard);
    assert_eq!(window.get_bottom_player().name.as_str(), "bob_tactics");
    assert_eq!(window.get_bottom_player().clock.as_str(), "2:59");
    assert_eq!(window.get_board_size(), small_size);

    // Both toggles act at once, stay in step, and are saved.
    let saved = || {
        luft::load_config_from_path(&cfg_path)
            .config
            .general
            .show_players
    };
    window.invoke_menu_action("show-players".into());
    assert!(!window.get_players_visible() && !menu_row(&window, "show-players").checked);
    assert!(!pref.get_show_players() && !saved());
    assert_eq!(window.get_board_size(), full_size);
    pref.invoke_show_players_toggled(true);
    assert!(window.get_players_visible() && menu_row(&window, "show-players").checked);
    assert!(pref.get_show_players() && saved());

    // Replacing the game hides the lines again, undoing that brings them back.
    dispatch(Action::NewGame);
    assert!(!window.get_players_visible());
    dispatch(Action::Undo);
    assert!(window.get_players_visible());
    assert_eq!(window.get_board_size(), small_size);

    controller.borrow_mut().stop_all_timers();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn headless_game_picker_filters_and_games_step_from_the_keyboard() {
    use slint::platform::WindowEvent;
    use slint::platform::software_renderer::{
        MinimalSoftwareWindow, PremultipliedRgbaColor, RepaintBufferType,
    };

    let sw_window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    sw_window.set_size(slint::PhysicalSize::new(1020, 700));
    let _ = slint::platform::set_platform(Box::new(HeadlessPlatform {
        window: Rc::clone(&sw_window),
    }));

    let config_dir = make_temp_test_dir("game_picker");
    let controller = Rc::new(RefCell::new(UiController::with_sinks(
        HashMap::new(),
        ConfigStore::load_from_path(config_dir.join("config.toml")),
        Box::new(RecordingClipboard::default()),
        Box::new(RecordingFileIo {
            requests: Rc::new(RefCell::new(Vec::new())),
            events: Rc::new(RefCell::new(Vec::new())),
        }),
    )));
    let window = MainWindow::new().expect("MainWindow must instantiate headlessly");
    wire_ui_callbacks(&window, Rc::clone(&controller));
    controller.borrow_mut().sync_all(&window);
    window.show().expect("show window");

    let frame = RefCell::new(vec![PremultipliedRgbaColor::default(); 1020 * 700]);
    // Lays out the dialog, which also moves the keyboard focus into its filter field.
    let render = || {
        slint::platform::update_timers_and_animations();
        sw_window.request_redraw();
        sw_window.draw_if_needed(|renderer| {
            renderer.render(&mut frame.borrow_mut(), 1020);
        });
    };
    let press = |key: SharedString| {
        sw_window.dispatch_event(WindowEvent::KeyPressed { text: key.clone() });
        sw_window.dispatch_event(WindowEvent::KeyReleased { text: key });
        render();
    };
    let press_primary = |key: SlintKey| {
        let primary = SharedString::from(if cfg!(target_os = "macos") {
            SlintKey::Meta
        } else {
            SlintKey::Control
        });
        sw_window.dispatch_event(WindowEvent::KeyPressed {
            text: primary.clone(),
        });
        press(key.into());
        sw_window.dispatch_event(WindowEvent::KeyReleased { text: primary });
    };
    let type_text = |text: &str| {
        for ch in text.chars() {
            press(ch.into());
        }
    };
    let active_game = || controller.borrow().state.store().active_index();
    let numbers = || -> Vec<String> {
        window
            .get_game_picker_items()
            .iter()
            .map(|item| item.number_label.to_string())
            .collect()
    };
    let banner = || window.get_status_banner_text().to_string();

    let games =
        luft_core::parse_pgn_games(&generate_thousand_game_pgn(50)).expect("parse 50 games");
    controller.borrow_mut().dispatch(
        &window,
        Action::PgnFileLoaded {
            path: PathBuf::from("fifty.pgn"),
            games,
            skipped: None,
        },
    );
    render();

    // Typing filters at once, including letters that are board shortcuts.
    let flipped = controller.borrow().state.board_flipped();
    type_text("playerb4");
    assert_eq!(window.get_game_picker_filter(), "playerb4");
    assert_eq!(controller.borrow().state.board_flipped(), flipped);
    assert_eq!(numbers().len(), 11);
    assert_eq!(numbers()[..3], ["4", "40", "41"]);
    assert_eq!(
        window.get_game_picker_subtitle(),
        "fifty.pgn · 11 of 50 games"
    );

    // The arrows select within the matches; Enter opens the selected game.
    assert_eq!(window.get_game_picker_selected_row(), 0);
    press(SlintKey::UpArrow.into());
    assert_eq!(window.get_game_picker_selected_row(), 0);
    press(SlintKey::PageDown.into());
    press(SlintKey::PageDown.into());
    assert_eq!(window.get_game_picker_selected_row(), 10);
    press(SlintKey::UpArrow.into());
    press(SlintKey::Return.into());
    assert!(!window.get_game_picker_open());
    assert_eq!(active_game(), 47);

    // The board has the keyboard again: each press moves exactly one game.
    press_primary(SlintKey::RightArrow);
    assert_eq!(active_game(), 48);
    press_primary(SlintKey::RightArrow);
    assert_eq!(active_game(), 49);
    press_primary(SlintKey::RightArrow);
    assert_eq!(active_game(), 49);
    assert_eq!(banner(), "This is the last game.");
    press(SlintKey::RightArrow.into());
    assert_eq!(banner(), "", "the note belongs to the old position");
    press_primary(SlintKey::LeftArrow);
    assert_eq!(active_game(), 48);
    window.invoke_menu_action("prev-game".into());
    assert_eq!(active_game(), 47);
    window.invoke_menu_action("next-game".into());
    assert_eq!(active_game(), 48);

    // In the comment field the same keys move the text cursor.
    window.invoke_focus_comment_editor();
    press_primary(SlintKey::LeftArrow);
    assert_eq!(active_game(), 48);
    window.invoke_focus_main_keys();

    // It reopens unfiltered with the active game selected. Without a match Enter does nothing.
    window.invoke_game_picker_requested();
    render();
    assert_eq!(window.get_game_picker_filter(), "");
    assert_eq!(numbers().len(), 50);
    assert_eq!(window.get_game_picker_selected_row(), 48);
    type_text("nobody");
    assert_eq!(numbers().len(), 0);
    assert_eq!(window.get_game_picker_selected_row(), -1);
    press(SlintKey::Return.into());
    assert!(window.get_game_picker_open());
    press(SlintKey::Escape.into());
    assert!(!window.get_game_picker_open());
    assert_eq!(active_game(), 48);
    press_primary(SlintKey::LeftArrow);
    assert_eq!(active_game(), 47);
    let _ = std::fs::remove_dir_all(config_dir);
}

#[test]
fn headless_recent_files_are_listed_reopened_saved_and_cleared() {
    init_headless_slint_platform();
    let dir = make_temp_test_dir("recent_files");
    let config_path = dir.join("config.toml");
    std::fs::write(&config_path, "# mine\nversion = 1\n").expect("write config");
    let requests = Rc::new(RefCell::new(Vec::new()));
    let events = Rc::new(RefCell::new(Vec::new()));
    let start = || {
        let window = MainWindow::new().expect("create MainWindow");
        let controller = Rc::new(RefCell::new(UiController::with_sinks(
            HashMap::new(),
            ConfigStore::load_from_path(config_path.clone()),
            Box::new(RecordingClipboard::default()),
            Box::new(RecordingFileIo {
                requests: Rc::clone(&requests),
                events: Rc::clone(&events),
            }),
        )));
        wire_ui_callbacks(&window, Rc::clone(&controller));
        controller.borrow_mut().sync_all(&window);
        (window, controller)
    };
    let recent = |window: &MainWindow| -> Vec<String> {
        let rows = menu_rows(window).into_iter();
        rows.filter(|(menu, _)| menu == "Open Recent")
            .map(|(_, row)| row.title.to_string())
            .collect()
    };
    let (window, controller) = start();
    let finish = |event: FileIoEvent| {
        events.borrow_mut().push(event);
        controller.borrow_mut().poll_file_io(&window);
    };
    let opened = |name: &str| FileIoEvent::Opened {
        path: dir.join(name),
        games: luft_core::parse_pgn_games("1. e4 *").expect("parse"),
        skipped: None,
    };

    assert_eq!(recent(&window), ["No recent files"]);
    finish(opened("a.pgn"));
    finish(opened("b.pgn"));
    assert_eq!(recent(&window), ["b.pgn", "a.pgn", "Clear Recent Files"]);
    // A file that cannot be opened is not listed.
    finish(FileIoEvent::Failed("not found".to_owned()));
    assert_eq!(recent(&window).len(), 3);

    // A file saved under a new name is listed, too.
    window.invoke_menu_action("save-pgn-as".into());
    let token = match requests.borrow_mut().pop() {
        Some(FileIoRequest::SavePgnDialog { token, .. }) => token,
        other => panic!("expected a Save As dialog, got {other:?}"),
    };
    finish(FileIoEvent::Saved {
        path: dir.join("c.pgn"),
        token,
    });
    let listed = ["c.pgn", "b.pgn", "a.pgn", "Clear Recent Files"];
    assert_eq!(recent(&window), listed);

    // The list survives a restart, and choosing an entry reads that file.
    let (window, _controller) = start();
    assert_eq!(recent(&window), listed);
    let a = dir.join("a.pgn");
    window.invoke_menu_action(format!("recent:{}", a.display()).into());
    assert_eq!(
        requests.borrow_mut().pop(),
        Some(FileIoRequest::ReadPgnFile { path: a })
    );

    window.invoke_menu_action("clear-recent-files".into());
    assert_eq!(recent(&window), ["No recent files"]);
    let text = std::fs::read_to_string(&config_path).expect("read config");
    assert_eq!(text, "# mine\nversion = 1\n");
    let _ = std::fs::remove_dir_all(dir);
}

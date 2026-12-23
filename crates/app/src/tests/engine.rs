//! Engine lifecycle, engine pane, I/O log, and wakeup-driven repaints.

use super::*;

#[test]
fn space_launches_engine_lazily_follows_navigation_and_switches_profiles() {
    use std::sync::mpsc::{self, Sender};

    use luft_core::EngineKind;
    use luft_engine::{EngineEvent, EngineIdentity, parse_line};
    use slint::platform::WindowEvent;
    use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};

    let sw_window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    sw_window.set_size(slint::PhysicalSize::new(1020, 700));
    let _ = slint::platform::set_platform(Box::new(HeadlessPlatform {
        window: Rc::clone(&sw_window),
    }));

    let config_path =
        std::env::temp_dir().join(format!("luft_m36_engine_{}.toml", std::process::id()));
    let without_engines = ConfigStore::load_from_path(config_path.clone());
    let mut config = without_engines.clone();
    config
        .upsert_engine_profile(EngineProfile {
            id: "sf".to_owned(),
            name: "Stockfish".to_owned(),
            path: "/opt/stockfish".into(),
            ..EngineProfile::default()
        })
        .expect("add engine");

    // Each launch records the profile and keeps the event sender for the test to script.
    let link = RecordingLink::default();
    type Launched = Vec<(String, Sender<EngineEvent>)>;
    let launched: Rc<RefCell<Launched>> = Rc::default();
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
    let dir = locate_piece_set_dir(DEFAULT_PIECE_SET).expect("cburnett directory must exist");
    let controller = Rc::new(RefCell::new(
        UiController::with_sinks(
            load_piece_images(&dir).expect("cburnett SVGs must load"),
            without_engines,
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
    let window = MainWindow::new().expect("MainWindow must instantiate headlessly");
    controller.borrow_mut().sync_all(&window);
    wire_ui_callbacks(&window, Rc::clone(&controller));
    let press_space = || {
        sw_window.dispatch_event(WindowEvent::KeyPressed {
            text: SharedString::from(" "),
        });
        sw_window.dispatch_event(WindowEvent::KeyReleased {
            text: SharedString::from(" "),
        });
    };
    let send = |event: EngineEvent| {
        launched
            .borrow()
            .last()
            .expect("an engine was launched")
            .1
            .send(event)
            .expect("session alive");
        controller.borrow_mut().poll_engine(&window);
    };
    let line = |text: &str| EngineEvent::Line(parse_line(text));
    // Panel rows as `score|stat|pv[|stats]`.
    let rows = || -> Vec<String> {
        use slint::Model;
        window
            .get_analysis_rows()
            .iter()
            .map(|r| {
                let pv: Vec<String> = r.moves.iter().map(|m| m.text.to_string()).collect();
                let mut row = format!("{}|{}|{}", r.score, r.stat, pv.join(" "));
                if !r.stats.is_empty() {
                    row.push('|');
                    row.push_str(&r.stats);
                }
                row
            })
            .collect()
    };

    // Without engine profiles, Space explains how to configure one and stays off.
    press_space();
    assert!(!window.get_menu_analysis_enabled());
    assert!(!window.get_engine_visible());
    assert!(window.get_status_banner_is_error());
    assert!(
        window
            .get_status_banner_text()
            .contains("No engine configured")
    );
    assert!(launched.borrow().is_empty());

    // With a profile, Space launches it exactly once; nothing is sent before the handshake.
    controller.borrow_mut().config = config;
    controller.borrow_mut().sync_engine_menu(&window);
    press_space();
    assert!(window.get_menu_analysis_enabled());
    assert_eq!(launched.borrow().len(), 1);
    assert!(window.get_engine_visible());
    assert_eq!(window.get_engine_status().as_str(), "Stockfish · starting");
    assert!(link.take().is_empty());

    let identity = EngineIdentity {
        pid: 42,
        name: Some("Stockfish 19".to_owned()),
        author: None,
        kind: EngineKind::AlphaBeta,
        options: Vec::new(),
        show_hidden: false,
        skipped_options: Vec::new(),
    };
    send(EngineEvent::Ready { identity });
    assert_eq!(link.take(), ["position startpos", "go infinite"]);
    assert!(rows().is_empty());
    send(line(
        "info depth 12 seldepth 18 multipv 1 score cp 25 nodes 9000 nps 1500000 pv e2e4 e7e5 g1f3",
    ));
    send(line(
        "info depth 12 seldepth 16 multipv 2 score cp 18 nodes 9000 pv d2d4 d7d5",
    ));
    assert_eq!(
        window.get_engine_status().as_str(),
        "Stockfish 19 · analysing · depth 12/18 · 1.5M n/s"
    );
    assert_eq!(
        rows(),
        ["+0.25|12/18|1. e4 e5 2. Nf3", "+0.18|12/16|1. d4 d5"]
    );
    // Alpha-beta lines have no Lc0 stats even when the stats row is on.
    window.invoke_menu_action("show-engine-stats".into());
    assert!(window.get_menu_show_engine_stats());
    assert_eq!(rows()[0], "+0.25|12/18|1. e4 e5 2. Nf3");
    window.invoke_menu_action("show-engine-stats".into());
    assert!(!window.get_menu_show_engine_stats());
    assert!(
        link.take().is_empty(),
        "display options never touch the engine"
    );

    // Arrows: one 70%-opaque outline each, labelled with the White-POV score in an opaque
    // pill of the arrow's colour.
    let arrow_fills = || -> Vec<u32> {
        use slint::Model;
        window
            .get_engine_arrows()
            .iter()
            .map(|a| a.fill.as_argb_encoded())
            .collect()
    };
    let labels = || -> Vec<String> {
        use slint::Model;
        window
            .get_engine_arrow_labels()
            .iter()
            .map(|l| l.text.to_string())
            .collect()
    };
    assert_eq!(
        arrow_fills(),
        [
            ArrowStyle::Minimal.fill_argb(ArrowClass::Best),
            ArrowStyle::Minimal.fill_argb(ArrowClass::Good),
        ],
        "default Minimal best e4 and good d4"
    );
    assert_eq!(labels(), ["+0.3", "+0.2"]);
    {
        use slint::Model;
        let label_borders: Vec<u32> = window
            .get_engine_arrow_labels()
            .iter()
            .map(|l| l.border_color.as_argb_encoded())
            .collect();
        assert_eq!(
            label_borders,
            [
                0xee00_0000 | ArrowStyle::Minimal.class_rgb(ArrowClass::Best),
                0xee00_0000 | ArrowStyle::Minimal.class_rgb(ArrowClass::Good),
            ]
        );
    }
    // Switching to Classic via View -> Arrow Style restores original Nibbler fills & solid pills.
    window.invoke_menu_action("arrow-style-classic".into());
    assert_eq!(
        arrow_fills(),
        [0xb366_aaaa, 0xb366_aa66],
        "classic best e4 and good d4"
    );
    {
        use slint::Model;
        let pills: Vec<u32> = window
            .get_engine_arrow_labels()
            .iter()
            .map(|l| l.fill.as_argb_encoded())
            .collect();
        assert_eq!(pills, [0xff66_aaaa, 0xff66_aa66]);
        assert_eq!(checked_titles(&window, "Arrow Style"), ["Classic"]);
    }
    window.invoke_menu_action("arrow-style-minimal".into());
    // `A` hides arrows and labels; the View menu shows them again.
    sw_window.dispatch_event(WindowEvent::KeyPressed {
        text: SharedString::from("a"),
    });
    assert!(!menu_row(&window, "show-engine-arrows").checked);
    assert!(arrow_fills().is_empty() && labels().is_empty());
    window.invoke_menu_action("show-engine-arrows".into());
    assert!(menu_row(&window, "show-engine-arrows").checked);
    assert_eq!(arrow_fills().len(), 2);
    // Label choice from the View menu; the radio items follow it.
    window.invoke_menu_action("arrow-label-rank".into());
    assert_eq!(labels(), ["1", "2"]);
    assert_eq!(checked_titles(&window, "Arrow Labels"), ["Rank"]);
    window.invoke_menu_action("arrow-label-score".into());

    // Eval bar: best line's White `E`, score at White's (bottom) end; flip, side, and `B`.
    let bar = || window.get_eval_bar();
    let e25 = luft_core::cp_to_expected_score(25);
    assert!(bar().visible && bar().left && bar().bottom_is_white);
    assert!((f64::from(bar().bottom_share) - e25).abs() < 1e-4);
    assert_eq!(bar().text.as_str(), "+0.3");
    assert!(bar().text_at_bottom);
    sw_window.dispatch_event(WindowEvent::KeyPressed {
        text: SharedString::from("f"),
    });
    assert!(!bar().bottom_is_white && !bar().text_at_bottom);
    assert!((f64::from(bar().bottom_share) - (1.0 - e25)).abs() < 1e-4);
    window.invoke_menu_action("flip-board".into());
    window.invoke_menu_action("eval-bar-right".into());
    assert!(bar().visible && !bar().left);
    assert_eq!(checked_titles(&window, "Evaluation Bar Side"), ["Right"]);
    sw_window.dispatch_event(WindowEvent::KeyPressed {
        text: SharedString::from("b"),
    });
    assert!(!bar().visible && !menu_row(&window, "show-eval-bar").checked);
    window.invoke_menu_action("show-eval-bar".into());
    assert!(bar().visible && menu_row(&window, "show-eval-bar").checked);
    window.invoke_menu_action("eval-bar-left".into());
    assert!(link.take().is_empty(), "bar options never touch the engine");

    // Hovering a line move previews the position after it on the board, arrows hidden;
    // the current node and the search are untouched.
    let square = |col: usize, row: usize| {
        window
            .get_squares()
            .row_data(row * 8 + col)
            .expect("square")
    };
    let root = controller.borrow().state.tree().root();
    let rows_model = window.get_analysis_rows();
    let first_moves = rows_model.row_data(0).expect("row").moves;
    window.invoke_analysis_line_hovered(0, 2);
    assert!(square(4, 4).has_piece && square(4, 3).has_piece && !square(4, 1).has_piece);
    assert!(square(4, 1).is_last_move && square(4, 3).is_last_move);
    assert!(arrow_fills().is_empty() && labels().is_empty());
    assert_eq!(controller.borrow().state.current_node_id(), root);
    // New output updates the panel models in place (hover survives) and the preview.
    send(line(
        "info depth 13 seldepth 18 multipv 1 score cp 27 nodes 9500 pv e2e4 c7c5 g1f3",
    ));
    assert_eq!(rows()[0], "+0.27|13/18|1. e4 c5 2. Nf3");
    assert!(window.get_analysis_rows() == rows_model);
    assert!(rows_model.row_data(0).expect("row").moves == first_moves);
    assert!(square(2, 3).has_piece && !square(4, 3).has_piece);
    // Hovering the score previews the whole line; a late exit of the old move is ignored.
    window.invoke_analysis_line_hovered(1, 0);
    window.invoke_analysis_line_unhovered(0, 2);
    assert!(square(3, 4).has_piece && square(3, 3).has_piece && square(3, 1).is_last_move);
    window.invoke_analysis_line_unhovered(1, 0);
    assert!(!square(3, 4).has_piece && square(3, 6).has_piece && square(4, 1).has_piece);
    assert_eq!(arrow_fills().len(), 2);
    assert!(link.take().is_empty(), "previews never touch the engine");

    // Clicking the e4 arrowhead plays 1. e4. Navigating stops the search once; stale output
    // is dropped; then the new node is searched.
    let e4 = (4.5 / 8.0, 4.5 / 8.0);
    window.invoke_board_left_down(e4.0, e4.1, true);
    window.invoke_board_left_up(e4.0, e4.1);
    assert_eq!(
        controller
            .borrow()
            .state
            .current_node()
            .incoming()
            .map(|m| m.san.clone()),
        Some("e4".to_owned())
    );
    assert_eq!(link.take(), ["stop"]);
    assert!(arrow_fills().is_empty(), "no analysis for the new node yet");
    assert!(rows().is_empty());
    assert_eq!(bar().text.as_str(), "", "neutral bar without analysis");
    assert!((bar().bottom_share - 0.5).abs() < 1e-6);
    send(line("info depth 13 score cp 99 pv d2d4"));
    send(line("bestmove e2e4"));
    assert_eq!(link.take(), ["position startpos moves e2e4", "go infinite"]);
    send(line("info depth 9 score cp -20 pv e7e5 g1f3"));
    // Black to move: -0.20 for Black is +0.20 for White.
    assert_eq!(rows(), ["+0.20|9|1... e5 2. Nf3"]);
    assert_eq!(bar().text.as_str(), "+0.2");

    // Space stops analysis; the cached line stays visible.
    press_space();
    assert!(!window.get_menu_analysis_enabled());
    assert_eq!(link.take(), ["stop"]);
    send(line("bestmove e7e5"));
    assert_eq!(
        window.get_engine_status().as_str(),
        "Stockfish 19 · idle · depth 9"
    );
    assert_eq!(rows(), ["+0.20|9|1... e5 2. Nf3"]);

    // Clicking a line move plays the line up to it; F1 replays the best move through
    // the existing tree; F2 without a second line does nothing. No engine traffic while off.
    let e4_node = controller.borrow().state.current_node_id();
    let san = || {
        controller
            .borrow()
            .state
            .current_node()
            .incoming()
            .map(|m| m.san.clone())
    };
    let press = |key: SlintKey| {
        sw_window.dispatch_event(WindowEvent::KeyPressed {
            text: SharedString::from(key),
        });
        sw_window.dispatch_event(WindowEvent::KeyReleased {
            text: SharedString::from(key),
        });
    };
    window.invoke_analysis_line_hovered(0, 2);
    window.invoke_analysis_line_clicked(0, 2);
    assert_eq!(san().as_deref(), Some("Nf3"));
    assert!(controller.borrow().preview.is_none() && !square(4, 3).is_last_move);
    assert!(square(5, 5).is_last_move && square(6, 7).is_last_move);
    let tree_len = controller.borrow().state.tree().len();
    controller
        .borrow_mut()
        .dispatch(&window, Action::SelectNode(e4_node));
    press(SlintKey::F1);
    assert_eq!(san().as_deref(), Some("e5"));
    assert_eq!(controller.borrow().state.tree().len(), tree_len);
    controller
        .borrow_mut()
        .dispatch(&window, Action::SelectNode(e4_node));
    press(SlintKey::F2);
    assert_eq!(controller.borrow().state.current_node_id(), e4_node);
    assert!(link.take().is_empty());

    // A new game sends `ucinewgame` and forgets cached analysis.
    controller.borrow_mut().dispatch(&window, Action::NewGame);
    assert_eq!(link.take(), ["ucinewgame"]);
    assert!(controller.borrow().analysis.get(e4_node).is_none());

    // Switching profile from the Engine menu persists it and relaunches on the next Space.
    controller
        .borrow_mut()
        .config
        .upsert_engine_profile(EngineProfile {
            id: "lc0".to_owned(),
            name: "Lc0".to_owned(),
            path: "/opt/lc0".into(),
            node_limit: Some(10_000),
            ..EngineProfile::default()
        })
        .expect("add engine");
    controller.borrow_mut().sync_engine_menu(&window);
    window.invoke_menu_action(SharedString::from("engine:lc0"));
    assert_eq!(
        controller.borrow().config.config().active_engine.as_deref(),
        Some("lc0")
    );
    assert!(!window.get_engine_visible());
    {
        use slint::Model;
        let profiles = window.get_engine_profiles();
        let active: Vec<_> = profiles
            .iter()
            .map(|p| (p.id.to_string(), p.active))
            .collect();
        assert_eq!(active, [("sf".to_owned(), false), ("lc0".to_owned(), true)]);
    }
    let saved = std::fs::read_to_string(&config_path).expect("config saved");
    assert!(saved.contains("active_engine = \"lc0\""), "{saved}");
    press_space();
    assert_eq!(launched.borrow().len(), 2);
    assert_eq!(launched.borrow()[1].0, "lc0");
    let identity = EngineIdentity {
        pid: 43,
        name: Some("Lc0 v0.33.0".to_owned()),
        author: None,
        kind: EngineKind::Mcts,
        options: Vec::new(),
        show_hidden: true,
        skipped_options: Vec::new(),
    };
    send(EngineEvent::Ready { identity });
    assert_eq!(link.take(), ["position startpos", "go nodes 10000"]);

    // MCTS rows rank by visits and show the visit share; stats appear on request.
    send(line(
        "info depth 7 nodes 1000 score cp 3 wdl 170 646 184 multipv 1 pv e2e4 e7e5",
    ));
    send(line(
        "info depth 7 nodes 1000 score cp -2 multipv 2 pv d2d4 d7d5",
    ));
    send(line(
        "info string d2d4  (293 ) N:     600 (+ 1) (P: 30.0%) (WL: 0.05) (D: 0.552) \
             (M: 184.9) (Q: 0.05) (U: 0.2) (S: 0.01) (V: 0.04) ",
    ));
    send(line(
        "info string e2e4  (322 ) N:     400 (+ 1) (P: 40.0%) (WL: 0.06) (D: 0.552) \
             (M: 184.9) (Q: 0.06) (U: 0.2) (S: 0.01) (V: 0.04) ",
    ));
    assert_eq!(rows(), ["-0.02|60.0%|1. d4 d5", "+0.03|40.0%|1. e4 e5"]);
    assert_eq!(
        window.get_engine_status().as_str(),
        "Lc0 v0.33.0 · analysing · N 1.0k"
    );
    window.invoke_menu_action("show-engine-stats".into());
    assert_eq!(
        rows()[0],
        "-0.02|60.0%|1. d4 d5|N 600  P 30.0%  Q +0.050  D 0.552  M 185  U 0.200  S +0.010  V +0.040"
    );

    // A crash without restart shuts the session down and switches analysis off.
    send(EngineEvent::Crashed {
        exit_code: Some(134),
        restarting: false,
    });
    assert!(!window.get_menu_analysis_enabled());
    assert!(!window.get_engine_visible());
    assert_eq!(
        window.get_status_banner_text().as_str(),
        "Lc0 v0.33.0 crashed (exit 134)"
    );
    let _ = std::fs::remove_file(&config_path);
}

#[test]
fn headless_engine_io_log_viewer_banner_actions_and_about_dialog() {
    use luft_engine::{EngineEvent, UciLogDirection, UciLogEntry, parse_line};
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

    let clip_writes = Rc::new(RefCell::new(Vec::new()));
    let clipboard = RecordingClipboard {
        writes: Rc::clone(&clip_writes),
        next_read: Rc::new(RefCell::new(None)),
        read_count: Rc::new(RefCell::new(0)),
        ..RecordingClipboard::default()
    };
    let file_io = RecordingFileIo {
        requests: Rc::new(RefCell::new(Vec::new())),
        events: Rc::new(RefCell::new(Vec::new())),
    };
    let dir = make_temp_test_dir("m92_engine");
    let config_path = dir.join("config.toml");
    let mut config = ConfigStore::load_from_path(config_path.clone());
    config
        .upsert_engine_profile(EngineProfile {
            id: "sf".to_owned(),
            name: "Stockfish".to_owned(),
            path: PathBuf::from("/usr/bin/stockfish"),
            ..EngineProfile::default()
        })
        .expect("add engine");

    let (tx, rx) = std::sync::mpsc::channel();
    let rx_slot = Rc::new(RefCell::new(Some(rx)));
    let rx_slot_for_factory = Rc::clone(&rx_slot);
    let factory: EngineFactory = Box::new(move |profile| {
        let link = RecordingLink(std::sync::Arc::new(std::sync::Mutex::new(Vec::new())));
        let rx = rx_slot_for_factory
            .borrow_mut()
            .take()
            .expect("single fake engine spawn");
        Ok(EngineSession::with_link(profile, Box::new(link), rx))
    });

    let controller = Rc::new(RefCell::new(
        UiController::with_sinks(
            HashMap::new(),
            config,
            Box::new(clipboard),
            Box::new(file_io),
        )
        .with_engine_factory(factory),
    ));
    let window = MainWindow::new().expect("headless MainWindow");
    slint::set_xdg_app_id(APP_ID).expect("set xdg app id after MainWindow::new");
    let pref = PreferencesWindow::new().expect("headless PreferencesWindow");
    let log_win = EngineLogWindow::new().expect("headless EngineLogWindow");
    controller.borrow_mut().sync_all(&window);
    wire_ui_callbacks(&window, Rc::clone(&controller));
    wire_preferences_callbacks(&window, &pref, Rc::clone(&controller));
    wire_engine_log_callbacks(&window, &log_win, Rc::clone(&controller));

    // 1. About Luft dialog (`Help -> About Luft`): shows version/license/repo/config, copies to
    //    clipboard, and closes on `Esc`.
    assert!(!window.get_about_open());
    window.invoke_menu_action(SharedString::from("about"));
    assert!(window.get_about_open());
    assert_eq!(
        window.get_about_version().as_str(),
        env!("CARGO_PKG_VERSION")
    );
    assert_eq!(
        window.get_about_license().as_str(),
        env!("CARGO_PKG_LICENSE")
    );
    assert_eq!(
        window.get_about_config_path().as_str(),
        config_path.to_string_lossy()
    );
    window.invoke_about_copy_repository();
    assert_eq!(
        clip_writes.borrow().last().map(String::as_str),
        Some(env!("CARGO_PKG_REPOSITORY"))
    );
    window.invoke_about_copy_config_path();
    assert_eq!(
        clip_writes.borrow().last().map(String::as_str),
        config_path.to_str()
    );
    assert!(window.invoke_key_pressed_event(
        SharedString::from(char::from(SlintKey::Escape).to_string()),
        false,
        false,
        false,
        false,
        false,
    ));
    assert!(!window.get_about_open());

    // 2. Engine I/O Log viewer: opening when empty enables capture automatically, streams raw
    //    UCI lines, supports Hide info + direction filter + Copy Log + Clear.
    assert!(!menu_row(&window, "toggle-engine-io-log").checked);
    window.invoke_menu_action(SharedString::from("open-engine-io-log"));
    assert!(menu_row(&window, "toggle-engine-io-log").checked);
    assert!(log_win.get_capture_enabled());

    // Launch fake engine and emit raw IoLog entries + stderr + fatal crash.
    window.invoke_menu_action(SharedString::from("toggle-analysis"));
    tx.send(EngineEvent::IoLog(UciLogEntry {
        direction: UciLogDirection::ToEngine,
        line: "uci".to_owned(),
    }))
    .expect("send");
    tx.send(EngineEvent::IoLog(UciLogEntry {
        direction: UciLogDirection::FromEngine,
        line: "info depth 12 score cp 20 pv e2e4".to_owned(),
    }))
    .expect("send");
    tx.send(EngineEvent::IoLog(UciLogEntry {
        direction: UciLogDirection::FromEngine,
        line: "bestmove e2e4".to_owned(),
    }))
    .expect("send");
    tx.send(EngineEvent::IoLog(UciLogEntry {
        direction: UciLogDirection::Stderr,
        line: "fatal weights error".to_owned(),
    }))
    .expect("send");
    tx.send(EngineEvent::Line(parse_line("bestmove e2e4")))
        .expect("send");
    tx.send(EngineEvent::Stderr("fatal weights error".to_owned()))
        .expect("send");
    tx.send(EngineEvent::Crashed {
        exit_code: Some(1),
        restarting: false,
    })
    .expect("send");
    controller.borrow_mut().poll_engine(&window);

    // Fatal crash banner includes stderr detail and offers the "Engine Log" quick action.
    assert!(window.get_status_banner_is_error());
    assert!(
        window
            .get_status_banner_text()
            .as_str()
            .contains("fatal weights error"),
        "{}",
        window.get_status_banner_text()
    );
    assert_eq!(
        window.get_status_banner_action_label().as_str(),
        "Engine Log"
    );

    // All 4 log entries appear in EngineLogWindow; Hide info hides the `info depth ...` row.
    assert_eq!(log_win.get_rows().row_count(), 4);
    log_win.invoke_hide_info_toggled();
    assert_eq!(log_win.get_rows().row_count(), 3);
    log_win.invoke_copy_requested();
    let copied = clip_writes.borrow().last().cloned().expect("copied log");
    assert!(copied.contains(">> uci"), "{copied}");
    assert!(!copied.contains("info depth 12"), "{copied}");
    assert!(copied.contains("ERR fatal weights error"), "{copied}");

    // Copy Line callback copies a single inspected line to the clipboard.
    log_win.invoke_copy_line_requested(SharedString::from("[00:00.000] [Mock] >> uci"));
    assert_eq!(
        clip_writes.borrow().last().map(String::as_str),
        Some("[00:00.000] [Mock] >> uci")
    );

    // Sliding window caps visible rows cleanly at MAX_VISIBLE_LOG_ROWS under a burst.
    log_win.invoke_hide_info_toggled(); // show all again
    {
        let mut ctrl = controller.borrow_mut();
        for idx in 0..(MAX_VISIBLE_LOG_ROWS + 25) {
            ctrl.engine_io_log.push(
                "Mock",
                UciLogEntry {
                    direction: UciLogDirection::FromEngine,
                    line: format!("info depth {idx} score cp 12 pv e2e4"),
                },
            );
        }
        ctrl.sync_engine_log_window(true);
    }
    assert_eq!(log_win.get_rows().row_count(), MAX_VISIBLE_LOG_ROWS);

    // Clear empties rows and summary; closing hides cleanly without crashing.
    log_win.invoke_clear_requested();
    assert_eq!(log_win.get_rows().row_count(), 0);
    log_win.invoke_close_requested();
    assert!(!controller.borrow().engine_log_visible);

    // Clicking the "Engine Log" banner action reopens the viewer.
    window.invoke_status_banner_action_clicked();
    assert!(controller.borrow().engine_log_visible);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn headless_engine_pane_multipv_stepper_and_plus_minus_shortcuts_update_live_and_persist() {
    use luft_engine::{EngineEvent, UciOption, parse_line};
    use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
    use std::sync::mpsc::{self, Sender};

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

    let dir = std::env::temp_dir().join(format!("luft-multipv-pane-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create test dir");
    let cfg_path = dir.join("config.toml");

    let mut store = ConfigStore::load_from_path(cfg_path.clone());
    store
        .upsert_engine_profile(EngineProfile {
            id: "berserk".to_owned(),
            name: "Berserk".to_owned(),
            path: PathBuf::from("/usr/bin/berserk"),
            ..EngineProfile::default()
        })
        .expect("add alpha-beta engine");
    store
        .upsert_engine_profile(EngineProfile {
            id: "lc0".to_owned(),
            name: "Lc0".to_owned(),
            path: PathBuf::from("/usr/bin/lc0"),
            kind: EngineKindOverride::Mcts,
            ..EngineProfile::default()
        })
        .expect("add mcts engine");

    type LaunchedEngines = Rc<RefCell<Vec<(String, Sender<EngineEvent>)>>>;
    let launched: LaunchedEngines = Rc::default();
    let link = RecordingLink::default();
    let factory_launched = Rc::clone(&launched);
    let factory_link = link.clone();

    let mut ctrl = UiController::with_sinks(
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
    );
    ctrl.engine_factory = Some(Box::new(move |profile: &EngineProfile| {
        let (tx, rx) = mpsc::channel();
        factory_launched.borrow_mut().push((profile.id.clone(), tx));
        Ok(EngineSession::with_link(
            profile,
            Box::new(factory_link.clone()),
            rx,
        ))
    }));
    let controller = Rc::new(RefCell::new(ctrl));

    let window = MainWindow::new().expect("headless MainWindow");
    let pref = PreferencesWindow::new().expect("headless PreferencesWindow");
    controller.borrow_mut().sync_all(&window);
    wire_ui_callbacks(&window, Rc::clone(&controller));
    wire_preferences_callbacks(&window, &pref, Rc::clone(&controller));

    // 1. Before analysis starts, stepper is hidden and `+` / `-` are clean no-ops.
    assert!(!window.get_engine_multipv_visible());
    assert!(window.invoke_key_pressed_event(
        SharedString::from("+"),
        false,
        false,
        false,
        true,
        false
    ));
    assert!(
        controller
            .borrow()
            .config
            .config()
            .engine_by_id("berserk")
            .expect("berserk")
            .uci_options
            .is_empty()
    );

    // 2. Start analysis with an alpha-beta UCI engine advertising MultiPV 1..=500.
    controller
        .borrow_mut()
        .dispatch(&window, Action::ToggleAnalysis);
    let send = |idx: usize, event: EngineEvent| {
        launched.borrow()[idx].1.send(event).expect("send");
        controller.borrow_mut().poll_engine(&window);
    };
    send(
        0,
        EngineEvent::Ready {
            identity: EngineIdentity {
                pid: 42,
                name: Some("Berserk 13".to_owned()),
                author: None,
                kind: EngineKind::AlphaBeta,
                options: vec![UciOption {
                    name: "MultiPV".to_owned(),
                    kind: UciOptionKind::Spin {
                        default: Some(1),
                        min: Some(1),
                        max: Some(500),
                    },
                }],
                show_hidden: false,
                skipped_options: Vec::new(),
            },
        },
    );
    let _ = link.take();

    // Nibbler default MultiPV=3 is displayed in the engine pane stepper.
    assert!(window.get_engine_multipv_visible());
    assert_eq!(window.get_engine_multipv_value(), 3);
    assert!(window.get_engine_multipv_can_decrease());
    assert!(window.get_engine_multipv_can_increase());

    // 3. Clicking `+` on the engine pane increases MultiPV to 4, sends live setoption, and persists.
    window.invoke_engine_multipv_stepped(1);
    assert_eq!(window.get_engine_multipv_value(), 4);
    assert_eq!(pref.get_engine_multipv_text().as_str(), "4");
    assert_eq!(link.take(), ["stop"]);
    send(0, EngineEvent::Line(parse_line("bestmove e2e4")));
    assert_eq!(
        link.take(),
        [
            "setoption name MultiPV value 4",
            "position startpos",
            "go infinite",
        ]
    );
    let saved = std::fs::read_to_string(&cfg_path).expect("read config");
    assert!(saved.contains("MultiPV = 4"), "{saved}");

    // 4. `+` shortcut works with Shift (US keyboard) and unmodified (European/numpad).
    assert!(window.invoke_key_pressed_event(
        SharedString::from("+"),
        false,
        false,
        false,
        true,
        false
    ));
    assert_eq!(window.get_engine_multipv_value(), 5);
    assert!(window.invoke_key_pressed_event(
        SharedString::from("+"),
        false,
        false,
        false,
        false,
        false
    ));
    assert_eq!(window.get_engine_multipv_value(), 6);

    // 5. `-` shortcut decreases down to min=1 and clamps there (does not jump back to Nibbler default 3).
    for expected in (1..6).rev() {
        assert!(window.invoke_key_pressed_event(
            SharedString::from("-"),
            false,
            false,
            false,
            false,
            false
        ));
        assert_eq!(window.get_engine_multipv_value(), expected);
    }
    assert!(!window.get_engine_multipv_can_decrease());
    assert!(window.invoke_key_pressed_event(
        SharedString::from("-"),
        false,
        false,
        false,
        false,
        false
    ));
    assert_eq!(window.get_engine_multipv_value(), 1);

    // 6. With an MCTS/Lc0 engine, both change the listed moves and leave its `MultiPV` alone.
    controller
        .borrow_mut()
        .dispatch(&window, Action::SelectEngine("lc0".to_owned()));
    send(
        1,
        EngineEvent::Ready {
            identity: EngineIdentity {
                pid: 43,
                name: Some("Lc0 v0.31".to_owned()),
                author: None,
                kind: EngineKind::Mcts,
                options: vec![UciOption {
                    name: "MultiPV".to_owned(),
                    kind: UciOptionKind::Spin {
                        default: Some(1),
                        min: Some(1),
                        max: Some(500),
                    },
                }],
                show_hidden: true,
                skipped_options: Vec::new(),
            },
        },
    );
    assert!(window.get_engine_multipv_visible());
    assert_eq!(window.get_engine_multipv_value(), 12);
    assert!(window.invoke_key_pressed_event(
        SharedString::from("+"),
        false,
        false,
        false,
        false,
        false
    ));
    assert!(
        controller
            .borrow()
            .config
            .config()
            .engine_by_id("lc0")
            .expect("lc0")
            .uci_options
            .is_empty()
    );

    assert_eq!(window.get_engine_multipv_value(), 13);

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn headless_plus_and_minus_change_the_listed_moves_of_lc0_but_not_its_search() {
    let rig = EngineRig::new("mcts_lines");
    let window = &rig.window;
    let config =
        || std::fs::read_to_string(rig.config_dir.join("config.toml")).expect("read config");
    let profile = rig.controller.borrow().config.config().engines[0].clone();
    rig.dispatch(Action::UpdatePreference(
        PreferenceUpdate::UpdateEngineProfile(EngineProfile {
            kind: EngineKindOverride::Mcts,
            ..profile
        }),
    ));
    rig.dispatch(Action::ToggleAnalysis);
    rig.ready(EngineKind::Mcts);
    // Fifteen moves, each with more visits than the arrows need.
    let moves = [
        "a2a3", "a2a4", "b2b3", "b2b4", "c2c3", "c2c4", "d2d3", "d2d4", "e2e3", "e2e4", "f2f3",
        "f2f4", "g2g3", "g2g4", "h2h3",
    ];
    for (n, uci) in (1..).zip(moves) {
        rig.output(&format!(
            "info depth 7 nodes 3000 score cp {n} multipv {n} pv {uci}"
        ));
        rig.output(&format!(
            "info string {uci}  (322 ) N:     {} (+ 1) (P: 5.0%) (WL: 0.06) (D: 0.552) \
             (M: 184.9) (Q: 0.06) (U: 0.2) (S: 0.01) (V: 0.04) ",
            300 - 10 * n
        ));
    }
    let listed = || {
        rig.controller.borrow_mut().sync_analysis_view(window);
        window.get_analysis_rows().row_count()
    };
    let arrows = || {
        rig.controller.borrow_mut().sync_engine_arrows(window);
        rig.controller
            .borrow()
            .engine_arrow_labels_model
            .row_count()
    };
    assert_eq!(listed(), 12);
    let all_arrows = arrows();
    assert!(all_arrows > 1);
    rig.link.take();

    // The moves with the most visits stay.
    let first = window.get_analysis_rows().row_data(0).expect("row").uci;
    for expected in (1..12).rev() {
        rig.dispatch(Action::DecreaseMultiPv);
        assert_eq!(listed(), expected);
    }
    assert_eq!(
        window.get_analysis_rows().row_data(0).expect("row").uci,
        first
    );
    assert!(!window.get_engine_multipv_can_decrease());
    rig.dispatch(Action::DecreaseMultiPv);
    assert_eq!(listed(), 1);
    assert_eq!(arrows(), all_arrows);

    // The buttons do the same, and more than twelve moves can be listed.
    for _ in 0..13 {
        window.invoke_engine_multipv_stepped(1);
    }
    assert_eq!(window.get_engine_multipv_value(), 14);
    assert_eq!(listed(), 14);
    assert!(config().contains("mcts_lines = 14"), "{}", config());
    assert!(!config().contains("MultiPV = 14"), "{}", config());
    assert_eq!(rig.link.take(), Vec::<String>::new(), "the search goes on");

    // Without the engine, its analysis keeps the number of moves.
    rig.dispatch(Action::ToggleAnalysis);
    assert_eq!(listed(), 14);
    rig.controller.borrow_mut().stop_all_timers();
}

#[test]
fn headless_engine_dropdown_and_scroll_wheel_navigation_with_preference_toggle() {
    use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};

    struct ScrollAndEnginePlatform;
    impl slint::platform::Platform for ScrollAndEnginePlatform {
        fn create_window_adapter(
            &self,
        ) -> std::result::Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError>
        {
            let win = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
            win.set_size(slint::PhysicalSize::new(1020, 700));
            Ok(win as Rc<dyn slint::platform::WindowAdapter>)
        }
    }
    let _ = slint::platform::set_platform(Box::new(ScrollAndEnginePlatform));

    let dir = std::env::temp_dir().join(format!("luft-scroll-engine-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create test dir");
    let cfg_path = dir.join("config.toml");

    let mut store = ConfigStore::load_from_path(cfg_path.clone());
    assert!(store.config().general.scroll_wheel_navigation);
    store
        .upsert_engine_profile(EngineProfile {
            id: "sf".to_owned(),
            name: "Stockfish 17".to_owned(),
            path: PathBuf::from("/usr/bin/stockfish"),
            ..EngineProfile::default()
        })
        .expect("add stockfish");
    store
        .upsert_engine_profile(EngineProfile {
            id: "lc0".to_owned(),
            name: "Lc0".to_owned(),
            path: PathBuf::from("/usr/bin/lc0"),
            kind: EngineKindOverride::Mcts,
            ..EngineProfile::default()
        })
        .expect("add lc0");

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

    // 1. Engine dropdown reflects active engine and switches via menu-action.
    assert_eq!(window.get_active_engine_name().as_str(), "Stockfish 17");
    window.invoke_menu_action(SharedString::from("engine:lc0"));
    assert_eq!(window.get_active_engine_name().as_str(), "Lc0");

    // Clicking "Configure engines…" opens Preferences directly to the Engines tab (index 2).
    window.invoke_engine_configure_requested();
    assert_eq!(pref.get_active_tab(), 2);

    // 2. Scroll wheel navigation is on by default: down -> next move, up -> previous move.
    assert!(window.get_scroll_wheel_navigation());
    assert!(pref.get_scroll_wheel_navigation());
    let tree = luft_core::parse_pgn("1. e4 e5 2. Nf3 Nc6 *").expect("parse test game");
    controller.borrow_mut().dispatch(
        &window,
        Action::PgnFileLoaded {
            path: dir.join("game.pgn"),
            games: vec![tree],
            skipped: None,
        },
    );
    assert!(window.get_move_is_at_root());

    // Discrete mouse wheel down (-60px) -> 1. e4, then 1... e5.
    window.invoke_board_wheel_scrolled(-60.0);
    assert_eq!(window.get_move_status_title().as_str(), "1. e4");
    window.invoke_board_wheel_scrolled(-60.0);
    assert_eq!(window.get_move_status_title().as_str(), "1... e5");

    // Smooth trackpad deltas accumulate past threshold (20px) to step once.
    window.invoke_board_wheel_scrolled(-8.0);
    assert_eq!(window.get_move_status_title().as_str(), "1... e5");
    window.invoke_board_wheel_scrolled(-14.0);
    assert_eq!(window.get_move_status_title().as_str(), "2. Nf3");

    // Discrete mouse wheel up (+60px) -> back to 1... e5.
    window.invoke_board_wheel_scrolled(60.0);
    assert_eq!(window.get_move_status_title().as_str(), "1... e5");

    // 3. Toggling off in Preferences disables scroll wheel navigation and persists to disk.
    pref.invoke_scroll_wheel_navigation_toggled(false);
    assert!(!window.get_scroll_wheel_navigation());
    assert!(!pref.get_scroll_wheel_navigation());
    window.invoke_board_wheel_scrolled(-60.0);
    assert_eq!(window.get_move_status_title().as_str(), "1... e5");
    let reloaded = luft::load_config_from_path(&cfg_path);
    assert_eq!(reloaded.warning, None);
    assert!(!reloaded.config.general.scroll_wheel_navigation);

    // Re-enabling restores scroll wheel navigation immediately.
    pref.invoke_scroll_wheel_navigation_toggled(true);
    assert!(window.get_scroll_wheel_navigation());
    window.invoke_board_wheel_scrolled(-60.0);
    assert_eq!(window.get_move_status_title().as_str(), "2. Nf3");

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn headless_engine_wakeups_drive_search_and_throttled_repaints() {
    use luft_engine::{EngineEvent, EngineIdentity, parse_line};
    use std::sync::atomic::{AtomicUsize, Ordering};

    init_headless_slint_platform();
    let dir = make_temp_test_dir("on_demand_engine_timer");
    let mut cfg_store = ConfigStore::load_from_path(dir.join("config.toml"));
    cfg_store
        .upsert_engine_profile(EngineProfile {
            id: "sf".to_owned(),
            name: "Stockfish".to_owned(),
            path: PathBuf::from("/fake/stockfish"),
            args: Vec::new(),
            kind: EngineKindOverride::Auto,
            node_limit: None,
            nibbler_defaults: false,
            uci_options: BTreeMap::new(),
        })
        .expect("add stockfish profile");
    cfg_store
        .update(|c| c.active_engine = Some("sf".to_owned()))
        .expect("set active");

    let link = RecordingLink::default();
    let launched: Rc<RefCell<Vec<std::sync::mpsc::Sender<EngineEvent>>>> =
        Rc::new(RefCell::new(Vec::new()));
    let launched_for_factory = Rc::clone(&launched);
    let link_for_factory = link.clone();
    let factory: EngineFactory = Box::new(move |profile| {
        let (tx, rx) = std::sync::mpsc::channel();
        launched_for_factory.borrow_mut().push(tx);
        Ok(EngineSession::with_link(
            profile,
            Box::new(link_for_factory.clone()),
            rx,
        ))
    });

    let window = MainWindow::new().expect("create MainWindow");
    let controller = Rc::new(RefCell::new(
        UiController::with_sinks(
            HashMap::new(),
            cfg_store,
            Box::new(RecordingClipboard::default()),
            Box::new(RecordingFileIo {
                requests: Rc::new(RefCell::new(Vec::new())),
                events: Rc::new(RefCell::new(Vec::new())),
            }),
        )
        .with_engine_factory(factory),
    ));
    wire_ui_callbacks(&window, Rc::clone(&controller));
    controller.borrow_mut().sync_all(&window);

    // No engine launched at startup -> timer is stopped.
    assert!(!controller.borrow().is_engine_repaint_timer_running());

    // Stand-in for the event loop: counts wakeups, which the test answers with
    // `on_engine_output` at controlled times.
    let wakes = std::sync::Arc::new(AtomicUsize::new(0));
    let counter = std::sync::Arc::clone(&wakes);
    let waker = EngineWaker::new(move || {
        counter.fetch_add(1, Ordering::SeqCst);
    });
    controller.borrow_mut().engine_waker = Some(waker.clone());
    let take_wakes = || wakes.swap(0, Ordering::SeqCst);
    let timer_running = || controller.borrow().is_engine_repaint_timer_running();

    // Starting analysis (`Space`) needs no timer: the engine announces its own output.
    controller
        .borrow_mut()
        .dispatch(&window, Action::ToggleAnalysis);
    assert!(!timer_running());

    let tx = launched.borrow()[0].clone();
    let send = |line: &str| {
        let priority = if line.starts_with("bestmove") {
            WakePriority::Urgent
        } else {
            WakePriority::Routine
        };
        tx.send(EngineEvent::Line(parse_line(line))).expect("send");
        waker.wake(priority);
    };
    let output_at = |now: Instant| controller.borrow_mut().on_engine_output(&window, now);
    let repaint_at = |now: Instant| {
        // The real one-shot timer has stopped by the time its callback runs.
        if let Some(timer) = &controller.borrow().engine_repaint_timer {
            timer.stop();
        }
        controller.borrow_mut().on_engine_repaint_due(&window, now);
    };
    let rows = || window.get_analysis_rows().row_count();
    let ms = Duration::from_millis;

    tx.send(EngineEvent::Ready {
        identity: EngineIdentity {
            pid: 1,
            name: Some("Stockfish 17".to_owned()),
            author: None,
            kind: EngineKind::AlphaBeta,
            options: Vec::new(),
            show_hidden: false,
            skipped_options: Vec::new(),
        },
    })
    .expect("send Ready");
    waker.wake(WakePriority::Urgent);
    assert_eq!(take_wakes(), 1);
    let start = Instant::now();
    output_at(start);
    assert!(link.take().iter().any(|l| l == "go infinite"));

    // A burst of output costs one wakeup, and the first result is painted at once.
    send("info depth 1 multipv 1 score cp 20 nodes 30 pv e2e4");
    send("info depth 1 multipv 2 score cp 10 nodes 60 pv d2d4");
    assert_eq!(take_wakes(), 1);
    output_at(start + ms(2));
    assert_eq!(rows(), 2);

    // Later output waits for the throttle without waking the UI again.
    assert!(timer_running());
    send("info depth 2 multipv 3 score cp 5 nodes 90 pv g1f3");
    send("info depth 2 multipv 1 score cp 21 nodes 99 pv e2e4");
    assert_eq!(take_wakes(), 0);
    assert_eq!(rows(), 2);
    repaint_at(start + ms(122));
    assert_eq!(rows(), 3);
    assert!(timer_running());

    // Navigating stops the search. `bestmove` gets through although output is held back, and
    // the next search starts in the same wakeup.
    controller
        .borrow_mut()
        .dispatch(&window, Action::PlayUciMove("e2e4".to_owned()));
    assert_eq!(link.take(), vec!["stop".to_owned()]);
    assert_eq!(rows(), 0);
    send("bestmove e2e4");
    assert_eq!(take_wakes(), 1);
    output_at(start + ms(130));
    assert_eq!(
        link.take(),
        vec![
            "position startpos moves e2e4".to_owned(),
            "go infinite".to_owned()
        ]
    );

    // The first result of the new position skips the throttle, but only the first one, and
    // output without a move does not count.
    send("info string NNUE evaluation using nn.nnue");
    assert_eq!(take_wakes(), 1);
    output_at(start + ms(131));
    assert_eq!(rows(), 0);
    send("info depth 1 multipv 1 score cp -20 nodes 30 pv e7e5");
    assert_eq!(take_wakes(), 1);
    output_at(start + ms(132));
    assert_eq!(rows(), 1);
    send("info depth 1 multipv 2 score cp -25 nodes 60 pv c7c5");
    assert_eq!(take_wakes(), 0);

    // An urgent wakeup inside the interval drains at once but still paints later.
    waker.wake(WakePriority::Urgent);
    output_at(start + ms(140));
    assert_eq!(rows(), 1);
    repaint_at(start + ms(252));
    assert_eq!(rows(), 2);

    // Stopping analysis: after `bestmove` the timer runs out once and nothing wakes any more.
    controller
        .borrow_mut()
        .dispatch(&window, Action::ToggleAnalysis);
    take_wakes();
    send("bestmove e7e5");
    assert_eq!(take_wakes(), 1);
    output_at(start + ms(400));
    repaint_at(start + ms(520));
    assert!(!timer_running());
    assert_eq!(take_wakes(), 0);

    // A UCI button pressed while idle needs no timer either; its replies announce themselves.
    controller.borrow_mut().dispatch(
        &window,
        Action::PressEngineButton {
            profile_id: "sf".to_owned(),
            name: "Clear Hash".to_owned(),
        },
    );
    assert!(!timer_running());
    send("info string hash cleared");
    assert_eq!(take_wakes(), 1);
    output_at(start + ms(600));
    repaint_at(start + ms(720));
    assert!(!timer_running());

    controller.borrow_mut().stop_all_timers();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn headless_revisited_node_keeps_earlier_analysis_until_the_new_search_catches_up() {
    use luft_core::EngineKind;
    use luft_engine::{EngineEvent, EngineIdentity, parse_line};

    init_headless_slint_platform();
    let dir = make_temp_test_dir("revisited_node_keeps_analysis");
    let mut cfg_store = ConfigStore::load_from_path(dir.join("config.toml"));
    cfg_store
        .upsert_engine_profile(EngineProfile {
            id: "sf".to_owned(),
            name: "Stockfish".to_owned(),
            path: PathBuf::from("/fake/stockfish"),
            ..EngineProfile::default()
        })
        .expect("add stockfish profile");
    cfg_store
        .update(|c| c.active_engine = Some("sf".to_owned()))
        .expect("set active");

    let link = RecordingLink::default();
    let launched: Rc<RefCell<Vec<std::sync::mpsc::Sender<EngineEvent>>>> = Rc::default();
    let launched_for_factory = Rc::clone(&launched);
    let link_for_factory = link.clone();
    let factory: EngineFactory = Box::new(move |profile| {
        let (tx, rx) = std::sync::mpsc::channel();
        launched_for_factory.borrow_mut().push(tx);
        Ok(EngineSession::with_link(
            profile,
            Box::new(link_for_factory.clone()),
            rx,
        ))
    });
    let window = MainWindow::new().expect("create MainWindow");
    let controller = Rc::new(RefCell::new(
        UiController::with_sinks(
            HashMap::new(),
            cfg_store,
            Box::new(RecordingClipboard::default()),
            Box::new(RecordingFileIo {
                requests: Rc::new(RefCell::new(Vec::new())),
                events: Rc::new(RefCell::new(Vec::new())),
            }),
        )
        .with_engine_factory(factory),
    ));
    wire_ui_callbacks(&window, Rc::clone(&controller));
    controller.borrow_mut().sync_all(&window);
    let dispatch = |action| controller.borrow_mut().dispatch(&window, action);
    dispatch(Action::PlayUciMove("e2e4".to_owned()));
    dispatch(Action::PrevMove);
    dispatch(Action::ToggleAnalysis);

    let tx = launched.borrow()[0].clone();
    let send = |lines: &[&str]| {
        for line in lines {
            tx.send(EngineEvent::Line(parse_line(line))).expect("send");
        }
        controller.borrow_mut().poll_engine(&window);
    };
    tx.send(EngineEvent::Ready {
        identity: EngineIdentity {
            pid: 1,
            name: Some("Stockfish 17".to_owned()),
            author: None,
            kind: EngineKind::AlphaBeta,
            options: Vec::new(),
            show_hidden: false,
            skipped_options: Vec::new(),
        },
    })
    .expect("send Ready");
    send(&[
        "info depth 20 multipv 1 score cp 150 nps 1000000 pv e2e4 e7e5",
        "info depth 20 multipv 2 score cp 120 pv d2d4 d7d5",
    ]);

    // Everything the earlier analysis is shown in.
    let shown = || {
        let rows: Vec<_> = window
            .get_analysis_rows()
            .iter()
            .map(|r| (r.uci.to_string(), r.score.to_string(), r.stat.to_string()))
            .collect();
        let arrows: Vec<_> = window
            .get_engine_arrows()
            .iter()
            .map(|a| a.commands.to_string())
            .collect();
        let graph: Vec<_> = controller
            .borrow()
            .eval_graph
            .points
            .iter()
            .map(|p| format!("{p:?}"))
            .take(1)
            .collect();
        (rows, arrows, window.get_eval_bar(), graph)
    };
    let status = || window.get_engine_status().to_string();
    let earlier = shown();
    assert_eq!((earlier.0.len(), earlier.1.len()), (2, 2));

    // Leaving and returning shows the earlier analysis at once, through the engine's switch
    // and the restart from depth 1.
    dispatch(Action::NextMove);
    send(&["bestmove e2e4"]);
    assert_eq!(window.get_analysis_rows().row_count(), 0);
    dispatch(Action::PrevMove);
    assert_eq!(shown(), earlier);
    send(&["bestmove e7e5"]);
    assert_eq!(shown(), earlier);
    send(&["info depth 7 multipv 1 score cp -80 nps 1200000 pv a2a3 e7e5"]);
    assert_eq!(shown(), earlier);
    assert_eq!(
        status(),
        "Stockfish 17 · catching up · depth 7 of 20 · 1.2M n/s"
    );

    // Once as deep, the new search takes over.
    send(&[
        "info depth 20 multipv 1 score cp 90 nps 1200000 pv g1f3 d7d5",
        "info depth 20 multipv 2 score cp 80 pv c2c4 e7e5",
    ]);
    let newer = shown();
    assert_eq!(newer.0[0].0, "g1f3");
    assert_ne!(newer.1, earlier.1);
    assert_ne!(newer.2, earlier.2);
    assert_ne!(newer.3, earlier.3);
    assert_eq!(status(), "Stockfish 17 · analysing · depth 20 · 1.2M n/s");

    // Pausing while catching up returns to the deeper analysis, not to the shallow restart.
    dispatch(Action::ToggleAnalysis);
    send(&["bestmove g1f3"]);
    dispatch(Action::ToggleAnalysis);
    send(&["info depth 3 multipv 1 score cp 1 pv a2a3"]);
    dispatch(Action::ToggleAnalysis);
    send(&["bestmove a2a3"]);
    assert_eq!(shown(), newer);
    assert_eq!(status(), "Stockfish 17 · idle · depth 20");

    controller.borrow_mut().stop_all_timers();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn headless_current_move_stays_in_view_when_panels_take_space() {
    let rig = EngineRig::new("m202_scroll");
    let window = &rig.window;
    window.show().expect("show");
    // Like the event loop: `changed` callbacks run before and while the window is laid out.
    let repaint = || {
        slint::platform::update_timers_and_animations();
        window.window().take_snapshot().expect("repaint");
    };
    let scroll = || window.get_move_list_scroll_y();
    // Asking for the current move again scrolls only if it is out of view.
    let in_view = || {
        let before = scroll();
        let (y, height) = project_move_list(&rig.controller.borrow().state).active_scroll_target();
        window.invoke_ensure_move_visible(y, height);
        scroll() == before
    };

    // The evaluations bring the graph and the report, which take their space after the first paint.
    let moves: String = (2..=40)
        .map(|n| match n % 2 {
            0 => format!("{n}. Nf3 {{ [%eval 0.3] }} Nh6 {{ [%eval 0.4] }} "),
            _ => format!("{n}. Ng1 {{ [%eval 0.3] }} Ng8 {{ [%eval 0.4] }} "),
        })
        .collect();
    rig.dispatch(Action::ApplySmartPaste(format!(
        "1. e4 {{ [%eval 0.3] }} f6? {{ [%eval 1.5] Mistake. e5 was best. }} (1... e5) {moves}*"
    )));
    rig.dispatch(Action::LastMove);
    repaint();
    assert!(in_view(), "last move");

    // Both are hidden during a retry session and come back at its end.
    rig.dispatch(Action::RetryMistakes(Color::Black));
    repaint();
    assert!(window.get_retry_active());
    rig.dispatch(Action::StopRetry);
    repaint();
    assert!(in_view(), "after a retry session");

    // The engine pane opens and grows with the lines the engine reports.
    let before = scroll();
    rig.dispatch(Action::ToggleAnalysis);
    repaint();
    let with_pane = scroll();
    assert!(with_pane < before, "{with_pane} {before}");
    assert!(in_view(), "engine started");
    rig.ready(EngineKind::AlphaBeta);
    rig.output("info depth 9 multipv 1 score cp 20 pv g1f3");
    rig.output("info depth 9 multipv 2 score cp 10 pv e2e3");
    repaint();
    assert!(scroll() < with_pane, "{} {with_pane}", scroll());
    assert!(in_view(), "engine lines");

    // A list that was scrolled to other moves stays there.
    window
        .window()
        .dispatch_event(slint::platform::WindowEvent::PointerScrolled {
            position: slint::LogicalPosition::new(860.0, 320.0),
            delta_x: 0.0,
            delta_y: 5000.0,
        });
    repaint();
    assert_eq!(scroll(), 0.0);
    rig.output("info depth 9 multipv 3 score cp 0 pv d2d3");
    repaint();
    assert_eq!(scroll(), 0.0);
}

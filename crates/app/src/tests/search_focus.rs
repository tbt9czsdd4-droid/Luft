//! `searchmoves` focus/exclude and the threat search.

use super::*;

#[test]
fn headless_search_focus_exclude_and_context_menu_workflow() {
    use luft_engine::{EngineEvent, EngineIdentity, parse_line};

    init_headless_slint_platform();
    let dir = make_temp_test_dir("search_focus_exclude_workflow");
    let mut cfg_store = ConfigStore::in_memory(dir.join("config.toml"));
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

    let root = controller.borrow().state.current_node_id();

    // Start continuous analysis (`Space`) and bring mock Stockfish to Ready.
    controller
        .borrow_mut()
        .dispatch(&window, Action::ToggleAnalysis);
    let tx = launched.borrow()[0].clone();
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
        restarts: 0,
    })
    .expect("send Ready");
    controller.borrow_mut().poll_engine(&window);
    assert!(link.take().iter().any(|l| l == "go infinite"));

    // Feed 3 candidate lines into normal analysis.
    for info in [
        "info depth 16 multipv 1 score cp 35 pv e2e4 e7e5",
        "info depth 16 multipv 2 score cp 25 pv d2d4 d7d5",
        "info depth 16 multipv 3 score cp 20 pv g1f3 g8f6",
    ] {
        tx.send(EngineEvent::Line(parse_line(info)))
            .expect("send info");
    }
    controller.borrow_mut().poll_engine(&window);

    assert!(!window.get_search_focus_active());
    assert!(!menu_row(&window, "clear-search-focus").enabled);
    assert!(menu_row(&window, "exclude-top-search-move").enabled);
    assert_eq!(window.get_analysis_rows().row_count(), 3);
    assert_eq!(window.get_engine_arrows().row_count(), 3);
    let normal_cached = controller
        .borrow()
        .analysis
        .get(root)
        .expect("normal cache")
        .clone();

    // Prepare context menu on row 1 (`d2d4` -> `d4`) and invoke Focus.
    window.invoke_analysis_context_menu_prepare(1);
    assert_eq!(window.get_analysis_context_uci().as_str(), "d2d4");
    assert_eq!(window.get_analysis_context_san().as_str(), "d4");
    assert!(window.get_analysis_context_can_focus());
    assert!(window.get_analysis_context_can_exclude());
    assert!(!window.get_analysis_context_has_filter());

    window.invoke_analysis_context_action(SharedString::from("d2d4"), SharedString::from("focus"));
    assert!(window.get_search_focus_active());
    assert_eq!(
        window.get_search_focus_kind(),
        SearchFocusBannerKind::Focus.code()
    );
    assert_eq!(window.get_search_focus_label().as_str(), "Focus: d4");
    assert!(menu_row(&window, "clear-search-focus").enabled);
    // Old normal rows/arrows are immediately cleared while awaiting restricted output.
    assert_eq!(window.get_analysis_rows().row_count(), 0);
    assert_eq!(window.get_engine_arrows().row_count(), 0);
    assert!(link.take().iter().any(|l| l == "stop"));

    // Finish previous search -> engine launches `go infinite searchmoves d2d4`.
    tx.send(EngineEvent::Line(parse_line("bestmove e2e4")))
        .expect("send bestmove");
    controller.borrow_mut().poll_engine(&window);
    let sent = link.take();
    assert!(
        sent.iter().any(|l| l == "go infinite searchmoves d2d4"),
        "expected restricted go command, got: {sent:?}"
    );

    // Restricted output populates panel & arrows with ONLY `d2d4` without polluting normal cache.
    tx.send(EngineEvent::Line(parse_line(
        "info depth 18 multipv 1 score cp 28 pv d2d4 d7d5",
    )))
    .expect("send restricted info");
    controller.borrow_mut().poll_engine(&window);
    assert_eq!(window.get_analysis_rows().row_count(), 1);
    let focused_row = window.get_analysis_rows().row_data(0).expect("focused row");
    assert_eq!(focused_row.uci.as_str(), "d2d4");
    assert!(focused_row.is_focused);
    assert_eq!(window.get_engine_arrows().row_count(), 1);
    let normal_after = controller
        .borrow()
        .analysis
        .get(root)
        .expect("normal cache preserved")
        .clone();
    assert!(!normal_after.running);
    assert_eq!(normal_after.lines, normal_cached.lines);
    assert_eq!(normal_after.depth, normal_cached.depth);

    // Context menu on sole focused row disables Focus and enables Clear Move Filter.
    window.invoke_analysis_context_menu_prepare(0);
    assert!(!window.get_analysis_context_can_focus());
    assert!(window.get_analysis_context_has_filter());

    // Clicking the lit inline Focus button toggles focus back off -> restores normal cache at once.
    window.invoke_analysis_row_focus_clicked(0);
    assert!(!window.get_search_focus_active());
    assert!(!menu_row(&window, "clear-search-focus").enabled);
    assert_eq!(window.get_analysis_rows().row_count(), 3);
    assert_eq!(window.get_engine_arrows().row_count(), 3);
    assert!(link.take().iter().any(|l| l == "stop"));
    tx.send(EngineEvent::Line(parse_line("bestmove d2d4")))
        .expect("send bestmove");
    controller.borrow_mut().poll_engine(&window);
    assert!(link.take().iter().any(|l| l == "go infinite"));
    // Refill normal cache for alpha-beta restart.
    for info in [
        "info depth 16 multipv 1 score cp 35 pv e2e4 e7e5",
        "info depth 16 multipv 2 score cp 25 pv d2d4 d7d5",
        "info depth 16 multipv 3 score cp 20 pv g1f3 g8f6",
    ] {
        tx.send(EngineEvent::Line(parse_line(info)))
            .expect("send info");
    }
    controller.borrow_mut().poll_engine(&window);

    // Inline Exclude on row 0 (`e2e4`) excludes `e4` and sends 19 searchmoves without `e2e4`.
    window.invoke_analysis_row_exclude_clicked(0);
    assert!(window.get_search_focus_active());
    assert_eq!(
        window.get_search_focus_kind(),
        SearchFocusBannerKind::Exclude.code()
    );
    assert_eq!(window.get_search_focus_label().as_str(), "Exclude: e4");
    let _ = link.take();
    tx.send(EngineEvent::Line(parse_line("bestmove e2e4")))
        .expect("send bestmove");
    controller.borrow_mut().poll_engine(&window);
    let sent = link.take();
    let go_cmd = sent
        .iter()
        .find(|l| l.starts_with("go infinite searchmoves "))
        .expect("restricted exclude go command");
    let moves: Vec<&str> = go_cmd
        .strip_prefix("go infinite searchmoves ")
        .expect("prefix")
        .split_whitespace()
        .collect();
    assert_eq!(moves.len(), 19);
    assert!(!moves.contains(&"e2e4"));
    assert!(moves.contains(&"d2d4"));

    // Feed restricted output (`d2d4`, `g1f3`), then quick-exclude top move via Engine menu.
    for info in [
        "info depth 15 multipv 1 score cp 22 pv d2d4 d7d5",
        "info depth 15 multipv 2 score cp 18 pv g1f3 g8f6",
    ] {
        tx.send(EngineEvent::Line(parse_line(info)))
            .expect("send restricted info");
    }
    controller.borrow_mut().poll_engine(&window);
    // The default `X` shortcut quick-excludes the current top move.
    assert!(window.invoke_key_pressed_event(
        SharedString::from("x"),
        false,
        false,
        false,
        false,
        false
    ));
    assert_eq!(window.get_search_focus_label().as_str(), "Exclude: e4, d4");
    let _ = link.take();
    tx.send(EngineEvent::Line(parse_line("bestmove d2d4")))
        .expect("send bestmove");
    controller.borrow_mut().poll_engine(&window);
    let sent = link.take();
    let go_cmd = sent
        .iter()
        .find(|l| l.starts_with("go infinite searchmoves "))
        .expect("second restricted exclude go command");
    let moves: Vec<&str> = go_cmd
        .strip_prefix("go infinite searchmoves ")
        .expect("prefix")
        .split_whitespace()
        .collect();
    assert_eq!(moves.len(), 18);
    assert!(!moves.contains(&"e2e4"));
    assert!(!moves.contains(&"d2d4"));

    // Feed restricted output (`g1f3`), then play top filtered line (`F1`) -> filter auto-resets!
    tx.send(EngineEvent::Line(parse_line(
        "info depth 14 multipv 1 score cp 18 pv g1f3 g8f6",
    )))
    .expect("send g1f3 info");
    controller.borrow_mut().poll_engine(&window);
    controller
        .borrow_mut()
        .dispatch(&window, Action::PlayEngineLine(0));
    assert!(!window.get_search_focus_active());
    assert!(!controller.borrow().state.search_focus().is_active());
    assert_eq!(
        controller
            .borrow()
            .state
            .current_node()
            .incoming()
            .expect("incoming")
            .uci,
        "g1f3"
    );
    let _ = link.take();
    tx.send(EngineEvent::Line(parse_line("bestmove g1f3")))
        .expect("send bestmove");
    controller.borrow_mut().poll_engine(&window);
    let sent = link.take();
    assert!(sent.iter().any(|l| l == "position startpos moves g1f3"));
    assert!(sent.iter().any(|l| l == "go infinite"));

    controller.borrow_mut().stop_all_timers();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn headless_search_focus_all_legal_moves_excluded_pauses_and_resumes_on_clear() {
    use luft_engine::{EngineEvent, EngineIdentity, parse_line};

    init_headless_slint_platform();
    let dir = make_temp_test_dir("search_focus_all_excluded");
    let mut cfg_store = ConfigStore::in_memory(dir.join("config.toml"));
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

    // Load a 2-legal-move position (`h8g8`, `h8h7`) and start analysis.
    controller.borrow_mut().dispatch(
        &window,
        Action::LoadFen {
            fen: "7k/8/5K2/8/8/8/P7/8 b - - 0 1".to_owned(),
            castling_mode: CastlingMode::Standard,
        },
    );
    controller
        .borrow_mut()
        .dispatch(&window, Action::ToggleAnalysis);
    let tx = launched.borrow()[0].clone();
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
        restarts: 0,
    })
    .expect("send Ready");
    controller.borrow_mut().poll_engine(&window);
    assert!(link.take().iter().any(|l| l == "go infinite"));

    // Exclude first legal move -> searches only `h8h7`.
    controller
        .borrow_mut()
        .dispatch(&window, Action::ExcludeSearchMove("h8g8".to_owned()));
    let _ = link.take();
    tx.send(EngineEvent::Line(parse_line("bestmove h8g8")))
        .expect("send bestmove");
    controller.borrow_mut().poll_engine(&window);
    assert!(
        link.take()
            .iter()
            .any(|l| l == "go infinite searchmoves h8h7")
    );

    // Exclude the remaining legal move -> gracefully pauses engine with hint.
    controller
        .borrow_mut()
        .dispatch(&window, Action::ExcludeSearchMove("h8h7".to_owned()));
    assert!(window.get_search_focus_active());
    assert_eq!(
        window.get_search_focus_kind(),
        SearchFocusBannerKind::AllExcluded.code()
    );
    assert_eq!(
        window.get_search_focus_label().as_str(),
        "All legal moves excluded"
    );
    assert!(window.get_engine_status().as_str().contains("paused"));
    assert!(
        window
            .get_analysis_empty_text()
            .as_str()
            .contains("All legal moves are excluded")
    );
    assert_eq!(window.get_analysis_rows().row_count(), 0);
    assert_eq!(window.get_engine_arrows().row_count(), 0);
    assert!(link.take().iter().any(|l| l == "stop"));

    // After `bestmove`, no new `go` is sent and no engine timer runs at idle.
    tx.send(EngineEvent::Line(parse_line("bestmove h8h7")))
        .expect("send bestmove");
    controller.borrow_mut().poll_engine(&window);
    assert!(link.take().is_empty());
    assert!(!controller.borrow().is_engine_repaint_timer_running());
    assert!(controller.borrow().state.analysis_enabled());

    // Clicking Clear on the pill banner immediately resumes normal unrestricted search!
    window.invoke_search_focus_clear_clicked();
    assert!(!window.get_search_focus_active());
    let sent = link.take();
    assert!(sent.iter().any(|l| l == "go infinite"));

    // The default `Shift+X` shortcut clears a filter the same way (but not while typing).
    controller
        .borrow_mut()
        .dispatch(&window, Action::ExcludeSearchMove("h8g8".to_owned()));
    assert!(window.get_search_focus_active());
    assert!(!window.invoke_key_pressed_event(
        SharedString::from("X"),
        false,
        false,
        false,
        true,
        true
    ));
    assert!(window.get_search_focus_active());
    assert!(window.invoke_key_pressed_event(
        SharedString::from("X"),
        false,
        false,
        false,
        true,
        false
    ));
    assert!(!window.get_search_focus_active());
    assert!(!controller.borrow().state.search_focus().is_active());

    controller.borrow_mut().stop_all_timers();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn headless_show_threat_runs_transient_null_move_search_and_auto_clears() {
    use luft_engine::{EngineEvent, EngineIdentity, parse_line};

    init_headless_slint_platform();
    let dir = make_temp_test_dir("show_threat_workflow");
    let mut cfg_store = ConfigStore::in_memory(dir.join("config.toml"));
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

    // Black to move after 1. e4 e5 2. Qh5 Nc6 3. Bc4: White threatens Qxf7#.
    controller.borrow_mut().dispatch(
        &window,
        Action::LoadFen {
            fen: "r1bqkbnr/pppp1ppp/2n5/4p2Q/2B1P3/8/PPPP1PPP/RNB1K1NR b KQkq - 3 3".to_owned(),
            castling_mode: CastlingMode::Standard,
        },
    );
    let node = controller.borrow().state.current_node_id();
    let tree_len = controller.borrow().state.tree().len();
    assert!(!controller.borrow().state.analysis_enabled());
    assert!(!window.get_threat_active());
    assert!(!menu_row(&window, "show-threat").checked);

    // Engine -> Show Threat starts the engine even though continuous analysis is off.
    window.invoke_menu_action("show-threat".into());
    assert!(controller.borrow().state.show_threat());
    assert!(menu_row(&window, "show-threat").checked);
    assert_eq!(launched.borrow().len(), 1);
    let tx = launched.borrow()[0].clone();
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
        restarts: 0,
    })
    .expect("send Ready");
    controller.borrow_mut().poll_engine(&window);
    let sent = link.take();
    assert!(
        sent.iter().any(|l| l
            == "position fen r1bqkbnr/pppp1ppp/2n5/4p2Q/2B1P3/8/PPPP1PPP/RNB1K1NR w KQkq - 0 4"),
        "null-move position not sent: {sent:?}"
    );
    assert!(sent.iter().any(|l| l == "go infinite"));
    assert!(window.get_engine_visible());
    assert!(window.get_threat_active());
    assert_eq!(window.get_threat_label().as_str(), "Threat: searching…");
    assert!(
        window
            .get_engine_status()
            .as_str()
            .contains("threat search")
    );
    assert!(
        window
            .get_analysis_empty_text()
            .as_str()
            .contains("opponent's threat")
    );

    // The threat line becomes a crimson arrow + header readout; nothing else is touched.
    tx.send(EngineEvent::Line(parse_line(
        "info depth 9 seldepth 3 multipv 1 score mate 1 pv h5f7",
    )))
    .expect("send info");
    controller.borrow_mut().poll_engine(&window);
    let label = window.get_threat_label().to_string();
    assert!(label.starts_with("Threat: 4. Qxf7#"), "label: {label}");
    assert!(label.contains("#1"), "White-POV score: {label}");
    assert!(label.contains("depth 9/3"), "progress: {label}");
    let arrows = window.get_engine_arrows();
    assert_eq!(arrows.row_count(), 1);
    let threat_arrow = arrows.row_data(0).expect("threat arrow");
    assert_eq!(
        threat_arrow.fill.as_argb_encoded() & 0x00ff_ffff,
        luft::THREAT_RGB
    );
    assert!(controller.borrow().head_moves.is_empty());
    assert!(controller.borrow().analysis.get(node).is_none());
    assert!(controller.borrow().analysis.threat(node).is_some());
    assert_eq!(controller.borrow().state.tree().len(), tree_len);
    assert_eq!(controller.borrow().state.current_node_id(), node);
    assert!(!controller.borrow().state.is_dirty());

    // Hide stops the threat search; with analysis off no new search starts.
    window.invoke_threat_clear_clicked();
    assert!(!window.get_threat_active());
    assert!(!menu_row(&window, "show-threat").checked);
    assert_eq!(window.get_engine_arrows().row_count(), 0);
    assert!(link.take().iter().any(|l| l == "stop"));
    tx.send(EngineEvent::Line(parse_line("bestmove h5f7")))
        .expect("send bestmove");
    controller.borrow_mut().poll_engine(&window);
    assert!(!link.take().iter().any(|l| l.starts_with("go")));
    assert!(controller.borrow().analysis.threat(node).is_none());

    // Toggling again (default `T` shortcut) then playing a move auto-clears the threat.
    assert!(window.invoke_key_pressed_event(
        SharedString::from("t"),
        false,
        false,
        false,
        false,
        false
    ));
    assert!(window.get_threat_active());
    assert!(menu_row(&window, "show-threat").checked);
    assert!(link.take().iter().any(|l| l == "go infinite"));
    controller
        .borrow_mut()
        .dispatch(&window, Action::PlayUciLine(vec!["g7g6".to_owned()]));
    assert!(!controller.borrow().state.show_threat());
    assert!(!window.get_threat_active());
    assert!(link.take().iter().any(|l| l == "stop"));
    tx.send(EngineEvent::Line(parse_line("bestmove h5f7")))
        .expect("send bestmove");
    controller.borrow_mut().poll_engine(&window);
    assert!(!link.take().iter().any(|l| l.starts_with("go")));

    // In check: a non-fatal status note, no threat search.
    controller.borrow_mut().dispatch(
        &window,
        Action::LoadFen {
            fen: "4k3/8/8/8/8/8/4r3/4K3 w - - 0 1".to_owned(),
            castling_mode: CastlingMode::Standard,
        },
    );
    let _ = link.take();
    // The shortcut chooses the menu entry, which flips its own check mark before the action is
    // refused.
    let key = || SharedString::from("t");
    let events = [
        slint::platform::WindowEvent::KeyPressed { text: key() },
        slint::platform::WindowEvent::KeyReleased { text: key() },
    ];
    for event in events {
        window.window().dispatch_event(event);
    }
    assert!(!menu_row(&window, "show-threat").checked);
    assert!(!controller.borrow().state.show_threat());
    assert!(!window.get_threat_active());
    assert_eq!(
        window.get_status_banner_text().as_str(),
        "Show Threat is unavailable while in check."
    );
    assert!(!window.get_status_banner_is_error());
    assert!(!link.take().iter().any(|l| l.starts_with("go")));

    controller.borrow_mut().stop_all_timers();
    let _ = std::fs::remove_dir_all(dir);
}

/// Replays real Stockfish 19 and Lc0 v0.33 transcripts (recorded with `searchmoves` and a
/// null-move threat FEN) through the whole UI pipeline: Focus filter -> `go ... searchmoves`
/// -> panel rows and arrows restricted to the focused moves, then `T` -> crimson threat arrow
/// and header readout, without touching the game tree or the normal per-node cache.
#[test]
fn headless_recorded_stockfish_and_lc0_searchmoves_and_threat_transcripts() {
    use luft_engine::{EngineEvent, EngineIdentity, parse_line};

    const SF: &str =
        include_str!("../../../../tests/fixtures/uci/stockfish19_searchmoves_threat.txt");
    const LC0: &str =
        include_str!("../../../../tests/fixtures/uci/lc0_v033_searchmoves_threat.txt");
    // Black to move after 1. e4 e5 2. Qh5 Nc6 3. Bc4; passing the turn allows Qxf7#.
    const FEN: &str = "r1bqkbnr/pppp1ppp/2n5/4p2Q/2B1P3/8/PPPP1PPP/RNB1K1NR b KQkq - 3 3";
    const THREAT_FEN: &str =
        "position fen r1bqkbnr/pppp1ppp/2n5/4p2Q/2B1P3/8/PPPP1PPP/RNB1K1NR w KQkq - 0 4";
    let focused = ["d8e7", "g7g6", "g8h6"];

    init_headless_slint_platform();
    for (transcript, kind, engine_name) in [
        (SF, EngineKind::AlphaBeta, "Stockfish 19"),
        (LC0, EngineKind::Mcts, "Lc0 v0.33.0-rc0"),
    ] {
        let dir = make_temp_test_dir("recorded_searchmoves_threat");
        let mut cfg_store = ConfigStore::in_memory(dir.join("config.toml"));
        cfg_store
            .upsert_engine_profile(EngineProfile {
                id: "eng".to_owned(),
                name: engine_name.to_owned(),
                path: PathBuf::from("/fake/engine"),
                args: Vec::new(),
                kind: EngineKindOverride::Auto,
                node_limit: None,
                nibbler_defaults: false,
                uci_options: BTreeMap::new(),
            })
            .expect("add profile");
        cfg_store
            .update(|c| c.active_engine = Some("eng".to_owned()))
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

        controller.borrow_mut().dispatch(
            &window,
            Action::LoadFen {
                fen: FEN.to_owned(),
                castling_mode: CastlingMode::Standard,
            },
        );
        let node = controller.borrow().state.current_node_id();
        let tree_len = controller.borrow().state.tree().len();
        controller
            .borrow_mut()
            .dispatch(&window, Action::FocusSearchMove("g7g6".to_owned()));
        for mv in ["d8e7", "g8h6"] {
            controller
                .borrow_mut()
                .dispatch(&window, Action::AddFocusSearchMove(mv.to_owned()));
        }
        assert_eq!(
            window.get_search_focus_label().as_str(),
            "Focus: g6, Qe7, Nh6",
            "{engine_name}"
        );
        controller
            .borrow_mut()
            .dispatch(&window, Action::ToggleAnalysis);
        let tx = launched.borrow()[0].clone();
        tx.send(EngineEvent::Ready {
            identity: EngineIdentity {
                pid: 1,
                name: Some(engine_name.to_owned()),
                author: None,
                kind,
                options: Vec::new(),
                show_hidden: kind == EngineKind::Mcts,
                skipped_options: Vec::new(),
            },
            restarts: 0,
        })
        .expect("send Ready");
        controller.borrow_mut().poll_engine(&window);
        let sent = link.take();
        assert!(
            sent.iter()
                .any(|l| l == "go infinite searchmoves d8e7 g7g6 g8h6"),
            "{engine_name}: {sent:?}"
        );

        // Replay the recorded restricted search (everything before its `bestmove`).
        let mut lines = transcript.lines();
        for text in lines.by_ref().take_while(|l| !l.starts_with("bestmove")) {
            tx.send(EngineEvent::Line(parse_line(text)))
                .expect("send restricted line");
        }
        controller.borrow_mut().poll_engine(&window);
        let rows = window.get_analysis_rows();
        assert!(rows.row_count() > 0, "{engine_name}");
        let row_moves: Vec<String> = (0..rows.row_count())
            .filter_map(|i| rows.row_data(i))
            .map(|row| row.uci.to_string())
            .collect();
        assert_eq!(row_moves[0], "g7g6", "{engine_name}: {row_moves:?}");
        assert!(
            row_moves.iter().all(|m| focused.contains(&m.as_str())),
            "{engine_name}: rows outside the focus: {row_moves:?}"
        );
        let heads: Vec<String> = controller
            .borrow()
            .head_moves
            .iter()
            .map(|(_, uci)| uci.clone())
            .collect();
        assert!(!heads.is_empty(), "{engine_name}");
        assert!(
            heads.iter().all(|m| focused.contains(&m.as_str())),
            "{engine_name}: arrows outside the focus: {heads:?}"
        );
        assert!(controller.borrow().analysis.get(node).is_none());
        let restricted_best = controller
            .borrow()
            .analysis
            .restricted(node)
            .and_then(|a| a.best_line().map(|l| l.first_move.clone()));
        assert_eq!(restricted_best.as_deref(), Some("g7g6"), "{engine_name}");

        // `T` swaps in the recorded null-move threat search.
        assert!(window.invoke_key_pressed_event(
            SharedString::from("t"),
            false,
            false,
            false,
            false,
            false
        ));
        assert!(window.get_threat_active(), "{engine_name}");
        assert!(link.take().iter().any(|l| l == "stop"), "{engine_name}");
        tx.send(EngineEvent::Line(parse_line("bestmove g7g6 ponder h5f3")))
            .expect("send bestmove");
        controller.borrow_mut().poll_engine(&window);
        let sent = link.take();
        assert!(
            sent.iter().any(|l| l == THREAT_FEN),
            "{engine_name}: {sent:?}"
        );
        assert!(
            sent.iter().any(|l| l == "go infinite"),
            "{engine_name}: {sent:?}"
        );
        for text in lines.take_while(|l| !l.starts_with("bestmove")) {
            tx.send(EngineEvent::Line(parse_line(text)))
                .expect("send threat line");
        }
        controller.borrow_mut().poll_engine(&window);
        let label = window.get_threat_label().to_string();
        assert!(
            label.starts_with("Threat: 4. Qxf7#") && label.contains("#1"),
            "{engine_name}: {label}"
        );
        // The focused-line arrows stay; the crimson threat arrow is drawn on top of them.
        let arrows = window.get_engine_arrows();
        let crimson: Vec<bool> = (0..arrows.row_count())
            .filter_map(|i| arrows.row_data(i))
            .map(|a| a.fill.as_argb_encoded() & 0x00ff_ffff == luft::THREAT_RGB)
            .collect();
        assert_eq!(crimson.last(), Some(&true), "{engine_name}: {crimson:?}");
        assert_eq!(crimson.iter().filter(|&&c| c).count(), 1, "{engine_name}");
        let threat_best = controller
            .borrow()
            .analysis
            .threat(node)
            .and_then(|a| a.best_line())
            .and_then(|l| l.best_eval())
            .and_then(|e| e.score);
        // White-POV mate: White delivers Qxf7# in one.
        assert_eq!(
            threat_best,
            Some(luft_core::Score::Mate {
                winner: Color::White,
                moves: 1
            }),
            "{engine_name}"
        );
        assert!(controller.borrow().analysis.get(node).is_none());
        assert_eq!(controller.borrow().state.tree().len(), tree_len);
        assert_eq!(controller.borrow().state.current_node_id(), node);

        controller.borrow_mut().stop_all_timers();
        let _ = std::fs::remove_dir_all(dir);
    }
}

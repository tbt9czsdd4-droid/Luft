//! Whole-game analysis and the eval graph.

use luft_core::Nag;

use super::*;

#[test]
fn headless_whole_game_analysis_dialog_streaming_follow_cancel_and_strip() {
    use luft_engine::{EngineEvent, parse_line};
    use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
    use std::sync::mpsc;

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
        std::env::temp_dir().join(format!("luft_m73_batch_{}.toml", std::process::id()));
    let _ = std::fs::remove_file(&config_path);

    let mut cfg_store = ConfigStore::in_memory(config_path.clone());
    cfg_store
        .upsert_engine_profile(EngineProfile {
            id: "sf".to_owned(),
            name: "Stockfish".to_owned(),
            path: "/opt/stockfish".into(),
            kind: EngineKindOverride::AlphaBeta,
            ..EngineProfile::default()
        })
        .expect("sf");
    cfg_store
        .upsert_engine_profile(EngineProfile {
            id: "lc0".to_owned(),
            name: "Lc0".to_owned(),
            path: "/opt/lc0".into(),
            kind: EngineKindOverride::Mcts,
            ..EngineProfile::default()
        })
        .expect("lc0");
    cfg_store
        .update(|c| c.active_engine = Some("sf".to_owned()))
        .expect("active sf");

    type LaunchedEngines = Rc<RefCell<Vec<(String, mpsc::Sender<EngineEvent>)>>>;
    let link = RecordingLink::default();
    let launched: LaunchedEngines = Rc::new(RefCell::new(Vec::new()));
    let link_for_factory = link.clone();
    let launched_for_factory = Rc::clone(&launched);
    let factory: EngineFactory = Box::new(move |profile| {
        let (tx, rx) = mpsc::channel();
        launched_for_factory
            .borrow_mut()
            .push((profile.id.clone(), tx));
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
        )
        .with_engine_factory(factory),
    ));
    wire_ui_callbacks(&window, Rc::clone(&controller));
    controller.borrow_mut().sync_all(&window);

    // Build Fool's mate: 1. f3 e5 2. g4 Qh4# with a manual comment on 2. g4.
    for san in ["f3", "e5", "g4", "Qh4#"] {
        controller
            .borrow_mut()
            .dispatch(&window, Action::PlaySanMove(san.to_owned()));
    }
    let main_line = controller.borrow().state.tree().main_line();
    let (root_id, f3_id, e5_id, g4_id, _qh4_id) = (
        main_line[0],
        main_line[1],
        main_line[2],
        main_line[3],
        main_line[4],
    );
    controller
        .borrow_mut()
        .dispatch(&window, Action::SelectNode(g4_id));
    controller
        .borrow_mut()
        .dispatch(&window, Action::SetComment("User note on g4.".to_owned()));
    controller
        .borrow_mut()
        .dispatch(&window, Action::SelectNode(root_id));
    assert!(!menu_row(&window, "remove-auto-annotations").enabled);

    // Open Whole-Game Analysis dialog via Ctrl+Shift+A.
    let (ctrl_mod, meta_mod) = if cfg!(target_os = "macos") {
        (false, true)
    } else {
        (true, false)
    };
    assert!(window.invoke_key_pressed_event(
        SharedString::from("a"),
        ctrl_mod,
        meta_mod,
        false,
        true,
        false,
    ));
    assert!(window.get_game_analysis_open());
    assert!(!window.get_game_analysis_hide_depth());
    assert!(window.get_game_analysis_can_start());
    assert_eq!(
        window.get_game_analysis_auto_dir_label().as_str(),
        "Auto (Backwards)"
    );

    // Select Depth (index 1) for Stockfish, then switch to Lc0: Depth must hide and reset!
    window.invoke_game_analysis_limit_kind_selected(1);
    assert_eq!(window.get_game_analysis_limit_kind(), 1);
    window.invoke_game_analysis_engine_selected(SharedString::from("lc0"));
    assert!(window.get_game_analysis_hide_depth());
    assert_eq!(window.get_game_analysis_limit_kind(), 0);
    assert_eq!(
        window.get_game_analysis_auto_dir_label().as_str(),
        "Auto (Forwards)"
    );

    // Switch back to Stockfish, pick Depth 12, and start the batch analysis.
    window.invoke_game_analysis_engine_selected(SharedString::from("sf"));
    assert!(!window.get_game_analysis_hide_depth());
    window.invoke_game_analysis_limit_kind_selected(1);
    window.invoke_game_analysis_limit_preset_selected(0); // "12"
    assert_eq!(window.get_game_analysis_limit_text().as_str(), "12");
    window.invoke_game_analysis_start_requested();

    assert!(!window.get_game_analysis_open());
    assert!(window.get_batch_running());
    assert!(window.get_batch_follow_board());
    assert_eq!(launched.borrow().len(), 1);
    assert_eq!(launched.borrow()[0].0, "sf");

    let sf_tx = launched.borrow()[0].1.clone();
    sf_tx
        .send(EngineEvent::Ready {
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
        .expect("ready");
    controller.borrow_mut().poll_engine(&window);

    // Live board following jumped to step 0 (`g4`, backwards order).
    assert_eq!(controller.borrow().state.current_node_id(), g4_id);
    assert_eq!(window.get_batch_detail().as_str(), "0 / 4 positions (0%)");
    let sent = link.take();
    assert!(sent.iter().any(|l| l == "go depth 12"), "{sent:?}");

    // Complete step 0 (`g4`): Black has mate in 1 (`Qh4#`).
    sf_tx
        .send(EngineEvent::Line(parse_line(
            "info depth 12 multipv 1 score mate 1 pv d8h4",
        )))
        .expect("info g4");
    sf_tx
        .send(EngineEvent::Line(parse_line("bestmove d8h4")))
        .expect("bm g4");
    controller.borrow_mut().poll_engine(&window);

    // Cache populated for `g4`, progress advanced to 1/4, board followed to `e5`.
    assert!(controller.borrow().analysis.get(g4_id).is_some());
    assert_eq!(controller.borrow().state.current_node_id(), e5_id);
    assert_eq!(window.get_batch_detail().as_str(), "1 / 4 positions (25%)");

    // Manual navigation pauses live following; clicking Follow re-enables it.
    window.invoke_nav_first();
    assert_eq!(controller.borrow().state.current_node_id(), root_id);
    assert!(!window.get_batch_follow_board());
    window.invoke_batch_follow_toggled();
    assert!(window.get_batch_follow_board());
    assert_eq!(controller.borrow().state.current_node_id(), e5_id);

    // Complete step 1 (`e5`, White to move, equal -0.20 with best `d2d4`):
    // streams Blunder (`??`), note, and best-line variation onto `g4`!
    sf_tx
        .send(EngineEvent::Line(parse_line(
            "info depth 12 multipv 1 score cp -20 pv d2d4",
        )))
        .expect("info e5");
    sf_tx
        .send(EngineEvent::Line(parse_line("bestmove d2d4")))
        .expect("bm e5");
    controller.borrow_mut().poll_engine(&window);
    assert_eq!(controller.borrow().state.current_node_id(), f3_id);
    assert_eq!(window.get_batch_tally().as_str(), "?? 1");
    assert!(menu_row(&window, "remove-auto-annotations").enabled);

    // Complete steps 2 (`f3`) and 3 (`root`).
    sf_tx
        .send(EngineEvent::Line(parse_line(
            "info depth 12 multipv 1 score cp 50 pv e7e5",
        )))
        .expect("info f3");
    sf_tx
        .send(EngineEvent::Line(parse_line("bestmove e7e5")))
        .expect("bm f3");
    sf_tx
        .send(EngineEvent::Line(parse_line(
            "info depth 12 multipv 1 score cp 20 pv e2e4",
        )))
        .expect("info root");
    sf_tx
        .send(EngineEvent::Line(parse_line("bestmove e2e4")))
        .expect("bm root");
    controller.borrow_mut().poll_engine(&window);

    assert!(!window.get_batch_running());
    assert!(
        window
            .get_status_banner_text()
            .as_str()
            .contains("Game analysis complete (4 positions)")
    );
    assert!(controller.borrow().analysis.get(root_id).is_some());
    assert!(controller.borrow().analysis.get(f3_id).is_some());
    assert!(controller.borrow().analysis.get(e5_id).is_some());
    assert!(controller.borrow().analysis.get(g4_id).is_some());
    assert!(window.get_eval_graph().visible);
    assert!(!window.get_eval_graph().line_commands.is_empty());

    // Verify g4 kept the user comment alongside the auto-generated note, NAG, and variation.
    {
        let ctrl = controller.borrow();
        let g4_ann = ctrl.state.tree().node(g4_id).expect("g4").annotations();
        assert!(g4_ann.comment.contains("User note on g4."));
        assert!(g4_ann.comment.contains("Blunder. d4 was best."));
        assert_eq!(g4_ann.move_nag(), Some(Nag::BLUNDER));
        assert_eq!(
            ctrl.state.tree().node(e5_id).expect("e5").children().len(),
            2
        );
    }

    // Invoke "Remove Auto-Annotations" from Engine menu: strips generated annotations only.
    window.invoke_menu_action(SharedString::from("remove-auto-annotations"));
    assert!(!menu_row(&window, "remove-auto-annotations").enabled);
    {
        let ctrl = controller.borrow();
        let g4_ann = ctrl.state.tree().node(g4_id).expect("g4").annotations();
        assert_eq!(g4_ann.comment, "User note on g4.");
        assert_eq!(g4_ann.move_nag(), None);
        assert_eq!(g4_ann.eval, None);
        assert_eq!(
            ctrl.state.tree().node(e5_id).expect("e5").children().len(),
            1
        );
    }

    // Start a second run on the already-warm Stockfish session (no second spawn!) and cancel.
    window.invoke_menu_action(SharedString::from("whole-game-analysis"));
    assert!(window.get_game_analysis_open());
    window.invoke_game_analysis_start_requested();
    assert_eq!(
        launched.borrow().len(),
        1,
        "warm session must be reused without respawning"
    );
    assert!(window.get_batch_running());
    assert!(!menu_row(&window, "undo").enabled, "undo waits for the run");
    let _ = link.take();
    window.invoke_batch_cancel_requested();
    assert!(window.get_batch_cancelling());
    assert_eq!(link.take(), ["stop"]);

    sf_tx
        .send(EngineEvent::Line(parse_line("bestmove d8h4")))
        .expect("cancel bm");
    controller.borrow_mut().poll_engine(&window);
    assert!(!window.get_batch_running());
    assert_eq!(
        window.get_status_banner_text().as_str(),
        "Game analysis cancelled."
    );

    // Ctrl+Z is left to a focused text field, and otherwise undoes the annotation removal.
    let press = |key: &str, in_text_field: bool| {
        window.invoke_key_pressed_event(
            SharedString::from(key),
            ctrl_mod,
            meta_mod,
            false,
            false,
            in_text_field,
        )
    };
    assert!(menu_row(&window, "undo").enabled);
    assert!(!press("z", true));
    assert!(!menu_row(&window, "remove-auto-annotations").enabled);
    assert!(press("z", false));
    assert!(menu_row(&window, "remove-auto-annotations").enabled);
    assert!(menu_row(&window, "redo").enabled);

    // One step undoes the whole analysis run, the next one the comment typed before it.
    window.invoke_menu_action(SharedString::from("undo"));
    assert!(!menu_row(&window, "remove-auto-annotations").enabled);
    controller
        .borrow_mut()
        .dispatch(&window, Action::SelectNode(g4_id));
    assert_eq!(window.get_comment_text().as_str(), "User note on g4.");
    assert!(press("z", false));
    assert_eq!(window.get_comment_text().as_str(), "");
    assert!(press("y", false));
    assert_eq!(window.get_comment_text().as_str(), "User note on g4.");

    // Undo the comment, `2... Qh4#`, and `2. g4`, then play a different second move: the
    // analysis cached for `2. g4` must not show up for it.
    for _ in 0..3 {
        assert!(press("z", false));
    }
    assert_eq!(controller.borrow().state.current_node_id(), e5_id);
    assert!(controller.borrow().analysis.get(g4_id).is_some());
    controller
        .borrow_mut()
        .dispatch(&window, Action::PlaySanMove("g3".to_owned()));
    {
        let ctrl = controller.borrow();
        let g3_id = ctrl.state.current_node_id();
        assert_ne!(g3_id, g4_id);
        assert!(ctrl.analysis.get(g3_id).is_none());
    }
    assert!(!menu_row(&window, "redo").enabled);

    let _ = std::fs::remove_file(&config_path);
}

#[test]
fn headless_eval_graph_updates_live_hovers_and_clicks_to_navigate() {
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
        std::env::temp_dir().join(format!("luft_m74_graph_{}.toml", std::process::id()));
    let _ = std::fs::remove_file(&config_path);
    let cfg_store = ConfigStore::in_memory(config_path.clone());

    let window = MainWindow::new().expect("create MainWindow");
    let controller = Rc::new(RefCell::new(UiController::with_sinks(
        HashMap::new(),
        cfg_store,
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

    // Hidden on a fresh empty game.
    assert!(!window.get_eval_graph().visible);

    // Smart-pasting an annotated PGN with `[%eval]` tags and a blunder NAG displays the graph
    // immediately, even without any engine running.
    let pgn = "\
[Event \"Graph Test\"]
[Site \"?\"]
[Date \"2026.12.17\"]
[Round \"?\"]
[White \"A\"]
[Black \"B\"]
[Result \"0-1\"]

1. f3 { [%eval -0.50] } 1... e5 { [%eval 0.10] } 2. g4?? { [%eval #-1] [%luft eval=#-1;nag=4] } 2... Qh4# 0-1
";
    controller
        .borrow_mut()
        .dispatch(&window, Action::ApplySmartPaste(pgn.to_owned()));

    let main_line = controller.borrow().state.tree().main_line();
    assert_eq!(main_line.len(), 5);
    let (root_id, f3_id, e5_id, g4_id, qh4_id) = (
        main_line[0],
        main_line[1],
        main_line[2],
        main_line[3],
        main_line[4],
    );

    let graph = window.get_eval_graph();
    assert!(graph.visible);
    assert!(!graph.line_commands.is_empty());
    assert!(!graph.white_area_commands.is_empty());
    assert!(!graph.black_area_commands.is_empty());
    assert!(graph.cursor_on_main_line);
    assert_eq!(window.get_eval_graph_ticks().row_count(), 2);
    // Blunder marker on `2. g4??` (kind = 3).
    let markers = window.get_eval_graph_markers();
    assert!(
        (0..markers.row_count()).any(|i| {
            markers
                .row_data(i)
                .is_some_and(|m| m.kind == 3 && (m.x - 0.75).abs() < 1e-4)
        }),
        "expected blunder marker at x=0.75"
    );

    // Hovering updates the header readout and hover indicator without navigating away.
    assert_eq!(controller.borrow().state.current_node_id(), root_id);
    window.invoke_eval_graph_hovered(0.5); // 1... e5
    let hovered = window.get_eval_graph();
    assert!(hovered.hover_active);
    assert_eq!(hovered.header_left.as_str(), "1... e5");
    assert!(hovered.header_right.as_str().starts_with("+0.1"));
    assert_eq!(controller.borrow().state.current_node_id(), root_id);

    // Unhovering restores the active cursor readout.
    window.invoke_eval_graph_unhovered();
    let unhovered = window.get_eval_graph();
    assert!(!unhovered.hover_active);
    assert_eq!(unhovered.header_left.as_str(), "Eval · Start");

    // Clicking on the graph jumps directly to the nearest main-line move and moves the cursor.
    window.invoke_eval_graph_clicked(0.75); // 2. g4??
    assert_eq!(controller.borrow().state.current_node_id(), g4_id);
    let at_g4 = window.get_eval_graph();
    assert!((at_g4.cursor_x - 0.75).abs() < 1e-4);
    assert!(at_g4.cursor_has_y);
    assert!(at_g4.cursor_on_main_line);
    assert_eq!(at_g4.header_left.as_str(), "Eval · 2. g4");
    assert!(at_g4.header_right.as_str().contains("#-1"));

    // Clicking the right edge jumps to terminal checkmate `2... Qh4#` (E = 0.0).
    window.invoke_eval_graph_clicked(1.0);
    assert_eq!(controller.borrow().state.current_node_id(), qh4_id);
    assert_eq!(
        window.get_eval_graph().header_left.as_str(),
        "Eval · 2... Qh4#"
    );

    // Enter a side variation off `f3`: cursor tracks main-line ancestor (`f3`) as off-main-line,
    // and clicking the graph returns cleanly to the clicked main-line move (`e5`).
    controller
        .borrow_mut()
        .dispatch(&window, Action::SelectNode(f3_id));
    controller
        .borrow_mut()
        .dispatch(&window, Action::PlaySanMove("d5".to_owned()));
    let in_var = window.get_eval_graph();
    assert!(!in_var.cursor_on_main_line);
    assert!((in_var.cursor_x - 0.25).abs() < 1e-4);
    assert_eq!(in_var.header_left.as_str(), "Main line · 1. f3");

    window.invoke_eval_graph_clicked(0.5);
    assert_eq!(controller.borrow().state.current_node_id(), e5_id);
    assert!(window.get_eval_graph().cursor_on_main_line);

    // Removing auto-annotations strips `2. g4??`'s generated `[%eval]` and blunder marker while
    // keeping the user/manual `[%eval]` tags on `1. f3` and `1... e5` visible.
    window.invoke_menu_action(SharedString::from("remove-auto-annotations"));
    assert!(window.get_eval_graph().visible);
    let markers_after = window.get_eval_graph_markers();
    assert!(
        !(0..markers_after.row_count())
            .any(|i| markers_after.row_data(i).is_some_and(|m| m.kind == 3)),
        "auto-tagged blunder marker should be removed"
    );

    // Starting a New Game clears the graph and hides it again.
    window.invoke_menu_action(SharedString::from("new-game"));
    assert!(!window.get_eval_graph().visible);

    let _ = std::fs::remove_file(&config_path);
}

/// The report strip as shown: accuracy and `?!`, `?`, `??` counts for White, then Black.
fn shown_report(window: &MainWindow) -> Option<[(String, [i32; 3]); 2]> {
    window.get_report_visible().then(|| {
        [window.get_report_white(), window.get_report_black()].map(|side| {
            (
                side.accuracy.to_string(),
                [side.inaccuracies, side.mistakes, side.blunders],
            )
        })
    })
}

#[test]
fn headless_report_strip_follows_annotations_undo_and_game_switches() {
    init_headless_slint_platform();
    let config_dir = make_temp_test_dir("m192_strip");
    let window = MainWindow::new().expect("create MainWindow");
    let controller = Rc::new(RefCell::new(UiController::with_sinks(
        HashMap::new(),
        ConfigStore::in_memory(config_dir.join("config.toml")),
        Box::new(RecordingClipboard::default()),
        Box::new(RecordingFileIo {
            requests: Rc::new(RefCell::new(Vec::new())),
            events: Rc::new(RefCell::new(Vec::new())),
        }),
    )));
    wire_ui_callbacks(&window, Rc::clone(&controller));
    controller.borrow_mut().sync_all(&window);
    let dispatch = |action| controller.borrow_mut().dispatch(&window, action);
    assert_eq!(shown_report(&window), None);

    // An imported game with evaluations shows its report at once, without an engine.
    let evaluated = "[Event \"A\"]\n\n1. f3 { [%eval -0.50] } 1... e5 { [%eval 0.10] } \
         2. g4?? { [%eval #-1] [%luft eval=#-1;nag=4] } 2... Qh4# 0-1\n";
    let bare = "[Event \"B\"]\n\n1. e4 e5 *\n";
    dispatch(Action::ApplySmartPaste(format!("{evaluated}\n{bare}")));
    dispatch(Action::SelectGame(0));
    let report = shown_report(&window).expect("report");
    assert_eq!((report[0].1, report[1].1), ([0, 0, 1], [0, 0, 0]));
    assert_ne!(report[0].0, "100%");

    // It does not depend on the displayed move, even inside a variation.
    dispatch(Action::LastMove);
    dispatch(Action::FirstMove);
    dispatch(Action::PlaySanMove("d4".to_owned()));
    assert_eq!(shown_report(&window), Some(report.clone()));

    // Removing the annotations removes an evaluation, undo brings it back.
    dispatch(Action::RemoveAutoAnnotations);
    assert!(window.get_eval_graph().visible);
    assert_eq!(shown_report(&window), None);
    dispatch(Action::Undo);
    assert_eq!(shown_report(&window), Some(report.clone()));

    // Marks set by hand count.
    let f3 = controller.borrow().state.tree().main_line()[1];
    dispatch(Action::SelectNode(f3));
    dispatch(Action::SetMoveNag(Some(Nag::DUBIOUS)));
    assert_eq!(shown_report(&window).expect("report")[0].1, [1, 0, 1]);

    // The other game of the file has no evaluations.
    dispatch(Action::NextGame);
    assert_eq!(shown_report(&window), None);
    dispatch(Action::PrevGame);
    assert!(shown_report(&window).is_some());
    dispatch(Action::NewGame);
    assert_eq!(shown_report(&window), None);
    let _ = std::fs::remove_dir_all(config_dir);
}

#[test]
fn headless_report_strip_stays_up_while_a_new_last_move_awaits_the_engine() {
    use luft_engine::{EngineEvent, parse_line};

    init_headless_slint_platform();
    let config_dir = make_temp_test_dir("m192_live");
    let mut cfg_store = ConfigStore::in_memory(config_dir.join("config.toml"));
    cfg_store
        .upsert_engine_profile(EngineProfile {
            id: "sf".to_owned(),
            name: "Stockfish".to_owned(),
            path: PathBuf::from("/fake/stockfish"),
            ..EngineProfile::default()
        })
        .expect("add engine");
    cfg_store
        .update(|c| c.active_engine = Some("sf".to_owned()))
        .expect("set active");
    let launched = Rc::new(RefCell::new(Vec::new()));
    let launched_for_factory = Rc::clone(&launched);
    let factory: EngineFactory = Box::new(move |profile| {
        let (tx, rx) = std::sync::mpsc::channel();
        launched_for_factory.borrow_mut().push(tx);
        Ok(EngineSession::with_link(
            profile,
            Box::new(RecordingLink::default()),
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

    let pgn = "1. e4 { [%eval 0.20] } 1... e5 { [%eval 0.20] } *";
    dispatch(Action::ApplySmartPaste(pgn.to_owned()));
    dispatch(Action::LastMove);
    let before = shown_report(&window).expect("report");
    dispatch(Action::ToggleAnalysis);
    let tx = launched.borrow()[0].clone();
    let send = |event| {
        tx.send(event).expect("send");
        controller.borrow_mut().poll_engine(&window);
    };
    send(EngineEvent::Ready {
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
    });
    send(EngineEvent::Line(parse_line(
        "info depth 10 multipv 1 score cp 20 pv g1f3",
    )));

    // A losing move: the old report stays until the engine has judged the new position.
    dispatch(Action::PlaySanMove("Ba6".to_owned()));
    assert_eq!(shown_report(&window), Some(before.clone()));
    send(EngineEvent::Line(parse_line("bestmove g1f3")));
    assert_eq!(shown_report(&window), Some(before.clone()));
    send(EngineEvent::Line(parse_line(
        "info depth 10 multipv 1 score cp 350 pv b7a6",
    )));
    let after = shown_report(&window).expect("report");
    assert_ne!(after[0].0, before[0].0);
    assert_eq!(after[1].0, before[1].0);

    // Without a running engine nothing is on its way, so an incomplete game has no report.
    dispatch(Action::PlaySanMove("bxa6".to_owned()));
    assert_eq!(shown_report(&window), Some(after));
    dispatch(Action::ToggleAnalysis);
    assert_eq!(shown_report(&window), None);
    let _ = std::fs::remove_dir_all(config_dir);
}

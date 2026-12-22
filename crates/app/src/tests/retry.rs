//! Retrying mistakes.

use super::*;

#[test]
fn headless_retry_takes_best_moves_from_the_analysis_cache() {
    use luft_engine::{EngineEvent, parse_line};

    init_headless_slint_platform();
    let config_dir = make_temp_test_dir("m193_retry");
    let mut cfg_store = ConfigStore::in_memory(config_dir.join("config.toml"));
    cfg_store
        .upsert_engine_profile(EngineProfile {
            id: "sf".to_owned(),
            name: "Stockfish".to_owned(),
            path: PathBuf::from("/fake/stockfish"),
            ..EngineProfile::default()
        })
        .expect("add engine");
    cfg_store.set_active_engine("sf").expect("set active");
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
    let banner = || window.get_status_banner_text().to_string();

    // White's blunder has no saved better move, so there is nothing to compare answers with.
    dispatch(Action::ApplySmartPaste(
        "1. f3 e5 2. g4?? Qh4# *".to_owned(),
    ));
    dispatch(Action::RetryMistakes(Color::White));
    assert!(controller.borrow().state.retry().is_none());
    assert!(banner().starts_with("No better moves are known"));

    // Analysing the position before it is enough. The note disappears with the next position.
    let line = controller.borrow().state.tree().main_line();
    dispatch(Action::SelectNode(line[2]));
    assert_eq!(banner(), "");
    dispatch(Action::ToggleAnalysis);
    let tx = launched.borrow()[0].clone();
    for event in [
        EngineEvent::Ready {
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
        },
        EngineEvent::Line(parse_line(
            "info depth 10 multipv 1 score cp -60 pv b1c3 g8f6",
        )),
    ] {
        tx.send(event).expect("send");
        controller.borrow_mut().poll_engine(&window);
    }
    dispatch(Action::ToggleAnalysis);
    dispatch(Action::LastMove);

    dispatch(Action::RetryMistakes(Color::White));
    {
        let ctrl = controller.borrow();
        let retry = ctrl.state.retry().expect("session");
        let mistake = retry.mistake().expect("open mistake");
        assert_eq!(mistake.best_line, ["b1c3", "g8f6"]);
        assert_eq!(ctrl.state.current_node_id(), line[2]);
    }
    dispatch(Action::AnswerRetry("b1c3".to_owned()));
    assert_eq!(
        controller.borrow().state.retry().map(|retry| retry.found()),
        Some(1)
    );
    dispatch(Action::StopRetry);
    let ctrl = controller.borrow();
    assert!(ctrl.state.retry().is_none());
    assert_eq!(ctrl.state.current_node_id(), line[4]);
    let _ = std::fs::remove_dir_all(config_dir);
}

/// Centre of `square` in board fractions, White at the bottom.
fn centre(square: luft_core::Square) -> (f32, f32) {
    let (col, row) = square_to_grid(square, false);
    ((f32::from(col) + 0.5) / 8.0, (f32::from(row) + 0.5) / 8.0)
}

#[test]
fn headless_retry_round_with_board_and_keyboard() {
    use luft_core::Square;
    use luft_engine::{EngineEvent, parse_line};

    init_headless_slint_platform();
    let config_dir = make_temp_test_dir("m194_retry");
    let mut cfg_store = ConfigStore::in_memory(config_dir.join("config.toml"));
    cfg_store
        .upsert_engine_profile(EngineProfile {
            id: "sf".to_owned(),
            name: "Stockfish".to_owned(),
            path: PathBuf::from("/fake/stockfish"),
            ..EngineProfile::default()
        })
        .expect("add engine");
    cfg_store.set_active_engine("sf").expect("set active");
    let link = RecordingLink::default();
    let launched = Rc::new(RefCell::new(Vec::new()));
    let (link_for_factory, launched_for_factory) = (link.clone(), Rc::clone(&launched));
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
    let key = |text: &str| {
        window.invoke_key_pressed_event(text.into(), false, false, false, false, false);
    };
    let special = |key: SlintKey| {
        window.invoke_key_pressed_event(char::from(key).into(), false, false, false, false, false);
    };
    let drag = |from: Square, to: Square| {
        let (x, y) = centre(from);
        window.invoke_board_left_down(x, y, true);
        let (x, y) = centre(to);
        window.invoke_board_pointer_move(x, y);
        window.invoke_board_left_up(x, y);
    };
    let send = |line: &str| {
        launched.borrow()[0]
            .send(EngineEvent::Line(parse_line(line)))
            .expect("send");
        controller.borrow_mut().poll_engine(&window);
    };

    // Black's two mistakes; the position before the first one carries an arrow and a comment that
    // both show the answer.
    dispatch(Action::ApplySmartPaste(
        "1. e4 { [%eval 0.3] [%cal Ge7e5] e5 is best } f6? { [%eval 1.0] Mistake. e5 was best. } \
         (1... e5) 2. d4 { [%eval 1.0] } g5?? { [%eval #1] Blunder. e6 was best. } 3. Qh5# 1-0"
            .to_owned(),
    ));
    assert!(window.get_report_visible());
    assert_eq!(window.get_report_white().mistakes, 0);

    // The engine analyses the last position but one with a move filter.
    let line = controller.borrow().state.tree().main_line();
    dispatch(Action::SelectNode(line[4]));
    dispatch(Action::ToggleAnalysis);
    launched.borrow()[0]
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
        .expect("send");
    controller.borrow_mut().poll_engine(&window);
    send("info depth 12 multipv 1 score mate 1 pv d1h5");
    dispatch(Action::FocusSearchMove("d1h5".to_owned()));
    send("bestmove d1h5");
    send("info depth 12 multipv 1 score mate 1 pv d1h5");
    assert_eq!(window.get_analysis_rows().row_count(), 1);
    assert!(controller.borrow().engine_arrows_model.row_count() > 0);
    let pgn = controller.borrow().state.tree().to_pgn();
    let revision = controller.borrow().state.edit_revision();
    let config = controller.borrow().config.config().clone();
    link.take();

    // `R` with Black at the bottom.
    dispatch(Action::FlipBoard);
    key("r");
    dispatch(Action::FlipBoard);
    assert!(window.get_retry_active());
    assert_eq!(link.take(), ["stop"]);
    send("bestmove d1h5");
    assert_eq!(link.take(), Vec::<String>::new(), "the engine pauses");

    let nothing_given_away = || {
        let ctrl = controller.borrow();
        assert_eq!(ctrl.engine_arrows_model.row_count(), 0);
        assert_eq!(ctrl.engine_arrow_labels_model.row_count(), 0);
        assert_eq!(ctrl.user_drawings_model.row_count(), 0);
        assert!(ctrl.head_moves.is_empty() && ctrl.preview.is_none());
        assert!(!window.get_engine_visible());
        assert_eq!(window.get_analysis_rows().row_count(), 0);
        assert_eq!(window.get_eval_bar().text, "");
        assert_eq!(window.get_retry_card().solution, "");
        assert_eq!(ctrl.state.current_node_id(), line[1]);
    };
    nothing_given_away();
    let card = window.get_retry_card();
    assert_eq!(card.prompt, "You played 1... f6. Find a better move.");
    assert_eq!(
        (&*card.next_label, &*card.next_key),
        ("Show solution", "Space")
    );

    // Engine moves, threat, navigation, drawings, and plain clicks do nothing.
    for shortcut in ["t", "x", "+", "c", "m", "r"] {
        key(shortcut);
    }
    special(SlintKey::F1);
    special(SlintKey::RightArrow);
    let (x, y) = centre(Square::E5);
    window.invoke_board_wheel_scrolled(-40.0);
    window.invoke_board_right_down(x, y, false, false, false, false);
    window.invoke_board_right_up(x, y);
    window.invoke_board_left_down(x, y, true);
    window.invoke_board_left_up(x, y);
    nothing_given_away();

    // A dragged wrong move snaps back, one dropped off the board is no answer.
    drag(Square::A7, Square::A6);
    assert_eq!(
        window.get_retry_card().feedback,
        "a6 is not the best move. Try again."
    );
    assert!(!window.get_drag_active());
    let (x, y) = centre(Square::A7);
    window.invoke_board_left_down(x, y, true);
    window.invoke_board_pointer_move(-0.2, y);
    window.invoke_board_left_up(-0.2, y);
    nothing_given_away();

    // The right one shows its arrow and line; the position stays.
    drag(Square::E7, Square::E5);
    let card = window.get_retry_card();
    assert_eq!((card.feedback_kind, &*card.solution), (2, "1... e5"));
    assert_eq!(controller.borrow().engine_arrows_model.row_count(), 1);
    assert_eq!(controller.borrow().state.current_node_id(), line[1]);
    drag(Square::A7, Square::A6);
    assert_eq!(window.get_retry_card(), card);
    assert!(!window.get_drag_active());

    // Space: next mistake, solution, result. The card's button does the same.
    key(" ");
    assert_eq!(window.get_retry_card().title, "Mistake 2 of 2");
    assert_eq!(controller.borrow().engine_arrows_model.row_count(), 0);
    window.invoke_retry_continued();
    assert_eq!(window.get_retry_card().solution, "2... e6");
    assert_eq!(controller.borrow().engine_arrows_model.row_count(), 1);
    key(" ");
    assert_eq!(window.get_retry_card().prompt, "1 of 2 found");
    assert_eq!(controller.borrow().engine_arrows_model.row_count(), 0);

    // Escape restores the position, the filter, and the search; nothing was edited or saved.
    special(SlintKey::Escape);
    assert!(!window.get_retry_active());
    {
        let ctrl = controller.borrow();
        assert_eq!(ctrl.state.current_node_id(), line[4]);
        assert!(ctrl.state.analysis_enabled());
        assert!(ctrl.state.search_focus().is_active());
        assert_eq!(ctrl.state.tree().to_pgn(), pgn);
        assert_eq!(ctrl.state.edit_revision(), revision);
        assert_eq!(ctrl.config.config(), &config);
    }
    assert!(window.get_engine_visible());
    let sent = link.take();
    assert!(
        sent.iter()
            .any(|l| l.contains("go") && l.contains("searchmoves d1h5")),
        "{sent:?}"
    );

    // The buttons of the strip start and leave a session; analysing the game ends one as well.
    window.invoke_retry_requested(false);
    assert!(window.get_retry_active());
    window.invoke_retry_left();
    assert!(!window.get_retry_active());
    window.invoke_retry_requested(true);
    assert!(!window.get_retry_active());
    window.invoke_retry_requested(false);
    dispatch(Action::OpenGameAnalysis);
    window.invoke_game_analysis_start_requested();
    assert!(controller.borrow().active_batch.is_some());
    assert!(!window.get_retry_active());
    let _ = std::fs::remove_dir_all(config_dir);
}

#[test]
fn headless_retry_keeps_the_move_list_scroll_position() {
    init_headless_slint_platform();
    let config_dir = make_temp_test_dir("m194_scroll");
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
    window.show().expect("show");
    let dispatch = |action| {
        controller.borrow_mut().dispatch(&window, action);
        slint::platform::update_timers_and_animations();
    };

    // Longer than the panel, but short enough to fit while the card has the panel to itself.
    let shuffle: String = (2..=18)
        .map(|n| match n % 2 {
            0 => format!("{n}. Nf3 Nh6 "),
            _ => format!("{n}. Ng1 Ng8 "),
        })
        .collect();
    dispatch(Action::ApplySmartPaste(format!(
        "1. e4 f6? {{ Mistake. e5 was best. }} (1... e5) {shuffle}*"
    )));
    dispatch(Action::LastMove);
    // From the last move the list would scroll back by itself, to keep that move visible.
    for _ in 0..12 {
        dispatch(Action::PrevMove);
    }
    let scroll = window.get_move_list_scroll_y();
    assert!(scroll < 0.0, "{scroll}");
    dispatch(Action::RetryMistakes(Color::Black));
    assert!(window.get_retry_active());
    dispatch(Action::CancelInteraction);
    assert_eq!(window.get_move_list_scroll_y(), scroll);
    let _ = std::fs::remove_dir_all(config_dir);
}

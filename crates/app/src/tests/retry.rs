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

    // Black made no mistake.
    dispatch(Action::ApplySmartPaste(
        "1. f3 e5 2. g4?? Qh4# *".to_owned(),
    ));
    dispatch(Action::RetryMistakes(Color::Black));
    assert!(controller.borrow().state.retry().is_none());
    assert!(banner().starts_with("Black has no moves marked"));

    // The analysis of the position before White's blunder names the best move. The note
    // disappears with the next position.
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
            HashMap::from([("bP", slint::Image::default())]),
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

    let on_board = |square: Square| {
        let (col, row) = square_to_grid(square, false);
        let cell = window
            .get_squares()
            .row_data(usize::from(row) * 8 + usize::from(col))
            .expect("square");
        (cell.has_piece && !cell.hide_piece, cell.is_last_move)
    };
    let nothing_given_away = || {
        let ctrl = controller.borrow();
        assert_eq!(ctrl.engine_arrows_model.row_count(), 0);
        assert_eq!(ctrl.engine_arrow_labels_model.row_count(), 0);
        assert_eq!(ctrl.user_drawings_model.row_count(), 0);
        assert!(ctrl.head_moves.is_empty());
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

    // A dragged move stays on the board while it is checked, and no other one is taken. A wrong
    // one snaps back; one dropped off the board is no answer.
    drag(Square::A7, Square::A6);
    assert_eq!(window.get_retry_card().feedback, "Checking a6\u{2026}");
    assert!(!window.get_drag_active());
    assert_eq!(on_board(Square::A7), (false, true));
    assert_eq!(on_board(Square::A6), (true, true));
    nothing_given_away();
    send("info depth 12 multipv 1 score cp -30 pv e7e5");
    send("info depth 12 multipv 2 score cp -130 pv a7a6");
    drag(Square::E7, Square::E5);
    assert_eq!(window.get_retry_card().feedback, "Checking a6\u{2026}");
    assert_eq!(on_board(Square::A6), (true, true));
    nothing_given_away();
    send("bestmove e7e5");
    assert_eq!(on_board(Square::A7), (true, false));
    assert_eq!(on_board(Square::A6), (false, false));
    assert_eq!(
        window.get_retry_card().feedback,
        "a6 is not good enough. Try again."
    );
    assert!(!window.get_drag_active());
    let (x, y) = centre(Square::A7);
    window.invoke_board_left_down(x, y, true);
    window.invoke_board_pointer_move(-0.2, y);
    window.invoke_board_left_up(-0.2, y);
    nothing_given_away();

    // The right one stays on the board and shows its line; the game is where it was.
    drag(Square::E7, Square::E5);
    let card = window.get_retry_card();
    assert_eq!((card.feedback_kind, &*card.solution), (2, "1... e5"));
    assert_eq!(on_board(Square::E7), (false, true));
    assert_eq!(on_board(Square::E5), (true, true));
    assert_eq!(controller.borrow().engine_arrows_model.row_count(), 0);
    assert_eq!(controller.borrow().state.current_node_id(), line[1]);
    drag(Square::A7, Square::A6);
    assert_eq!(window.get_retry_card(), card);
    assert_eq!(on_board(Square::E5), (true, true));
    assert!(!window.get_drag_active());

    // Space: next mistake, solution, result. The card's button does the same.
    key(" ");
    assert_eq!(window.get_retry_card().title, "Mistake 2 of 2");
    assert!(controller.borrow().preview.is_none());
    assert_eq!(on_board(Square::E5), (false, false));
    assert_eq!(controller.borrow().engine_arrows_model.row_count(), 0);
    window.invoke_retry_continued();
    assert_eq!(window.get_retry_card().solution, "2... e6");
    assert_eq!(on_board(Square::E6), (false, false));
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

/// Black's 3... Nf6?? allows Qxf7#; the note names the best move, 3... g6.
const COMPARE_GAME: &str =
    "1. e4 e5 2. Qh5 Nc6 3. Bc4 Nf6?? { [%eval #1] Blunder. g6 was best. } 4. Qxf7# 1-0";

/// A main window with an engine profile (`MultiPV` 1) whose engine is played by the test.
struct EngineRig {
    window: MainWindow,
    controller: Rc<RefCell<UiController>>,
    link: RecordingLink,
    launched: Rc<RefCell<Vec<std::sync::mpsc::Sender<luft_engine::EngineEvent>>>>,
    config_dir: PathBuf,
}

impl EngineRig {
    fn new(name: &str) -> Self {
        init_headless_slint_platform();
        let config_dir = make_temp_test_dir(name);
        let mut config = ConfigStore::in_memory(config_dir.join("config.toml"));
        config
            .upsert_engine_profile(EngineProfile {
                id: "eng".to_owned(),
                name: "Engine".to_owned(),
                path: PathBuf::from("/fake/engine"),
                uci_options: BTreeMap::from([("MultiPV".to_owned(), luft::UciOptionValue::Int(1))]),
                ..EngineProfile::default()
            })
            .expect("add engine");
        config.set_active_engine("eng").expect("set active");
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
                config,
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
        Self {
            window,
            controller,
            link,
            launched,
            config_dir,
        }
    }

    fn dispatch(&self, action: Action) {
        self.controller.borrow_mut().dispatch(&self.window, action);
    }

    fn answer(&self, uci: &str) {
        self.dispatch(Action::AnswerRetry(uci.to_owned()));
    }

    /// Passes an event of the engine launched last to the UI.
    fn event(&self, event: luft_engine::EngineEvent) {
        let tx = self.launched.borrow().last().expect("engine").clone();
        tx.send(event).expect("send");
        self.controller.borrow_mut().poll_engine(&self.window);
    }

    fn output(&self, line: &str) {
        self.event(luft_engine::EngineEvent::Line(luft_engine::parse_line(
            line,
        )));
    }

    fn ready(&self, kind: EngineKind) {
        let option =
            luft_engine::parse_line("option name MultiPV type spin default 1 min 1 max 256");
        let luft_engine::EngineLine::Option(option) = option else {
            panic!("not an option: {option:?}");
        };
        self.event(luft_engine::EngineEvent::Ready {
            identity: EngineIdentity {
                pid: 1,
                name: Some("Engine".to_owned()),
                author: None,
                kind,
                options: vec![option],
                show_hidden: kind == EngineKind::Mcts,
                skipped_options: Vec::new(),
            },
            restarts: 0,
        });
    }

    fn feedback(&self) -> String {
        self.window.get_retry_card().feedback.to_string()
    }
}

impl Drop for EngineRig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.config_dir);
    }
}

#[test]
fn headless_retry_compares_answers_with_recorded_searches() {
    const SF: &str = include_str!("../../../../tests/fixtures/uci/stockfish19_retry_compare.txt");
    const LC0: &str = include_str!("../../../../tests/fixtures/uci/lc0_v033_retry_compare.txt");

    for (transcript, kind) in [(SF, EngineKind::AlphaBeta), (LC0, EngineKind::Mcts)] {
        let rig = EngineRig::new("m195_compare");
        rig.dispatch(Action::ApplySmartPaste(COMPARE_GAME.to_owned()));
        let line = rig.controller.borrow().state.tree().main_line();

        // The engine runs on another position when the retry begins, and pauses.
        rig.dispatch(Action::SelectNode(line[1]));
        rig.dispatch(Action::ToggleAnalysis);
        rig.ready(kind);
        rig.output("info depth 9 multipv 1 score cp -20 pv e7e5");
        let pgn = rig.controller.borrow().state.tree().to_pgn();
        rig.dispatch(Action::RetryMistakes(Color::Black));
        rig.output("bestmove e7e5");
        rig.link.take();

        // The recordings: 3... Qe7 is good enough, 3... d5 loses a pawn and more.
        // Git on Windows may check them out with CRLF.
        let transcript = transcript.replace("\r\n", "\n");
        let searches: Vec<&str> = transcript.split_inclusive("ponder h5f3\n").collect();
        for (answer, search, feedback) in [
            ("d7d5", searches[1], "d5 is not good enough. Try again."),
            (
                "d8e7",
                searches[0],
                "Qe7 is good too! The best move was g6.",
            ),
        ] {
            rig.answer(answer);
            let sent = rig.link.take();
            let go = format!("go movetime 1000 searchmoves {answer} g7g6");
            assert_eq!(sent.last(), Some(&go), "{sent:?}");
            // `MultiPV` is raised once, and stays so until the next normal search.
            assert_eq!(
                sent.contains(&"setoption name MultiPV value 2".to_owned()),
                answer == "d7d5",
                "{sent:?}"
            );
            let (output, end) = search.trim_end().rsplit_once('\n').expect("bestmove");
            output.lines().for_each(|line| rig.output(line));
            assert!(rig.feedback().starts_with("Checking"), "{}", rig.feedback());
            {
                let ctrl = rig.controller.borrow();
                assert_eq!(ctrl.engine_arrows_model.row_count(), 0);
                assert_eq!(rig.window.get_analysis_rows().row_count(), 0);
                assert_eq!(rig.window.get_eval_bar().text, "");
            }
            rig.output(end);
            assert_eq!(rig.feedback(), feedback, "{kind:?}");
            assert_eq!(rig.link.take(), Vec::<String>::new(), "the engine rests");
        }
        let card = rig.window.get_retry_card();
        assert!(
            card.solution.starts_with("3... Qe7 4. "),
            "{}",
            card.solution
        );
        let shown = |rig: &EngineRig| {
            let ctrl = rig.controller.borrow();
            ctrl.preview.as_ref().map(|preview| preview.moves.clone())
        };
        assert_eq!(shown(&rig), Some(vec!["d8e7".to_owned()]));
        assert_eq!(rig.controller.borrow().engine_arrows_model.row_count(), 0);

        // Back to the old search with its old settings; nothing was kept.
        rig.dispatch(Action::StopRetry);
        assert_eq!(
            rig.link.take(),
            [
                "setoption name MultiPV value 1",
                "position startpos moves e2e4",
                "go infinite"
            ]
        );
        assert_eq!(shown(&rig), None);
        let ctrl = rig.controller.borrow();
        assert!(ctrl.analysis.get(line[5]).is_none());
        assert!(ctrl.analysis.restricted(line[5]).is_none());
        assert!(ctrl.analysis.get(line[1]).is_some());
        assert_eq!(ctrl.state.tree().to_pgn(), pgn);
        assert_eq!(rig.launched.borrow().len(), 1);
    }
}

#[test]
fn headless_retry_starts_an_engine_only_when_needed() {
    let rig = EngineRig::new("m195_cold");
    rig.dispatch(Action::ApplySmartPaste(COMPARE_GAME.to_owned()));
    let line = rig.controller.borrow().state.tree().main_line();
    let before = rig.controller.borrow().analysis.clone();

    // The best move and the mistake itself need no engine.
    rig.dispatch(Action::RetryMistakes(Color::Black));
    assert_eq!(rig.window.get_retry_card().note, "");
    rig.answer("g8f6");
    assert_eq!(rig.feedback(), "Nf6 is the move you played. Try again.");
    assert!(rig.launched.borrow().is_empty());

    // Showing the solution drops the search, and what the engine still sends is ignored.
    rig.answer("d8e7");
    assert_eq!(rig.launched.borrow().len(), 1);
    rig.ready(EngineKind::AlphaBeta);
    rig.output("info depth 9 multipv 1 score cp 20 pv g7g6");
    rig.link.take();
    rig.dispatch(Action::ToggleAnalysis);
    assert_eq!(rig.link.take(), ["stop"]);
    rig.output("info depth 9 multipv 2 score cp 20 pv d8e7");
    rig.output("bestmove d8e7");
    assert_eq!(rig.feedback(), "The best move was:");
    assert_eq!(rig.link.take(), Vec::<String>::new());

    // Afterwards everything is as before: no engine, no results of it.
    rig.dispatch(Action::StopRetry);
    {
        let ctrl = rig.controller.borrow();
        assert!(ctrl.engine.is_none() && ctrl.retry_analysis.is_none());
        assert_eq!(ctrl.analysis, before);
        assert!(!ctrl.state.analysis_enabled());
        assert!(!rig.window.get_engine_visible());
    }

    // An engine that fails while it checks: the round goes on with the known best move.
    rig.dispatch(Action::RetryMistakes(Color::Black));
    rig.answer("d8e7");
    rig.event(luft_engine::EngineEvent::Crashed {
        exit_code: Some(1),
        restarting: false,
    });
    assert_eq!(rig.feedback(), "Qe7 is not the best move. Try again.");
    assert_ne!(rig.window.get_retry_card().note, "");
    assert!(rig.window.get_status_banner_text().contains("crashed"));
    rig.answer("d8f6");
    assert_eq!(rig.feedback(), "Qf6 is not the best move. Try again.");
    assert_eq!(rig.launched.borrow().len(), 2);
    rig.answer("g7g6");
    assert_eq!(rig.feedback(), "g6 is the best move!");
    rig.dispatch(Action::StopRetry);
    assert_eq!(rig.controller.borrow().state.current_node_id(), line[0]);
}

#[test]
fn headless_retry_looks_for_an_unknown_best_move() {
    let rig = EngineRig::new("m195_unknown");
    rig.dispatch(Action::ApplySmartPaste(
        "1. e4 e5 2. Qh5 Nc6 3. Bc4 Nf6?? 4. Qxf7# 1-0".to_owned(),
    ));
    rig.dispatch(Action::RetryMistakes(Color::Black));
    rig.ready(EngineKind::AlphaBeta);
    let sent = rig.link.take();
    let go = sent.last().expect("search");
    assert!(go.starts_with("go movetime 1000 searchmoves "), "{go}");
    assert!(go.contains("g7g6") && !go.contains("g8f6"), "{go}");

    // The answer comes before the best move is known, and must not lose the search.
    rig.output("info depth 12 multipv 1 score cp 24 pv g7g6 h5f3");
    rig.answer("d8e7");
    assert_eq!(rig.feedback(), "Checking Qe7\u{2026}");
    assert_eq!(rig.link.take(), Vec::<String>::new());
    rig.output("bestmove g7g6");
    assert_eq!(
        rig.link.take().last().map(String::as_str),
        Some("go movetime 1000 searchmoves d8e7 g7g6")
    );
    rig.output("info depth 12 multipv 1 score cp 24 pv g7g6 h5f3");
    rig.output("info depth 12 multipv 2 score cp 20 pv d8e7");
    // The moves trade places, and time runs out before the second one is reported again.
    rig.output("info depth 13 multipv 1 score cp 22 pv d8e7 g1f3");
    rig.output("bestmove d8e7");
    assert_eq!(rig.feedback(), "Qe7 is good too! The best move was g6.");

    // With an engine that cannot be used, there is nothing to retry.
    rig.dispatch(Action::StopRetry);
    rig.dispatch(Action::RetryMistakes(Color::Black));
    assert!(rig.window.get_retry_active());
    rig.event(luft_engine::EngineEvent::Crashed {
        exit_code: None,
        restarting: false,
    });
    assert!(!rig.window.get_retry_active());
    assert!(rig.controller.borrow().state.retry().is_none());
}

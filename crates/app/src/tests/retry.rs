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

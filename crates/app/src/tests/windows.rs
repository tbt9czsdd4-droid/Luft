//! Window geometry, close guard, lazy secondary windows, and on-demand timers.

use super::*;

#[test]
fn headless_window_size_restores_at_startup_and_persists_on_close() {
    use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};

    struct WindowSizePlatform;
    impl slint::platform::Platform for WindowSizePlatform {
        fn create_window_adapter(
            &self,
        ) -> std::result::Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError>
        {
            let win = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
            win.set_size(slint::PhysicalSize::new(1020, 700));
            Ok(win as Rc<dyn slint::platform::WindowAdapter>)
        }
    }
    let _ = slint::platform::set_platform(Box::new(WindowSizePlatform));

    let dir = std::env::temp_dir().join(format!("luft-window-size-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create test dir");
    let cfg_path = dir.join("config.toml");

    let make_ctrl = |store: ConfigStore| {
        UiController::with_sinks(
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
        )
    };

    // 1. Default size on first launch does not create config.toml unnecessarily.
    let window = MainWindow::new().expect("headless MainWindow");
    let mut ctrl = make_ctrl(ConfigStore::load_from_path(cfg_path.clone()));
    apply_saved_window_geometry(&window, ctrl.config.config().window);
    ctrl.save_window_geometry_now(&window);
    assert!(!cfg_path.exists());

    // 2. Resizing the window and closing persists the new size to config.toml.
    window
        .window()
        .set_size(slint::LogicalSize::new(1360.0, 840.0));
    ctrl.save_window_geometry_now(&window);
    assert!(cfg_path.exists());

    // 3. Reloading config on the next launch restores 1360x840 onto MainWindow.
    let reloaded_store = ConfigStore::load_from_path(cfg_path.clone());
    let saved = reloaded_store.config().window;
    assert_eq!(
        saved,
        WindowConfig {
            width: Some(1360),
            height: Some(840),
            ..WindowConfig::default()
        }
    );
    let next_window = MainWindow::new().expect("second MainWindow");
    apply_saved_window_geometry(&next_window, saved);
    assert_eq!(next_window.get_initial_width(), 1360.0);
    assert_eq!(next_window.get_initial_height(), 840.0);
    assert_eq!(
        next_window.window().size(),
        slint::PhysicalSize::new(1360, 840)
    );

    // 4. Broken config on disk is never overwritten by closing the window.
    std::fs::write(&cfg_path, "not valid = [toml").expect("write broken config");
    let mut broken_ctrl = make_ctrl(ConfigStore::load_from_path(cfg_path.clone()));
    assert!(broken_ctrl.config.broken_file_on_disk());
    next_window
        .window()
        .set_size(slint::LogicalSize::new(1500.0, 920.0));
    broken_ctrl.save_window_geometry_now(&next_window);
    assert_eq!(
        std::fs::read_to_string(&cfg_path).expect("read broken"),
        "not valid = [toml"
    );

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn headless_close_guard_prompts_for_unsaved_changes_and_closes_every_window() {
    use slint::platform::WindowEvent;

    init_headless_slint_platform();
    let dir = make_temp_test_dir("close_guard");
    let requests = Rc::new(RefCell::new(Vec::new()));
    let events = Rc::new(RefCell::new(Vec::new()));
    let window = MainWindow::new().expect("create MainWindow");
    let secondary_windows = Rc::new(RefCell::new(SecondaryWindows::default()));
    let controller = Rc::new(RefCell::new(UiController::with_sinks(
        HashMap::new(),
        ConfigStore::load_from_path(dir.join("config.toml")),
        Box::new(RecordingClipboard::default()),
        Box::new(RecordingFileIo {
            requests: Rc::clone(&requests),
            events: Rc::clone(&events),
        }),
    )));
    controller
        .borrow_mut()
        .attach_secondary_windows(Rc::downgrade(&secondary_windows));
    wire_ui_callbacks(&window, Rc::clone(&controller));
    wire_main_window_close(&window, Rc::clone(&controller));
    controller.borrow_mut().sync_all(&window);
    let show = || {
        window.show().expect("show MainWindow");
        window
            .window()
            .dispatch_event(WindowEvent::WindowActiveChanged(true));
    };
    let request_close = || window.window().dispatch_event(WindowEvent::CloseRequested);
    let press = |key: SlintKey| {
        for event in [
            WindowEvent::KeyPressed { text: key.into() },
            WindowEvent::KeyReleased { text: key.into() },
        ] {
            window.window().dispatch_event(event);
        }
    };
    let play = |san: &str| {
        controller
            .borrow_mut()
            .dispatch(&window, Action::PlaySanMove(san.to_owned()));
    };
    let finish = |event: FileIoEvent| {
        events.borrow_mut().push(event);
        controller.borrow_mut().poll_file_io(&window);
    };
    let submitted_token = || match requests.borrow().last() {
        Some(FileIoRequest::SavePgnDialog { token, .. }) => *token,
        other => panic!("expected a Save As request, got {other:?}"),
    };

    // Nothing unsaved: closes at once, together with the secondary windows.
    show();
    controller
        .borrow_mut()
        .dispatch(&window, Action::OpenPreferences);
    let pref = secondary_windows
        .borrow()
        .preferences
        .as_ref()
        .expect("PreferencesWindow created")
        .clone_strong();
    assert!(window.window().is_visible() && pref.window().is_visible());
    request_close();
    assert!(!window.window().is_visible() && !pref.window().is_visible());

    // By default unsaved changes are not asked about.
    show();
    play("e4");
    assert!(!pref.get_confirm_unsaved());
    request_close();
    assert!(!window.get_close_prompt_open() && !window.window().is_visible());

    // Turning the setting on persists it. Unsaved move: the prompt opens and takes the keyboard,
    // even from the comment field.
    show();
    pref.invoke_confirm_unsaved_toggled(true);
    assert!(pref.get_confirm_unsaved());
    assert!(controller.borrow().config.config().general.confirm_unsaved);
    window.invoke_focus_comment_editor();
    request_close();
    assert!(window.window().is_visible());
    assert!(window.get_close_prompt_open());
    assert_eq!(window.get_close_prompt_primary_label().as_str(), "Save");
    assert_eq!(
        window.get_close_prompt_message().as_str(),
        "This game has unsaved changes."
    );
    press(SlintKey::LeftArrow);
    assert_ne!(
        controller.borrow().state.current_node_id(),
        controller.borrow().state.tree().root(),
        "shortcuts are blocked while the prompt is open"
    );
    press(SlintKey::Escape);
    assert!(!window.get_close_prompt_open() && window.window().is_visible());

    // Enter saves; dismissing the Save As dialog or a failed write keeps the window open.
    for outcome in [
        FileIoEvent::Cancelled,
        FileIoEvent::Failed("disk full".to_owned()),
    ] {
        request_close();
        press(SlintKey::Return);
        assert!(window.get_close_prompt_open());
        assert_eq!(window.get_close_prompt_primary_label().as_str(), "");
        assert_eq!(
            window.get_close_prompt_message().as_str(),
            "Luft closes once this game is saved."
        );
        finish(outcome);
        assert!(!window.get_close_prompt_open() && window.window().is_visible());
    }
    assert_eq!(requests.borrow().len(), 2);

    // A successful save closes.
    request_close();
    window.invoke_close_prompt_primary();
    finish(FileIoEvent::Saved {
        path: dir.join("game.pgn"),
        token: submitted_token(),
    });
    assert!(!window.get_close_prompt_open() && !window.window().is_visible());

    // A replaced unsaved game is offered back; discarding closes without saving.
    show();
    play("e5");
    controller.borrow_mut().dispatch(&window, Action::NewGame);
    request_close();
    assert_eq!(window.get_close_prompt_primary_label().as_str(), "Go Back");
    assert!(
        window
            .get_close_prompt_message()
            .contains("“game.pgn” has unsaved changes")
    );
    press(SlintKey::Return);
    assert!(!window.get_close_prompt_open() && window.window().is_visible());
    assert_eq!(window.get_window_title().as_str(), "Luft — game.pgn*");
    request_close();
    window.invoke_close_prompt_discarded();
    assert!(!window.window().is_visible());
    assert_eq!(requests.borrow().len(), 3, "discarding must not save");

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn headless_closing_during_a_save_waits_until_the_file_is_written() {
    use slint::platform::WindowEvent;

    init_headless_slint_platform();
    let dir = make_temp_test_dir("close_during_save");
    let path = dir.join("game.pgn");
    std::fs::write(&path, "1. e4 *").expect("seed game");
    let window = MainWindow::new().expect("create MainWindow");
    let controller = Rc::new(RefCell::new(UiController::with_sinks(
        HashMap::new(),
        ConfigStore::load_from_path(dir.join("config.toml")),
        Box::new(RecordingClipboard::default()),
        Box::new(luft::FileIoWorker::new()),
    )));
    wire_ui_callbacks(&window, Rc::clone(&controller));
    wire_main_window_close(&window, Rc::clone(&controller));
    controller.borrow_mut().sync_all(&window);
    window.show().expect("show MainWindow");

    let dispatch = |action| controller.borrow_mut().dispatch(&window, action);
    let games = luft_core::parse_pgn_games("1. e4 *").expect("parse");
    dispatch(Action::PgnFileLoaded {
        path: path.clone(),
        games,
        skipped: None,
    });
    dispatch(Action::PlaySanMove("e4".to_owned()));
    dispatch(Action::PlaySanMove("e5".to_owned()));
    dispatch(Action::SavePgn);
    window.window().dispatch_event(WindowEvent::CloseRequested);
    assert!(
        window.window().is_visible(),
        "closing now would lose the save"
    );

    let deadline = Instant::now() + Duration::from_secs(10);
    while window.window().is_visible() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
        controller.borrow_mut().poll_file_io(&window);
    }
    assert!(!window.window().is_visible(), "closes once saved");
    let saved = std::fs::read_to_string(&path).expect("read game");
    assert!(saved.contains("e5"), "{saved}");

    controller.borrow_mut().stop_all_timers();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn headless_secondary_windows_are_created_lazily_and_wired_on_first_open() {
    init_headless_slint_platform();
    let dir = make_temp_test_dir("lazy_secondary_windows");
    let cfg_store = ConfigStore::load_from_path(dir.join("config.toml"));
    let window = MainWindow::new().expect("create MainWindow");
    let secondary_windows = Rc::new(RefCell::new(SecondaryWindows::default()));
    let controller = Rc::new(RefCell::new(UiController::with_sinks(
        HashMap::new(),
        cfg_store,
        Box::new(RecordingClipboard::default()),
        Box::new(RecordingFileIo {
            requests: Rc::new(RefCell::new(Vec::new())),
            events: Rc::new(RefCell::new(Vec::new())),
        }),
    )));
    controller
        .borrow_mut()
        .attach_secondary_windows(Rc::downgrade(&secondary_windows));
    wire_ui_callbacks(&window, Rc::clone(&controller));
    wire_main_window_close(&window, Rc::clone(&controller));
    controller.borrow_mut().sync_all(&window);

    // Startup creates zero secondary windows and starts zero idle timers.
    assert!(secondary_windows.borrow().preferences.is_none());
    assert!(secondary_windows.borrow().engine_log.is_none());
    assert!(secondary_windows.borrow().board_editor.is_none());
    assert!(!controller.borrow().is_background_poll_timer_running());
    assert!(!controller.borrow().is_engine_repaint_timer_running());
    assert!(!controller.borrow().is_window_geometry_timer_running());
    assert!(!controller.borrow().is_board_animation_timer_running());

    // Opening Preferences lazily creates and wires only PreferencesWindow.
    controller
        .borrow_mut()
        .dispatch(&window, Action::OpenPreferences);
    assert!(secondary_windows.borrow().preferences.is_some());
    assert!(secondary_windows.borrow().engine_log.is_none());
    assert!(secondary_windows.borrow().board_editor.is_none());
    let pref = secondary_windows
        .borrow()
        .preferences
        .as_ref()
        .expect("PreferencesWindow created")
        .clone_strong();
    pref.invoke_score_pov_selected(1); // SideToMove
    assert_eq!(
        controller.borrow().state.general_config().score_pov,
        ScorePov::SideToMove
    );
    // Opening again reuses the existing window without panic or duplicate state.
    controller
        .borrow_mut()
        .dispatch(&window, Action::OpenPreferences);
    assert!(secondary_windows.borrow().preferences.is_some());

    // Opening Engine I/O Log lazily creates and wires only EngineLogWindow.
    controller
        .borrow_mut()
        .dispatch(&window, Action::OpenEngineIoLog);
    assert!(secondary_windows.borrow().engine_log.is_some());
    assert!(secondary_windows.borrow().board_editor.is_none());
    let log_win = secondary_windows
        .borrow()
        .engine_log
        .as_ref()
        .expect("EngineLogWindow created")
        .clone_strong();
    let before_hide_info = controller.borrow().engine_io_log.hide_info;
    log_win.invoke_hide_info_toggled();
    assert_eq!(
        controller.borrow().engine_io_log.hide_info,
        !before_hide_info
    );

    // Opening Board Editor lazily creates and wires BoardEditorWindow.
    controller
        .borrow_mut()
        .dispatch(&window, Action::OpenBoardEditor);
    assert!(secondary_windows.borrow().board_editor.is_some());
    let editor_win = secondary_windows
        .borrow()
        .board_editor
        .as_ref()
        .expect("BoardEditorWindow created")
        .clone_strong();
    editor_win.invoke_clear_board_requested();
    assert_eq!(
        controller.borrow().board_editor_state.draft().to_fen(),
        "8/8/8/8/8/8/8/8 w - - 0 1"
    );

    controller.borrow_mut().stop_all_timers();
    secondary_windows.borrow_mut().clear();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn headless_background_and_geometry_timers_run_strictly_on_demand() {
    struct TrackingFileIo {
        in_flight: Rc<RefCell<usize>>,
        events: Rc<RefCell<Vec<FileIoEvent>>>,
    }

    impl FileIoSink for TrackingFileIo {
        fn submit(&mut self, _request: FileIoRequest) {
            *self.in_flight.borrow_mut() += 1;
        }

        fn drain_events(&mut self) -> Vec<FileIoEvent> {
            let drained = std::mem::take(&mut *self.events.borrow_mut());
            let mut count = self.in_flight.borrow_mut();
            *count = count.saturating_sub(drained.len());
            drained
        }

        fn has_pending_work(&self) -> bool {
            *self.in_flight.borrow() > 0 || !self.events.borrow().is_empty()
        }
    }

    init_headless_slint_platform();
    let dir = make_temp_test_dir("on_demand_background_timers");
    let cfg_store = ConfigStore::load_from_path(dir.join("config.toml"));
    let file_in_flight = Rc::new(RefCell::new(0usize));
    let file_events = Rc::new(RefCell::new(Vec::new()));
    let link_requests = Rc::new(RefCell::new(Vec::new()));
    let link_events = Rc::new(RefCell::new(Vec::new()));
    let vision_requests = Rc::new(RefCell::new(Vec::new()));
    let vision_events = Rc::new(RefCell::new(Vec::new()));
    let vision_cancelled = Rc::new(RefCell::new(0usize));

    let window = MainWindow::new().expect("create MainWindow");
    let controller = Rc::new(RefCell::new(
        UiController::with_sinks(
            HashMap::new(),
            cfg_store,
            Box::new(RecordingClipboard::default()),
            Box::new(TrackingFileIo {
                in_flight: Rc::clone(&file_in_flight),
                events: Rc::clone(&file_events),
            }),
        )
        .with_link_import(Box::new(RecordingLinkImport::new(
            Rc::clone(&link_requests),
            Rc::clone(&link_events),
        )))
        .with_vision(Box::new(RecordingVision::new(
            Rc::clone(&vision_requests),
            Rc::clone(&vision_events),
            Rc::clone(&vision_cancelled),
        ))),
    ));
    wire_ui_callbacks(&window, Rc::clone(&controller));
    controller.borrow_mut().sync_all(&window);

    // Idle at startup: zero timers running.
    assert!(!controller.borrow().is_background_poll_timer_running());
    assert!(!controller.borrow().is_engine_repaint_timer_running());
    assert!(!controller.borrow().is_window_geometry_timer_running());
    assert!(!controller.borrow().is_board_animation_timer_running());

    // 1. File I/O wakes the background poll timer and stops it once drained.
    controller.borrow_mut().dispatch(&window, Action::OpenPgn);
    assert!(controller.borrow().is_background_poll_timer_running());
    file_events.borrow_mut().push(FileIoEvent::Cancelled);
    controller.borrow_mut().poll_background(&window);
    assert!(!controller.borrow().is_background_poll_timer_running());

    // 2. Link import wakes the background poll timer and stops it on cancellation.
    controller.borrow_mut().dispatch(
        &window,
        Action::ImportLink("https://lichess.org/abcdefgh".to_owned()),
    );
    assert!(controller.borrow().is_background_poll_timer_running());
    controller
        .borrow_mut()
        .dispatch(&window, Action::CancelLinkImport);
    assert!(!controller.borrow().is_background_poll_timer_running());

    // 3. Vision recognition wakes the background poll timer and stops it on cancellation.
    controller
        .borrow_mut()
        .dispatch(&window, Action::RecognizeImageFile(dir.join("diagram.png")));
    assert!(controller.borrow().is_background_poll_timer_running());
    controller
        .borrow_mut()
        .dispatch(&window, Action::CancelImageRecognition);
    assert!(!controller.borrow().is_background_poll_timer_running());

    // 4. Window resize schedules a one-shot debounce timer and stops after flushing.
    window
        .window()
        .set_size(slint::LogicalSize::new(1180.0, 760.0));
    window.invoke_window_geometry_changed();
    assert!(controller.borrow().is_window_geometry_timer_running());
    controller
        .borrow_mut()
        .flush_window_geometry_debounce(&window);
    assert!(!controller.borrow().is_window_geometry_timer_running());
    let saved = controller.borrow().config.config().window;
    assert_eq!(saved.width, Some(1180));
    assert_eq!(saved.height, Some(760));

    controller.borrow_mut().stop_all_timers();
    let _ = std::fs::remove_dir_all(dir);
}

/// Runs pending `changed` callbacks, including those triggered by other ones.
fn settle() {
    for _ in 0..3 {
        slint::platform::update_timers_and_animations();
    }
}

#[test]
fn headless_side_panel_divider_drags_clamps_persists_and_resets() {
    use slint::LogicalPosition;
    use slint::platform::{PointerEventButton, WindowEvent};

    init_headless_slint_platform();
    let dir = make_temp_test_dir("side_panel");
    let cfg_path = dir.join("config.toml");
    let window = MainWindow::new().expect("create MainWindow");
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
    apply_saved_window_geometry(&window, WindowConfig::default());
    controller.borrow_mut().sync_all(&window);
    window.show().expect("show");
    let resize = |width: f32, height: f32| {
        let size = slint::LogicalSize::new(width, height);
        window.window().set_size(size);
        window
            .window()
            .dispatch_event(WindowEvent::Resized { size });
        settle();
    };
    resize(1400.0, 800.0);

    // Automatic width: 31 % of the window, at most 340 px, and nothing is stored.
    assert_eq!(window.get_panel_width(), 340.0);
    assert_eq!(controller.borrow().pv_move_limit, 12);

    let button = PointerEventButton::Left;
    let at = |x: f32| LogicalPosition::new(x, 400.0);
    let send = |event: WindowEvent| {
        window.window().dispatch_event(event);
        settle();
    };
    let drag = |from: f32, to: f32| {
        send(WindowEvent::PointerMoved { position: at(from) });
        send(WindowEvent::PointerPressed {
            position: at(from),
            button,
        });
        // Several steps, because the divider moves along with the pointer.
        for step in 1_u8..=4 {
            let x = from + (to - from) * f32::from(step) / 4.0;
            send(WindowEvent::PointerMoved { position: at(x) });
        }
        send(WindowEvent::PointerReleased {
            position: at(to),
            button,
        });
    };

    // The middle of the 8 px gap left of the panel; there is another one right of it.
    let divider = |panel_width: f32| 1400.0 - 8.0 - panel_width - 4.0;

    // A click without a drag keeps the automatic width.
    drag(divider(340.0), divider(340.0));
    assert_eq!(window.get_custom_panel_width(), 0.0);
    std::thread::sleep(Duration::from_millis(600));

    // Dragging left widens the panel by the same distance and shows longer lines.
    drag(divider(340.0), divider(640.0));
    assert_eq!(window.get_panel_width(), 640.0);
    assert_eq!(controller.borrow().pv_move_limit, 18);
    assert!(controller.borrow().is_window_geometry_timer_running());
    controller
        .borrow_mut()
        .flush_window_geometry_debounce(&window);
    let saved = std::fs::read_to_string(&cfg_path).expect("config saved");
    assert!(saved.contains("panel_width = 640"), "{saved}");

    // A narrow window limits the panel only while it is narrow.
    resize(800.0, 700.0);
    let limited = window.get_panel_width();
    assert!((260.0..480.0).contains(&limited), "{limited}");
    assert_eq!(window.get_custom_panel_width(), 640.0);
    resize(1400.0, 800.0);
    assert_eq!(window.get_panel_width(), 640.0);

    // Both ends are limited: the board keeps at least 320 px, the panel 260 px.
    drag(divider(640.0), 5.0);
    let widest = window.get_panel_width();
    assert!((900.0..=1048.0).contains(&widest), "{widest}");
    drag(divider(widest), 1390.0);
    assert_eq!(window.get_panel_width(), 260.0);

    // The next launch restores the saved width.
    let geometry = WindowConfig {
        panel_width: Some(500),
        ..WindowConfig::default()
    };
    let next = MainWindow::new().expect("second MainWindow");
    apply_saved_window_geometry(&next, geometry);
    assert_eq!(next.get_custom_panel_width(), 500.0);

    // A double-click returns to the automatic width and removes the key.
    std::thread::sleep(Duration::from_millis(600));
    drag(divider(260.0), divider(260.0));
    drag(divider(260.0), divider(260.0));
    assert_eq!(window.get_custom_panel_width(), 0.0);
    assert_eq!(window.get_panel_width(), 340.0);
    controller.borrow_mut().save_window_geometry_now(&window);
    let saved = std::fs::read_to_string(&cfg_path).expect("config saved");
    assert!(!saved.contains("panel_width"), "{saved}");

    controller.borrow_mut().stop_all_timers();
    let _ = std::fs::remove_dir_all(dir);
}

/// Gives a shown window this size.
fn resize(window: &MainWindow, width: f32, height: f32) {
    let size = slint::LogicalSize::new(width, height);
    window.window().set_size(size);
    window
        .window()
        .dispatch_event(slint::platform::WindowEvent::Resized { size });
    settle();
}

/// Opens the window the way the next start does, with the configuration saved in `config_dir`.
fn restarted_window(config_dir: &Path) -> MainWindow {
    let store = ConfigStore::load_from_path(config_dir.join("config.toml"));
    let window = MainWindow::new().expect("next MainWindow");
    apply_saved_window_geometry(&window, store.config().window);
    window
}

/// `count` moves for each side, all with an evaluation, which brings the graph and the report.
fn evaluated_game(count: usize) -> String {
    let moves: String = (1..=count)
        .map(|n| {
            let (white, black) = if n % 2 == 1 {
                ("Nf3", "Nf6")
            } else {
                ("Ng1", "Ng8")
            };
            format!("{n}. {white} {{ [%eval 0.3] }} {black} {{ [%eval 0.3] }} ")
        })
        .collect();
    format!("{moves}*")
}

/// Height of a move in the running text.
const MOVE_HEIGHT: u32 = 23;

/// Pixels in a picture of the window, including the last row and column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PixelBox {
    left: u32,
    top: u32,
    right: u32,
    bottom: u32,
}

impl PixelBox {
    fn height(&self) -> u32 {
        self.bottom - self.top + 1
    }

    fn contains(&self, x: u32, y: u32) -> bool {
        (self.left..=self.right).contains(&x) && (self.top..=self.bottom).contains(&y)
    }

    fn center(&self) -> slint::LogicalPosition {
        let middle = |a: u32, b: u32| (a + b) as f32 / 2.0;
        slint::LogicalPosition::new(middle(self.left, self.right), middle(self.top, self.bottom))
    }
}

/// The card below the board in the Nibbler layout, as painted.
struct LowerCard {
    picture: slint::SharedPixelBuffer<slint::Rgba8Pixel>,
    top: u32,
}

impl LowerCard {
    /// Paints the window like the event loop: `changed` callbacks run before and after.
    fn paint(window: &MainWindow) -> Self {
        settle();
        window.window().take_snapshot().expect("repaint");
        settle();
        let picture = window.window().take_snapshot().expect("repaint");
        let top = picture.height() - 8 - window.get_bottom_height() as u32;
        Self { picture, top }
    }

    fn pixels(&self) -> impl Iterator<Item = (u32, u32, slint::Rgba8Pixel)> + '_ {
        rows_of(&self.picture, self.top)
    }

    /// The current move: nothing else in the card has the colour behind it.
    fn current_move(&self) -> Option<PixelBox> {
        box_of(self.pixels(), 0x25_63_eb)
    }

    fn has_graph(&self) -> bool {
        box_of(self.pixels(), GRAPH_PLOT).is_some()
    }

    /// The box around all pixels of this colour beside the board, from this row of the window on and
    /// in the first `width` pixels of the side panel's rows.
    fn side_panel_box(
        &self,
        window: &MainWindow,
        colour: u32,
        from: u32,
        width: u32,
    ) -> Option<PixelBox> {
        let left = self.picture.width() - 8 - window.get_panel_width() as u32;
        let columns = left..left.saturating_add(width);
        let panel = rows_of(&self.picture, from)
            .filter(|(x, y, _)| columns.contains(x) && *y < self.top - 8);
        box_of(panel, colour)
    }

    fn graph_place(&self, window: &MainWindow) -> Option<GraphPlace> {
        let beside = self.side_panel_box(window, GRAPH_PLOT, 0, u32::MAX);
        let above = box_of(self.pixels(), GRAPH_PLOT);
        assert!(beside.is_none() || above.is_none(), "shown twice");
        beside
            .map(GraphPlace::BesideBoard)
            .or(above.map(GraphPlace::AboveMoves))
    }
}

/// All pixels from this row on.
fn rows_of(
    picture: &slint::SharedPixelBuffer<slint::Rgba8Pixel>,
    from: u32,
) -> impl Iterator<Item = (u32, u32, slint::Rgba8Pixel)> + '_ {
    let rows = picture.as_slice().chunks(picture.width() as usize);
    (0_u32..)
        .zip(rows)
        .skip(from as usize)
        .flat_map(|(y, row)| (0_u32..).zip(row).map(move |(x, pixel)| (x, y, *pixel)))
}

/// The smallest box around all pixels of this colour (0xRRGGBB).
fn box_of(
    pixels: impl Iterator<Item = (u32, u32, slint::Rgba8Pixel)>,
    colour: u32,
) -> Option<PixelBox> {
    let [_, r, g, b] = colour.to_be_bytes();
    let colour = slint::Rgba8Pixel::new(r, g, b, 0xff);
    pixels.filter(|(_, _, pixel)| *pixel == colour).fold(
        None,
        |found: Option<PixelBox>, (x, y, _)| {
            Some(found.map_or(
                PixelBox {
                    left: x,
                    top: y,
                    right: x,
                    bottom: y,
                },
                |b| PixelBox {
                    left: b.left.min(x),
                    top: b.top.min(y),
                    right: b.right.max(x),
                    bottom: b.bottom.max(y),
                },
            ))
        },
    )
}

/// The box around all pixels of this colour in the side panel of the Nibbler layout, or in the
/// first `width` pixels of its rows.
fn side_panel_box(window: &MainWindow, colour: u32, width: u32) -> Option<PixelBox> {
    LowerCard::paint(window).side_panel_box(window, colour, 0, width)
}

/// Where the graph is in the Nibbler layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GraphPlace {
    BesideBoard(PixelBox),
    AboveMoves(PixelBox),
}

/// The comment field, found by its border while it has the focus.
fn comment_field(window: &MainWindow) -> PixelBox {
    window.invoke_focus_comment_editor();
    let card = LowerCard::paint(window);
    window.invoke_focus_main_keys();
    // The cursor of a graph above it has the same colour.
    let from = match card.graph_place(window) {
        Some(GraphPlace::BesideBoard(plot)) => plot.bottom + 1,
        _ => 0,
    };
    card.side_panel_box(window, FOCUSED_FIELD_BORDER, from, FIELD_EDGE)
        .expect("the comment field")
}

/// Checks that the buttons for stepping are at the edge of the side panel and not pushed under the
/// lower card, and that the comment field above them is not squeezed.
fn assert_buttons_in_view(window: &MainWindow, case: &str) {
    let field = comment_field(window);
    let card = window.window().size().height - 8 - window.get_bottom_height() as u32;
    assert_eq!(card - field.bottom, 8 + 1 + 62 + 8 + 1, "{case}");
    assert!(field.height() >= 30, "{case}: {field:?}");
}

/// The Nibbler layout with everything that takes height beside the board: report, graph, engine
/// line, threat, and move filter. The message is set by the test, because each action clears it.
fn crowded_nibbler_panel(name: &str) -> EngineRig {
    let rig = EngineRig::new(name);
    let window = &rig.window;
    window.show().expect("show");
    window.invoke_menu_action("layout-nibbler".into());
    rig.dispatch(Action::UpdatePreference(PreferenceUpdate::OpeningName {
        show: false,
        position: None,
    }));
    rig.dispatch(Action::ApplySmartPaste(
        "1. e4 { [%eval 0.3] } f6? { [%eval 1.5] } (1... e5) \
         2. a4? { [%eval 0.1] } (2. d4) e5 { [%eval 0.2] } *"
            .to_owned(),
    ));
    rig.dispatch(Action::FirstMove);
    rig.dispatch(Action::NextMove);
    assert!(window.get_report_visible() && window.get_eval_graph().visible);
    rig.dispatch(Action::ToggleAnalysis);
    rig.ready(EngineKind::AlphaBeta);
    rig.output("info depth 9 multipv 1 score cp 0 pv e7e5 d2d4");
    rig.dispatch(Action::ExcludeTopSearchMove);
    rig.dispatch(Action::ToggleThreat);
    rig
}

/// Presses and releases the left button at this place.
fn click(window: &MainWindow, x: u32, y: u32) {
    use slint::platform::{PointerEventButton, WindowEvent};

    let position = slint::LogicalPosition::new(x as f32, y as f32);
    let button = PointerEventButton::Left;
    let window = window.window();
    window.dispatch_event(WindowEvent::PointerMoved { position });
    window.dispatch_event(WindowEvent::PointerPressed { position, button });
    window.dispatch_event(WindowEvent::PointerReleased { position, button });
    settle();
}

#[test]
fn headless_the_layout_key_switches_both_ways_but_not_while_typing() {
    use slint::platform::WindowEvent;

    let rig = EngineRig::new("layout_key");
    let window = &rig.window;
    window.show().expect("show");
    window.invoke_focus_main_keys();
    let press_l = || {
        let text = SharedString::from("l");
        let window = window.window();
        window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        window.dispatch_event(WindowEvent::KeyReleased { text });
        settle();
    };
    let file = rig.config_dir.join("config.toml");
    let saved = || std::fs::read_to_string(&file).expect("read saved config");
    // The menu shows the key beside the layout that it switches to.
    let assert_layout = |nibbler: bool| {
        assert_eq!(window.get_nibbler_layout(), nibbler);
        let (shown, other) = match nibbler {
            true => ("layout-nibbler", "layout-classic"),
            false => ("layout-classic", "layout-nibbler"),
        };
        assert_eq!(menu_row(window, shown).shortcut, slint::Keys::default());
        assert_eq!(menu_row(window, other).shortcut.to_string(), "L");
        assert!(menu_row(window, shown).checked && !menu_row(window, other).checked);
    };

    assert_layout(false);
    for nibbler in [true, false, true] {
        press_l();
        assert_layout(nibbler);
        assert_eq!(saved().contains("layout = \"nibbler\""), nibbler);
    }

    rig.dispatch(Action::ApplySmartPaste("1. e4 *".to_owned()));
    rig.dispatch(Action::LastMove);
    window.invoke_focus_comment_editor();
    press_l();
    assert_layout(true);
    assert_eq!(window.get_comment_text(), "l");

    // It still works both ways when the config cannot be saved.
    window.invoke_focus_main_keys();
    std::fs::remove_file(&file).expect("remove the config");
    std::fs::create_dir(&file).expect("a folder in its place");
    for nibbler in [false, true, false] {
        press_l();
        assert_eq!(window.get_nibbler_layout(), nibbler);
        assert!(!window.get_status_banner_text().is_empty());
    }
    rig.controller.borrow_mut().stop_all_timers();
}

#[test]
fn headless_running_text_shows_the_current_move_and_takes_clicks() {
    use slint::platform::{PointerEventButton, WindowEvent};

    let rig = EngineRig::new("running_text");
    let window = &rig.window;
    window.show().expect("show");
    resize(window, 560.0, 480.0);
    window.invoke_menu_action("layout-nibbler".into());
    // The opening names are read in the background, so this test sets one itself.
    rig.dispatch(Action::UpdatePreference(PreferenceUpdate::OpeningName {
        show: false,
        position: None,
    }));
    let moves: String = (2..=60)
        .map(|n| match n % 4 {
            0 => format!("{n}. Nf3 Nh6 ({n}... Na6 {}. Ng1) ", n + 1),
            1 | 3 => format!("{n}. Ng1 Ng8 "),
            _ => format!("{n}. Nf3 Nh6 "),
        })
        .collect();
    rig.dispatch(Action::ApplySmartPaste(format!(
        "1. e4 f6? {{ Mistake. e5 was best. }} (1... e5) {moves}*"
    )));
    let current = || rig.controller.borrow().state.current_node_id();
    let assert_in_view = |when: &str| -> PixelBox {
        let shown = LowerCard::paint(window).current_move();
        let shown = shown.unwrap_or_else(|| panic!("{when}: out of view"));
        assert_eq!(shown.height(), MOVE_HEIGHT, "{when}");
        shown
    };

    // Only the list of the displayed layout is filled.
    let count = rig.controller.borrow().state.tree().len() - 1;
    assert_eq!(window.get_running_moves().row_count(), count);
    assert_eq!(window.get_move_rows().row_count(), 0);

    rig.dispatch(Action::FirstMove);
    let start = LowerCard::paint(window);
    assert_eq!(start.current_move(), None);
    assert_eq!(window.get_move_list_scroll_y(), 0.0);
    rig.dispatch(Action::NextMove);
    let first = assert_in_view("first move");
    let first_node = current();
    // Being the current move leaves the text around it where it is, also in a variation.
    let assert_text_stays = |shown: PixelBox| {
        let now = LowerCard::paint(window);
        let changed = start.pixels().zip(now.pixels());
        let changed = changed.filter(|((x, y, a), (_, _, b))| a != b && !shown.contains(*x, *y));
        assert_eq!(changed.count(), 0, "{shown:?}");
    };
    assert_text_stays(first);
    rig.dispatch(Action::NextMove);
    let second = assert_in_view("second move");
    assert!(second.left > first.right && second.top == first.top);
    assert_text_stays(second);
    rig.dispatch(Action::NextVariation);
    let variation = assert_in_view("variation");
    assert!(variation.left > second.right);
    assert_text_stays(variation);
    rig.dispatch(Action::PrevVariation);

    // Line by line down and up again.
    window.set_custom_bottom_height(110.0);
    for step in 0..40 {
        rig.dispatch(Action::NextMove);
        assert_in_view(&format!("step {step}"));
    }
    assert!(window.get_move_list_scroll_y() < 0.0);
    for step in 0..40 {
        rig.dispatch(Action::PrevMove);
        assert_in_view(&format!("step {step} back"));
    }
    assert_eq!(window.get_move_list_scroll_y(), 0.0);
    window.set_custom_bottom_height(0.0);
    rig.dispatch(Action::LastMove);
    let last = assert_in_view("last move");
    let bottom = window.get_move_list_scroll_y();

    // The opening name appears a moment later, and the area gets lower or narrower.
    for below in [false, true] {
        window.set_opening_below_moves(below);
        window.set_opening_name("Some Opening".into());
        assert_in_view("opening name");
        window.set_opening_name("".into());
        assert_in_view("no opening name");
    }
    window.set_custom_bottom_height(110.0);
    assert_in_view("lowest area");
    assert!(window.get_move_list_scroll_y() < bottom);
    resize(window, 460.0, 480.0);
    assert_in_view("narrower window");
    resize(window, 900.0, 480.0);
    assert_in_view("wider window");
    window.set_custom_bottom_height(0.0);
    resize(window, 560.0, 480.0);
    assert_in_view("as before");

    // A text that was scrolled to other moves stays there, also after a retry session.
    let wheel = |delta_y: f32| {
        window
            .window()
            .dispatch_event(WindowEvent::PointerScrolled {
                position: last.center(),
                delta_x: 0.0,
                delta_y,
            });
    };
    wheel(5000.0);
    assert_eq!(LowerCard::paint(window).current_move(), None);
    assert_eq!(window.get_move_list_scroll_y(), 0.0);
    window.set_custom_bottom_height(110.0);
    assert_eq!(LowerCard::paint(window).current_move(), None);
    window.set_custom_bottom_height(0.0);
    LowerCard::paint(window);
    rig.dispatch(Action::RetryMistakes(Color::Black));
    LowerCard::paint(window);
    assert!(window.get_retry_active());
    rig.dispatch(Action::StopRetry);
    assert_eq!(LowerCard::paint(window).current_move(), None);
    assert_eq!(window.get_move_list_scroll_y(), 0.0);

    // A click selects a move without scrolling; a right click opens its menu.
    let press = |position, button| {
        let window = window.window();
        window.dispatch_event(WindowEvent::PointerMoved { position });
        window.dispatch_event(WindowEvent::PointerPressed { position, button });
        window.dispatch_event(WindowEvent::PointerReleased { position, button });
    };
    press(second.center(), PointerEventButton::Right);
    let second_node = i32::try_from(current().raw()).expect("small id");
    assert_ne!(window.get_context_menu_node_id(), -1);
    assert_ne!(window.get_context_menu_node_id(), second_node);
    window.window().dispatch_event(WindowEvent::KeyPressed {
        text: SlintKey::Escape.into(),
    });
    settle();
    press(first.center(), PointerEventButton::Left);
    assert_eq!(current(), first_node);
    assert_eq!(assert_in_view("clicked"), first);

    // Every change of the game shows its move, and a sign or a comment can make the text longer.
    wheel(-5000.0);
    assert_eq!(LowerCard::paint(window).current_move(), None);
    rig.dispatch(Action::SetMoveNag(Some(luft_core::Nag::GOOD)));
    let wider = assert_in_view("sign");
    assert!(wider.right > first.right);
    rig.dispatch(Action::SetComment("Best by test".to_owned()));
    assert!(assert_in_view("comment").right > wider.right);
    rig.dispatch(Action::PlaySanMove("d5".to_owned()));
    assert_in_view("new variation");
    let running = window.get_running_moves();
    let new_move = running.iter().find(|m| m.text == "1... d5");
    let new_move = new_move.expect("the new variation");
    assert_eq!((new_move.opening.as_str(), new_move.is_main), ("(", false));

    // The Classic layout gets its rows back, also when it is chosen during a retry session. The
    // other layout was scrolled differently, so that position does not come back.
    rig.dispatch(Action::FirstMove);
    LowerCard::paint(window);
    rig.dispatch(Action::RetryMistakes(Color::Black));
    window.invoke_menu_action("layout-classic".into());
    LowerCard::paint(window);
    rig.dispatch(Action::StopRetry);
    LowerCard::paint(window);
    rig.dispatch(Action::LastMove);
    LowerCard::paint(window);
    assert_eq!(window.get_running_moves().row_count(), 0);
    let view = project_move_list(&rig.controller.borrow().state);
    assert_eq!(window.get_move_rows().row_count(), view.rows.len());
    let classic_scroll = window.get_move_list_scroll_y();
    assert!(classic_scroll < -500.0, "{classic_scroll}");
    rig.dispatch(Action::RetryMistakes(Color::Black));
    window.invoke_menu_action("layout-nibbler".into());
    LowerCard::paint(window);
    rig.dispatch(Action::StopRetry);
    assert_in_view("Nibbler chosen during a retry session");
    let nibbler_scroll = window.get_move_list_scroll_y();
    rig.dispatch(Action::RetryMistakes(Color::Black));
    window.invoke_menu_action("layout-classic".into());
    LowerCard::paint(window);
    rig.dispatch(Action::StopRetry);
    LowerCard::paint(window);
    let scroll = window.get_move_list_scroll_y();
    assert!(scroll < nibbler_scroll, "{scroll} {nibbler_scroll}");
    let (y, height) = view.active_scroll_target();
    window.invoke_ensure_move_visible(y, height);
    assert_eq!(window.get_move_list_scroll_y(), scroll);
    rig.controller.borrow_mut().stop_all_timers();
}

#[test]
fn headless_window_layout_switches_at_once_and_keeps_the_game_and_the_comment() {
    use slint::platform::WindowEvent;

    let rig = EngineRig::new("window_layout");
    let window = &rig.window;
    let pref = PreferencesWindow::new().expect("PreferencesWindow");
    wire_preferences_callbacks(window, &pref, Rc::clone(&rig.controller));
    window.show().expect("show");
    resize(window, 1400.0, 800.0);
    window.set_custom_panel_width(500.0);

    // Like the event loop: `changed` callbacks run before and while the window is laid out.
    let repaint = || {
        settle();
        window.window().take_snapshot().expect("repaint");
        settle();
    };
    let config =
        || std::fs::read_to_string(rig.config_dir.join("config.toml")).expect("read saved config");
    // Asking for the current move again scrolls only if it is out of view.
    let assert_in_view = |when: &str| {
        let before = window.get_move_list_scroll_y();
        assert!(before < 0.0, "{when}: the list is long enough to scroll");
        if window.get_nibbler_layout() {
            let shown = LowerCard::paint(window).current_move();
            assert_eq!(shown.map(|b| b.height()), Some(MOVE_HEIGHT), "{when}");
            return;
        }
        let (y, height) = project_move_list(&rig.controller.borrow().state).active_scroll_target();
        window.invoke_ensure_move_visible(y, height);
        assert_eq!(window.get_move_list_scroll_y(), before, "{when}");
    };
    let shown = || {
        let controller = rig.controller.borrow();
        let node = controller.state.current_node_id();
        (
            node,
            controller.state.tree().len(),
            window.get_comment_text(),
        )
    };

    // A config without the key opens the Classic layout.
    assert!(!window.get_nibbler_layout() && !config().contains("layout"));
    assert_eq!(checked_titles(window, "Layout"), ["Classic"]);
    assert_eq!(pref.get_window_layout_index(), 0);

    rig.dispatch(Action::ApplySmartPaste(evaluated_game(200)));
    rig.dispatch(Action::LastMove);
    window.invoke_focus_comment_editor();
    for letter in ["h", "a", "l", "f"] {
        let text = SharedString::from(letter);
        let window = window.window();
        window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        window.dispatch_event(WindowEvent::KeyReleased { text });
    }
    repaint();
    assert_in_view("before");
    let before = shown();
    assert_eq!(before.2, "half");
    let classic_board = window.get_board_size();
    assert_eq!(window.get_panel_width(), 500.0);

    // The View menu switches and saves at once; the panel gets the width that the board leaves.
    window.invoke_menu_action("layout-nibbler".into());
    assert!(config().contains("layout = \"nibbler\""), "{}", config());
    repaint();
    assert!(window.get_nibbler_layout() && window.get_board_size() < classic_board);
    assert!(window.get_panel_width() > 500.0);
    assert_eq!(shown(), before);
    assert_in_view("Nibbler");
    // Choosing the current layout again keeps its check mark.
    window.invoke_menu_action("layout-nibbler".into());
    assert_eq!(checked_titles(window, "Layout"), ["Nibbler"]);
    assert_eq!(pref.get_window_layout_index(), 1);

    // Saving another window size leaves the layout alone, and the next start has both.
    resize(window, 1500.0, 900.0);
    rig.controller.borrow_mut().save_window_geometry_now(window);
    let next = restarted_window(&rig.config_dir);
    assert!(next.get_nibbler_layout());
    assert_eq!(next.get_initial_width(), 1500.0);
    assert_eq!(next.get_custom_panel_width(), 500.0);
    resize(window, 1400.0, 800.0);

    // Preferences switches back, with the panel as wide as before.
    pref.invoke_window_layout_selected(0);
    repaint();
    assert!(!window.get_nibbler_layout() && !config().contains("layout"));
    assert_eq!(checked_titles(window, "Layout"), ["Classic"]);
    assert_eq!(pref.get_window_layout_index(), 0);
    assert_eq!(window.get_board_size(), classic_board);
    assert_eq!(window.get_panel_width(), 500.0);
    assert_eq!(shown(), before);
    assert_in_view("Classic again");
    assert!(!restarted_window(&rig.config_dir).get_nibbler_layout());
    rig.controller.borrow_mut().stop_all_timers();
}

/// Behind the curve of the graph; nothing else in the window has it.
const GRAPH_PLOT: u32 = 0x23_28_33;
/// Colours that only one part of the side panel has.
const FIRST_ENGINE_LINE: u32 = 0x22_29_34;
const FOCUSED_FIELD_BORDER: u32 = 0x3b_82_f6;
const RETRY_CARD_BORDER: u32 = 0x39_41_4e;
/// Reaches the left edge of the comment field, but not the dot of a running engine further right,
/// which has the same colour.
const FIELD_EDGE: u32 = 18;

#[test]
fn headless_nibbler_side_panel_shares_its_height_between_lines_and_comment() {
    let rig = EngineRig::new("nibbler_side_panel");
    let window = &rig.window;
    window.show().expect("show");
    resize(window, 1020.0, 700.0);
    assert_eq!(window.get_engine_line_rows(), 1);
    window.invoke_menu_action("layout-nibbler".into());
    settle();
    assert_eq!(window.get_engine_line_rows(), 2);
    assert_eq!(window.get_analysis_key(), "Space");
    let limit = rig.controller.borrow().pv_move_limit;
    assert!(limit > 20, "enough moves for two rows: {limit}");

    // The comment field is as high as in Classic, grows with its text up to a limit, and shrinks.
    rig.dispatch(Action::ApplySmartPaste(evaluated_game(20)));
    let field_height = |comment: &str| {
        rig.dispatch(Action::SetComment(comment.to_owned()));
        comment_field(window).height()
    };
    let sentence = "The knight goes back again, and nothing has changed on the board. ";
    assert_eq!(field_height(""), 68);
    assert_eq!(field_height(sentence), 68);
    let grown = field_height(&sentence.repeat(6));
    assert!((80..130).contains(&grown), "{grown}");
    let limited = field_height(&sentence.repeat(30));
    assert!((grown..=170).contains(&limited), "{limited}");
    assert_eq!(field_height(&sentence.repeat(60)), limited);
    assert_eq!(field_height(""), 68);

    // Eight lines with different first moves, all longer than one row.
    rig.dispatch(Action::ApplySmartPaste("1. e4 e5 *".to_owned()));
    rig.dispatch(Action::FirstMove);
    rig.dispatch(Action::ToggleAnalysis);
    rig.ready(EngineKind::AlphaBeta);
    let firsts = [
        "a2a3", "a2a4", "b2b3", "d2d3", "e2e3", "f2f3", "g2g3", "h2h3",
    ];
    for (n, first) in (1..).zip(firsts) {
        let rest = " g8f6 b1c3 f6g8 c3b1".repeat(6);
        rig.output(&format!(
            "info depth 9 multipv {n} score cp 0 pv {first}{rest}"
        ));
    }
    assert_eq!(window.get_analysis_rows().row_count(), 8);
    // Only the start position has lines. Left of the score, whose smoothed edges and those of other
    // text can have any colour.
    let first_line = || {
        rig.dispatch(Action::FirstMove);
        side_panel_box(window, FIRST_ENGINE_LINE, 6).expect("the first line")
    };
    // Moves up to the clicked one, after a click `x` px into the moves of a line and `y` px down.
    let clicked = |line: PixelBox, x: u32, y: u32| -> Vec<String> {
        rig.dispatch(Action::FirstMove);
        settle();
        click(window, line.left + 109 + x, line.top + y);
        let controller = rig.controller.borrow();
        let tree = controller.state.tree();
        let path = tree.path_to_node(controller.state.current_node_id());
        path.expect("path")
            .iter()
            .filter_map(|id| Some(tree.node(*id)?.incoming()?.san.clone()))
            .collect()
    };
    let field_top = || {
        let field = comment_field(window);
        assert!(field.height() >= 30, "{field:?}");
        field.top
    };

    // Two rows for each line, and the second one goes on where the first one ends.
    let line = first_line();
    assert_eq!(line.height(), 42);
    assert_eq!(clicked(line, 10, 10), ["a3"]);
    let second_row = clicked(line, 10, 31);
    assert!((8..25).contains(&second_row.len()), "{second_row:?}");
    assert_eq!(clicked(line, 10, 42 + 10), ["a4"]);

    // With statistics below each line, fewer lines fit, but the panel does not get higher.
    let top = field_top();
    rig.dispatch(Action::ToggleEngineStats);
    assert_eq!(first_line().height(), 42 + 14);
    rig.dispatch(Action::ToggleThreat);
    window.set_status_banner_text("Message".into());
    assert!(window.get_threat_active());
    assert_eq!(field_top(), top);
    rig.dispatch(Action::ClearThreat);
    rig.dispatch(Action::ToggleEngineStats);

    // Where there is room, all eight lines are shown at once.
    resize(window, 1409.0, 1058.0);
    let line = first_line();
    assert_eq!(line.height(), 42);
    assert!(field_top() > line.top + 8 * 42);
    assert_eq!(clicked(line, 10, 7 * 42 + 10), ["h3"]);

    // In the smallest window, lines have one row, two of them are shown, and the buttons for
    // stepping stay in view, also below a message.
    resize(window, 640.0, 420.0);
    assert_eq!(window.get_engine_line_rows(), 1);
    assert!(rig.controller.borrow().pv_move_limit < limit);
    window.set_status_banner_text("".into());
    let line = first_line();
    assert_eq!(line.height(), 22);
    assert!(field_top() > line.top + 2 * 22);
    assert_eq!(clicked(line, 10, 22 + 10), ["a4"]);
    window.set_status_banner_text("Message".into());
    assert!(field_top() > line.top + 22);
    rig.dispatch(Action::FirstMove);
    let lower_card = LowerCard::paint(window).top;
    // The middle one of five buttons, 28 px high and 6 px above the edge of the panel.
    let middle = 640 - 8 - window.get_panel_width() as u32 / 2;
    let before = rig.controller.borrow().state.current_node_id();
    click(window, middle, lower_card - 8 - 7 - 14);
    assert_ne!(rig.controller.borrow().state.current_node_id(), before);
    rig.controller.borrow_mut().stop_all_timers();
}

#[test]
fn headless_low_nibbler_area_shows_moves_instead_of_the_graph() {
    let rig = EngineRig::new("low_area");
    let window = &rig.window;
    // Names of its own from the start. The real ones are read in the background, and until they are
    // there, every step removes the strip with the name.
    let mut openings = OpeningIndex::new();
    assert_eq!(openings.load_tsv_str("B00\tSome Opening\t1. e4").loaded, 1);
    rig.controller.borrow_mut().opening_index = Some(Some(openings));
    window.show().expect("show");
    resize(window, 700.0, 620.0);
    window.invoke_menu_action("layout-nibbler".into());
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
    assert!(window.get_eval_graph().visible && window.get_report_visible());

    // The graph is shown while two lines of moves fit below it, and both fit without it as well.
    for (height, graph) in [
        (0.0, true),
        (174.0, true),
        (173.0, false),
        (110.0, false),
        (174.0, true),
    ] {
        window.set_custom_bottom_height(height);
        rig.dispatch(Action::FirstMove);
        for step in 0..24 {
            rig.dispatch(Action::NextMove);
            if step % 8 > 1 {
                continue;
            }
            assert_eq!(window.get_opening_name(), "Some Opening");
            let card = LowerCard::paint(window);
            assert_eq!(card.has_graph(), graph, "{height}");
            let shown = card.current_move().expect("in view");
            assert_eq!(shown.height(), MOVE_HEIGHT, "{height}, step {step}");
            // The edge of the strips above the moves.
            let strips = if graph { 92 + 24 } else { 24 };
            assert!(shown.top > card.top + strips, "{height}, step {step}");
        }
    }

    // A low window shows no graph and gives the height to the board.
    window.set_custom_bottom_height(0.0);
    resize(window, 640.0, 420.0);
    window.set_status_banner_text("".into());
    let card = LowerCard::paint(window);
    assert!(!card.has_graph() && card.current_move().is_some());
    assert!(window.get_bottom_height() < 140.0);

    // Black's side of the report is in the same line as White's, with its button at the right edge.
    let row = card.top + 1 + 5 + 9;
    click(window, 640 - 9 - 10 - 17, row);
    assert!(window.get_retry_active());

    // The card of the session is beside the board, all of it, and nothing hints at the answer below.
    for solution in [false, true] {
        if solution {
            rig.dispatch(Action::ShowRetrySolution);
        }
        let below = LowerCard::paint(window);
        assert!(below.current_move().is_none() && !below.has_graph());
        let card = side_panel_box(window, RETRY_CARD_BORDER, u32::MAX).expect("card");
        assert!(card.bottom < below.top - 8 - 5, "{card:?} {}", below.top);
        assert!(card.height() > 80, "{card:?}");
        if solution {
            click(window, card.right - 40, card.bottom - 26);
            assert!(!window.get_retry_active(), "the button to leave");
        }
    }
    assert!(LowerCard::paint(window).current_move().is_some());
    rig.controller.borrow_mut().stop_all_timers();
}

#[test]
fn headless_nibbler_report_is_beside_the_board_where_the_buttons_stay_in_view() {
    let rig = crowded_nibbler_panel("report_beside_board");
    let window = &rig.window;

    // Height of the strips above the moves (graph: 92 px, report: 29 px).
    let strips = || {
        window.set_status_banner_text("Message".into());
        assert!(window.get_threat_active() && window.get_search_focus_active());
        assert_buttons_in_view(window, "report");
        let card = LowerCard::paint(window);
        card.current_move().expect("the current move").top - card.top - 5
    };
    for (width, height, expected) in [
        (1020.0, 560.0, 29),
        (1020.0, 580.0, 29),
        (1020.0, 590.0, 92),
        (1020.0, 620.0, 92),
        (1020.0, 680.0, 92),
        (640.0, 580.0, 29),
        (640.0, 590.0, 92),
        (640.0, 670.0, 92),
    ] {
        resize(window, width, height);
        assert_eq!(strips(), expected, "{width} x {height}");
    }
    rig.dispatch(Action::ToggleEngineStats);
    for (width, height, expected) in [
        (1020.0, 590.0, 29),
        (1020.0, 610.0, 92),
        (640.0, 610.0, 92),
        (1020.0, 720.0, 0),
    ] {
        resize(window, width, height);
        assert_eq!(strips(), expected, "{width} x {height} with statistics");
    }
    rig.dispatch(Action::ToggleEngineStats);
    rig.dispatch(Action::ToggleAnalysis);

    // Both buttons work: one under the other at the right edge, whatever the width, and side by side
    // below the graph when the lower area leaves no room beside the board.
    let retried = |x: u32, y: u32| {
        click(window, x, y);
        assert!(window.get_retry_active(), "no button at {x}, {y}");
        let prompt = window.get_retry_card().prompt;
        window.invoke_retry_left();
        assert!(!window.get_retry_active());
        prompt
    };
    let for_white = "You played 2. a4. Find a better move.";
    let for_black = "You played 1... f6. Find a better move.";
    for width in [1900.0, 1200.0, 640.0] {
        resize(window, width, 700.0);
        let comment = LowerCard::paint(window).top - 8 - 1 - 62 - 108;
        let button = width as u32 - 8 - 11 - 17;
        assert_eq!(retried(button, comment - 28), for_white, "{width}");
        assert_eq!(retried(button, comment - 10), for_black, "{width}");
    }
    resize(window, 1020.0, 700.0);
    window.set_custom_bottom_height(10_000.0);
    let card = LowerCard::paint(window);
    assert!(card.has_graph());
    let row = card.top + 1 + 92 + 5 + 9;
    let side = (1020 - 2 * 9 - 44) / 2;
    assert_eq!(retried(9 + 10 + side - 17, row), for_white);
    assert_eq!(retried(1020 - 9 - 10 - 17, row), for_black);
    rig.controller.borrow_mut().stop_all_timers();
}

#[test]
fn headless_accuracy_bars_fill_the_report_where_there_is_room() {
    let rig = EngineRig::new("accuracy_bars");
    let window = &rig.window;
    window.show().expect("show");
    window.invoke_menu_action("layout-nibbler".into());

    // The bars of White and Black, in the two lines of the report: above the comment in the Nibbler
    // layout, and above the graph, which is above the comment, in Classic.
    let bars = || {
        let card = LowerCard::paint(window);
        let below = if window.get_nibbler_layout() { 8 } else { 100 };
        let bottom = card.top - below - 1 - 62 - 108;
        let left = card.picture.width() - 8 - window.get_panel_width() as u32;
        [(0xcb_d5_e1, 37), (0x64_74_8b, 19)].map(|(colour, line)| {
            let line = bottom - line..bottom - line + 18;
            let row = rows_of(&card.picture, line.start)
                .take_while(|(_, y, _)| line.contains(y))
                .filter(|(x, _, _)| *x >= left);
            box_of(row, colour).filter(|bar| bar.right - bar.left > 20)
        })
    };
    let length = |bar: PixelBox| (bar.right - bar.left + 1) as f32;

    resize(window, 1400.0, 900.0);
    rig.dispatch(Action::ApplySmartPaste(evaluated_game(4)));
    assert_eq!(window.get_report_white().accuracy, "100%");
    let [Some(full), Some(also_full)] = bars() else {
        panic!("no bars");
    };
    assert_eq!((full.left, full.right), (also_full.left, also_full.right));

    // 100% beside a lower accuracy: both start at the same place, and the length is the accuracy.
    rig.dispatch(Action::ApplySmartPaste(
        "1. e4 { [%eval 0.3] } f6? { [%eval 1.5] } (1... e5) 2. d4 { [%eval 1.5] } *".to_owned(),
    ));
    let share = window.get_report_black().accuracy_share;
    assert!((0.3..0.95).contains(&share), "{share}");
    let [Some(white), Some(black)] = bars() else {
        panic!("no bars");
    };
    assert_eq!((white.left, white.right), (full.left, full.right));
    assert_eq!(black.left, full.left);
    assert!((length(black) - length(full) * share).abs() <= 2.0);

    // Not in a narrow panel.
    resize(window, 640.0, 900.0);
    assert_eq!(bars(), [None, None]);

    // In Classic from the automatic width of the panel on, and longer in a wider one. How long also
    // depends on the font, which differs between systems.
    window.invoke_menu_action("layout-classic".into());
    assert_eq!(bars(), [None, None]);
    resize(window, 1020.0, 700.0);
    assert_eq!(bars(), [None, None]);
    resize(window, 1400.0, 900.0);
    assert_eq!(window.get_panel_width(), 340.0);
    let mut shorter = 0.0;
    for panel in [0.0, 341.0, 420.0, 700.0] {
        window.set_custom_panel_width(panel);
        let [Some(white), Some(black)] = bars() else {
            panic!("no bars at {panel}");
        };
        assert_eq!(white.left, black.left, "{panel}");
        assert!(
            (length(black) - length(white) * share).abs() <= 2.0,
            "{panel}"
        );
        assert!(length(white) > shorter, "{panel}");
        shorter = length(white);
    }
    window.set_custom_panel_width(339.0);
    assert_eq!(bars(), [None, None]);
    rig.controller.borrow_mut().stop_all_timers();
}

#[test]
fn headless_nibbler_graph_is_beside_the_board_where_it_fits() {
    let rig = crowded_nibbler_panel("graph_beside_board");
    let window = &rig.window;
    let is_beside = |case: &str| {
        window.set_status_banner_text("Message".into());
        assert!(window.get_threat_active() && window.get_search_focus_active());
        assert_buttons_in_view(window, case);
        matches!(
            LowerCard::paint(window)
                .graph_place(window)
                .unwrap_or_else(|| panic!("no graph: {case}")),
            GraphPlace::BesideBoard(_)
        )
    };

    for statistics in [false, true] {
        // The automatic height gives the board the height of the graph from the same size on.
        for (width, height, beside, lower_card) in [
            (1020.0, 680.0, false, 205.0),
            (1020.0, 690.0, true, 116.0),
            (640.0, 690.0, true, 116.0),
            (1020.0, 1165.0, true, 248.0),
        ] {
            resize(window, width, height);
            let case = format!("{width} x {height}, statistics: {statistics}");
            assert_eq!(window.get_bottom_height(), lower_card, "{case}");
            assert_eq!(is_beside(&case), beside, "{case}");
        }
        // Dragging the gap in the default window moves the graph, but never hides it.
        resize(window, 1020.0, 700.0);
        for (lower_card, beside) in [
            (110.0, true),
            (150.0, true),
            (175.0, true),
            (176.0, false),
            (300.0, false),
        ] {
            window.set_custom_bottom_height(lower_card);
            let case = format!("lower card {lower_card}, statistics: {statistics}");
            assert_eq!(is_beside(&case), beside, "{case}");
            assert_eq!(window.get_bottom_height(), lower_card, "kept as dragged");
        }
        // At the limit everything fits with the report in two lines as well.
        resize(window, 640.0, 700.0);
        window.set_custom_bottom_height(175.0);
        assert!(is_beside("narrow panel at the limit"));
        window.set_custom_bottom_height(0.0);
        rig.dispatch(Action::ToggleEngineStats);
    }

    // The board does not change its size with the graph, and a retry session hides the graph.
    rig.dispatch(Action::ToggleAnalysis);
    for height in [640.0, 700.0, 1000.0] {
        resize(window, 1020.0, height);
        rig.dispatch(Action::ApplySmartPaste(evaluated_game(4)));
        assert!(LowerCard::paint(window).graph_place(window).is_some());
        let board = window.get_board_size();
        rig.dispatch(Action::ApplySmartPaste("1. e4 e5 *".to_owned()));
        assert_eq!(LowerCard::paint(window).graph_place(window), None);
        assert_eq!(window.get_board_size(), board, "{height}");
        rig.dispatch(Action::ApplySmartPaste(
            "1. e4 { [%eval 0.3] } f6? { [%eval 1.5] } (1... e5) *".to_owned(),
        ));
        assert!(LowerCard::paint(window).graph_place(window).is_some());
        window.invoke_retry_requested(false);
        assert!(window.get_retry_active());
        assert_eq!(LowerCard::paint(window).graph_place(window), None);
        assert_eq!(window.get_board_size(), board, "{height}, retry");
        window.invoke_retry_left();
    }
    rig.controller.borrow_mut().stop_all_timers();
}

#[test]
fn headless_graph_beside_the_board_takes_clicks_and_dragging() {
    use slint::platform::{PointerEventButton, WindowEvent};

    let rig = EngineRig::new("graph_beside_board_clicks");
    let window = &rig.window;
    window.show().expect("show");
    window.invoke_menu_action("layout-nibbler".into());
    resize(window, 1020.0, 700.0);
    rig.dispatch(Action::ApplySmartPaste(evaluated_game(20)));
    let Some(GraphPlace::BesideBoard(plot)) = LowerCard::paint(window).graph_place(window) else {
        panic!("the graph is not beside the board");
    };
    let half_moves = || {
        let controller = rig.controller.borrow();
        let tree = controller.state.tree();
        let path = tree.path_to_node(controller.state.current_node_id());
        path.expect("path").len() - 1
    };
    let middle = plot.center();
    let last = slint::LogicalPosition::new(plot.right as f32, middle.y);
    let first = slint::LogicalPosition::new(plot.left as f32, middle.y);

    // A click goes to the move below the pointer and takes the focus from the comment.
    window.invoke_focus_comment_editor();
    click(window, middle.x as u32, middle.y as u32);
    assert!((19..=22).contains(&half_moves()), "{}", half_moves());
    assert!(side_panel_box(window, FOCUSED_FIELD_BORDER, FIELD_EDGE).is_none());
    click(window, plot.right, plot.top + 2);
    assert_eq!(half_moves(), 40);

    // Dragging steps along, also outside the graph, until the button is released.
    let send = |event: WindowEvent| {
        window.window().dispatch_event(event);
        settle();
    };
    let button = PointerEventButton::Left;
    let position = first;
    send(WindowEvent::PointerMoved { position });
    assert_eq!(half_moves(), 40, "only hovered");
    assert!(window.get_eval_graph().hover_active);
    send(WindowEvent::PointerPressed { position, button });
    let start = half_moves();
    assert!(start <= 1, "{start}");
    send(WindowEvent::PointerMoved { position: middle });
    assert!((19..=22).contains(&half_moves()), "{}", half_moves());
    let above = slint::LogicalPosition::new(last.x, plot.top as f32 - 60.0);
    send(WindowEvent::PointerMoved { position: above });
    assert_eq!(half_moves(), 40);
    send(WindowEvent::PointerReleased {
        position: above,
        button,
    });
    send(WindowEvent::PointerMoved { position: first });
    send(WindowEvent::PointerMoved { position: above });
    assert_eq!(half_moves(), 40, "released");
    assert!(!window.get_eval_graph().hover_active);
    rig.controller.borrow_mut().stop_all_timers();
}

#[test]
fn headless_move_list_lower_than_a_row_does_not_shift_while_stepping() {
    let rig = EngineRig::new("lower_than_a_row");
    let window = &rig.window;
    window.show().expect("show");
    resize(window, 640.0, 420.0);
    // The names are read in the background and would take height at any moment.
    rig.dispatch(Action::UpdatePreference(PreferenceUpdate::OpeningName {
        show: false,
        position: None,
    }));
    rig.dispatch(Action::ApplySmartPaste(evaluated_game(20)));
    rig.dispatch(Action::FirstMove);
    window.set_status_banner_text("".into());
    LowerCard::paint(window);
    let place = |action: Action| {
        rig.dispatch(action);
        LowerCard::paint(window);
        let view = project_move_list(&rig.controller.borrow().state);
        window.get_move_list_scroll_y() + view.active_scroll_target().0
    };
    let first = place(Action::NextMove);
    assert!(first < 0.0, "the row is cut off at both edges: {first}");
    for step in 0..30 {
        assert_eq!(place(Action::NextMove), first, "step {step}");
    }
    for step in 0..30 {
        assert_eq!(place(Action::PrevMove), first, "step {step} back");
    }
    rig.controller.borrow_mut().stop_all_timers();
}

#[test]
fn headless_lower_area_drags_clamps_persists_and_resets() {
    use slint::LogicalPosition;
    use slint::platform::{PointerEventButton, WindowEvent};

    let rig = EngineRig::new("lower_area");
    let window = &rig.window;
    window.show().expect("show");
    resize(window, 1400.0, 800.0);
    window.invoke_menu_action("layout-nibbler".into());
    settle();
    let save = || {
        rig.controller.borrow_mut().save_window_geometry_now(window);
        std::fs::read_to_string(rig.config_dir.join("config.toml")).expect("read saved config")
    };

    // The automatic height does not depend on the graph and the report, so the board stays.
    let automatic = window.get_bottom_height();
    let board = window.get_board_size();
    assert!((140.0..=164.0).contains(&automatic), "{automatic}");
    rig.dispatch(Action::ApplySmartPaste(evaluated_game(10)));
    settle();
    assert!(window.get_eval_graph().visible && window.get_report_visible());
    assert_eq!(window.get_bottom_height(), automatic);
    assert_eq!(window.get_board_size(), board);

    let button = PointerEventButton::Left;
    let at = |y: f32| LogicalPosition::new(300.0, y);
    let send = |event: WindowEvent| {
        window.window().dispatch_event(event);
        settle();
    };
    let drag = |from: f32, to: f32| {
        send(WindowEvent::PointerMoved { position: at(from) });
        send(WindowEvent::PointerPressed {
            position: at(from),
            button,
        });
        // Several steps, because the divider moves along with the pointer.
        for step in 1_u8..=4 {
            let y = from + (to - from) * f32::from(step) / 4.0;
            send(WindowEvent::PointerMoved { position: at(y) });
        }
        send(WindowEvent::PointerReleased {
            position: at(to),
            button,
        });
    };
    // The middle of the 8 px gap above the area; there is another one below it.
    let divider = |height: f32| 800.0 - 8.0 - height - 4.0;

    // A click without a drag keeps the automatic height.
    drag(divider(automatic), divider(automatic));
    assert_eq!(window.get_custom_bottom_height(), 0.0);
    std::thread::sleep(Duration::from_millis(600));

    // Dragging down makes the area lower by the same distance and the board bigger.
    drag(divider(automatic), divider(120.0));
    assert_eq!(window.get_bottom_height(), 120.0);
    assert!(window.get_board_size() > board);
    assert!(rig.controller.borrow().is_window_geometry_timer_running());
    let saved = save();
    assert!(saved.contains("bottom_height = 120"), "{saved}");
    assert!(saved.contains("layout = \"nibbler\""), "{saved}");
    assert!(!saved.contains("panel_width"), "{saved}");
    let next = restarted_window(&rig.config_dir);
    assert!(next.get_nibbler_layout());
    assert_eq!(next.get_custom_bottom_height(), 120.0);

    // Both ends are limited: the area keeps at least 110 px, the board about 250 px.
    drag(divider(120.0), 790.0);
    assert_eq!(window.get_bottom_height(), 110.0);
    drag(divider(110.0), 5.0);
    let highest = window.get_bottom_height();
    let smallest_board = window.get_board_size();
    assert!((400.0..=470.0).contains(&highest), "{highest}");
    assert!((240.0..320.0).contains(&smallest_board), "{smallest_board}");

    // A low window limits the area only while it is low, and Classic keeps the key.
    resize(window, 1400.0, 500.0);
    assert!(window.get_bottom_height() < highest);
    resize(window, 1400.0, 800.0);
    assert_eq!(window.get_bottom_height(), highest);
    window.invoke_menu_action("layout-classic".into());
    settle();
    assert_eq!(window.get_bottom_height(), 0.0);
    let saved = save();
    let key = format!("bottom_height = {highest}");
    assert!(saved.contains(&key), "{key}: {saved}");
    window.invoke_menu_action("layout-nibbler".into());
    settle();
    assert_eq!(window.get_bottom_height(), highest);

    // A double-click returns to the automatic height and removes the key.
    std::thread::sleep(Duration::from_millis(600));
    drag(divider(highest), divider(highest));
    drag(divider(highest), divider(highest));
    assert_eq!(window.get_custom_bottom_height(), 0.0);
    assert_eq!(window.get_bottom_height(), automatic);
    let saved = save();
    assert!(!saved.contains("bottom_height"), "{saved}");
    rig.controller.borrow_mut().stop_all_timers();
}

#[test]
fn headless_eval_graph_curve_spans_the_plot_at_any_panel_width() {
    let rig = EngineRig::new("eval_graph_width");
    let window = &rig.window;
    window.show().expect("show");
    resize(window, 1409.0, 1058.0);
    rig.dispatch(Action::ApplySmartPaste(evaluated_game(10)));

    // Columns of the cursor and of both ends of the curve, read from the painted window.
    let columns = || {
        settle();
        let picture = window.window().take_snapshot().expect("repaint");
        let (width, height) = (picture.width() as usize, picture.height() as usize);
        let pixels = picture.as_slice();
        let panel_left = width - 8 - window.get_panel_width() as usize;
        let cursor_rows = |x: usize| {
            let is_cursor = |y: &usize| {
                let p = pixels[y * width + x];
                (p.r, p.g, p.b) == (0x3b, 0x82, 0xf6)
            };
            (0..height).filter(is_cursor).collect::<Vec<_>>()
        };
        let (cursor, rows) = (panel_left..width)
            .map(|x| (x, cursor_rows(x)))
            .find(|(_, rows)| rows.len() >= 40)
            .expect("cursor of the graph");
        let is_curve = |x: &usize| {
            (rows[0]..=rows[rows.len() - 1]).any(|y| {
                let p = pixels[y * width + x];
                p.r.min(p.g).min(p.b) > 150
            })
        };
        let mut curve = (panel_left..width).filter(is_curve);
        let first = curve.next().expect("curve");
        (cursor, first, curve.next_back().expect("curve"))
    };

    // 0 is the automatic width.
    for panel_width in [0.0, 260.0, 700.0] {
        window.set_custom_panel_width(panel_width);
        // The start position has no evaluation, so the curve begins at the first move. The dot of
        // the cursor hides the end of the curve that it stands on.
        rig.dispatch(Action::FirstMove);
        rig.dispatch(Action::NextMove);
        let (first_move, _, curve_end) = columns();
        rig.dispatch(Action::LastMove);
        let (last_move, curve_start, _) = columns();
        assert!(last_move > first_move + 200, "{first_move} {last_move}");
        assert!(
            curve_start.abs_diff(first_move) <= 2 && curve_end.abs_diff(last_move) <= 2,
            "panel {panel_width}: curve {curve_start}..{curve_end}, moves {first_move}..{last_move}"
        );
    }
}

#[test]
fn headless_startup_file_loads_in_the_background_and_reports_problems() {
    init_headless_slint_platform();
    let dir = make_temp_test_dir("startup_file");
    let good = dir.join("my game.pgn");
    std::fs::write(&good, "[White \"Ann\"]\n\n1. e4 e5 *").expect("write game");
    let broken = dir.join("broken.pgn");
    std::fs::write(&broken, "1. e4 e5 2. Kxe8").expect("write broken game");

    // Opens `path` the way `main` does, with `warning` already in the banner.
    let open = |path: &Path, warning: &str| {
        let window = MainWindow::new().expect("create MainWindow");
        let controller = Rc::new(RefCell::new(UiController::with_sinks(
            HashMap::new(),
            ConfigStore::load_from_path(dir.join("config.toml")),
            Box::new(RecordingClipboard::default()),
            Box::new(luft::FileIoWorker::new()),
        )));
        wire_ui_callbacks(&window, Rc::clone(&controller));
        controller.borrow_mut().sync_all(&window);
        if !warning.is_empty() {
            controller.borrow_mut().set_banner(&window, warning, true);
        }
        controller
            .borrow_mut()
            .open_startup_file(path.to_path_buf(), &window);
        assert_eq!(
            window.get_window_title().as_str(),
            "Luft",
            "nothing may be loaded on the UI thread"
        );
        assert!(controller.borrow().is_background_poll_timer_running());

        let deadline = Instant::now() + Duration::from_secs(10);
        while controller.borrow().is_background_poll_timer_running() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
            controller.borrow_mut().poll_background(&window);
        }
        assert!(
            !controller.borrow().is_background_poll_timer_running(),
            "polling must stop after loading"
        );
        (window, controller)
    };

    let (window, controller) = open(&good, "");
    assert_eq!(window.get_window_title().as_str(), "Luft — my game.pgn");
    assert_eq!(
        window.get_status_banner_text().as_str(),
        "Opened my game.pgn"
    );
    assert!(!window.get_status_banner_is_error());
    assert_eq!(
        controller.borrow().state.store().file_path(),
        Some(good.as_path())
    );

    for (path, problem) in [
        (dir.join("missing.pgn"), "file or folder not found"),
        (broken, "illegal move"),
    ] {
        let (window, _controller) = open(&path, "");
        assert_eq!(window.get_window_title().as_str(), "Luft");
        assert!(window.get_status_banner_is_error());
        let text = window.get_status_banner_text();
        assert!(text.contains(problem), "{text}");
    }

    let (window, controller) = open(&good, "Config is broken");
    assert_eq!(
        window.get_status_banner_text().as_str(),
        "Config is broken | Opened my game.pgn"
    );
    assert!(window.get_status_banner_is_error());
    // Only the startup file's result carries the warning.
    controller.borrow_mut().dispatch(
        &window,
        Action::PgnFileLoaded {
            path: good.clone(),
            games: luft_core::parse_pgn_games("1. d4 *").expect("parse"),
            skipped: None,
        },
    );
    assert_eq!(
        window.get_status_banner_text().as_str(),
        "Opened my game.pgn"
    );

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn headless_dialogs_keep_the_keyboard_away_from_the_comment_behind_them() {
    use slint::platform::{Key as SlintKey, WindowEvent};

    init_headless_slint_platform();
    let dir = make_temp_test_dir("dialog_focus");
    let window = MainWindow::new().expect("create MainWindow");
    let controller = Rc::new(RefCell::new(UiController::with_sinks(
        HashMap::new(),
        ConfigStore::load_from_path(dir.join("config.toml")),
        Box::new(RecordingClipboard::default()),
        Box::new(RecordingFileIo {
            requests: Rc::new(RefCell::new(Vec::new())),
            events: Rc::new(RefCell::new(Vec::new())),
        }),
    )));
    wire_ui_callbacks(&window, Rc::clone(&controller));
    controller.borrow_mut().sync_all(&window);
    window.show().expect("show MainWindow");
    window
        .window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    let press = |key: SharedString| {
        window
            .window()
            .dispatch_event(WindowEvent::KeyPressed { text: key.clone() });
        window
            .window()
            .dispatch_event(WindowEvent::KeyReleased { text: key });
        settle();
    };
    let comment = || {
        controller
            .borrow()
            .state
            .current_annotations()
            .comment
            .clone()
    };

    // Two games, because "Choose Game" needs more than one; the paste opens it.
    controller.borrow_mut().dispatch(
        &window,
        Action::ApplySmartPaste(
            "[White \"A\"]\n\n{Note} 1. e4 *\n\n[White \"B\"]\n\n1. d4 *\n".to_owned(),
        ),
    );
    press(SlintKey::Escape.into());
    assert_eq!(comment(), "Note");

    type IsOpen = fn(&MainWindow) -> bool;
    let dialogs: [(&str, IsOpen); 5] = [
        ("choose-game", MainWindow::get_game_picker_open),
        ("whole-game-analysis", MainWindow::get_game_analysis_open),
        ("import-link", MainWindow::get_link_import_open),
        ("shortcut-help", MainWindow::get_shortcut_help_open),
        ("about", MainWindow::get_about_open),
    ];
    let mut problems = Vec::new();
    for (name, is_open) in dialogs {
        for writing in [false, true] {
            // A shortcut can open a dialog while the comment has the focus.
            if writing {
                window.invoke_focus_comment_editor();
            } else {
                window.invoke_focus_main_keys();
            }
            window.invoke_menu_action(SharedString::from(name));
            settle();
            assert!(is_open(&window), "{name} opens");
            press("f".into());
            if menu_row(&window, "flip-board").checked {
                problems.push(format!("{name}, {writing}: a menu shortcut works"));
            }
            press("7".into());
            for key in [SlintKey::Tab, SlintKey::Backtab] {
                for step in 1..=6 {
                    press(key.into());
                    press("7".into());
                    if window.get_comment_focused() {
                        problems.push(format!("{name}, {writing}: {key:?} {step} has the focus"));
                    }
                }
            }
            if comment() != "Note" {
                problems.push(format!("{name}, {writing}: comment {:?}", comment()));
                window.invoke_comment_edited("Note".into());
                controller.borrow_mut().sync_all(&window);
            }
            press(SlintKey::Escape.into());
            if is_open(&window) {
                problems.push(format!("{name}, {writing}: Esc does not close it"));
                press(SlintKey::Escape.into());
            }
            assert!(!is_open(&window), "{name} closes");
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));

    // Without a dialog, the comment takes the keyboard as before.
    window.invoke_focus_comment_editor();
    press("7".into());
    assert!(window.get_comment_focused());
    assert!(comment().contains('7'), "{:?}", comment());

    let _ = std::fs::remove_dir_all(dir);
}

/// A platform whose time the test sets, so that nothing has to wait for a timer.
struct ClockPlatform(Rc<std::cell::Cell<Duration>>);

impl slint::platform::Platform for ClockPlatform {
    fn create_window_adapter(
        &self,
    ) -> std::result::Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
        use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
        Ok(MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer))
    }

    fn duration_since_start(&self) -> Duration {
        self.0.get()
    }
}

#[test]
fn headless_success_messages_disappear_while_errors_and_buttons_stay() {
    let clock = Rc::new(std::cell::Cell::new(Duration::ZERO));
    slint::platform::set_platform(Box::new(ClockPlatform(Rc::clone(&clock))))
        .expect("a fresh thread has no platform");
    let wait = |time: Duration| {
        clock.set(clock.get() + time);
        slint::platform::update_timers_and_animations();
    };
    let almost = BANNER_DURATION - Duration::from_millis(100);
    let rest = Duration::from_millis(200);

    let dir = make_temp_test_dir("banner_timer");
    let window = MainWindow::new().expect("create MainWindow");
    let controller = Rc::new(RefCell::new(UiController::with_sinks(
        HashMap::new(),
        ConfigStore::load_from_path(dir.join("config.toml")),
        Box::new(RecordingClipboard::default()),
        Box::new(RecordingFileIo {
            requests: Rc::new(RefCell::new(Vec::new())),
            events: Rc::new(RefCell::new(Vec::new())),
        }),
    )));
    wire_ui_callbacks(&window, Rc::clone(&controller));
    controller.borrow_mut().sync_all(&window);
    let banner = || window.get_status_banner_text().to_string();
    let timer_runs = || controller.borrow().is_banner_timer_running();
    let load = |skipped| {
        controller.borrow_mut().dispatch(
            &window,
            Action::PgnFileLoaded {
                path: dir.join("game.pgn"),
                games: luft_core::parse_pgn_games("1. e4 *").expect("parse"),
                skipped,
            },
        );
    };

    // Each message gets its full time, also when it replaces another one.
    load(None);
    wait(almost);
    assert_eq!(banner(), "Opened game.pgn");
    load(None);
    wait(almost);
    assert_eq!(banner(), "Opened game.pgn");
    wait(rest);
    assert_eq!(banner(), "");
    assert!(!timer_runs(), "nothing may wake the UI at rest");

    // Errors stay, also when they replace a message that was about to go. The warning about
    // skipped games is one of them.
    load(None);
    let partly_readable = luft_core::parse_pgn_bytes(b"1. e4 *\n\n[White \"X\"]\n\n1. Ke3 *")
        .expect("one readable game");
    load(partly_readable.skipped);
    assert!(!timer_runs());
    wait(BANNER_DURATION * 10);
    assert!(banner().contains("skipped 1 unreadable game"));

    // So do messages with a button.
    load(None);
    controller.borrow_mut().set_banner_with_action(
        &window,
        "Engine found.",
        false,
        BannerAction::OpenEnginesPreferences,
    );
    wait(BANNER_DURATION * 10);
    assert_eq!(banner(), "Engine found.");

    // Dismissing a message also ends its timer.
    load(None);
    assert!(timer_runs());
    window.invoke_status_banner_dismissed();
    assert!(!timer_runs());
    let _ = std::fs::remove_dir_all(dir);
}

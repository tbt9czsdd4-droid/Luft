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
            maximized: false,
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
        ConfigStore::in_memory(dir.join("config.toml")),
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

    // Unsaved move: the prompt opens and takes the keyboard, even from the comment field.
    show();
    play("e4");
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
fn headless_secondary_windows_are_created_lazily_and_wired_on_first_open() {
    init_headless_slint_platform();
    let dir = make_temp_test_dir("lazy_secondary_windows");
    let cfg_store = ConfigStore::in_memory(dir.join("config.toml"));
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
    assert_eq!(controller.borrow().state.score_pov(), ScorePov::SideToMove);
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
    let cfg_store = ConfigStore::in_memory(dir.join("config.toml"));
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

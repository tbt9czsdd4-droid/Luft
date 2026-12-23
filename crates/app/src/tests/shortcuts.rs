//! Key translation, menu shortcuts, remapping, and the cheat sheet.

use super::*;

#[test]
fn slint_key_translation_maps_arrows_specials_chars_and_ctrl_codes() {
    assert_eq!(
        slint_text_to_key(&SharedString::from(SlintKey::LeftArrow), false),
        Some(Key::Left)
    );
    assert_eq!(
        slint_text_to_key(&SharedString::from(SlintKey::RightArrow), false),
        Some(Key::Right)
    );
    assert_eq!(
        slint_text_to_key(&SharedString::from(SlintKey::UpArrow), false),
        Some(Key::Up)
    );
    assert_eq!(
        slint_text_to_key(&SharedString::from(SlintKey::DownArrow), false),
        Some(Key::Down)
    );
    assert_eq!(
        slint_text_to_key(&SharedString::from(SlintKey::Home), false),
        Some(Key::Home)
    );
    assert_eq!(
        slint_text_to_key(&SharedString::from(SlintKey::End), false),
        Some(Key::End)
    );
    assert_eq!(
        slint_text_to_key(&SharedString::from(SlintKey::Backspace), true),
        Some(Key::Backspace)
    );
    assert_eq!(
        slint_text_to_key(&SharedString::from(SlintKey::Escape), false),
        Some(Key::Escape)
    );
    assert_eq!(slint_text_to_key(" ", false), Some(Key::Space));
    assert_eq!(
        slint_text_to_key(&SharedString::from(SlintKey::F2), false),
        Some(Key::F(2))
    );
    assert_eq!(slint_text_to_key("F", false), Some(Key::char('f')));
    assert_eq!(slint_text_to_key("r", true), Some(Key::char('r')));
    // ASCII control codes emitted for Ctrl+C (\x03), Ctrl+R (\x12), Ctrl+L (\x0c), Ctrl+N (\x0e) on some X11 setups.
    assert_eq!(slint_text_to_key("\u{0003}", true), Some(Key::char('c')));
    assert_eq!(slint_text_to_key("\u{0012}", true), Some(Key::char('r')));
    assert_eq!(slint_text_to_key("\u{000c}", true), Some(Key::char('l')));
    assert_eq!(slint_text_to_key("\u{000e}", true), Some(Key::char('n')));
    assert_eq!(slint_text_to_key("\u{0012}", false), None);
    assert_eq!(slint_text_to_key("", false), None);
}

#[test]
fn menubar_and_keyboard_shortcuts_dispatch_once_and_sync_menu_state() {
    use slint::Model;
    use slint::platform::WindowEvent;
    use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};

    let sw_window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    sw_window.set_size(slint::PhysicalSize::new(1020, 700));
    let _ = slint::platform::set_platform(Box::new(HeadlessPlatform {
        window: Rc::clone(&sw_window),
    }));

    let config_dir = make_temp_test_dir("shortcuts");
    let dir = locate_piece_set_dir(DEFAULT_PIECE_SET).expect("cburnett directory must exist");
    let pieces = load_piece_images(&dir).expect("cburnett SVGs must load");
    let copied = Rc::new(RefCell::new(Vec::new()));
    let clipboard_content = Rc::new(RefCell::new(None));
    let clipboard_reads = Rc::new(RefCell::new(0usize));
    let file_requests = Rc::new(RefCell::new(Vec::new()));
    let file_events = Rc::new(RefCell::new(Vec::new()));
    let link_requests = Rc::new(RefCell::new(Vec::new()));
    let link_events = Rc::new(RefCell::new(Vec::new()));
    let controller = Rc::new(RefCell::new(
        UiController::with_sinks(
            pieces,
            ConfigStore::load_from_path(config_dir.join("config.toml")),
            Box::new(RecordingClipboard {
                writes: Rc::clone(&copied),
                next_read: Rc::clone(&clipboard_content),
                read_count: Rc::clone(&clipboard_reads),
                ..RecordingClipboard::default()
            }),
            Box::new(RecordingFileIo {
                requests: Rc::clone(&file_requests),
                events: Rc::clone(&file_events),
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
    let primary_key = if cfg!(target_os = "macos") {
        SlintKey::Meta
    } else {
        SlintKey::Control
    };

    // Pressing Ctrl+C (Cmd+C on macOS) at root must copy the starting FEN EXACTLY ONCE
    // (no double-fire with MenuBar shortcut).
    sw_window.dispatch_event(WindowEvent::KeyPressed {
        text: SharedString::from(primary_key),
    });
    sw_window.dispatch_event(WindowEvent::KeyPressed {
        text: SharedString::from("c"),
    });
    sw_window.dispatch_event(WindowEvent::KeyReleased {
        text: SharedString::from(primary_key),
    });
    assert_eq!(
        copied.borrow().as_slice(),
        ["rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1"],
        "Ctrl+C must copy the current FEN exactly once"
    );

    // Initial menu state at root.
    assert!(!menu_row(&window, "flip-board").checked);
    assert!(!menu_row(&window, "prev-move").enabled);
    assert!(!menu_row(&window, "next-move").enabled);
    assert!(!menu_row(&window, "promote-variation").enabled);

    // Pressing 'f' must flip the board EXACTLY ONCE (no double-fire between MenuBar shortcut and FocusScope).
    sw_window.dispatch_event(WindowEvent::KeyPressed {
        text: SharedString::from("f"),
    });
    assert!(
        controller.borrow().state.board_flipped(),
        "pressing 'f' must flip the board once, not toggle twice"
    );
    assert!(menu_row(&window, "flip-board").checked);

    // Invoking the menu callback flips it back via the exact same UiController::dispatch path.
    window.invoke_menu_action("flip-board".into());
    assert!(!controller.borrow().state.board_flipped());
    assert!(!menu_row(&window, "flip-board").checked);

    // Play 1. e4 e5 (1... c5 2. Nf3) (1... e6) to exercise Navigate and Variations menu items.
    {
        let mut ctrl = controller.borrow_mut();
        ctrl.dispatch(&window, Action::PlaySanMove("e4".to_string()));
        let e4 = ctrl.state.current_node_id();
        ctrl.dispatch(&window, Action::PlaySanMove("e5".to_string()));
        ctrl.dispatch(&window, Action::SelectNode(e4));
        ctrl.dispatch(&window, Action::PlaySanMove("c5".to_string()));
        ctrl.dispatch(&window, Action::PlaySanMove("Nf3".to_string()));
        ctrl.dispatch(&window, Action::SelectNode(e4));
        ctrl.dispatch(&window, Action::PlaySanMove("e6".to_string()));
        // Jump back to 2. Nf3 in the Sicilian variation.
        ctrl.dispatch(&window, Action::PrevVariation);
        ctrl.dispatch(&window, Action::NextMove);
    }
    assert!(menu_row(&window, "prev-move").enabled);
    assert!(!menu_row(&window, "next-move").enabled);
    assert!(menu_row(&window, "promote-variation").enabled);
    assert!(menu_row(&window, "delete-from-here").enabled);

    // LeftArrow must step back ONCE (from 2. Nf3 to 1... c5), not twice!
    sw_window.dispatch_event(WindowEvent::KeyPressed {
        text: SharedString::from(SlintKey::LeftArrow),
    });
    assert_eq!(
        controller
            .borrow()
            .state
            .current_node()
            .incoming()
            .map(|m| m.san.as_str()),
        Some("c5"),
        "LeftArrow must move back exactly one ply, not double-fire"
    );
    assert!(menu_row(&window, "next-move").enabled);
    assert!(menu_row(&window, "prev-variation").enabled);
    assert!(menu_row(&window, "next-variation").enabled);

    // DownArrow moves to 1... e6 (last variation); then Ctrl+Up promotes it ONE level (to middle, not main line!).
    sw_window.dispatch_event(WindowEvent::KeyPressed {
        text: SharedString::from(SlintKey::DownArrow),
    });
    assert_eq!(
        controller
            .borrow()
            .state
            .current_node()
            .incoming()
            .map(|m| m.san.as_str()),
        Some("e6")
    );
    assert!(menu_row(&window, "prev-variation").enabled);
    assert!(!menu_row(&window, "next-variation").enabled);

    sw_window.dispatch_event(WindowEvent::KeyPressed {
        text: SharedString::from(primary_key),
    });
    sw_window.dispatch_event(WindowEvent::KeyPressed {
        text: SharedString::from(SlintKey::UpArrow),
    });
    sw_window.dispatch_event(WindowEvent::KeyReleased {
        text: SharedString::from(primary_key),
    });
    // If Ctrl+Up double-fired, 1... e6 would have jumped two slots all the way to the main line!
    assert!(
        menu_row(&window, "promote-variation").enabled,
        "Ctrl+Up must promote exactly one slot (not double-fire to main line)"
    );
    assert!(menu_row(&window, "prev-variation").enabled);
    assert!(menu_row(&window, "next-variation").enabled);

    // Promote to Main Line via MenuBar callback.
    window.invoke_menu_action("promote-to-main-line".into());
    assert!(!menu_row(&window, "promote-variation").enabled);
    assert!(!menu_row(&window, "prev-variation").enabled);
    assert!(menu_row(&window, "next-variation").enabled);

    // Copy FEN via Edit -> Copy FEN menu callback after 1. e4 e6.
    let expected_e6_fen = controller.borrow().state.current_position().to_fen();
    window.invoke_menu_action("copy-fen".into());
    assert_eq!(copied.borrow().len(), 2);
    assert_eq!(
        copied.borrow().last().map(String::as_str),
        Some(expected_e6_fen.as_str())
    );
    assert_eq!(
        expected_e6_fen,
        "rnbqkbnr/pppp1ppp/4p3/8/4P3/8/PPPP1PPP/RNBQKBNR w KQkq - 0 2"
    );

    // Copy PGN via Ctrl+Shift+C must fire EXACTLY ONCE (no double-fire with MenuBar)
    // and serialize the full game tree including nested variations.
    let expected_pgn = controller.borrow().state.tree().to_pgn();
    assert_eq!(expected_pgn, "1. e4 e6 (1... e5) (1... c5 2. Nf3) *");
    sw_window.dispatch_event(WindowEvent::KeyPressed {
        text: SharedString::from(primary_key),
    });
    sw_window.dispatch_event(WindowEvent::KeyPressed {
        text: SharedString::from(SlintKey::Shift),
    });
    sw_window.dispatch_event(WindowEvent::KeyPressed {
        text: SharedString::from("C"),
    });
    sw_window.dispatch_event(WindowEvent::KeyReleased {
        text: SharedString::from(SlintKey::Shift),
    });
    sw_window.dispatch_event(WindowEvent::KeyReleased {
        text: SharedString::from(primary_key),
    });
    assert_eq!(
        copied.borrow().len(),
        3,
        "Ctrl+Shift+C must copy PGN exactly once, not double-fire"
    );
    assert_eq!(
        copied.borrow().last().map(String::as_str),
        Some(expected_pgn.as_str())
    );

    // Edit -> Copy PGN menu callback copies the identical PGN.
    window.invoke_menu_action("copy-pgn".into());
    assert_eq!(copied.borrow().len(), 4);
    assert_eq!(
        copied.borrow().last().map(String::as_str),
        Some(expected_pgn.as_str())
    );

    // New Game via MenuBar callback resets tree and menu enabled states.
    window.invoke_menu_action("new-game".into());
    assert_eq!(controller.borrow().state.tree().len(), 1);
    assert!(!menu_row(&window, "prev-move").enabled);
    assert!(!menu_row(&window, "next-move").enabled);
    assert!(!menu_row(&window, "delete-from-here").enabled);
    assert!(!menu_row(&window, "choose-game").enabled);
    assert_eq!(window.get_window_title().as_str(), "Luft");

    // Pressing Ctrl+O (Cmd+O on macOS) must request OpenPgnDialog EXACTLY ONCE
    // (no double-fire with MenuBar).
    sw_window.dispatch_event(WindowEvent::KeyPressed {
        text: SharedString::from(primary_key),
    });
    sw_window.dispatch_event(WindowEvent::KeyPressed {
        text: SharedString::from("o"),
    });
    sw_window.dispatch_event(WindowEvent::KeyReleased {
        text: SharedString::from(primary_key),
    });
    assert_eq!(
        file_requests.borrow().as_slice(),
        &[FileIoRequest::OpenPgnDialog { initial_dir: None }],
        "Ctrl+O must submit OpenPgnDialog exactly once"
    );

    // Simulate background worker loading the 2-chapter lichess study fixture.
    let fixture_path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/lichess_study.pgn");
    let loaded_games = luft::read_and_parse_pgn_file(&fixture_path)
        .expect("study fixture must parse")
        .games;
    file_events.borrow_mut().push(FileIoEvent::Opened {
        path: fixture_path.clone(),
        games: loaded_games,
        skipped: None,
    });
    controller.borrow_mut().poll_file_io(&window);

    assert!(window.get_game_picker_open());
    assert!(menu_row(&window, "choose-game").enabled);
    assert_eq!(window.get_game_badge_label().as_str(), "Game 1/2");
    assert_eq!(window.get_game_picker_items().row_count(), 2);
    assert_eq!(
        window.get_window_title().as_str(),
        "Luft — lichess_study.pgn [Game 1/2]"
    );
    assert_eq!(
        window.get_status_banner_text().as_str(),
        "Opened lichess_study.pgn (2 games)"
    );
    assert!(!window.get_status_banner_is_error());

    // While the game picker modal is open, board shortcuts like 'f' are blocked,
    // while Esc closes the modal cleanly.
    let flipped_before = controller.borrow().state.board_flipped();
    sw_window.dispatch_event(WindowEvent::KeyPressed {
        text: SharedString::from("f"),
    });
    assert_eq!(controller.borrow().state.board_flipped(), flipped_before);
    sw_window.dispatch_event(WindowEvent::KeyPressed {
        text: SharedString::from(SlintKey::Escape),
    });
    assert!(!window.get_game_picker_open());

    // Reopen picker via badge callback and select Chapter 2 (index 1).
    window.invoke_game_picker_requested();
    assert!(window.get_game_picker_open());
    window.invoke_game_picker_selected(1);
    assert!(!window.get_game_picker_open());
    assert_eq!(controller.borrow().state.store().active_index(), 1);
    assert_eq!(window.get_game_badge_label().as_str(), "Game 2/2");
    assert_eq!(
        window.get_window_title().as_str(),
        "Luft — lichess_study.pgn [Game 2/2]"
    );

    // Edit Chapter 2 -> title gains `*`, and Ctrl+S writes BOTH games once.
    controller.borrow_mut().dispatch(&window, Action::LastMove);
    controller
        .borrow_mut()
        .dispatch(&window, Action::PlaySanMove("Kc5".to_string()));
    assert_eq!(
        window.get_window_title().as_str(),
        "Luft — lichess_study.pgn [Game 2/2]*"
    );

    file_requests.borrow_mut().clear();
    sw_window.dispatch_event(WindowEvent::KeyPressed {
        text: SharedString::from(primary_key),
    });
    sw_window.dispatch_event(WindowEvent::KeyPressed {
        text: SharedString::from("s"),
    });
    sw_window.dispatch_event(WindowEvent::KeyReleased {
        text: SharedString::from(primary_key),
    });
    let saved_token = match file_requests.borrow().as_slice() {
        [
            FileIoRequest::WritePgnFile {
                path,
                contents,
                token,
            },
        ] => {
            assert_eq!(path, &fixture_path);
            let reparsed =
                luft_core::parse_pgn_games(contents).expect("saved multi-game must parse");
            assert_eq!(reparsed.len(), 2);
            *token
        }
        other => panic!("Ctrl+S must submit WritePgnFile once, got {other:?}"),
    };

    // Completing the save clears `*` and shows confirmation banner; dismissing clears it.
    file_events.borrow_mut().push(FileIoEvent::Saved {
        path: fixture_path,
        token: saved_token,
    });
    controller.borrow_mut().poll_file_io(&window);
    assert_eq!(
        window.get_window_title().as_str(),
        "Luft — lichess_study.pgn [Game 2/2]"
    );
    assert_eq!(
        window.get_status_banner_text().as_str(),
        "Saved lichess_study.pgn"
    );
    window.invoke_status_banner_dismissed();
    assert_eq!(window.get_status_banner_text().as_str(), "");

    // Ctrl+Shift+S opens the Save As dialog exactly once and does not also trigger Ctrl+S.
    file_requests.borrow_mut().clear();
    let shift = SharedString::from(SlintKey::Shift);
    for text in [primary_key.into(), shift.clone(), SharedString::from("S")] {
        sw_window.dispatch_event(WindowEvent::KeyPressed { text });
    }
    for text in [SharedString::from("S"), shift, primary_key.into()] {
        sw_window.dispatch_event(WindowEvent::KeyReleased { text });
    }
    assert!(
        matches!(
            file_requests.borrow().as_slice(),
            [FileIoRequest::SavePgnDialog { suggested_name, .. }]
                if suggested_name == "lichess_study.pgn"
        ),
        "Ctrl+Shift+S must submit SavePgnDialog once, got {:?}",
        file_requests.borrow()
    );

    // Worker error shows error banner.
    file_events
        .borrow_mut()
        .push(FileIoEvent::Failed("disk full".to_string()));
    controller.borrow_mut().poll_file_io(&window);
    assert_eq!(window.get_status_banner_text().as_str(), "disk full");
    assert!(window.get_status_banner_is_error());

    // New Game clears multi-game store, badge, error banner, and title.
    window.invoke_menu_action("new-game".into());
    assert!(!menu_row(&window, "choose-game").enabled);
    assert_eq!(window.get_game_badge_label().as_str(), "");
    assert_eq!(window.get_status_banner_text().as_str(), "");
    assert_eq!(window.get_window_title().as_str(), "Luft");

    // Smart Paste via Ctrl+V must read clipboard EXACTLY ONCE (no double-fire with MenuBar).
    let fen_to_paste = "r1bqkbnr/pppp1ppp/2n5/4p3/4P3/5N2/PPPP1PPP/RNBQKB1R w KQkq - 2 3";
    *clipboard_content.borrow_mut() = Some(fen_to_paste.to_string());
    *clipboard_reads.borrow_mut() = 0;
    sw_window.dispatch_event(WindowEvent::KeyPressed {
        text: SharedString::from(primary_key),
    });
    sw_window.dispatch_event(WindowEvent::KeyPressed {
        text: SharedString::from("v"),
    });
    sw_window.dispatch_event(WindowEvent::KeyReleased {
        text: SharedString::from(primary_key),
    });
    assert_eq!(
        *clipboard_reads.borrow(),
        1,
        "Ctrl+V must trigger Smart Paste exactly once"
    );
    assert_eq!(
        controller.borrow().state.current_position().to_fen(),
        fen_to_paste
    );
    assert_eq!(window.get_status_banner_text().as_str(), "Pasted FEN");
    assert!(!window.get_status_banner_is_error());

    // Smart Paste of a Lichess URL starts a non-blocking import without replacing the position yet.
    *clipboard_content.borrow_mut() = Some("https://lichess.org/AbCdEfGh1234".to_string());
    window.invoke_menu_action("smart-paste".into());
    assert_eq!(
        controller.borrow().state.current_position().to_fen(),
        fen_to_paste
    );
    assert!(window.get_link_import_running());
    assert!(
        window
            .get_link_import_status()
            .as_str()
            .contains("AbCdEfGh")
    );
    assert_eq!(
        link_requests.borrow().as_slice(),
        [(
            1,
            ChessLink::LichessGame {
                id: "AbCdEfGh".to_string()
            }
        )]
    );
    assert!(!window.get_status_banner_is_error());

    // Smart Paste of the Lichess annotated game fixture preserves moves, variations, comments,
    // NAGs, and [%clk]/[%eval] tags losslessly when copied back out via CopyPgn.
    let lichess_game_path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/lichess_game.pgn");
    let lichess_pgn =
        std::fs::read_to_string(&lichess_game_path).expect("lichess_game.pgn must read");
    let expected_tree = luft_core::parse_pgn(&lichess_pgn).expect("lichess_game.pgn must parse");
    *clipboard_content.borrow_mut() = Some(lichess_pgn);
    window.invoke_menu_action("smart-paste".into());
    assert_eq!(window.get_status_banner_text().as_str(), "Pasted PGN");
    assert!(!window.get_status_banner_is_error());
    assert_eq!(controller.borrow().state.tree(), &expected_tree);

    // Copy PGN back out -> re-parse matches original fixture tree identically.
    window.invoke_menu_action("copy-pgn".into());
    let reparsed_after_copy = luft_core::parse_pgn(
        clipboard_content
            .borrow()
            .as_deref()
            .expect("CopyPgn must populate clipboard"),
    )
    .expect("copied PGN must re-parse");
    assert_eq!(reparsed_after_copy, expected_tree);

    // Smart Paste of a multi-game Chess.com fixture opens the game picker with both games.
    let chesscom_path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/chesscom_game.pgn");
    let chesscom_pgn =
        std::fs::read_to_string(&chesscom_path).expect("chesscom_game.pgn must read");
    *clipboard_content.borrow_mut() = Some(chesscom_pgn);
    window.invoke_menu_action("smart-paste".into());
    assert!(window.get_game_picker_open());
    assert_eq!(window.get_game_badge_label().as_str(), "Game 1/2");
    assert_eq!(
        window.get_status_banner_text().as_str(),
        "Pasted PGN (2 games)"
    );
    window.invoke_game_picker_closed();

    // Empty clipboard surfaces a clear error banner without crashing or mutating state.
    *clipboard_content.borrow_mut() = None;
    window.invoke_menu_action("smart-paste".into());
    assert!(window.get_status_banner_is_error());
    assert!(
        window
            .get_status_banner_text()
            .as_str()
            .contains("Clipboard is empty")
    );

    // Broken config file on startup falls back to defaults and surfaces a dismissible warning banner.
    let broken_path = std::env::temp_dir().join(format!(
        "luft_m31_headless_broken_{}.toml",
        std::process::id()
    ));
    std::fs::write(&broken_path, "version = \"not-a-number\"\n").expect("write broken config");
    let broken_cfg = ConfigStore::load_from_path(broken_path.clone());
    let mut broken_ctrl = UiController::with_sinks(
        load_piece_images(&dir).expect("cburnett SVGs must load"),
        broken_cfg,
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
    broken_ctrl.sync_all(&window);
    assert!(window.get_status_banner_is_error());
    assert!(
        window
            .get_status_banner_text()
            .as_str()
            .contains("Invalid config")
    );
    let _ = std::fs::remove_file(&broken_path);
    let _ = std::fs::remove_dir_all(config_dir);
}

#[test]
fn slint_keys_conversion_covers_every_default_binding_and_special_key() {
    let defaults = luft::shortcut_catalog().into_iter();
    for chord in defaults.filter_map(|spec| spec.default_chord) {
        let keys = key_chord_to_slint_keys(Some(chord));
        assert_ne!(
            keys,
            Keys::default(),
            "expected non-empty slint::Keys for {chord:?}"
        );
    }

    let extra_chords = [
        KeyChord::unmodified(Key::Home),
        KeyChord::unmodified(Key::End),
        KeyChord::unmodified(Key::PageUp),
        KeyChord::unmodified(Key::PageDown),
        KeyChord::unmodified(Key::Delete),
        KeyChord::unmodified(Key::Tab),
        KeyChord::unmodified(Key::Enter),
        KeyChord::unmodified(Key::F(12)),
        KeyChord::unmodified(Key::char('?')),
        KeyChord::unmodified(Key::char(',')),
        KeyChord::primary(Key::char('+')),
        KeyChord::shift(Key::Left),
        KeyChord::shift(Key::Right),
    ];
    for chord in extra_chords {
        assert_ne!(
            key_chord_to_slint_keys(Some(chord)),
            Keys::default(),
            "expected non-empty slint::Keys for {chord:?}"
        );
    }

    // The keys an open menu needs look like any other shortcut there, but never match a key press.
    for (key, name) in [
        (Key::Left, "LeftArrow"),
        (Key::Right, "RightArrow"),
        (Key::Up, "UpArrow"),
        (Key::Down, "DownArrow"),
    ] {
        let matching = Keys::from_parts([name]).expect("a key of Slint");
        let shown = key_chord_to_slint_keys(Some(KeyChord::unmodified(key)));
        assert_ne!(shown, matching, "{name}");
        assert_eq!(shown.to_string(), matching.to_string(), "{name}");
        let with_shift = Keys::from_parts(["Shift", name]).expect("a key of Slint");
        assert_eq!(
            key_chord_to_slint_keys(Some(KeyChord::shift(key))),
            with_shift
        );
    }

    assert_eq!(key_chord_to_slint_keys(None), Keys::default());
    assert_eq!(
        slint_text_to_key(&char::from(SlintKey::Shift).to_string(), false),
        None
    );
    assert_eq!(
        slint_text_to_key(&char::from(SlintKey::Delete).to_string(), false),
        Some(Key::Delete)
    );
    assert_eq!(
        slint_text_to_key(&char::from(SlintKey::PageUp).to_string(), false),
        Some(Key::PageUp)
    );
}

#[test]
fn headless_shortcuts_remapping_persistence_and_cheat_sheet_overlay() {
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

    let dir = std::env::temp_dir().join(format!("luft-m91-shortcuts-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create test dir");
    let cfg_path = dir.join("config.toml");

    let config = ConfigStore::load_from_path(cfg_path.clone());
    let controller = Rc::new(RefCell::new(UiController::with_sinks(
        PieceAtlas::new(),
        config,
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
    let window = MainWindow::new().expect("headless MainWindow");
    slint::set_xdg_app_id(APP_ID).expect("set xdg app id after MainWindow::new");
    let pref = PreferencesWindow::new().expect("headless PreferencesWindow");
    controller
        .borrow_mut()
        .set_preferences_window(pref.as_weak());
    controller.borrow_mut().sync_all(&window);
    controller
        .borrow_mut()
        .sync_preferences(&pref, false, false);
    wire_ui_callbacks(&window, Rc::clone(&controller));
    wire_preferences_callbacks(&window, &pref, Rc::clone(&controller));

    // 1. Seed two moves and verify new default Shift+Left / Shift+Right navigation.
    controller
        .borrow_mut()
        .dispatch(&window, Action::PlaySanMove("e4".to_owned()));
    controller
        .borrow_mut()
        .dispatch(&window, Action::PlaySanMove("e5".to_owned()));
    let end_node = controller.borrow().state.current_node_id();
    let root_node = controller.borrow().state.tree().root();

    assert!(window.invoke_key_pressed_event(
        SharedString::from(char::from(SlintKey::LeftArrow).to_string()),
        false,
        false,
        false,
        true,
        false,
    ));
    assert_eq!(controller.borrow().state.current_node_id(), root_node);
    assert!(window.invoke_key_pressed_event(
        SharedString::from(char::from(SlintKey::RightArrow).to_string()),
        false,
        false,
        false,
        true,
        false,
    ));
    assert_eq!(controller.borrow().state.current_node_id(), end_node);

    // 2. Pressing `?` (including with Shift=true as sent on US/DE keyboards) toggles the cheat sheet.
    assert!(!window.get_shortcut_help_open());
    assert!(!window.invoke_key_pressed_event(
        SharedString::from("?"),
        false,
        false,
        false,
        true,
        true, // suppressed while typing in text input
    ));
    assert!(!window.get_shortcut_help_open());

    assert!(window.invoke_key_pressed_event(
        SharedString::from("?"),
        false,
        false,
        false,
        true,
        false,
    ));
    assert!(window.get_shortcut_help_open());
    assert!(window.get_shortcut_help_left().row_count() > 0);
    assert!(window.get_shortcut_help_right().row_count() > 0);

    // Pressing `?` again closes it.
    assert!(window.invoke_key_pressed_event(
        SharedString::from("?"),
        false,
        false,
        false,
        true,
        false,
    ));
    assert!(!window.get_shortcut_help_open());

    // Help -> Keyboard Shortcuts opens it, and "Customize…" closes it & switches Preferences to tab 4.
    window.invoke_menu_action("shortcut-help".into());
    assert!(window.get_shortcut_help_open());
    window.invoke_shortcut_help_open_preferences();
    assert!(!window.get_shortcut_help_open());
    assert_eq!(pref.get_active_tab(), 4);

    // 3. Interactive key recording in Preferences -> Shortcuts + conflict resolution (Option A).
    pref.invoke_shortcut_record_toggled(SharedString::from("first_move"));
    assert_eq!(pref.get_shortcut_recording_id().as_str(), "first_move");
    // Bare Shift key press is ignored and keeps recording active.
    pref.invoke_shortcut_key_recorded(
        SharedString::from("first_move"),
        SharedString::from(char::from(SlintKey::Shift).to_string()),
        false,
        false,
        false,
        true,
    );
    assert_eq!(pref.get_shortcut_recording_id().as_str(), "first_move");
    // Recording `Home` rebinds `first_move`, saves `[shortcuts]` to config.toml, and updates menu keys.
    pref.invoke_shortcut_key_recorded(
        SharedString::from("first_move"),
        SharedString::from(char::from(SlintKey::Home).to_string()),
        false,
        false,
        false,
        false,
    );
    assert_eq!(pref.get_shortcut_recording_id().as_str(), "");
    assert!(pref.get_shortcuts_has_overrides());
    assert_eq!(
        menu_row(&window, "first-move").shortcut,
        key_chord_to_slint_keys(Some(KeyChord::unmodified(Key::Home)))
    );

    // Old `Shift+Left` no longer fires; new `Home` jumps to root.
    assert!(!window.invoke_key_pressed_event(
        SharedString::from(char::from(SlintKey::LeftArrow).to_string()),
        false,
        false,
        false,
        true,
        false,
    ));
    assert!(window.invoke_key_pressed_event(
        SharedString::from(char::from(SlintKey::Home).to_string()),
        false,
        false,
        false,
        false,
        false,
    ));
    assert_eq!(controller.borrow().state.current_node_id(), root_node);

    // Rebinding `flip_board` to `A` displaces `toggle_arrows` and shows an inline notice.
    pref.invoke_shortcut_key_recorded(
        SharedString::from("flip_board"),
        SharedString::from("a"),
        false,
        false,
        false,
        false,
    );
    assert!(
        pref.get_shortcut_notice()
            .as_str()
            .contains("Toggle engine arrows")
    );
    assert!(!pref.get_shortcut_notice_is_error());
    assert_eq!(
        controller.borrow().keymap.chord_for(&Action::FlipBoard),
        Some(KeyChord::unmodified(Key::char('a')))
    );
    assert_eq!(
        controller.borrow().keymap.chord_for(&Action::ToggleArrows),
        None
    );
    assert_eq!(
        menu_row(&window, "show-engine-arrows").shortcut,
        Keys::default()
    );

    // Reloading config from disk preserves overrides cleanly.
    let reloaded_cfg = ConfigStore::load_from_path(cfg_path.clone());
    let (reloaded_keymap, warnings) = Keymap::from_overrides(&reloaded_cfg.config().shortcuts);
    assert!(warnings.is_empty());
    assert_eq!(
        reloaded_keymap.chord_for(&Action::FirstMove),
        Some(KeyChord::unmodified(Key::Home))
    );
    assert_eq!(
        reloaded_keymap.chord_for(&Action::FlipBoard),
        Some(KeyChord::unmodified(Key::char('a')))
    );
    assert_eq!(reloaded_keymap.chord_for(&Action::ToggleArrows), None);

    // Reset All Defaults clears `[shortcuts]` from disk and restores defaults.
    pref.invoke_shortcuts_reset_all();
    assert!(!pref.get_shortcuts_has_overrides());
    assert_eq!(
        controller.borrow().keymap.chord_for(&Action::FirstMove),
        Some(KeyChord::shift(Key::Left))
    );
    let on_disk = std::fs::read_to_string(&cfg_path).expect("read config");
    assert!(!on_disk.contains("[shortcuts]"), "{on_disk}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn headless_an_open_menu_gets_the_arrow_keys_before_the_board() {
    use slint::LogicalPosition;
    use slint::platform::{PointerEventButton, WindowEvent};

    init_headless_slint_platform();
    let dir = make_temp_test_dir("menu_arrows");
    let recent = dir.join("recent.pgn");
    let mut config = ConfigStore::load_from_path(dir.join("config.toml"));
    config
        .update_recent_files(|config| config.add_recent_file(&recent))
        .expect("config saved");
    let file_requests = Rc::new(RefCell::new(Vec::new()));
    let controller = Rc::new(RefCell::new(UiController::with_sinks(
        HashMap::new(),
        config,
        Box::new(RecordingClipboard::default()),
        Box::new(RecordingFileIo {
            requests: Rc::clone(&file_requests),
            events: Rc::new(RefCell::new(Vec::new())),
        }),
    )));
    let window = MainWindow::new().expect("MainWindow must instantiate headlessly");
    wire_ui_callbacks(&window, Rc::clone(&controller));
    controller.borrow_mut().sync_all(&window);
    window.show().expect("show");

    let press = |key: SlintKey| {
        let text = SharedString::from(key);
        let send = |event| window.window().dispatch_event(event);
        send(WindowEvent::KeyPressed { text: text.clone() });
        send(WindowEvent::KeyReleased { text });
        slint::platform::update_timers_and_animations();
    };
    let open_file_menu = || {
        let position = LogicalPosition::new(20.0, 18.0);
        let button = PointerEventButton::Left;
        window
            .window()
            .dispatch_event(WindowEvent::PointerPressed { position, button });
        window
            .window()
            .dispatch_event(WindowEvent::PointerReleased { position, button });
        slint::platform::update_timers_and_animations();
    };
    let current_san = || {
        let ctrl = controller.borrow();
        let incoming = ctrl.state.current_node().incoming();
        incoming.map(|m| m.san.clone()).unwrap_or_default()
    };

    // On 1... c5 every arrow key has something to do on the board.
    controller.borrow_mut().dispatch(
        &window,
        Action::ApplySmartPaste("1. e4 e5 (1... c5 2. Nf3) (1... e6) 2. Nf3 *".to_owned()),
    );
    for action in [Action::FirstMove, Action::NextMove, Action::NextMove] {
        controller.borrow_mut().dispatch(&window, action);
    }
    press(SlintKey::DownArrow);
    assert_eq!(current_san(), "c5");
    for id in ["prev-move", "next-move", "prev-variation", "next-variation"] {
        assert!(menu_row(&window, id).enabled, "{id}");
    }

    // File -> Open Recent: Right opens the submenu, Left closes it, and Enter chooses its file.
    open_file_menu();
    for _ in 0..5 {
        press(SlintKey::DownArrow);
    }
    press(SlintKey::UpArrow);
    press(SlintKey::RightArrow);
    press(SlintKey::LeftArrow);
    press(SlintKey::RightArrow);
    press(SlintKey::DownArrow);
    assert_eq!(current_san(), "c5", "the board must not move below a menu");
    assert_eq!(file_requests.borrow().as_slice(), []);
    press(SlintKey::Return);
    assert_eq!(
        file_requests.borrow().as_slice(),
        [FileIoRequest::ReadPgnFile {
            path: recent.clone()
        }]
    );

    // With the menu closed, by choosing or with Esc, the keys belong to the board again.
    press(SlintKey::RightArrow);
    assert_eq!(current_san(), "Nf3");
    open_file_menu();
    press(SlintKey::LeftArrow);
    assert_eq!(current_san(), "Nf3", "Left closes a menu without a parent");
    open_file_menu();
    press(SlintKey::Escape);
    press(SlintKey::LeftArrow);
    assert_eq!(current_san(), "c5");
    press(SlintKey::DownArrow);
    assert_eq!(current_san(), "e6");
    press(SlintKey::UpArrow);
    assert_eq!(current_san(), "c5");

    controller.borrow_mut().stop_all_timers();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn headless_mistake_jumps_from_keyboard_and_menu_with_status_notes() {
    use slint::platform::WindowEvent;
    use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};

    let sw_window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    sw_window.set_size(slint::PhysicalSize::new(1020, 700));
    let _ = slint::platform::set_platform(Box::new(HeadlessPlatform {
        window: Rc::clone(&sw_window),
    }));

    let config_dir = make_temp_test_dir("mistake_jumps");
    let controller = Rc::new(RefCell::new(UiController::with_sinks(
        HashMap::new(),
        ConfigStore::load_from_path(config_dir.join("config.toml")),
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
    let window = MainWindow::new().expect("MainWindow must instantiate headlessly");
    wire_ui_callbacks(&window, Rc::clone(&controller));
    controller.borrow_mut().sync_all(&window);

    let press_m = || {
        sw_window.dispatch_event(WindowEvent::KeyPressed { text: "m".into() });
        sw_window.dispatch_event(WindowEvent::KeyReleased { text: "m".into() });
    };
    let press_shift_m = || {
        let shift = SharedString::from(SlintKey::Shift);
        sw_window.dispatch_event(WindowEvent::KeyPressed {
            text: shift.clone(),
        });
        sw_window.dispatch_event(WindowEvent::KeyPressed { text: "M".into() });
        sw_window.dispatch_event(WindowEvent::KeyReleased { text: "M".into() });
        sw_window.dispatch_event(WindowEvent::KeyReleased { text: shift });
    };
    let current_san = || {
        controller
            .borrow()
            .state
            .current_node()
            .incoming()
            .map(|m| m.san.clone())
    };
    let banner = || window.get_status_banner_text().to_string();

    press_m();
    assert_eq!(banner(), "No moves marked ?!, ?, or ?? on the main line.");
    assert!(!window.get_status_banner_is_error());

    {
        let mut ctrl = controller.borrow_mut();
        ctrl.dispatch(
            &window,
            Action::PgnFileLoaded {
                path: PathBuf::from("game.pgn"),
                games: luft_core::parse_pgn_games("1. e4 e5 $6 2. Nf3 Nc6 3. Bc4 Nd4 $4 4. c3 *")
                    .expect("valid PGN"),
                skipped: None,
            },
        );
        ctrl.dispatch(&window, Action::FirstMove);
    }

    // Each key press moves exactly one mistake: the menu shortcut and the key handler must not
    // both fire.
    press_m();
    assert_eq!(current_san().as_deref(), Some("e5"));
    press_m();
    assert_eq!(current_san().as_deref(), Some("Nd4"));
    press_m();
    assert_eq!(current_san().as_deref(), Some("Nd4"));
    assert_eq!(banner(), "No later mistakes on the main line.");

    // The note goes away with the next position; other messages stay.
    press_shift_m();
    assert_eq!(current_san().as_deref(), Some("e5"));
    assert_eq!(banner(), "");
    controller
        .borrow_mut()
        .set_banner(&window, "Saved game.pgn", false);
    window.invoke_menu_action("next-mistake".into());
    assert_eq!(current_san().as_deref(), Some("Nd4"));
    assert_eq!(banner(), "Saved game.pgn");
    window.invoke_menu_action("prev-mistake".into());
    assert_eq!(current_san().as_deref(), Some("e5"));
    let _ = std::fs::remove_dir_all(config_dir);
}

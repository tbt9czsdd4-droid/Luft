//! Board drawings, comments, and NAGs.

use super::*;

#[test]
fn headless_user_board_drawings_follow_right_drag_flip_navigation_and_clear() {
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
        "luft_m61_user_drawings_{}.toml",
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

    let drawing_argbs = || -> Vec<u32> {
        let model = window.get_user_drawings();
        (0..model.row_count())
            .map(|i| {
                let c = model.row_data(i).expect("drawing").fill;
                (u32::from(c.alpha()) << 24)
                    | (u32::from(c.red()) << 16)
                    | (u32::from(c.green()) << 8)
                    | u32::from(c.blue())
            })
            .collect()
    };

    let sq_center = |sq: Square, flipped: bool| {
        let (col, row) = luft::square_to_grid(sq, flipped);
        ((f32::from(col) + 0.5) / 8.0, (f32::from(row) + 0.5) / 8.0)
    };

    assert!(drawing_argbs().is_empty());
    assert!(!menu_row(&window, "clear-drawings").enabled);

    // Plain right-drag e2 -> e4 shows a translucent green preview, then commits an arrow.
    let (e2x, e2y) = sq_center(Square::E2, false);
    let (e4x, e4y) = sq_center(Square::E4, false);
    window.invoke_board_right_down(e2x, e2y, false, false, false, false);
    assert_eq!(drawing_argbs(), vec![0x8c_15_78_1b]);
    window.invoke_board_pointer_move(e4x, e4y);
    assert_eq!(drawing_argbs(), vec![0x8c_15_78_1b]);
    window.invoke_board_right_up(e4x, e4y);
    assert_eq!(drawing_argbs(), vec![0xc8_15_78_1b]);
    assert!(menu_row(&window, "clear-drawings").enabled);

    // Shift+Alt right-click on d4 commits a yellow circle (rendered beneath arrows).
    let (d4x, d4y) = sq_center(Square::D4, false);
    window.invoke_board_right_down(d4x, d4y, false, false, true, true);
    window.invoke_board_right_up(d4x, d4y);
    assert_eq!(drawing_argbs(), vec![0xc8_e6_8f_00, 0xc8_15_78_1b]);

    // Flipping the board re-orients rendered drawing paths.
    let before_flip = window
        .get_user_drawings()
        .row_data(0)
        .expect("circle")
        .commands;
    window.invoke_menu_action(SharedString::from("flip-board"));
    let after_flip = window
        .get_user_drawings()
        .row_data(0)
        .expect("circle")
        .commands;
    assert_ne!(before_flip, after_flip);
    window.invoke_menu_action(SharedString::from("flip-board"));

    // Playing 1. e4 via board left-click preserves root drawings and shows an empty layer on 1. e4.
    window.invoke_board_left_down(e2x, e2y, true);
    window.invoke_board_left_up(e2x, e2y);
    window.invoke_board_left_down(e4x, e4y, true);
    window.invoke_board_left_up(e4x, e4y);
    assert!(drawing_argbs().is_empty());
    assert!(!menu_row(&window, "clear-drawings").enabled);

    // Navigating back to root restores the 2 committed drawings.
    window.invoke_nav_prev();
    assert_eq!(drawing_argbs(), vec![0xc8_e6_8f_00, 0xc8_15_78_1b]);
    assert!(menu_row(&window, "clear-drawings").enabled);

    // Plain left-click on an empty non-move square (a4) clears drawings.
    let (a4x, a4y) = sq_center(Square::A4, false);
    window.invoke_board_left_down(a4x, a4y, true);
    window.invoke_board_left_up(a4x, a4y);
    assert!(drawing_argbs().is_empty());
    assert!(!menu_row(&window, "clear-drawings").enabled);

    // Alt right-click draws a blue circle, and `C` (or menu clear-drawings) clears it.
    window.invoke_board_right_down(d4x, d4y, false, false, true, false);
    window.invoke_board_right_up(d4x, d4y);
    assert_eq!(drawing_argbs(), vec![0xc8_00_30_88]);
    assert!(window.invoke_key_pressed_event(
        SharedString::from("c"),
        false,
        false,
        false,
        false,
        false
    ));
    assert!(drawing_argbs().is_empty());
    assert!(!menu_row(&window, "clear-drawings").enabled);

    let _ = std::fs::remove_file(&config_path);
}

#[test]
fn headless_annotation_ui_comment_editor_nags_context_menu_and_pgn_round_trip() {
    use slint::platform::WindowEvent;
    use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
    use std::cell::Cell;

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
        std::env::temp_dir().join(format!("luft_m63_annotations_{}.toml", std::process::id()));
    let pgn_path =
        std::env::temp_dir().join(format!("luft_m63_roundtrip_{}.pgn", std::process::id()));
    let _ = std::fs::remove_file(&config_path);
    let _ = std::fs::remove_file(&pgn_path);

    let clipboard_writes = Rc::new(RefCell::new(Vec::new()));
    let window = MainWindow::new().expect("create MainWindow");
    let controller = Rc::new(RefCell::new(UiController::with_sinks(
        HashMap::new(),
        ConfigStore::load_from_path(config_path.clone()),
        Box::new(RecordingClipboard {
            writes: Rc::clone(&clipboard_writes),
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

    // Load a PGN with prose, clock/eval tags, drawings, and a nested variation.
    let seed_pgn = "\
[Event \"M6.3 Test\"]\n\
[Site \"?\"]\n\
[Date \"2026.12.17\"]\n\
[Round \"?\"]\n\
[White \"A\"]\n\
[Black \"B\"]\n\
[Result \"*\"]\n\n\
{ Root note [%csl Gd4] } 1. e4 { Initial e4 note [%eval 0.25] [%clk 0:09:58.7] [%cal Ge2e4] } 1... e5 (1... c5 2. Nf3 (2. Nc3 Nc6) 2... d6) 2. Nf3 *";
    controller
        .borrow_mut()
        .dispatch(&window, Action::ApplySmartPaste(seed_pgn.to_owned()));

    assert!(window.get_move_is_at_root());
    assert_eq!(window.get_comment_text().as_str(), "Root note");
    assert_eq!(window.get_current_move_nag(), 0);

    // Alt+1 on root does nothing.
    assert!(window.invoke_key_pressed_event(
        SharedString::from("1"),
        false,
        false,
        true,
        false,
        false,
    ));
    assert_eq!(window.get_current_move_nag(), 0);

    // Edit root comment; root drawing `[%csl Gd4]` stays intact.
    window.invoke_comment_edited(SharedString::from("Updated root note"));
    assert_eq!(
        controller.borrow().state.current_annotations().comment,
        "Updated root note"
    );
    assert_eq!(
        controller
            .borrow()
            .state
            .current_annotations()
            .drawings
            .len(),
        1
    );

    // Step to 1. e4: comment editor loads prose; move row shows comment indicator.
    window.invoke_nav_next();
    assert_eq!(window.get_comment_text().as_str(), "Initial e4 note");
    let e4_row = window.get_move_rows().row_data(0).expect("row 0");
    let e4_raw = e4_row.white_node_id;
    assert!(e4_row.white_has_comment);
    assert!(!e4_row.black_has_comment);

    // Edit 1. e4 comment prose and confirm [%eval], [%clk], and [%cal] survive untouched.
    window.invoke_comment_edited(SharedString::from("Best by test."));
    {
        let ctrl = controller.borrow();
        let ann = ctrl.state.current_annotations();
        assert_eq!(ann.comment, "Best by test.");
        assert_eq!(ann.eval.as_deref(), Some("0.25"));
        assert_eq!(ann.clock.as_deref(), Some("0:09:58.7"));
        assert_eq!(ann.drawings.len(), 1);
    }

    // NAG shortcuts Alt+1..Alt+6 set, replace, and toggle move-assessment NAGs.
    for (digit, expected_nag, expected_sym) in [
        ("1", 1, "!"),
        ("2", 2, "?"),
        ("3", 3, "!!"),
        ("4", 4, "??"),
        ("5", 5, "!?"),
        ("6", 6, "?!"),
    ] {
        assert!(window.invoke_key_pressed_event(
            SharedString::from(digit),
            false,
            false,
            true,
            false,
            false,
        ));
        assert_eq!(window.get_current_move_nag(), expected_nag);
        assert_eq!(
            window.get_move_status_title().as_str(),
            format!("1. e4{expected_sym}")
        );
        assert_eq!(
            window
                .get_move_rows()
                .row_data(0)
                .expect("row 0")
                .white_text
                .as_str(),
            format!("e4{expected_sym}")
        );
    }
    // Pressing Alt+6 again toggles `?!` off.
    assert!(window.invoke_key_pressed_event(
        SharedString::from("6"),
        false,
        false,
        true,
        false,
        false,
    ));
    assert_eq!(window.get_current_move_nag(), 0);
    assert_eq!(window.get_move_status_title().as_str(), "1. e4");

    // Quick NAG chip toggle sets `!`.
    window.invoke_move_nag_toggled(1);
    assert_eq!(window.get_current_move_nag(), 1);
    assert_eq!(window.get_move_status_title().as_str(), "1. e4!");

    // Focus comment editor: NoTextInput shortcuts are suppressed, Global shortcuts still work.
    window.invoke_focus_comment_editor();
    assert!(window.get_comment_focused());
    assert!(!window.invoke_key_pressed_event(
        SharedString::from("f"),
        false,
        false,
        false,
        false,
        true,
    ));
    assert!(!menu_row(&window, "flip-board").checked);
    assert!(!window.invoke_key_pressed_event(
        SharedString::from("c"),
        false,
        false,
        false,
        false,
        true,
    ));
    assert!(menu_row(&window, "clear-drawings").enabled);
    assert!(!window.invoke_key_pressed_event(
        SharedString::from(SlintKey::LeftArrow),
        false,
        false,
        false,
        false,
        true,
    ));
    assert_eq!(window.get_move_status_title().as_str(), "1. e4!");
    // Alt+5 (Global) still works while typing in the comment editor.
    assert!(window.invoke_key_pressed_event(
        SharedString::from("5"),
        false,
        false,
        true,
        false,
        true,
    ));
    assert_eq!(window.get_current_move_nag(), 5);

    // Dispatch real Slint key events while `comment-input` is focused: typing `f`, `c`,
    // `a`, `b`, `Space`, `LeftArrow`, and `Backspace` must stay inside the comment editor
    // rather than firing single-key or navigation shortcuts, and `Esc` returns focus.
    for key_text in [
        SharedString::from(" "),
        SharedString::from("f"),
        SharedString::from("c"),
        SharedString::from("a"),
        SharedString::from("b"),
        SharedString::from(SlintKey::LeftArrow),
        SharedString::from(SlintKey::Backspace),
    ] {
        window.window().dispatch_event(WindowEvent::KeyPressed {
            text: key_text.clone(),
        });
        window
            .window()
            .dispatch_event(WindowEvent::KeyReleased { text: key_text });
    }
    assert!(!menu_row(&window, "flip-board").checked);
    assert!(menu_row(&window, "clear-drawings").enabled);
    assert!(menu_row(&window, "show-engine-arrows").checked);
    assert!(menu_row(&window, "show-eval-bar").checked);
    assert!(!window.get_menu_analysis_enabled());
    assert_eq!(window.get_move_status_title().as_str(), "1. e4!?");
    assert!(
        window.get_comment_text().as_str().contains("fcb"),
        "expected typed characters (minus backspaced 'a') in comment editor, got {:?}",
        window.get_comment_text()
    );
    // Restore clean comment text before round-trip checks.
    window.invoke_comment_edited(SharedString::from("Best by test."));

    let esc = SharedString::from(SlintKey::Escape);
    window
        .window()
        .dispatch_event(WindowEvent::KeyPressed { text: esc.clone() });
    window
        .window()
        .dispatch_event(WindowEvent::KeyReleased { text: esc });
    assert!(!window.get_comment_focused());

    // Move-list ContextMenu: prepare on main-line move vs variation move.
    window.invoke_move_context_menu_prepare(e4_raw);
    assert_eq!(window.get_context_menu_node_id(), e4_raw);
    assert!(!window.get_context_menu_can_promote());
    assert!(window.get_context_menu_can_delete());
    assert!(window.get_context_menu_can_set_nag());
    assert_eq!(window.get_context_menu_nag(), 5);

    // Locate 1... c5 and nested 2. Nc3 variation tokens.
    let find_token_id = |needle: &str| -> i32 {
        let rows = window.get_move_rows();
        for i in 0..rows.row_count() {
            let row = rows.row_data(i).expect("row");
            if row.is_variation {
                for j in 0..row.tokens.row_count() {
                    let tok = row.tokens.row_data(j).expect("tok");
                    if tok.text.as_str().contains(needle) {
                        return tok.node_id;
                    }
                }
            }
        }
        panic!("could not find variation token `{needle}`");
    };

    let c5_raw = find_token_id("c5");
    let nc3_raw = find_token_id("Nc3");

    window.invoke_move_context_menu_prepare(c5_raw);
    assert!(window.get_context_menu_can_promote());
    assert!(window.get_context_menu_can_delete());
    assert!(window.get_context_menu_can_set_nag());
    assert_eq!(window.get_context_menu_nag(), 0);

    // ContextMenu -> Set NAG (`!!`), then Edit Comment, then Clear NAG.
    window.invoke_move_context_action(c5_raw, SharedString::from("nag-3"));
    assert_eq!(window.get_move_status_title().as_str(), "1... c5!!");
    assert_eq!(window.get_current_move_nag(), 3);

    window.invoke_move_context_action(c5_raw, SharedString::from("edit-comment"));
    assert!(window.get_comment_focused());
    window.invoke_comment_edited(SharedString::from("Sharp Sicilian"));

    window.invoke_move_context_menu_prepare(c5_raw);
    assert_eq!(window.get_context_menu_nag(), 3);
    window.invoke_move_context_action(c5_raw, SharedString::from("nag-clear"));
    assert_eq!(window.get_current_move_nag(), 0);
    // Re-apply `!` on c5 so it survives the round-trip check.
    window.invoke_move_context_action(c5_raw, SharedString::from("nag-1"));
    assert_eq!(window.get_current_move_nag(), 1);

    // ContextMenu -> Promote to Main Line on nested `2. Nc3`, then Delete From Here on `2... Nc6`.
    let nc6_raw = find_token_id("Nc6");
    window.invoke_move_context_action(nc3_raw, SharedString::from("promote-to-main-line"));
    assert!(
        controller
            .borrow()
            .state
            .tree()
            .is_on_main_line(controller.borrow().state.current_node_id())
            .expect("valid node")
    );
    window.invoke_move_context_action(nc6_raw, SharedString::from("delete-from-here"));
    // After deleting 2... Nc6, cursor moves back to 2. Nc3.
    assert_eq!(window.get_move_status_title().as_str(), "2. Nc3");

    // ContextMenu -> Promote Variation on 1... e5 (now a variation after promoting c5/Nc3).
    let e5_raw = find_token_id("e5");
    window.invoke_move_context_action(e5_raw, SharedString::from("promote-variation"));
    assert!(
        controller
            .borrow()
            .state
            .tree()
            .is_on_main_line(controller.borrow().state.current_node_id())
            .expect("valid node")
    );

    // Full M6 gate round-trip: serialize -> write PGN file -> read back -> Copy PGN -> Smart Paste.
    let saved_pgn = controller.borrow().state.store().serialize_all();
    luft::write_pgn_file(&pgn_path, &saved_pgn).expect("write PGN file");
    let reloaded_games = luft::read_and_parse_pgn_file(&pgn_path)
        .expect("read PGN file")
        .games;
    assert_eq!(reloaded_games.len(), 1);
    assert_eq!(reloaded_games[0].to_pgn(), saved_pgn);

    // Also test clipboard CopyPgn -> NewGame -> SmartPaste round-trip.
    let copy_seen = Cell::new(false);
    window.invoke_menu_action(SharedString::from("copy-pgn"));
    let copied_pgn = clipboard_writes
        .borrow()
        .last()
        .cloned()
        .expect("copied PGN");
    copy_seen.set(!copied_pgn.is_empty());
    assert!(copy_seen.get());

    window.invoke_menu_action(SharedString::from("new-game"));
    assert_eq!(window.get_comment_text().as_str(), "");
    controller
        .borrow_mut()
        .dispatch(&window, Action::ApplySmartPaste(copied_pgn.clone()));
    assert_eq!(window.get_comment_text().as_str(), "Updated root note");
    assert_eq!(controller.borrow().state.tree().to_pgn(), copied_pgn);

    // Verify 1. e4 kept its prose, NAG `!?`, drawing, eval, and clock after reload.
    window.invoke_nav_next();
    assert_eq!(window.get_comment_text().as_str(), "Best by test.");
    assert_eq!(window.get_current_move_nag(), 5);
    {
        let ctrl = controller.borrow();
        let ann = ctrl.state.current_annotations();
        assert_eq!(ann.eval.as_deref(), Some("0.25"));
        assert_eq!(ann.clock.as_deref(), Some("0:09:58.7"));
        assert_eq!(ann.drawings.len(), 1);
    }

    let _ = std::fs::remove_file(&config_path);
    let _ = std::fs::remove_file(&pgn_path);
}

//! Board Editor editing and loading.

use super::*;

#[test]
fn board_editor_window_opens_from_menu_and_shortcut_and_edits_independently() {
    use luft::square_to_grid;
    use luft_core::{Piece, Role};
    use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};

    struct BoardEditorTestPlatform;
    impl slint::platform::Platform for BoardEditorTestPlatform {
        fn create_window_adapter(
            &self,
        ) -> std::result::Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError>
        {
            let win = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
            win.set_size(slint::PhysicalSize::new(1020, 700));
            Ok(win as Rc<dyn slint::platform::WindowAdapter>)
        }
    }
    let _ = slint::platform::set_platform(Box::new(BoardEditorTestPlatform));

    let dir = std::env::temp_dir().join(format!("luft-board-editor-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create test dir");
    let cfg_path = dir.join("config.toml");
    let mut store = ConfigStore::load_from_path(cfg_path);
    store
        .upsert_engine_profile(EngineProfile {
            id: "sf".to_owned(),
            name: "Stockfish".to_owned(),
            path: PathBuf::from("/usr/bin/stockfish"),
            ..EngineProfile::default()
        })
        .expect("add stockfish profile");
    let link = RecordingLink::default();
    let factory: EngineFactory = {
        let link = link.clone();
        Box::new(move |profile: &EngineProfile| {
            let (_tx, rx) = std::sync::mpsc::channel();
            Ok(EngineSession::with_link(
                profile,
                Box::new(link.clone()),
                rx,
            ))
        })
    };
    let controller = Rc::new(RefCell::new(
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
        .with_engine_factory(factory),
    ));

    let window = MainWindow::new().expect("MainWindow");
    let editor_win = BoardEditorWindow::new().expect("BoardEditorWindow");
    wire_ui_callbacks(&window, Rc::clone(&controller));
    wire_board_editor_callbacks(&window, &editor_win, Rc::clone(&controller));
    controller.borrow_mut().sync_all(&window);

    // Play 1. e4 and turn on analysis in the main window.
    controller
        .borrow_mut()
        .dispatch(&window, Action::PlaySanMove("e4".to_owned()));
    controller
        .borrow_mut()
        .dispatch(&window, Action::SetAnalysis(true));
    let main_fen_after_e4 = controller.borrow().state.current_position().to_fen();
    assert!(controller.borrow().state.analysis_enabled());

    // Open via File -> Setup Position... menu item; pre-populates from 1. e4 without
    // disturbing the main window or stopping analysis.
    window.invoke_menu_action(SharedString::from(MenuCommand::SetupPosition.as_id()));
    assert!(controller.borrow().board_editor_visible);
    assert_eq!(
        controller.borrow().board_editor_state.draft().to_fen(),
        main_fen_after_e4
    );
    assert_eq!(editor_win.get_squares().row_count(), 64);
    assert_eq!(editor_win.get_top_palette().row_count(), 6);
    assert_eq!(editor_win.get_bottom_palette().row_count(), 6);
    assert_eq!(
        editor_win
            .get_top_palette()
            .row_data(0)
            .expect("top palette 0")
            .code
            .as_str(),
        "bK"
    );
    assert_eq!(
        editor_win
            .get_bottom_palette()
            .row_data(0)
            .expect("bottom palette 0")
            .code
            .as_str(),
        "wK"
    );

    let sq_center = |sq: Square, flipped: bool| {
        let (col, row) = square_to_grid(sq, flipped);
        ((f32::from(col) + 0.5) / 8.0, (f32::from(row) + 0.5) / 8.0)
    };

    // Drag White Queen from palette onto d4 -> drag ghost activates, then drops wQ on d4.
    let (d4x, d4y) = sq_center(Square::D4, false);
    editor_win.invoke_palette_pointer_down(SharedString::from("wQ"), 0.2, 1.08);
    assert_eq!(editor_win.get_active_tool_kind(), 2);
    editor_win.invoke_pointer_move(d4x, d4y);
    assert!(editor_win.get_drag_active());
    editor_win.invoke_pointer_up(d4x, d4y);
    assert!(!editor_win.get_drag_active());
    assert_eq!(
        controller
            .borrow()
            .board_editor_state
            .draft()
            .piece_at(Square::D4),
        Some(Piece {
            color: Color::White,
            role: Role::Queen
        })
    );

    // Click-to-stamp White Queen onto c4, then click c4 again to toggle it off.
    let (c4x, c4y) = sq_center(Square::C4, false);
    editor_win.invoke_board_left_down(c4x, c4y);
    editor_win.invoke_pointer_up(c4x, c4y);
    assert_eq!(
        controller
            .borrow()
            .board_editor_state
            .draft()
            .piece_at(Square::C4),
        Some(Piece {
            color: Color::White,
            role: Role::Queen
        })
    );
    editor_win.invoke_board_left_down(c4x, c4y);
    editor_win.invoke_pointer_up(c4x, c4y);
    assert_eq!(
        controller
            .borrow()
            .board_editor_state
            .draft()
            .piece_at(Square::C4),
        None
    );

    // Switch to Pointer tool, drag d4 -> d5, then drag d5 off-board to delete.
    editor_win.invoke_select_pointer_tool();
    assert_eq!(editor_win.get_active_tool_kind(), 0);
    let (d5x, d5y) = sq_center(Square::D5, false);
    editor_win.invoke_board_left_down(d4x, d4y);
    editor_win.invoke_pointer_move(d5x, d5y);
    editor_win.invoke_pointer_up(d5x, d5y);
    assert_eq!(
        controller
            .borrow()
            .board_editor_state
            .draft()
            .piece_at(Square::D4),
        None
    );
    assert_eq!(
        controller
            .borrow()
            .board_editor_state
            .draft()
            .piece_at(Square::D5),
        Some(Piece {
            color: Color::White,
            role: Role::Queen
        })
    );
    editor_win.invoke_board_left_down(d5x, d5y);
    editor_win.invoke_pointer_move(1.2, d5y);
    editor_win.invoke_pointer_up(1.2, d5y);
    assert_eq!(
        controller
            .borrow()
            .board_editor_state
            .draft()
            .piece_at(Square::D5),
        None
    );

    // Right-click deletes the White pawn on e4.
    let (e4x, e4y) = sq_center(Square::E4, false);
    editor_win.invoke_board_right_down(e4x, e4y);
    assert_eq!(
        controller
            .borrow()
            .board_editor_state
            .draft()
            .piece_at(Square::E4),
        None
    );

    // Flip swaps palettes and flips editor only (main window remains unflipped).
    editor_win.invoke_flip_requested();
    assert!(controller.borrow().board_editor_state.flipped());
    assert!(!controller.borrow().state.board_flipped());
    assert_eq!(
        editor_win
            .get_top_palette()
            .row_data(0)
            .expect("flipped top palette 0")
            .code
            .as_str(),
        "wK"
    );
    assert_eq!(
        editor_win
            .get_bottom_palette()
            .row_data(0)
            .expect("flipped bottom palette 0")
            .code
            .as_str(),
        "bK"
    );

    // Clear (preserves side to move: Black after 1. e4), Start Position, and Current Board presets.
    editor_win.invoke_clear_board_requested();
    assert_eq!(
        controller.borrow().board_editor_state.draft().to_fen(),
        "8/8/8/8/8/8/8/8 b - - 0 1"
    );
    editor_win.invoke_start_position_requested();
    assert_eq!(
        controller.borrow().board_editor_state.draft().to_fen(),
        luft_core::PositionState::initial().to_fen()
    );
    editor_win.invoke_current_board_requested();
    assert_eq!(
        controller.borrow().board_editor_state.draft().to_fen(),
        main_fen_after_e4
    );

    // Close editor and reopen via Ctrl+E shortcut; main window position & analysis untouched.
    editor_win.invoke_close_requested();
    assert!(!controller.borrow().board_editor_visible);
    assert_eq!(
        controller.borrow().state.current_position().to_fen(),
        main_fen_after_e4
    );
    assert!(controller.borrow().state.analysis_enabled());

    let is_macos = cfg!(target_os = "macos");
    let handled = window.invoke_key_pressed_event(
        SharedString::from("e"),
        !is_macos,
        is_macos,
        false,
        false,
        false,
    );
    assert!(handled);
    assert!(controller.borrow().board_editor_visible);
    assert_eq!(
        controller.borrow().board_editor_state.draft().to_fen(),
        main_fen_after_e4
    );

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn board_editor_metadata_fen_chess960_shortcuts_and_dual_load_workflow() {
    use std::sync::mpsc::{self, Sender};

    use luft_engine::{EngineEvent, EngineIdentity, parse_line};
    use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};

    struct BoardEditorM113Platform;
    impl slint::platform::Platform for BoardEditorM113Platform {
        fn create_window_adapter(
            &self,
        ) -> std::result::Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError>
        {
            let win = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
            win.set_size(slint::PhysicalSize::new(1020, 700));
            Ok(win as Rc<dyn slint::platform::WindowAdapter>)
        }
    }
    let _ = slint::platform::set_platform(Box::new(BoardEditorM113Platform));

    let dir = std::env::temp_dir().join(format!("luft-board-editor-m113-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create test dir");
    let cfg_path = dir.join("config.toml");
    let mut store = ConfigStore::load_from_path(cfg_path);
    store
        .upsert_engine_profile(EngineProfile {
            id: "sf".to_owned(),
            name: "Stockfish".to_owned(),
            path: PathBuf::from("/usr/bin/stockfish"),
            ..EngineProfile::default()
        })
        .expect("add stockfish profile");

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

    let clip_writes = Rc::new(RefCell::new(Vec::<String>::new()));
    let clip_read = Rc::new(RefCell::new(None::<String>));
    let controller = Rc::new(RefCell::new(
        UiController::with_sinks(
            PieceAtlas::new(),
            store,
            Box::new(RecordingClipboard {
                writes: Rc::clone(&clip_writes),
                next_read: Rc::clone(&clip_read),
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

    let window = MainWindow::new().expect("MainWindow");
    let editor_win = BoardEditorWindow::new().expect("BoardEditorWindow");
    wire_ui_callbacks(&window, Rc::clone(&controller));
    wire_board_editor_callbacks(&window, &editor_win, Rc::clone(&controller));
    controller.borrow_mut().sync_all(&window);

    // Start analysis in the main window and bring mock Stockfish (with UCI_Chess960) to Ready.
    controller
        .borrow_mut()
        .dispatch(&window, Action::SetAnalysis(true));
    assert!(controller.borrow().state.analysis_enabled());
    assert_eq!(launched.borrow().len(), 1);
    let engine_tx = launched.borrow()[0].1.clone();
    let mut options = Vec::new();
    if let luft_engine::EngineLine::Option(opt) =
        parse_line("option name UCI_Chess960 type check default false")
    {
        options.push(opt);
    }
    let identity = EngineIdentity {
        pid: 99,
        name: Some("Stockfish 17".to_owned()),
        author: None,
        kind: EngineKind::AlphaBeta,
        options,
        show_hidden: false,
        skipped_options: Vec::new(),
    };
    engine_tx
        .send(EngineEvent::Ready {
            identity,
            restarts: 0,
        })
        .expect("send ready");
    controller.borrow_mut().poll_engine(&window);
    let _ = link.take();

    // Open Board Editor and verify live metadata sync.
    controller
        .borrow_mut()
        .dispatch(&window, Action::OpenBoardEditor);
    assert!(controller.borrow().board_editor_visible);
    assert!(editor_win.get_position_valid());
    assert!(editor_win.get_turn_is_white());
    assert!(!editor_win.get_is_chess960());
    assert_eq!(editor_win.get_white_castling().row_count(), 2);
    assert_eq!(editor_win.get_black_castling().row_count(), 2);

    // Metadata controls: side to move, castling checkbox, counters -> live FEN updates.
    editor_win.invoke_turn_changed(false);
    editor_win.invoke_castling_toggled(true, SharedString::from("h1"), false);
    editor_win.invoke_halfmoves_stepped(2);
    editor_win.invoke_fullmoves_stepped(3);
    assert_eq!(
        editor_win.get_fen_text().as_str(),
        "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR b Qkq - 2 4"
    );

    // Bidirectional FEN bar: invalid syntax disables Load; valid puzzle FEN re-enables Load.
    editor_win.invoke_fen_edited(SharedString::from("invalid-fen"));
    assert!(editor_win.get_fen_has_error());
    assert!(!editor_win.get_position_valid());

    let puzzle_fen = "4k3/8/8/8/8/8/3Q4/4K3 w - - 0 1";
    editor_win.invoke_fen_edited(SharedString::from(puzzle_fen));
    assert!(!editor_win.get_fen_has_error());
    assert!(editor_win.get_position_valid());

    // Copy FEN button + Ctrl+C shortcut write live FEN to clipboard.
    editor_win.invoke_copy_fen_requested();
    assert_eq!(
        clip_writes.borrow().last().map(String::as_str),
        Some(puzzle_fen)
    );
    assert!(editor_win.get_validation_is_notice());

    let is_macos = cfg!(target_os = "macos");
    // Shortcuts are ignored when a text input has focus.
    assert!(!editor_win.invoke_editor_key_pressed(
        SharedString::from("c"),
        !is_macos,
        is_macos,
        false,
        false,
        true,
    ));
    assert!(editor_win.invoke_editor_key_pressed(
        SharedString::from("c"),
        !is_macos,
        is_macos,
        false,
        false,
        false,
    ));
    assert_eq!(clip_writes.borrow().len(), 2);

    // Ctrl+V shortcut pastes a valid FEN (with en passant candidate) from clipboard.
    let ep_fen = "rnbqkbnr/ppppp1pp/8/4Pp2/8/8/PPPP1PPP/RNBQKBNR w KQkq - 0 3";
    *clip_read.borrow_mut() = Some(ep_fen.to_owned());
    assert!(editor_win.invoke_editor_key_pressed(
        SharedString::from("v"),
        !is_macos,
        is_macos,
        false,
        false,
        false,
    ));
    assert_eq!(editor_win.get_ep_options().row_count(), 2);
    editor_win.invoke_ep_selected(SharedString::from("f6"));
    assert!(editor_win.get_fen_text().as_str().contains(" f6 "));

    // Load Position (engine stopped): replaces main game, stops analysis, closes editor.
    editor_win.invoke_fen_edited(SharedString::from(puzzle_fen));
    editor_win.invoke_load_position_requested();
    assert!(!controller.borrow().board_editor_visible);
    assert_eq!(
        controller.borrow().state.current_position().to_fen(),
        puzzle_fen
    );
    assert!(!controller.borrow().state.analysis_enabled());

    // Reopen editor, switch to Chess960, load SP 0, and click Load & Analyze.
    controller
        .borrow_mut()
        .dispatch(&window, Action::OpenBoardEditor);
    editor_win.invoke_castling_mode_changed(true);
    assert!(editor_win.get_is_chess960());
    editor_win.invoke_sp_edited(SharedString::from("960"));
    assert!(!editor_win.get_sp_error().is_empty());
    editor_win.invoke_sp_edited(SharedString::from("0"));
    assert!(editor_win.get_sp_error().is_empty());
    assert_eq!(editor_win.get_white_castling().row_count(), 2);
    assert_eq!(
        editor_win
            .get_white_castling()
            .row_data(0)
            .expect("c960 white rook 0")
            .label
            .as_str(),
        "F (O-O-O)"
    );

    let sp0_fen = editor_win.get_fen_text().to_string();
    let _ = link.take();
    editor_win.invoke_load_and_analyze_requested();
    assert!(!controller.borrow().board_editor_visible);
    assert!(controller.borrow().state.analysis_enabled());
    assert_eq!(
        controller.borrow().state.tree().castling_mode(),
        CastlingMode::Chess960
    );
    assert_eq!(
        controller.borrow().state.current_position().to_fen(),
        sp0_fen
    );

    // Engine may still be finishing its prior stop; deliver bestmove so queued options + go flush.
    engine_tx
        .send(EngineEvent::Line(parse_line("bestmove e2e4")))
        .expect("send bestmove");
    controller.borrow_mut().poll_engine(&window);
    let sent = link.take();
    assert!(
        sent.iter()
            .any(|line| line == "setoption name UCI_Chess960 value true"),
        "expected UCI_Chess960 true after Load & Analyze, got: {sent:?}"
    );
    assert!(
        sent.iter()
            .any(|line| line.starts_with(&format!("position fen {sp0_fen}"))),
        "expected position fen for SP 0, got: {sent:?}"
    );
    assert!(
        sent.iter().any(|line| line.starts_with("go ")),
        "expected engine go command after Load & Analyze, got: {sent:?}"
    );

    let _ = std::fs::remove_dir_all(dir);
}

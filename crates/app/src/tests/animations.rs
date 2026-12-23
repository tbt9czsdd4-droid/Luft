//! Board move animations.

use super::*;

#[test]
fn headless_board_move_animations_overlay_preemption_and_snap_rules() {
    use luft_engine::{
        EngineEvent, EngineIdentity, EngineLine, SearchAction, SearchConfig, SearchInfo,
        SearchKind, SearchLimit, SearchMachine, SearchRequest, parse_line,
    };
    use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};

    struct AnimPlatform;
    impl slint::platform::Platform for AnimPlatform {
        fn create_window_adapter(
            &self,
        ) -> std::result::Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError>
        {
            let win = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
            win.set_size(slint::PhysicalSize::new(1020, 700));
            Ok(win as Rc<dyn slint::platform::WindowAdapter>)
        }
    }
    let _ = slint::platform::set_platform(Box::new(AnimPlatform));

    let dir = std::env::temp_dir().join(format!("luft-anim-m13-2-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create test dir");
    let cfg_path = dir.join("config.toml");

    let controller = Rc::new(RefCell::new(UiController::with_sinks(
        PieceAtlas::new(),
        ConfigStore::load_from_path(cfg_path),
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

    let window = MainWindow::new().expect("MainWindow");
    wire_ui_callbacks(&window, Rc::clone(&controller));
    controller.borrow_mut().sync_all(&window);

    let hidden_grid_coords = |win: &MainWindow| -> Vec<(i32, i32)> {
        let model = win.get_squares();
        (0..model.row_count())
            .filter_map(|i| model.row_data(i))
            .filter(|sq| sq.hide_piece)
            .map(|sq| (sq.col, sq.row))
            .collect()
    };
    let square_center = |sq: Square, flipped: bool| -> (f32, f32) {
        let (col, row) = square_to_grid(sq, flipped);
        ((f32::from(col) + 0.5) / 8.0, (f32::from(row) + 0.5) / 8.0)
    };

    // 0. Idle at rest: no sprites active, timer stopped, no hidden squares.
    assert!(!window.get_anim_0_active());
    assert!(!window.get_anim_1_active());
    assert!(!controller.borrow().is_board_animation_timer_running());
    assert!(hidden_grid_coords(&window).is_empty());

    // Load a sample game with castling; GameReplaced snaps.
    let tree = luft_core::parse_pgn("1. e4 e5 2. Nf3 Nc6 3. Bb5 a6 4. Ba4 Nf6 5. O-O Be7 *")
        .expect("parse game");
    let main_line = tree.main_line();
    let node_e4 = main_line[1];
    let node_nf6 = main_line[8];
    controller.borrow_mut().dispatch(
        &window,
        Action::PgnFileLoaded {
            path: dir.join("game.pgn"),
            games: vec![tree],
            skipped: None,
        },
    );
    assert!(!window.get_anim_0_active());
    assert!(!controller.borrow().is_board_animation_timer_running());

    // 1. 1-ply forward via scroll wheel -> 1. e4 animates e2 (4,6) -> e4 (4,4).
    window.invoke_board_wheel_scrolled(-60.0);
    assert!(window.get_anim_0_active());
    assert!(!window.get_anim_1_active());
    assert!((window.get_anim_0_col() - 4.0).abs() < 1e-4);
    assert!((window.get_anim_0_row() - 6.0).abs() < 1e-4);
    assert_eq!(hidden_grid_coords(&window), vec![(4, 4)]);
    assert!(controller.borrow().is_board_animation_timer_running());

    // Mid-flight tick updates only scalar coordinates while keeping e4 hidden.
    let mid_tick = controller
        .borrow_mut()
        .tick_board_animation(&window, Instant::now() + Duration::from_millis(50));
    assert_eq!(mid_tick, AnimationTick::InFlight);
    assert!(window.get_anim_0_active());
    assert!(window.get_anim_0_row() < 6.0 && window.get_anim_0_row() > 4.0);
    assert_eq!(hidden_grid_coords(&window), vec![(4, 4)]);
    assert!(controller.borrow().is_board_animation_timer_running());

    // Finish tick clears sprites, unhides e4 in place, and stops the timer immediately.
    let end_tick = controller
        .borrow_mut()
        .tick_board_animation(&window, Instant::now() + Duration::from_millis(150));
    assert_eq!(end_tick, AnimationTick::Finished);
    assert!(!window.get_anim_0_active());
    assert!(!window.get_anim_1_active());
    assert!(hidden_grid_coords(&window).is_empty());
    assert!(!controller.borrow().is_board_animation_timer_running());

    // 2. Rapid scrolling / instant preemption: step back to root, then rapidly forward x2.
    window.invoke_board_wheel_scrolled(60.0);
    assert!(window.get_anim_0_active());
    assert_eq!(hidden_grid_coords(&window), vec![(4, 6)]); // e2 hidden on backward step

    window.invoke_board_wheel_scrolled(-60.0); // preempt -> 1. e4
    assert!(window.get_anim_0_active());
    assert_eq!(hidden_grid_coords(&window), vec![(4, 4)]); // e2 unhidden, e4 hidden

    window.invoke_board_wheel_scrolled(-60.0); // preempt -> 1... e5
    assert!(window.get_anim_0_active());
    assert!((window.get_anim_0_col() - 4.0).abs() < 1e-4);
    assert!((window.get_anim_0_row() - 1.0).abs() < 1e-4); // e7 start
    assert_eq!(hidden_grid_coords(&window), vec![(4, 3)]); // e4 unhidden, e5 hidden
    assert!(controller.borrow().is_board_animation_timer_running());

    // 3. Distant move-list jump (>1 ply) to 4... Nf6 snaps and cancels in-flight animation.
    window.invoke_move_selected(node_nf6.raw() as i32);
    assert!(!window.get_anim_0_active());
    assert!(!controller.borrow().is_board_animation_timer_running());
    assert!(hidden_grid_coords(&window).is_empty());

    // 4. Castling 5. O-O animates BOTH sprites (slot 0 = rook h1->f1, slot 1 = king e1->g1).
    window.invoke_nav_next();
    assert!(window.get_anim_0_active());
    assert!(window.get_anim_1_active());
    assert!((window.get_anim_0_col() - 7.0).abs() < 1e-4);
    assert!((window.get_anim_0_row() - 7.0).abs() < 1e-4);
    assert!((window.get_anim_1_col() - 4.0).abs() < 1e-4);
    assert!((window.get_anim_1_row() - 7.0).abs() < 1e-4);
    let mut castle_hidden = hidden_grid_coords(&window);
    castle_hidden.sort();
    assert_eq!(castle_hidden, vec![(5, 7), (6, 7)]); // f1 & g1 hidden

    let castle_mid = controller
        .borrow_mut()
        .tick_board_animation(&window, Instant::now() + Duration::from_millis(50));
    assert_eq!(castle_mid, AnimationTick::InFlight);
    assert!(window.get_anim_0_col() < 7.0 && window.get_anim_0_col() > 5.0);
    assert!(window.get_anim_1_col() > 4.0 && window.get_anim_1_col() < 6.0);

    let castle_end = controller
        .borrow_mut()
        .tick_board_animation(&window, Instant::now() + Duration::from_millis(150));
    assert_eq!(castle_end, AnimationTick::Finished);
    assert!(!window.get_anim_0_active());
    assert!(!window.get_anim_1_active());
    assert!(hidden_grid_coords(&window).is_empty());
    assert!(!controller.borrow().is_board_animation_timer_running());

    // Adjacent move-list click (1 ply back to 4... Nf6) animates!
    window.invoke_move_selected(node_nf6.raw() as i32);
    assert!(window.get_anim_0_active());
    assert!(window.get_anim_1_active());

    // Board flip cancels in-flight animation immediately and stops timer.
    window.invoke_nav_flip();
    assert!(!window.get_anim_0_active());
    assert!(!window.get_anim_1_active());
    assert!(!controller.borrow().is_board_animation_timer_running());
    assert!(hidden_grid_coords(&window).is_empty());
    window.invoke_nav_flip(); // restore White-bottom

    // Shift+Left (`FirstMove`) snaps even when 1 ply from root.
    window.invoke_move_selected(node_e4.raw() as i32);
    window.invoke_nav_first();
    assert!(!window.get_anim_0_active());
    assert!(!controller.borrow().is_board_animation_timer_running());
    assert!(hidden_grid_coords(&window).is_empty());

    // 5. New game -> click-click move animates, drag-drop move snaps, drag start cancels!
    controller.borrow_mut().dispatch(&window, Action::NewGame);
    let (e2x, e2y) = square_center(Square::E2, false);
    let (e4x, e4y) = square_center(Square::E4, false);
    let (e7x, e7y) = square_center(Square::E7, false);
    let (e5x, e5y) = square_center(Square::E5, false);

    // Click-click e2 -> e4 animates.
    window.invoke_board_left_down(e2x, e2y, true);
    window.invoke_board_left_up(e2x, e2y);
    window.invoke_board_left_down(e4x, e4y, true);
    window.invoke_board_left_up(e4x, e4y);
    assert!(window.get_anim_0_active());
    assert_eq!(hidden_grid_coords(&window), vec![(4, 4)]);
    assert!(controller.borrow().is_board_animation_timer_running());

    // Starting a drag on e7 cancels the in-flight e2->e4 glide immediately!
    window.invoke_board_left_down(e7x, e7y, true);
    window.invoke_board_pointer_move(e5x, e5y);
    assert!(!window.get_anim_0_active());
    assert!(!controller.borrow().is_board_animation_timer_running());
    // Only the drag origin (e7 = col 4, row 1) is hidden, NOT e4!
    assert_eq!(hidden_grid_coords(&window), vec![(4, 1)]);

    // Dropping the dragged piece on e5 SNAPS (does not animate!).
    window.invoke_board_left_up(e5x, e5y);
    assert!(!window.get_anim_0_active());
    assert!(!controller.borrow().is_board_animation_timer_running());
    assert!(hidden_grid_coords(&window).is_empty());

    // 6. Hover preview cancels in-flight animation; F1 and engine arrow-click animate!
    let seed_analysis = |ctrl: &mut UiController, node: NodeId, info_line: &str| {
        let mut machine = SearchMachine::new(SearchConfig::default());
        let _ = machine.set_desired(Some(SearchRequest {
            node,
            position: "position startpos".to_owned(),
            side_to_move: ctrl.state.current_position().turn(),
            castling_mode: CastlingMode::Standard,
            limit: SearchLimit::Infinite,
            searchmoves: Vec::new(),
            min_multipv: None,
            kind: SearchKind::Normal,
        }));
        let search = machine
            .handle_event(&EngineEvent::Ready {
                identity: EngineIdentity {
                    pid: 0,
                    name: None,
                    author: None,
                    kind: EngineKind::AlphaBeta,
                    options: Vec::new(),
                    show_hidden: false,
                    skipped_options: Vec::new(),
                },
                restarts: 0,
            })
            .into_iter()
            .find_map(|a| match a {
                SearchAction::Started { search, .. } => Some(search),
                _ => None,
            })
            .expect("search id");
        let EngineLine::Info(info) = parse_line(info_line) else {
            panic!("expected UCI info line");
        };
        let eval = info
            .eval()
            .map(|e| e.to_white_pov(ctrl.state.current_position().turn()));
        ctrl.analysis.apply(&SearchAction::Started {
            search,
            node,
            kind: SearchKind::Normal,
        });
        ctrl.analysis.apply(&SearchAction::Info(SearchInfo {
            search,
            node,
            kind: SearchKind::Normal,
            info,
            eval,
        }));
    };
    let current_after_e5 = controller.borrow().state.current_node_id();
    {
        let mut ctrl = controller.borrow_mut();
        seed_analysis(
            &mut ctrl,
            current_after_e5,
            "info depth 12 multipv 1 score cp 25 pv g1f3 b8c6",
        );
        ctrl.last_analysis_engine_name = Some("MockSF".to_owned());
        ctrl.sync_analysis_view(&window);
        ctrl.sync_engine_arrows(&window);
    }

    // Trigger a 1-ply backward animation, then hover analysis line -> cancels immediately.
    window.invoke_nav_prev();
    assert!(window.get_anim_0_active());
    window.invoke_nav_next(); // back to e5 (animating e7->e5)
    assert!(window.get_anim_0_active());
    window.invoke_analysis_line_hovered(0, 1);
    assert!(!window.get_anim_0_active());
    assert!(!controller.borrow().is_board_animation_timer_running());
    assert!(hidden_grid_coords(&window).is_empty());
    window.invoke_analysis_line_unhovered(0, 1);

    // Press F1 (`PlayEngineLine(0)`) -> plays g1f3 with animation!
    controller
        .borrow_mut()
        .dispatch(&window, Action::PlayEngineLine(0));
    assert!(window.get_anim_0_active());
    assert_eq!(hidden_grid_coords(&window), vec![(5, 5)]); // f3 hidden
    assert!(controller.borrow().is_board_animation_timer_running());
    controller
        .borrow_mut()
        .tick_board_animation(&window, Instant::now() + Duration::from_millis(150));
    assert!(!window.get_anim_0_active());

    // Engine arrowhead click on c6 plays b8c6 with animation!
    let current_after_nf3 = controller.borrow().state.current_node_id();
    {
        let mut ctrl = controller.borrow_mut();
        seed_analysis(
            &mut ctrl,
            current_after_nf3,
            "info depth 12 multipv 1 score cp 20 pv b8c6",
        );
        ctrl.sync_engine_arrows(&window);
    }
    let (c6x, c6y) = square_center(Square::C6, false);
    window.invoke_board_left_down(c6x, c6y, true);
    window.invoke_board_left_up(c6x, c6y);
    assert!(window.get_anim_0_active());
    assert_eq!(hidden_grid_coords(&window), vec![(2, 2)]); // c6 hidden

    // 7. Promotion picker opens and chooses cleanly without lingering animation.
    controller.borrow_mut().dispatch(
        &window,
        Action::LoadFen {
            fen: "k7/4P3/8/8/8/8/8/4K3 w - - 0 1".to_owned(),
            castling_mode: CastlingMode::Standard,
        },
    );
    assert!(!window.get_anim_0_active());
    let (e7x, e7y) = square_center(Square::E7, false);
    let (e8x, e8y) = square_center(Square::E8, false);
    window.invoke_board_left_down(e7x, e7y, true);
    window.invoke_board_left_up(e7x, e7y);
    window.invoke_board_left_down(e8x, e8y, true);
    window.invoke_board_left_up(e8x, e8y);
    assert!(window.get_promotion_active());
    assert!(!window.get_anim_0_active());
    window.invoke_promotion_chosen(0);
    assert!(!window.get_promotion_active());
    assert!(!window.get_anim_0_active());
    assert!(!controller.borrow().is_board_animation_timer_running());
    assert!(hidden_grid_coords(&window).is_empty());

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn headless_batch_analysis_follow_animates_single_ply_and_snaps_jumps() {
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

    let dir = std::env::temp_dir().join(format!(
        "luft_m134_batch_anim_{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).expect("temp dir");

    let mut cfg_store = ConfigStore::in_memory(dir.join("config.toml"));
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

    let hidden_grid_coords = |win: &MainWindow| -> Vec<(i32, i32)> {
        let model = win.get_squares();
        (0..model.row_count())
            .filter_map(|i| model.row_data(i))
            .filter(|sq| sq.hide_piece)
            .map(|sq| (sq.col, sq.row))
            .collect()
    };

    // --- Part 1: Backwards batch follow (1. f3 e5 2. g4 Qh4#) ---
    for san in ["f3", "e5", "g4", "Qh4#"] {
        controller
            .borrow_mut()
            .dispatch(&window, Action::PlaySanMove(san.to_owned()));
    }
    let main_line = controller.borrow().state.tree().main_line();
    let (root_id, f3_id, e5_id, g4_id) = (main_line[0], main_line[1], main_line[2], main_line[3]);
    controller.borrow_mut().dispatch(&window, Action::FirstMove);
    assert_eq!(controller.borrow().state.current_node_id(), root_id);

    controller
        .borrow_mut()
        .dispatch(&window, Action::OpenGameAnalysis);
    window.invoke_game_analysis_limit_kind_selected(1); // Depth
    window.invoke_game_analysis_limit_preset_selected(0); // 12
    window.invoke_game_analysis_start_requested();
    assert!(window.get_batch_running());
    assert!(window.get_batch_follow_board());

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

    // Initial multi-ply jump root -> g4 snaps cleanly (no animation).
    assert_eq!(controller.borrow().state.current_node_id(), g4_id);
    assert!(!window.get_anim_0_active());
    assert!(!controller.borrow().is_board_animation_timer_running());
    assert!(hidden_grid_coords(&window).is_empty());

    // Step 0 (`g4`) completes -> board follows 1 ply back to `e5` with White pawn g4 (6,4) -> g2 (6,6).
    sf_tx
        .send(EngineEvent::Line(parse_line(
            "info depth 12 multipv 1 score mate 1 pv d8h4",
        )))
        .expect("info g4");
    sf_tx
        .send(EngineEvent::Line(parse_line("bestmove d8h4")))
        .expect("bm g4");
    controller.borrow_mut().poll_engine(&window);

    assert_eq!(controller.borrow().state.current_node_id(), e5_id);
    assert!(window.get_anim_0_active());
    assert!(!window.get_anim_1_active());
    assert!((window.get_anim_0_col() - 6.0).abs() < 1e-4);
    assert!((window.get_anim_0_row() - 4.0).abs() < 1e-4);
    assert_eq!(hidden_grid_coords(&window), vec![(6, 6)]); // g2 hidden while gliding
    assert!(controller.borrow().is_board_animation_timer_running());

    let mid_tick = controller
        .borrow_mut()
        .tick_board_animation(&window, Instant::now() + Duration::from_millis(50));
    assert_eq!(mid_tick, AnimationTick::InFlight);
    assert!(window.get_anim_0_row() > 4.0 && window.get_anim_0_row() < 6.0);

    let end_tick = controller
        .borrow_mut()
        .tick_board_animation(&window, Instant::now() + Duration::from_millis(150));
    assert_eq!(end_tick, AnimationTick::Finished);
    assert!(!window.get_anim_0_active());
    assert!(!controller.borrow().is_board_animation_timer_running());
    assert!(hidden_grid_coords(&window).is_empty());

    // Stepping 1 ply back pauses follow; clicking Follow glides 1 ply forward (f3 -> e5).
    window.invoke_nav_prev();
    assert_eq!(controller.borrow().state.current_node_id(), f3_id);
    assert!(!window.get_batch_follow_board());
    controller
        .borrow_mut()
        .tick_board_animation(&window, Instant::now() + Duration::from_millis(150));

    window.invoke_batch_follow_toggled();
    assert!(window.get_batch_follow_board());
    assert_eq!(controller.borrow().state.current_node_id(), e5_id);
    assert!(window.get_anim_0_active());
    assert!((window.get_anim_0_col() - 4.0).abs() < 1e-4);
    assert!((window.get_anim_0_row() - 1.0).abs() < 1e-4); // e7 -> e5
    assert_eq!(hidden_grid_coords(&window), vec![(4, 3)]); // e5 hidden

    // Jumping to root (>1 ply away) and clicking Follow snaps immediately.
    window.invoke_nav_first();
    assert_eq!(controller.borrow().state.current_node_id(), root_id);
    window.invoke_batch_follow_toggled();
    assert_eq!(controller.borrow().state.current_node_id(), e5_id);
    assert!(!window.get_anim_0_active());
    assert!(!controller.borrow().is_board_animation_timer_running());
    assert!(hidden_grid_coords(&window).is_empty());

    // Multiple steps completing in one poll (`e5 -> f3 -> root`, 2 plies) snap cleanly!
    for (info, bm) in [
        (
            "info depth 12 multipv 1 score cp -20 pv d2d4",
            "bestmove d2d4",
        ),
        (
            "info depth 12 multipv 1 score cp 50 pv e7e5",
            "bestmove e7e5",
        ),
        (
            "info depth 12 multipv 1 score cp 20 pv e2e4",
            "bestmove e2e4",
        ),
    ] {
        sf_tx
            .send(EngineEvent::Line(parse_line(info)))
            .expect("info");
        sf_tx.send(EngineEvent::Line(parse_line(bm))).expect("bm");
    }
    controller.borrow_mut().poll_engine(&window);
    assert!(!window.get_batch_running());
    assert_eq!(controller.borrow().state.current_node_id(), root_id);
    assert!(!window.get_anim_0_active());
    assert!(!controller.borrow().is_board_animation_timer_running());
    assert!(hidden_grid_coords(&window).is_empty());

    // --- Part 2: Forwards batch follow with castling, preemption, and MoveAnimation::Off ---
    let tree = luft_core::parse_pgn("1. e4 e5 2. Nf3 Nc6 3. Bb5 a6 4. Ba4 Nf6 5. O-O Be7 6. Re1 *")
        .expect("parse ruy lopez");
    let ruy_line = tree.main_line();
    let node_nf6 = ruy_line[8];
    let node_oo = ruy_line[9];
    let node_be7 = ruy_line[10];
    let node_re1 = ruy_line[11];
    controller.borrow_mut().dispatch(
        &window,
        Action::PgnFileLoaded {
            path: dir.join("ruy.pgn"),
            games: vec![tree],
            skipped: None,
        },
    );

    controller
        .borrow_mut()
        .dispatch(&window, Action::OpenGameAnalysis);
    window.invoke_game_analysis_full_game_changed(false);
    window.invoke_game_analysis_start_move_changed(SharedString::from("5"));
    window.invoke_game_analysis_end_move_changed(SharedString::from("6"));
    window.invoke_game_analysis_direction_selected(2); // Forwards
    window.invoke_game_analysis_limit_kind_selected(1); // Depth
    window.invoke_game_analysis_limit_preset_selected(0); // 12
    window.invoke_game_analysis_start_requested();
    assert!(window.get_batch_running());

    // Engine is already warm, so Started fired immediately and jumped root -> Nf6 (snap).
    assert_eq!(controller.borrow().state.current_node_id(), node_nf6);
    assert!(!window.get_anim_0_active());
    assert!(!controller.borrow().is_board_animation_timer_running());

    // Complete Nf6 -> follows 1 ply forward to 5. O-O animating BOTH rook & king sprites!
    sf_tx
        .send(EngineEvent::Line(parse_line(
            "info depth 12 multipv 1 score cp 25 pv e1g1",
        )))
        .expect("info nf6");
    sf_tx
        .send(EngineEvent::Line(parse_line("bestmove e1g1")))
        .expect("bm nf6");
    controller.borrow_mut().poll_engine(&window);

    assert_eq!(controller.borrow().state.current_node_id(), node_oo);
    assert!(window.get_anim_0_active());
    assert!(window.get_anim_1_active());
    assert!((window.get_anim_0_col() - 7.0).abs() < 1e-4); // rook h1
    assert!((window.get_anim_0_row() - 7.0).abs() < 1e-4);
    assert!((window.get_anim_1_col() - 4.0).abs() < 1e-4); // king e1
    assert!((window.get_anim_1_row() - 7.0).abs() < 1e-4);
    let mut castle_hidden = hidden_grid_coords(&window);
    castle_hidden.sort();
    assert_eq!(castle_hidden, vec![(5, 7), (6, 7)]); // f1 & g1 hidden
    assert!(controller.borrow().is_board_animation_timer_running());

    // Preempt in-flight castling animation with next 1-ply step 5... Be7 (f8 (5,0) -> e7 (4,1)).
    sf_tx
        .send(EngineEvent::Line(parse_line(
            "info depth 12 multipv 1 score cp 20 pv f8e7",
        )))
        .expect("info oo");
    sf_tx
        .send(EngineEvent::Line(parse_line("bestmove f8e7")))
        .expect("bm oo");
    controller.borrow_mut().poll_engine(&window);

    assert_eq!(controller.borrow().state.current_node_id(), node_be7);
    assert!(window.get_anim_0_active());
    assert!(!window.get_anim_1_active());
    assert!((window.get_anim_0_col() - 5.0).abs() < 1e-4);
    assert!((window.get_anim_0_row() - 0.0).abs() < 1e-4);
    assert_eq!(hidden_grid_coords(&window), vec![(4, 1)]); // only e7 hidden; f1 & g1 unhidden!

    // Disable animations live via MoveAnimation::Off -> next 1-ply step 6. Re1 snaps cleanly.
    controller.borrow_mut().dispatch(
        &window,
        Action::UpdatePreference(PreferenceUpdate::MoveAnimation(MoveAnimation::Off)),
    );
    sf_tx
        .send(EngineEvent::Line(parse_line(
            "info depth 12 multipv 1 score cp 25 pv f1e1",
        )))
        .expect("info be7");
    sf_tx
        .send(EngineEvent::Line(parse_line("bestmove f1e1")))
        .expect("bm be7");
    controller.borrow_mut().poll_engine(&window);

    assert_eq!(controller.borrow().state.current_node_id(), node_re1);
    assert!(!window.get_anim_0_active());
    assert!(!window.get_anim_1_active());
    assert!(!controller.borrow().is_board_animation_timer_running());
    assert!(hidden_grid_coords(&window).is_empty());

    let _ = std::fs::remove_dir_all(dir);
}

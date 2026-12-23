//! Ignored benchmarks that need a release build or a real engine.

use super::*;

fn read_rss_kib() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            return rest.split_whitespace().next()?.parse().ok();
        }
    }
    None
}

#[test]
#[ignore = "performance and stress benchmark; run with cargo test --release --bin luft perf_stress_benchmark -- --ignored --nocapture"]
fn perf_stress_benchmark() {
    use luft_engine::{EngineEvent, EngineIdentity, EngineLine, parse_line};
    use slint::platform::software_renderer::{
        MinimalSoftwareWindow, PremultipliedRgbaColor, RepaintBufferType,
    };
    use std::time::Instant;

    let created_windows: Rc<RefCell<Vec<Rc<MinimalSoftwareWindow>>>> =
        Rc::new(RefCell::new(Vec::new()));
    struct BenchPlatform {
        windows: Rc<RefCell<Vec<Rc<MinimalSoftwareWindow>>>>,
    }
    impl slint::platform::Platform for BenchPlatform {
        fn create_window_adapter(
            &self,
        ) -> std::result::Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError>
        {
            let win = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
            win.set_size(slint::PhysicalSize::new(1020, 700));
            self.windows.borrow_mut().push(Rc::clone(&win));
            Ok(win as Rc<dyn slint::platform::WindowAdapter>)
        }
    }
    let _ = slint::platform::set_platform(Box::new(BenchPlatform {
        windows: Rc::clone(&created_windows),
    }));

    let mut framebuffer = vec![PremultipliedRgbaColor::default(); 1020 * 700];
    let render_main = |fb: &mut [PremultipliedRgbaColor]| {
        if let Some(sw) = created_windows.borrow().first() {
            sw.draw_if_needed(|renderer| {
                renderer.render(fb, 1020);
            });
        }
    };

    println!("=== M9.3 Performance & Stress Benchmark (with Slint render) ===");
    let rss0 = read_rss_kib().unwrap_or(0);
    println!("Initial RSS: {:.1} MiB", rss0 as f64 / 1024.0);

    // 1. Startup breakdown
    let t_start = Instant::now();
    let config_path = std::env::temp_dir().join(format!("luft_bench_{}.toml", std::process::id()));
    let _ = std::fs::remove_file(&config_path);
    let t0 = Instant::now();
    let config = ConfigStore::in_memory(config_path.clone());
    let roots = AssetRoots::discover(config.path());
    let d_roots = t0.elapsed();

    let t0 = Instant::now();
    let mut warnings = Vec::new();
    let pieces = load_configured_pieces(&roots, DEFAULT_PIECE_SET, &mut warnings).expect("pieces");
    let d_pieces = t0.elapsed();

    let t0 = Instant::now();
    let (theme, _) = resolve_board_theme(&roots, &config.config().board.theme);
    let d_theme = t0.elapsed();

    let t0 = Instant::now();
    let controller = Rc::new(RefCell::new(UiController::with_sinks(
        pieces,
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
    let d_ctrl = t0.elapsed();

    let t0 = Instant::now();
    let window = MainWindow::new().expect("MainWindow");
    let d_main_win = t0.elapsed();

    let t0 = Instant::now();
    let pref_window = PreferencesWindow::new().expect("PreferencesWindow");
    let d_pref_win = t0.elapsed();

    let t0 = Instant::now();
    let log_window = EngineLogWindow::new().expect("EngineLogWindow");
    let d_log_win = t0.elapsed();

    let t0 = Instant::now();
    controller.borrow_mut().sync_all(&window);
    let (tex, _) = apply_board_theme(&window, &theme, None);
    controller.borrow_mut().set_active_theme(theme, tex);
    wire_ui_callbacks(&window, Rc::clone(&controller));
    wire_preferences_callbacks(&window, &pref_window, Rc::clone(&controller));
    wire_engine_log_callbacks(&window, &log_window, Rc::clone(&controller));
    let d_sync = t0.elapsed();

    let t0 = Instant::now();
    render_main(&mut framebuffer);
    let d_first_frame = t0.elapsed();
    let d_startup_total = t_start.elapsed();
    let rss_after_startup = read_rss_kib().unwrap_or(0);

    println!(
        "Startup total: {:?} (roots={:?}, pieces={:?}, theme={:?}, ctrl={:?}, MainWin={:?}, PrefWin={:?}, LogWin={:?}, sync+wire={:?}, first_frame={:?}) | RSS: {:.1} MiB",
        d_startup_total,
        d_roots,
        d_pieces,
        d_theme,
        d_ctrl,
        d_main_win,
        d_pref_win,
        d_log_win,
        d_sync,
        d_first_frame,
        rss_after_startup as f64 / 1024.0
    );

    // 2. 1,000-game PGN stress
    let pgn_1000 = generate_thousand_game_pgn(1_000);
    println!(
        "\n1,000-game PGN size: {:.2} MiB",
        pgn_1000.len() as f64 / (1024.0 * 1024.0)
    );

    let rss_before_pgn = read_rss_kib().unwrap_or(0);
    let t0 = Instant::now();
    let games = luft_core::parse_pgn_games(&pgn_1000).expect("parse 1000 games");
    let d_parse = t0.elapsed();
    let rss_after_parse = read_rss_kib().unwrap_or(0);
    println!(
        "parse_pgn_games(1000 games): {:?} ({} games) | RSS delta: +{:.1} MiB (total {:.1} MiB)",
        d_parse,
        games.len(),
        (rss_after_parse.saturating_sub(rss_before_pgn)) as f64 / 1024.0,
        rss_after_parse as f64 / 1024.0
    );

    let t0 = Instant::now();
    controller.borrow_mut().dispatch(
        &window,
        Action::PgnFileLoaded {
            path: PathBuf::from("/tmp/bench_1000.pgn"),
            games,
            skipped: None,
        },
    );
    let d_load_dispatch = t0.elapsed();
    let t0 = Instant::now();
    render_main(&mut framebuffer);
    let d_picker_render = t0.elapsed();
    let rss_after_picker = read_rss_kib().unwrap_or(0);
    println!(
        "1000-game picker open: dispatch={:?}, first_render={:?} | RSS: {:.1} MiB (+{:.1} MiB)",
        d_load_dispatch,
        d_picker_render,
        rss_after_picker as f64 / 1024.0,
        (rss_after_picker.saturating_sub(rss_after_parse)) as f64 / 1024.0
    );

    for filter in ["p", "playerw9", "0-1 playerb99", ""] {
        let t0 = Instant::now();
        window.set_game_picker_filter(filter.into());
        window.invoke_game_picker_filter_changed(filter.into());
        let d_filter = t0.elapsed();
        let t0 = Instant::now();
        slint::platform::update_timers_and_animations();
        render_main(&mut framebuffer);
        println!(
            "Picker filter {filter:?}: filter={:?}, render={:?} ({} rows)",
            d_filter,
            t0.elapsed(),
            window.get_game_picker_items().row_count()
        );
    }
    let t0 = Instant::now();
    window.invoke_game_picker_selection_moved(500);
    slint::platform::update_timers_and_animations();
    render_main(&mut framebuffer);
    println!("Picker selection +500 + render: {:?}", t0.elapsed());

    let t0 = Instant::now();
    controller
        .borrow_mut()
        .dispatch(&window, Action::SelectGame(500));
    render_main(&mut framebuffer);
    let d_select = t0.elapsed();
    println!("Action::SelectGame(500) + render: {:?}", d_select);

    let t0 = Instant::now();
    let saved = controller.borrow().state.store().serialize_all();
    let d_serialize = t0.elapsed();
    println!(
        "PgnStore::serialize_all(1000 games): {:?} ({:.2} MiB)",
        d_serialize,
        saved.len() as f64 / (1024.0 * 1024.0)
    );
    drop(saved);
    drop(pgn_1000);

    // 3. Long game navigation (build a 100-move = 200-ply game by repeating knight shuffles)
    let mut long_pgn = String::from("[Event \"Long Game\"]\n\n");
    long_pgn.push_str("1. Nf3 Nf6 2. Ng1 Ng8 ");
    for m in (3..=100).step_by(2) {
        use std::fmt::Write as _;
        let _ = write!(long_pgn, "{m}. Nf3 Nf6 {}. Ng1 Ng8 ", m + 1);
    }
    long_pgn.push('*');
    let long_tree = luft_core::parse_pgn(&long_pgn).expect("long game");
    assert!(long_tree.main_line().len() >= 200);
    controller.borrow_mut().dispatch(
        &window,
        Action::PgnFileLoaded {
            path: PathBuf::from("/tmp/long_200ply.pgn"),
            games: vec![long_tree],
            skipped: None,
        },
    );
    render_main(&mut framebuffer);

    let t0 = Instant::now();
    let mut nav_max = Duration::ZERO;
    for _ in 0..60 {
        let tm = Instant::now();
        controller.borrow_mut().dispatch(&window, Action::NextMove);
        render_main(&mut framebuffer);
        nav_max = nav_max.max(tm.elapsed());
    }
    let d_nav60 = t0.elapsed();
    println!(
        "\nNavigate 60 plies in 200-ply game (with render): total={:?}, avg={:.2} ms/move, max={:.2} ms",
        d_nav60,
        d_nav60.as_secs_f64() * 1000.0 / 60.0,
        nav_max.as_secs_f64() * 1000.0
    );

    // 4. Sustained Stockfish output on the 200-ply game (tests eval_graph + arrows + analysis + render)
    let (tx, rx) = std::sync::mpsc::channel::<EngineEvent>();
    let sent = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let profile = EngineProfile {
        id: "sf-bench".to_owned(),
        name: "Stockfish Bench".to_owned(),
        path: PathBuf::from("/usr/bin/stockfish"),
        ..EngineProfile::default()
    };
    let session = EngineSession::with_link(
        &profile,
        Box::new(RecordingLink(std::sync::Arc::clone(&sent))),
        rx,
    );
    {
        let mut ctrl = controller.borrow_mut();
        ctrl.engine = Some(session);
        ctrl.state.apply(Action::SetAnalysis(true));
        tx.send(EngineEvent::Ready {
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
        .expect("send ready");
        ctrl.poll_engine(&window);
        ctrl.sync_engine(&window);
    }

    let sf_lines = [
        parse_line(
            "info depth 24 seldepth 36 multipv 1 score cp 42 wdl 320 560 120 nodes 45123456 nps 2345678 pv e2e4 c7c5 g1f3 d7d6 d2d4 c5d4 f3d4 g8f6 b1c3 a7a6 f1e2 e7e5",
        ),
        parse_line(
            "info depth 24 seldepth 34 multipv 2 score cp 35 wdl 290 580 130 nodes 45123456 nps 2345678 pv d2d4 d7d5 c2c4 e7e6 b1c3 g8f6 c4d5 e6d5 c1g5 f8e7 e2e3 e8g8",
        ),
        parse_line(
            "info depth 24 seldepth 33 multipv 3 score cp 28 wdl 270 590 140 nodes 45123456 nps 2345678 pv g1f3 d7d5 d2d4 g8f6 c2c4 e7e6 g2g3 f8e7 f1g2 e8g8 e1g1 d5c4",
        ),
    ];

    let mut sf_poll_times = Vec::new();
    let mut sf_render_times = Vec::new();
    for tick in 0..20 {
        for i in 0..500 {
            let mut line = sf_lines[i % 3].clone();
            if let EngineLine::Info(ref mut info) = line {
                info.nodes = Some(100_000 + (tick * 500 + i) as u64 * 100);
                info.depth = Some(15 + (tick as u32 % 12));
                if let Some(luft_core::UciScore::Cp(ref mut cp)) = info.score {
                    *cp += (tick as i32) - 10;
                }
            }
            tx.send(EngineEvent::Line(line)).expect("send");
        }
        let t0 = Instant::now();
        controller.borrow_mut().poll_engine(&window);
        sf_poll_times.push(t0.elapsed());
        let t1 = Instant::now();
        render_main(&mut framebuffer);
        sf_render_times.push(t1.elapsed());
    }
    let avg_ms =
        |v: &[Duration]| v.iter().map(|d| d.as_secs_f64() * 1000.0).sum::<f64>() / v.len() as f64;
    let max_ms = |v: &[Duration]| {
        v.iter()
            .map(|d| d.as_secs_f64() * 1000.0)
            .fold(0.0_f64, f64::max)
    };
    println!(
        "Stockfish UI tick on 200-ply game (500 info/tick, 20 ticks): poll avg={:.2} ms (max {:.2} ms), render avg={:.2} ms (max {:.2} ms)",
        avg_ms(&sf_poll_times),
        max_ms(&sf_poll_times),
        avg_ms(&sf_render_times),
        max_ms(&sf_render_times),
    );

    // 5. Sustained Lc0 output (30 legal moves x VerboseMoveStats + MultiPV per tick)
    let (ltx, lrx) = std::sync::mpsc::channel::<EngineEvent>();
    let lsent = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let lprofile = EngineProfile {
        id: "lc0-bench".to_owned(),
        name: "Lc0 Bench".to_owned(),
        path: PathBuf::from("/usr/bin/lc0"),
        ..EngineProfile::default()
    };
    let lsession = EngineSession::with_link(
        &lprofile,
        Box::new(RecordingLink(std::sync::Arc::clone(&lsent))),
        lrx,
    );
    {
        let mut ctrl = controller.borrow_mut();
        ctrl.analysis.clear();
        ctrl.engine = Some(lsession);
        ltx.send(EngineEvent::Ready {
            identity: EngineIdentity {
                pid: 2,
                name: Some("Lc0 v0.31.0".to_owned()),
                author: None,
                kind: EngineKind::Mcts,
                options: Vec::new(),
                show_hidden: true,
                skipped_options: Vec::new(),
            },
            restarts: 0,
        })
        .expect("send ready");
        ctrl.poll_engine(&window);
        ctrl.sync_engine(&window);
    }
    let legal_ucis: Vec<String> = controller
        .borrow()
        .state
        .current_position()
        .legal_moves()
        .into_iter()
        .map(|m| m.to_uci(luft_core::CastlingMode::Standard).to_string())
        .collect();
    let mut lc0_poll_times = Vec::new();
    let mut lc0_render_times = Vec::new();
    for tick in 0..20_u64 {
        for burst in 0..10_u64 {
            let mut total_n = 0_u64;
            for (mi, uci) in legal_ucis.iter().enumerate() {
                let n = (20 - mi.min(19)) as u64 * (tick * 10 + burst + 1) * 15;
                total_n += n;
                let vline = format!(
                    "info string {uci:<5} (329 ) N: {n:>7} (+1) (P: 5.00%) (WL:  0.05000) (D:  0.500) (M: 50.0) (Q:  0.05000) (U: 0.01000) (S:  0.06000) (V:  0.0400)"
                );
                ltx.send(EngineEvent::Line(parse_line(&vline)))
                    .expect("send");
                let iline = format!(
                    "info depth 12 seldepth 22 multipv {} score cp {} wdl 300 500 200 nodes {total_n} nps 15000 pv {uci}",
                    mi + 1,
                    30 - (mi as i32 * 3)
                );
                ltx.send(EngineEvent::Line(parse_line(&iline)))
                    .expect("send");
            }
            let node_line = format!(
                "info string node  (20  ) N: {total_n:>7} (+0) (P: 0.00%) (WL:  0.05000) (D:  0.500) (M: 50.0) (Q:  0.05000) (U: 0.00000) (S:  0.05000) (V:  0.0400)"
            );
            ltx.send(EngineEvent::Line(parse_line(&node_line)))
                .expect("send");
        }
        let t0 = Instant::now();
        controller.borrow_mut().poll_engine(&window);
        lc0_poll_times.push(t0.elapsed());
        let t1 = Instant::now();
        render_main(&mut framebuffer);
        lc0_render_times.push(t1.elapsed());
    }
    println!(
        "Lc0 UI tick on 200-ply game ({} legal moves x 10 bursts/tick, 20 ticks): poll avg={:.2} ms (max {:.2} ms), render avg={:.2} ms (max {:.2} ms)",
        legal_ucis.len(),
        avg_ms(&lc0_poll_times),
        max_ms(&lc0_poll_times),
        avg_ms(&lc0_render_times),
        max_ms(&lc0_render_times),
    );

    // 6. AssetCatalog::discover (Preferences -> Board & Pieces)
    let rss_before_cat = read_rss_kib().unwrap_or(0);
    let t0 = Instant::now();
    let _ = controller.borrow_mut().ensure_asset_catalog();
    let d_catalog = t0.elapsed();
    let rss_end = read_rss_kib().unwrap_or(0);
    println!(
        "\nAssetCatalog::discover (lazy on Preferences open): {:?} | RSS delta: +{:.1} MiB (final {:.1} MiB)",
        d_catalog,
        (rss_end.saturating_sub(rss_before_cat)) as f64 / 1024.0,
        rss_end as f64 / 1024.0
    );
}

/// Live latency check on a real event loop (opt-in via `--ignored`). Prints navigation to
/// first arrow, the duration of a warm 40-ply batch at 100 ms/move, and idle wakeups.
/// Path: `LUFT_TEST_STOCKFISH`.
#[test]
#[ignore = "requires a local Stockfish binary"]
fn live_engine_latency() {
    use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
    use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};

    type Task = Box<dyn FnOnce() + Send>;
    struct Proxy(std::sync::Mutex<Sender<Task>>);
    impl slint::platform::EventLoopProxy for Proxy {
        fn quit_event_loop(&self) -> std::result::Result<(), slint::EventLoopError> {
            Ok(())
        }
        fn invoke_from_event_loop(
            &self,
            event: Task,
        ) -> std::result::Result<(), slint::EventLoopError> {
            self.0
                .lock()
                .expect("proxy")
                .send(event)
                .map_err(|_| slint::EventLoopError::EventLoopTerminated)
        }
    }
    struct LoopPlatform(Sender<Task>);
    impl slint::platform::Platform for LoopPlatform {
        fn create_window_adapter(
            &self,
        ) -> std::result::Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError>
        {
            let win = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
            win.set_size(slint::PhysicalSize::new(1020, 700));
            Ok(win as Rc<dyn slint::platform::WindowAdapter>)
        }
        fn new_event_loop_proxy(&self) -> Option<Box<dyn slint::platform::EventLoopProxy>> {
            Some(Box::new(Proxy(std::sync::Mutex::new(self.0.clone()))))
        }
    }
    /// Runs the event loop until `done` or `timeout`; returns the number of loop wakeups.
    fn run_until(tasks: &Receiver<Task>, timeout: Duration, done: &dyn Fn() -> bool) -> u32 {
        let deadline = Instant::now() + timeout;
        let mut wakeups = 0;
        while !done() {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            let timer = slint::platform::duration_until_next_timer_update();
            match tasks.recv_timeout(timer.map_or(left, |t| t.min(left))) {
                Ok(task) => {
                    task();
                    wakeups += 1;
                }
                Err(RecvTimeoutError::Timeout) => {
                    wakeups += u32::from(timer.is_some_and(|t| t < left));
                }
                Err(RecvTimeoutError::Disconnected) => panic!("event loop closed"),
            }
            slint::platform::update_timers_and_animations();
        }
        wakeups
    }

    let (task_tx, tasks) = channel();
    slint::platform::set_platform(Box::new(LoopPlatform(task_tx))).expect("platform");
    let stockfish =
        std::env::var("LUFT_TEST_STOCKFISH").unwrap_or_else(|_| "/usr/bin/stockfish".into());
    let dir = make_temp_test_dir("live_latency");
    let mut cfg_store = ConfigStore::in_memory(dir.join("config.toml"));
    cfg_store
        .upsert_engine_profile(EngineProfile {
            id: "sf".to_owned(),
            name: "Stockfish".to_owned(),
            path: stockfish.into(),
            uci_options: BTreeMap::from([("Threads".to_owned(), UciOptionValue::Int(3))]),
            ..EngineProfile::default()
        })
        .expect("profile");
    cfg_store
        .update(|c| c.active_engine = Some("sf".to_owned()))
        .expect("active");
    let window = MainWindow::new().expect("create MainWindow");
    let controller = Rc::new(RefCell::new(UiController::with_sinks(
        HashMap::new(),
        cfg_store,
        Box::new(RecordingClipboard::default()),
        Box::new(RecordingFileIo {
            requests: Rc::new(RefCell::new(Vec::new())),
            events: Rc::new(RefCell::new(Vec::new())),
        }),
    )));
    wire_ui_callbacks(&window, Rc::clone(&controller));
    controller.borrow_mut().sync_all(&window);
    let dispatch = |action| controller.borrow_mut().dispatch(&window, action);
    for uci in "e2e4 e7e5 g1f3 b8c6 f1b5 a7a6 b5a4 g8f6 e1g1 f8e7 f1e1 b7b5 a4b3 d7d6 c2c3 \
                    e8g8 h2h3 c6b8 d2d4 b8d7 b1d2 c8b7 b3c2 f8e8 d2f1 e7f8 f1g3 g7g6 a2a4 c7c5 \
                    d4d5 c5c4 c1g5 h7h6 g5e3 d7c5 d1d2 h6h5 e3g5 f8e7"
        .split_whitespace()
    {
        dispatch(Action::PlayUciMove(uci.to_owned()));
    }
    assert_eq!(controller.borrow().state.tree().main_line().len(), 41);
    let _ = run_until(&tasks, Duration::from_secs(2), &|| {
        controller.borrow().opening_index.is_some()
    });

    let arrows = || window.get_engine_arrows().row_count();
    dispatch(Action::ToggleAnalysis);
    run_until(&tasks, Duration::from_secs(10), &|| arrows() > 0);
    assert!(arrows() > 0, "no analysis from Stockfish");
    let mut latencies = Vec::new();
    let mut first_counts = Vec::new();
    for _ in 0..30 {
        run_until(&tasks, Duration::from_millis(400), &|| false);
        let start = Instant::now();
        dispatch(Action::PrevMove);
        assert_eq!(arrows(), 0, "a new position starts without arrows");
        run_until(&tasks, Duration::from_secs(5), &|| arrows() > 0);
        latencies.push(start.elapsed());
        first_counts.push(arrows());
    }
    // Revisited nodes show their earlier arrows at once and never flash empty.
    for _ in 0..10 {
        dispatch(Action::NextMove);
        run_until(&tasks, Duration::from_millis(400), &|| arrows() == 0);
        assert!(arrows() > 0, "a revisited position lost its arrows");
    }
    latencies.sort_unstable();
    println!(
        "navigation -> first arrow: median {:?}, max {:?}; arrows in first paint: {first_counts:?}",
        latencies[latencies.len() / 2],
        latencies[latencies.len() - 1],
    );
    let wakeups = run_until(&tasks, Duration::from_secs(2), &|| false);
    println!("while analysing: {:.1} wakeups/s", f64::from(wakeups) / 2.0);

    dispatch(Action::OpenGameAnalysis);
    window.invoke_game_analysis_limit_kind_selected(0); // Time per move
    controller.borrow_mut().game_analysis_form.movetime_text = "100ms".to_owned();
    let start = Instant::now();
    window.invoke_game_analysis_start_requested();
    assert!(window.get_batch_running());
    run_until(&tasks, Duration::from_secs(20), &|| {
        !window.get_batch_running()
    });
    assert!(!window.get_batch_running(), "batch did not finish");
    println!("warm 40-ply batch at 100 ms/move: {:?}", start.elapsed());

    run_until(&tasks, Duration::from_millis(500), &|| false);
    let idle = run_until(&tasks, Duration::from_secs(2), &|| false);
    println!("idle wakeups in 2 s: {idle}");
    assert_eq!(idle, 0);
    assert!(!controller.borrow().is_engine_repaint_timer_running());
    controller.borrow_mut().stop_all_timers();
    let _ = std::fs::remove_dir_all(dir);
}

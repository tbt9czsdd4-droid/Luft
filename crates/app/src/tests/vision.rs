//! Image paste and position recognition review.

use super::*;

#[test]
fn smart_paste_image_priority_file_import_and_vision_worker_handoff() {
    use luft_vision::{
        BoardOrientation, OrientationEstimate, PieceClass, SideToMoveInference, SquareRecognition,
    };
    use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};

    struct VisionM125Platform;
    impl slint::platform::Platform for VisionM125Platform {
        fn create_window_adapter(
            &self,
        ) -> std::result::Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError>
        {
            let win = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
            win.set_size(slint::PhysicalSize::new(1020, 700));
            Ok(win as Rc<dyn slint::platform::WindowAdapter>)
        }
    }
    let _ = slint::platform::set_platform(Box::new(VisionM125Platform));

    let dir = std::env::temp_dir().join(format!(
        "luft_m125_vision_paste_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));
    std::fs::create_dir_all(&dir).expect("create temp config dir");
    let cfg = ConfigStore::load_from_path(dir.join("config.toml"));
    let pieces_dir = locate_piece_set_dir(DEFAULT_PIECE_SET).expect("bundled cburnett pieces");

    let clip_text = Rc::new(RefCell::new(None::<String>));
    let clip_image = Rc::new(RefCell::new(None::<RgbaImage>));
    let clip_image_reads = Rc::new(RefCell::new(0usize));
    let file_requests = Rc::new(RefCell::new(Vec::<FileIoRequest>::new()));
    let file_events = Rc::new(RefCell::new(Vec::<FileIoEvent>::new()));
    let vision_requests = Rc::new(RefCell::new(Vec::<(u64, VisionRequest)>::new()));
    let vision_events = Rc::new(RefCell::new(Vec::<VisionEvent>::new()));
    let vision_cancels = Rc::new(RefCell::new(0usize));

    let controller = Rc::new(RefCell::new(
        UiController::with_sinks(
            load_piece_images(&pieces_dir).expect("load pieces"),
            cfg,
            Box::new(RecordingClipboard {
                writes: Rc::default(),
                next_read: Rc::clone(&clip_text),
                read_count: Rc::default(),
                next_image: Rc::clone(&clip_image),
                image_read_count: Rc::clone(&clip_image_reads),
                ..RecordingClipboard::default()
            }),
            Box::new(RecordingFileIo {
                requests: Rc::clone(&file_requests),
                events: Rc::clone(&file_events),
            }),
        )
        .with_vision(Box::new(RecordingVision::new(
            Rc::clone(&vision_requests),
            Rc::clone(&vision_events),
            Rc::clone(&vision_cancels),
        ))),
    ));

    let window = MainWindow::new().expect("MainWindow must instantiate");
    let editor_win = BoardEditorWindow::new().expect("BoardEditorWindow must instantiate");
    controller.borrow_mut().board_editor_window = Some(editor_win.as_weak());
    wire_ui_callbacks(&window, Rc::clone(&controller));
    wire_board_editor_callbacks(&window, &editor_win, Rc::clone(&controller));
    controller.borrow_mut().sync_all(&window);
    // Always through the Board Editor, also if the position is read for sure.
    controller.borrow_mut().dispatch(
        &window,
        Action::UpdatePreference(luft::PreferenceUpdate::FastImagePaste(false)),
    );

    let sample_bitmap =
        RgbaImage::from_rgba(4, 4, vec![180u8; 4 * 4 * 4]).expect("valid 4x4 RGBA bitmap");

    // 1. Priority: valid FEN text beats a simultaneously present clipboard RGBA bitmap.
    let fen = "4k3/8/8/8/8/8/4P3/4K3 w - - 0 1";
    *clip_text.borrow_mut() = Some(fen.to_owned());
    *clip_image.borrow_mut() = Some(sample_bitmap.clone());
    window.invoke_menu_action("smart-paste".into());
    assert_eq!(controller.borrow().state.current_position().to_fen(), fen);
    assert!(vision_requests.borrow().is_empty());
    assert_eq!(*clip_image_reads.borrow(), 0);

    // 2. Priority: local image `file://` URI beats a simultaneously present clipboard bitmap.
    *clip_text.borrow_mut() = Some("file:///tmp/my%20board.png\r\n".to_owned());
    window.invoke_menu_action("smart-paste".into());
    assert_eq!(vision_requests.borrow().len(), 1);
    assert_eq!(
        vision_requests.borrow()[0],
        (
            1,
            VisionRequest::RecognizeFile {
                path: PathBuf::from("/tmp/my board.png")
            }
        )
    );
    assert!(
        window
            .get_status_banner_text()
            .as_str()
            .contains("my board.png")
    );
    assert_eq!(window.get_status_banner_action_label().as_str(), "Cancel");
    assert!(!window.get_status_banner_is_error());

    // 3. Clicking Cancel cancels request 1 and ignores any late event for request 1.
    window.invoke_status_banner_action_clicked();
    assert_eq!(*vision_cancels.borrow(), 1);
    assert_eq!(
        window.get_status_banner_text().as_str(),
        "Image recognition cancelled"
    );
    assert_eq!(window.get_status_banner_action_label().as_str(), "");
    vision_events.borrow_mut().push(VisionEvent::Failed {
        request_id: 1,
        source: VisionImageSource::File(PathBuf::from("/tmp/my board.png")),
        image: None,
        board_not_found: false,
        error: "stale failure must be ignored".to_owned(),
    });
    controller.borrow_mut().poll_vision(&window);
    assert_eq!(
        window.get_status_banner_text().as_str(),
        "Image recognition cancelled"
    );

    // 4. Clipboard with only an RGBA bitmap submits `RecognizeImage` from Clipboard.
    *clip_text.borrow_mut() = None;
    *clip_image.borrow_mut() = Some(sample_bitmap.clone());
    window.invoke_menu_action("smart-paste".into());
    assert_eq!(vision_requests.borrow().len(), 2);
    assert_eq!(
        vision_requests.borrow()[1],
        (
            2,
            VisionRequest::RecognizeImage {
                source: VisionImageSource::Clipboard,
                image: Arc::new(sample_bitmap.clone()),
            }
        )
    );
    assert!(
        window
            .get_status_banner_text()
            .as_str()
            .contains("clipboard image")
    );

    // Progress event updates status banner while preserving the Cancel action.
    vision_events.borrow_mut().push(VisionEvent::Progress {
        request_id: 2,
        message: "Loading board-vision model...".to_owned(),
    });
    controller.borrow_mut().poll_vision(&window);
    assert_eq!(
        window.get_status_banner_text().as_str(),
        "Loading board-vision model..."
    );
    assert_eq!(window.get_status_banner_action_label().as_str(), "Cancel");

    // Recognition completion opens Board Editor with the recognized draft & orientation
    // without replacing the main window's current game.
    let recognized_fen = "4k3/8/8/8/3Q4/8/8/4K3 b - - 0 1";
    let draft = luft_core::PositionDraft::from_fen_smart(recognized_fen, CastlingMode::Standard)
        .expect("valid recognized draft");
    let squares: Box<[SquareRecognition; 64]> = Box::new(std::array::from_fn(|i| {
        let sq = Square::ALL[i];
        let class = PieceClass::from_piece(draft.piece_at(sq));
        SquareRecognition {
            square: sq,
            raw_class: class,
            raw_confidence: 0.99,
            final_class: class,
            confidence: 0.99,
            margin: 0.98,
            repaired: false,
            repair_reason: None,
            low_confidence: false,
        }
    }));
    let result = RecognitionResult {
        draft,
        orientation: OrientationEstimate {
            orientation: BoardOrientation::BlackBottom,
            white_bottom_score: 0.1,
            black_bottom_score: 8.5,
            confidence: 0.99,
            ambiguous: false,
        },
        side_to_move: SideToMoveInference::AssumedFromBottom(luft_core::Color::White),
        squares,
        light_on_right: true,
        overall_confidence: 0.99,
        localization: None,
        board_rect: None,
    };
    vision_events.borrow_mut().push(VisionEvent::Recognized {
        request_id: 2,
        source: VisionImageSource::Clipboard,
        image: Arc::new(sample_bitmap.clone()),
        result: Box::new(result),
    });
    controller.borrow_mut().poll_vision(&window);
    assert!(controller.borrow().board_editor_visible);
    assert!(controller.borrow().board_editor_state.flipped());
    assert_eq!(editor_win.get_fen_text().as_str(), recognized_fen);
    assert_eq!(controller.borrow().state.current_position().to_fen(), fen);
    assert!(!controller.borrow().state.board_flipped());
    assert!(
        window
            .get_status_banner_text()
            .as_str()
            .contains("Recognized position from clipboard image")
    );
    assert_eq!(window.get_status_banner_action_label().as_str(), "");

    // Clicking Load Position carries the recognized Black-bottom orientation into MainWindow
    // so the rendered 64 squares match the Board Editor without rotating 180°.
    let editor_squares_before: Vec<(i32, i32, bool, SharedString, SharedString)> = (0..64)
        .map(|i| {
            let sq = editor_win.get_squares().row_data(i).expect("editor square");
            (sq.col, sq.row, sq.has_piece, sq.rank_label, sq.file_label)
        })
        .collect();
    editor_win.invoke_load_position_requested();
    assert!(!controller.borrow().board_editor_visible);
    assert!(controller.borrow().state.board_flipped());
    assert!(menu_row(&window, "flip-board").checked);
    assert_eq!(
        controller.borrow().state.current_position().to_fen(),
        recognized_fen
    );
    let main_squares_after: Vec<(i32, i32, bool, SharedString, SharedString)> = (0..64)
        .map(|i| {
            let sq = window.get_squares().row_data(i).expect("main square");
            (sq.col, sq.row, sq.has_piece, sq.rank_label, sq.file_label)
        })
        .collect();
    assert_eq!(main_squares_after, editor_squares_before);

    // 5. Browser-style "Copy Image" (non-chess URL text + RGBA bitmap) falls back to bitmap.
    *clip_text.borrow_mut() = Some("https://cdn.example.com/diagrams/puzzle.png".to_owned());
    *clip_image.borrow_mut() = Some(sample_bitmap.clone());
    window.invoke_menu_action("smart-paste".into());
    assert_eq!(vision_requests.borrow().len(), 3);
    assert!(matches!(
        vision_requests.borrow()[2],
        (
            3,
            VisionRequest::RecognizeImage {
                source: VisionImageSource::Clipboard,
                ..
            }
        )
    ));

    // 6. `File -> Import Position from Image...` opens image picker, feeds chosen file into
    //    `VisionWorker`, and surfaces worker failure in the error banner.
    window.invoke_menu_action("import-image".into());
    assert_eq!(
        file_requests.borrow().last(),
        Some(&FileIoRequest::OpenImageDialog { initial_dir: None })
    );
    let chosen = PathBuf::from("/tmp/scanned_book.webp");
    file_events.borrow_mut().push(FileIoEvent::ImagePathPicked {
        path: chosen.clone(),
    });
    controller.borrow_mut().poll_file_io(&window);
    assert_eq!(vision_requests.borrow().len(), 4);
    assert_eq!(
        vision_requests.borrow()[3],
        (
            4,
            VisionRequest::RecognizeFile {
                path: chosen.clone()
            }
        )
    );
    vision_events.borrow_mut().push(VisionEvent::Failed {
        request_id: 4,
        source: VisionImageSource::File(chosen),
        image: None,
        board_not_found: true,
        error: "No chessboard detected in scanned_book.webp".to_owned(),
    });
    controller.borrow_mut().poll_vision(&window);
    assert!(window.get_status_banner_is_error());
    assert!(
        window
            .get_status_banner_text()
            .as_str()
            .contains("No chessboard detected")
    );

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn board_editor_vision_review_rotate_180_crop_fallback_and_editor_paste() {
    use luft_vision::{
        BoardOrientation, OrientationEstimate, PieceClass, RepairReason, SideToMoveInference,
        SquareRecognition,
    };
    use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};

    struct VisionM126Platform;
    impl slint::platform::Platform for VisionM126Platform {
        fn create_window_adapter(
            &self,
        ) -> std::result::Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError>
        {
            let win = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
            win.set_size(slint::PhysicalSize::new(1020, 700));
            Ok(win as Rc<dyn slint::platform::WindowAdapter>)
        }
    }
    let _ = slint::platform::set_platform(Box::new(VisionM126Platform));

    let dir = std::env::temp_dir().join(format!(
        "luft_m126_vision_review_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));
    std::fs::create_dir_all(&dir).expect("create temp config dir");
    let cfg = ConfigStore::load_from_path(dir.join("config.toml"));
    let pieces_dir = locate_piece_set_dir(DEFAULT_PIECE_SET).expect("bundled cburnett pieces");

    let clip_text = Rc::new(RefCell::new(None::<String>));
    let clip_image = Rc::new(RefCell::new(None::<RgbaImage>));
    let clip_image_reads = Rc::new(RefCell::new(0usize));
    let vision_requests = Rc::new(RefCell::new(Vec::<(u64, VisionRequest)>::new()));
    let vision_events = Rc::new(RefCell::new(Vec::<VisionEvent>::new()));
    let vision_cancels = Rc::new(RefCell::new(0usize));

    let controller = Rc::new(RefCell::new(
        UiController::with_sinks(
            load_piece_images(&pieces_dir).expect("load pieces"),
            cfg,
            Box::new(RecordingClipboard {
                writes: Rc::default(),
                next_read: Rc::clone(&clip_text),
                read_count: Rc::default(),
                next_image: Rc::clone(&clip_image),
                image_read_count: Rc::clone(&clip_image_reads),
                ..RecordingClipboard::default()
            }),
            Box::new(RecordingFileIo {
                requests: Rc::default(),
                events: Rc::default(),
            }),
        )
        .with_vision(Box::new(RecordingVision::new(
            Rc::clone(&vision_requests),
            Rc::clone(&vision_events),
            Rc::clone(&vision_cancels),
        ))),
    ));

    let window = MainWindow::new().expect("MainWindow must instantiate");
    let editor_win = BoardEditorWindow::new().expect("BoardEditorWindow must instantiate");
    controller.borrow_mut().board_editor_window = Some(editor_win.as_weak());
    wire_ui_callbacks(&window, Rc::clone(&controller));
    wire_board_editor_callbacks(&window, &editor_win, Rc::clone(&controller));
    controller.borrow_mut().sync_all(&window);

    let full_screen_img = Arc::new(
        RgbaImage::from_rgba(400, 300, vec![160u8; 400 * 300 * 4])
            .expect("valid 400x300 test screenshot"),
    );

    // 1. Pasting an image where Stage 1 returns `BoardNotFound` with decoded image routes
    //    directly into `BoardEditorWindow` with the interactive Adjust Crop overlay open.
    *clip_image.borrow_mut() = Some((*full_screen_img).clone());
    window.invoke_menu_action("smart-paste".into());
    assert_eq!(vision_requests.borrow().len(), 1);
    vision_events.borrow_mut().push(VisionEvent::Failed {
        request_id: 1,
        source: VisionImageSource::Clipboard,
        image: Some(Arc::clone(&full_screen_img)),
        board_not_found: true,
        error: "No chessboard detected in clipboard image".to_owned(),
    });
    controller.borrow_mut().poll_vision(&window);

    assert!(controller.borrow().board_editor_visible);
    assert!(editor_win.get_vision_review_active());
    assert!(editor_win.get_vision_board_not_found());
    assert!(editor_win.get_crop_overlay_open());
    assert!(!editor_win.get_crop_can_recognize());
    assert!(!editor_win.get_vision_can_rotate());

    // 2. Dragging a rectangle over the crop canvas enables Recognize Crop and dispatches
    //    `VisionRequest::RecognizeCrop` with exact pixel coordinates.
    editor_win.invoke_crop_pointer_down(0.25, 0.20);
    editor_win.invoke_crop_pointer_move(0.75, 0.80);
    editor_win.invoke_crop_pointer_up(0.75, 0.80);
    assert!(editor_win.get_crop_has_selection());
    assert!(editor_win.get_crop_can_recognize());

    editor_win.invoke_crop_recognize_requested();
    assert!(!editor_win.get_crop_overlay_open());
    assert!(editor_win.get_vision_busy());
    assert_eq!(vision_requests.borrow().len(), 2);
    assert_eq!(
        vision_requests.borrow()[1],
        (
            2,
            VisionRequest::RecognizeCrop {
                source: VisionImageSource::Clipboard,
                image: Arc::clone(&full_screen_img),
                rect: BoardRect {
                    x: 100,
                    y: 60,
                    width: 200,
                    height: 180,
                },
                options: PostprocessOptions::default(),
            }
        )
    );

    // 3. Completing crop recognition populates Board Editor with highlights, orientation notice,
    //    thumbnail, and clears busy state.
    let recognized_fen = "4k3/8/8/8/8/2N5/8/4K3 w - - 0 1";
    let draft = luft_core::PositionDraft::from_fen_smart(recognized_fen, CastlingMode::Standard)
        .expect("recognized draft");
    let squares: Box<[SquareRecognition; 64]> = Box::new(std::array::from_fn(|i| {
        let sq = Square::ALL[i];
        let cls = PieceClass::from_piece(draft.piece_at(sq));
        let is_low = sq == Square::C3;
        let is_repaired = sq == Square::E8;
        SquareRecognition {
            square: sq,
            raw_class: cls,
            raw_confidence: if is_low { 0.65 } else { 0.99 },
            final_class: cls,
            confidence: if is_low { 0.65 } else { 0.99 },
            margin: 0.9,
            repaired: is_repaired,
            repair_reason: is_repaired.then_some(RepairReason::MissingKingAdded),
            low_confidence: is_low,
        }
    }));
    let result = RecognitionResult {
        draft,
        orientation: OrientationEstimate {
            orientation: BoardOrientation::WhiteBottom,
            white_bottom_score: 1.8,
            black_bottom_score: 1.2,
            confidence: 0.65,
            ambiguous: true,
        },
        side_to_move: SideToMoveInference::AssumedFromBottom(luft_core::Color::White),
        squares,
        light_on_right: true,
        overall_confidence: 0.88,
        localization: None,
        board_rect: Some(BoardRect {
            x: 100,
            y: 60,
            width: 200,
            height: 180,
        }),
    };
    vision_events.borrow_mut().push(VisionEvent::Recognized {
        request_id: 2,
        source: VisionImageSource::Clipboard,
        image: Arc::clone(&full_screen_img),
        result: Box::new(result),
    });
    controller.borrow_mut().poll_vision(&window);

    assert!(!editor_win.get_vision_busy());
    assert!(!editor_win.get_vision_board_not_found());
    assert!(editor_win.get_vision_orientation_ambiguous());
    assert_eq!(editor_win.get_vision_low_confidence_count(), 1);
    assert_eq!(editor_win.get_vision_repaired_count(), 1);
    assert_eq!(
        editor_win.get_vision_orientation_label().as_str(),
        "White at bottom"
    );
    assert!(editor_win.get_vision_can_rotate());
    assert_eq!(editor_win.get_fen_text().as_str(), recognized_fen);
    let low_count = (0..64)
        .filter(|&i| {
            editor_win
                .get_squares()
                .row_data(i)
                .expect("sq")
                .is_low_confidence
        })
        .count();
    let rep_count = (0..64)
        .filter(|&i| {
            editor_win
                .get_squares()
                .row_data(i)
                .expect("sq")
                .is_repaired
        })
        .count();
    assert_eq!(low_count, 1);
    assert_eq!(rep_count, 1);

    // 4. Clicking Rotate 180° inverts coordinates & FEN (`c3 -> f6`, `e1 -> d8`, `e8 -> d1`),
    //    clears ambiguity, and sets orientation to Black at bottom.
    editor_win.invoke_rotate_180_requested();
    //    The side to move was only assumed, so it stays the side at the bottom.
    let rotated_fen = "3K4/8/5N2/8/8/8/8/3k4 b - - 0 1";
    assert_eq!(editor_win.get_fen_text().as_str(), rotated_fen);
    assert!(editor_win.get_vision_turn_source().contains("assumed"));
    assert!(!editor_win.get_vision_orientation_ambiguous());
    assert_eq!(
        editor_win.get_vision_orientation_label().as_str(),
        "Black at bottom"
    );
    assert!(controller.borrow().board_editor_state.flipped());
    editor_win.invoke_turn_changed(true);
    assert_eq!(editor_win.get_vision_turn_source().as_str(), "");
    let rotated_fen = rotated_fen.replace(" b ", " w ");

    // 5. Esc closes Adjust Crop overlay without closing the Board Editor window.
    editor_win.invoke_adjust_crop_requested();
    assert!(editor_win.get_crop_overlay_open());
    let is_macos = cfg!(target_os = "macos");
    assert!(editor_win.invoke_editor_key_pressed(
        SharedString::from(char::from(SlintKey::Escape).to_string()),
        false,
        false,
        false,
        false,
        false,
    ));
    assert!(!editor_win.get_crop_overlay_open());
    assert!(controller.borrow().board_editor_visible);

    // 6. Ctrl+V inside Board Editor supports pasting a clipboard RGBA image bitmap and a
    //    local image file path cleanly.
    *clip_text.borrow_mut() = None;
    *clip_image.borrow_mut() = Some((*full_screen_img).clone());
    assert!(editor_win.invoke_editor_key_pressed(
        SharedString::from("v"),
        !is_macos,
        is_macos,
        false,
        false,
        false,
    ));
    assert_eq!(vision_requests.borrow().len(), 3);
    assert!(matches!(
        vision_requests.borrow()[2],
        (
            3,
            VisionRequest::RecognizeImage {
                source: VisionImageSource::Clipboard,
                ..
            }
        )
    ));
    assert!(editor_win.get_vision_busy());

    *clip_text.borrow_mut() = Some("/tmp/another_diagram.png".to_owned());
    assert!(editor_win.invoke_editor_key_pressed(
        SharedString::from("v"),
        !is_macos,
        is_macos,
        false,
        false,
        false,
    ));
    assert_eq!(vision_requests.borrow().len(), 4);
    assert_eq!(
        vision_requests.borrow()[3],
        (
            4,
            VisionRequest::RecognizeFile {
                path: PathBuf::from("/tmp/another_diagram.png")
            }
        )
    );

    // 7. Clicking Load Position commits the rotated position with Black-bottom orientation,
    //    closes the editor, and cancels the still-in-flight editor vision request.
    editor_win.invoke_load_position_requested();
    assert!(!controller.borrow().board_editor_visible);
    assert_eq!(*vision_cancels.borrow(), 1);
    assert_eq!(
        controller.borrow().state.current_position().to_fen(),
        rotated_fen
    );
    assert!(controller.borrow().state.board_flipped());

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn end_to_end_clipboard_bitmap_through_real_vision_worker_to_board_editor_and_load_analyze() {
    use std::sync::mpsc::{self, Sender};

    use luft_engine::{EngineEvent, EngineIdentity};
    use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};

    struct VisionE2ePlatform;
    impl slint::platform::Platform for VisionE2ePlatform {
        fn create_window_adapter(
            &self,
        ) -> std::result::Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError>
        {
            let win = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
            win.set_size(slint::PhysicalSize::new(1020, 700));
            Ok(win as Rc<dyn slint::platform::WindowAdapter>)
        }
    }
    let _ = slint::platform::set_platform(Box::new(VisionE2ePlatform));

    let dir = std::env::temp_dir().join(format!(
        "luft_m127_e2e_vision_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));
    std::fs::create_dir_all(&dir).expect("create temp config dir");
    let mut store = ConfigStore::load_from_path(dir.join("config.toml"));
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

    let pieces_dir = locate_piece_set_dir(DEFAULT_PIECE_SET).expect("bundled cburnett pieces");
    let clip_text = Rc::new(RefCell::new(None::<String>));
    let clip_image = Rc::new(RefCell::new(None::<RgbaImage>));
    let clip_image_reads = Rc::new(RefCell::new(0usize));

    // Note: intentionally uses the REAL `VisionWorker` wired by `UiController::with_sinks`
    // (lazy-loading the bundled `assets/models/chess_piece_cnn_v1.lvis` on first paste).
    let controller = Rc::new(RefCell::new(
        UiController::with_sinks(
            load_piece_images(&pieces_dir).expect("load pieces"),
            store,
            Box::new(RecordingClipboard {
                writes: Rc::default(),
                next_read: Rc::clone(&clip_text),
                read_count: Rc::default(),
                next_image: Rc::clone(&clip_image),
                image_read_count: Rc::clone(&clip_image_reads),
                ..RecordingClipboard::default()
            }),
            Box::new(RecordingFileIo {
                requests: Rc::default(),
                events: Rc::default(),
            }),
        )
        .with_engine_factory(factory),
    ));

    let window = MainWindow::new().expect("MainWindow must instantiate");
    let editor_win = BoardEditorWindow::new().expect("BoardEditorWindow must instantiate");
    controller.borrow_mut().board_editor_window = Some(editor_win.as_weak());
    wire_ui_callbacks(&window, Rc::clone(&controller));
    wire_board_editor_callbacks(&window, &editor_win, Rc::clone(&controller));
    controller.borrow_mut().sync_all(&window);
    // Always through the Board Editor, also if the position is read for sure.
    controller.borrow_mut().dispatch(
        &window,
        Action::UpdatePreference(luft::PreferenceUpdate::FastImagePaste(false)),
    );

    let poll_until_vision_idle = |ctrl: &Rc<RefCell<UiController>>, win: &MainWindow| {
        let deadline = Instant::now() + Duration::from_secs(30);
        while ctrl.borrow().active_vision.is_some() {
            ctrl.borrow_mut().poll_vision(win);
            if ctrl.borrow().active_vision.is_none() {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for real VisionWorker to finish"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    };

    let fixtures_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/vision");

    // 1. Mock clipboard RGBA bitmap (full-screen cluttered green board) -> Smart Paste ->
    //    real off-thread `VisionWorker` -> opens `BoardEditorWindow` with recognized FEN.
    let cluttered_img = RgbaImage::from_file(fixtures_dir.join("cluttered_fullscreen_green.png"))
        .expect("decode cluttered fixture");
    let start_fen = controller.borrow().state.current_position().to_fen();
    *clip_image.borrow_mut() = Some(cluttered_img);

    window.invoke_menu_action("smart-paste".into());
    assert!(controller.borrow().active_vision.is_some());
    assert_eq!(window.get_status_banner_action_label().as_str(), "Cancel");
    assert!(!controller.borrow().board_editor_visible);
    assert_eq!(
        controller.borrow().state.current_position().to_fen(),
        start_fen
    );

    poll_until_vision_idle(&controller, &window);

    let expected_cluttered_fen =
        "r1bqk2r/pppp1ppp/2n2n2/2b1p3/2B1P3/5N2/PPPP1PPP/RNBQ1RK1 w kq - 0 1";
    assert!(controller.borrow().board_editor_visible);
    assert!(editor_win.get_vision_review_active());
    assert!(!editor_win.get_vision_busy());
    assert!(!editor_win.get_vision_board_not_found());
    assert!(!editor_win.get_vision_orientation_ambiguous());
    assert!(editor_win.get_position_valid());
    assert_eq!(editor_win.get_fen_text().as_str(), expected_cluttered_fen);
    assert_eq!(
        controller.borrow().state.current_position().to_fen(),
        start_fen,
        "main board must remain unchanged until user commits in Board Editor"
    );

    // 2. Click `Load & Analyze`: loads recognized position into MainWindow and starts engine.
    editor_win.invoke_load_and_analyze_requested();
    assert!(!controller.borrow().board_editor_visible);
    assert_eq!(
        controller.borrow().state.current_position().to_fen(),
        expected_cluttered_fen
    );
    assert!(!controller.borrow().state.board_flipped());
    assert!(controller.borrow().state.analysis_enabled());
    assert_eq!(launched.borrow().len(), 1);

    let engine_tx = launched.borrow()[0].1.clone();
    engine_tx
        .send(EngineEvent::Ready {
            identity: EngineIdentity {
                pid: 127,
                name: Some("Stockfish 17".to_owned()),
                author: None,
                kind: EngineKind::AlphaBeta,
                options: Vec::new(),
                show_hidden: false,
                skipped_options: Vec::new(),
            },
        })
        .expect("send Ready");
    controller.borrow_mut().poll_engine(&window);
    let sent = link.take();
    assert!(
        sent.iter()
            .any(|line| line == &format!("position fen {expected_cluttered_fen}")),
        "expected engine to search recognized FEN, got: {sent:?}"
    );
    assert!(
        sent.iter().any(|line| line.starts_with("go ")),
        "expected engine `go` after Load & Analyze, got: {sent:?}"
    );

    // 3. Pasting a non-board bitmap triggers real Stage 1 `BoardNotFound` -> opens
    //    Board Editor directly in Adjust Crop overlay without disrupting the main board.
    let mut non_board_rgba = Vec::with_capacity(320 * 240 * 4);
    for y in 0..240_u32 {
        for x in 0..320_u32 {
            non_board_rgba.extend_from_slice(&[
                ((x * 255) / 320) as u8,
                ((y * 255) / 240) as u8,
                120,
                255,
            ]);
        }
    }
    *clip_image.borrow_mut() =
        Some(RgbaImage::from_rgba(320, 240, non_board_rgba).expect("valid gradient"));
    window.invoke_menu_action("smart-paste".into());
    poll_until_vision_idle(&controller, &window);

    assert!(controller.borrow().board_editor_visible);
    assert!(editor_win.get_vision_board_not_found());
    assert!(editor_win.get_crop_overlay_open());
    assert_eq!(
        controller.borrow().state.current_position().to_fen(),
        expected_cluttered_fen
    );
    assert!(controller.borrow().state.analysis_enabled());

    // 4. Pasting a hatched book diagram directly inside Board Editor (`Ctrl+V` / `Cmd+V`)
    //    recognizes it cleanly, exits crop mode, and `Load Position` pauses analysis.
    let book_img = RgbaImage::from_file(fixtures_dir.join("book_diagram_hatched.png"))
        .expect("decode book diagram fixture");
    *clip_image.borrow_mut() = Some(book_img);
    let is_macos = cfg!(target_os = "macos");
    assert!(editor_win.invoke_editor_key_pressed(
        SharedString::from("v"),
        !is_macos,
        is_macos,
        false,
        false,
        false,
    ));
    poll_until_vision_idle(&controller, &window);

    let expected_book_fen = "8/5pk1/6p1/3P3p/2Q4P/6P1/5PK1/4q3 w - - 0 1";
    assert!(!editor_win.get_crop_overlay_open());
    assert!(!editor_win.get_vision_board_not_found());
    assert_eq!(editor_win.get_fen_text().as_str(), expected_book_fen);

    editor_win.invoke_load_position_requested();
    assert!(!controller.borrow().board_editor_visible);
    assert_eq!(
        controller.borrow().state.current_position().to_fen(),
        expected_book_fen
    );
    assert!(!controller.borrow().state.analysis_enabled());

    // 5. Enabling Fast image paste lets a generous-margin dashboard screenshot
    //    (`small_board_corner.png`) run through the real `VisionWorker` and load straight
    //    onto `MainWindow` without opening `BoardEditorWindow`.
    controller.borrow_mut().dispatch(
        &window,
        Action::UpdatePreference(PreferenceUpdate::FastImagePaste(true)),
    );
    let corner_img = RgbaImage::from_file(fixtures_dir.join("small_board_corner.png"))
        .expect("decode small_board_corner fixture");
    *clip_image.borrow_mut() = Some(corner_img);
    window.invoke_menu_action("smart-paste".into());
    poll_until_vision_idle(&controller, &window);

    let expected_corner_fen =
        "r2q1rk1/ppp2ppp/2np1n2/2b1p3/2B1P1b1/2NP1N2/PPP2PPP/R1BQ1RK1 w - - 0 1";
    assert!(
        !controller.borrow().board_editor_visible,
        "fast image paste on a high-confidence generous-margin screenshot must skip Board Editor"
    );
    assert_eq!(
        controller.borrow().state.current_position().to_fen(),
        expected_corner_fen
    );
    assert!(
        window
            .get_status_banner_text()
            .as_str()
            .contains("Loaded position from clipboard image")
    );

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn fast_image_paste_preference_loads_high_confidence_directly_and_falls_back_when_uncertain() {
    use luft_vision::{
        BoardOrientation, OrientationEstimate, PieceClass, SideToMoveInference, SquareRecognition,
    };
    use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};

    struct FastPastePlatform;
    impl slint::platform::Platform for FastPastePlatform {
        fn create_window_adapter(
            &self,
        ) -> std::result::Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError>
        {
            let win = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
            win.set_size(slint::PhysicalSize::new(1020, 700));
            Ok(win as Rc<dyn slint::platform::WindowAdapter>)
        }
    }
    let _ = slint::platform::set_platform(Box::new(FastPastePlatform));

    let dir = std::env::temp_dir().join(format!(
        "luft_fast_image_paste_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));
    std::fs::create_dir_all(&dir).expect("create temp config dir");
    let cfg_path = dir.join("config.toml");
    let store = ConfigStore::load_from_path(cfg_path.clone());
    assert!(store.config().general.fast_image_paste);

    let pieces_dir = locate_piece_set_dir(DEFAULT_PIECE_SET).expect("bundled cburnett pieces");
    let clip_image = Rc::new(RefCell::new(None::<RgbaImage>));
    let vision_requests = Rc::new(RefCell::new(Vec::<(u64, VisionRequest)>::new()));
    let vision_events = Rc::new(RefCell::new(Vec::<VisionEvent>::new()));
    let vision_cancels = Rc::new(RefCell::new(0usize));

    let controller = Rc::new(RefCell::new(
        UiController::with_sinks(
            load_piece_images(&pieces_dir).expect("load pieces"),
            store,
            Box::new(RecordingClipboard {
                writes: Rc::default(),
                next_read: Rc::default(),
                read_count: Rc::default(),
                next_image: Rc::clone(&clip_image),
                image_read_count: Rc::default(),
                ..RecordingClipboard::default()
            }),
            Box::new(RecordingFileIo {
                requests: Rc::default(),
                events: Rc::default(),
            }),
        )
        .with_vision(Box::new(RecordingVision::new(
            Rc::clone(&vision_requests),
            Rc::clone(&vision_events),
            Rc::clone(&vision_cancels),
        ))),
    ));

    let window = MainWindow::new().expect("MainWindow");
    let pref = PreferencesWindow::new().expect("PreferencesWindow");
    let editor_win = BoardEditorWindow::new().expect("BoardEditorWindow");
    controller.borrow_mut().preferences = Some(pref.as_weak());
    controller.borrow_mut().board_editor_window = Some(editor_win.as_weak());
    wire_ui_callbacks(&window, Rc::clone(&controller));
    wire_preferences_callbacks(&window, &pref, Rc::clone(&controller));
    wire_board_editor_callbacks(&window, &editor_win, Rc::clone(&controller));
    controller.borrow_mut().sync_all(&window);
    controller
        .borrow_mut()
        .sync_preferences(&pref, false, false);

    assert!(pref.get_fast_image_paste());

    let sample_img =
        Arc::new(RgbaImage::from_rgba(64, 64, vec![140u8; 64 * 64 * 4]).expect("rgba"));
    *clip_image.borrow_mut() = Some((*sample_img).clone());

    let make_result =
        |fen: &str, orientation: BoardOrientation, ambiguous: bool, low_sq: Option<Square>| {
            let draft = luft_core::PositionDraft::from_fen_smart(fen, CastlingMode::Standard)
                .expect("valid fen");
            let squares: Box<[SquareRecognition; 64]> = Box::new(std::array::from_fn(|i| {
                let sq = Square::ALL[i];
                let cls = PieceClass::from_piece(draft.piece_at(sq));
                let is_low = low_sq == Some(sq);
                let conf = if is_low { 0.62 } else { 0.99 };
                SquareRecognition {
                    square: sq,
                    raw_class: cls,
                    raw_confidence: conf,
                    final_class: cls,
                    confidence: conf,
                    margin: 0.95,
                    repaired: false,
                    repair_reason: None,
                    low_confidence: is_low,
                }
            }));
            RecognitionResult {
                draft,
                orientation: OrientationEstimate {
                    orientation,
                    white_bottom_score: 9.0,
                    black_bottom_score: 0.5,
                    confidence: if ambiguous { 0.55 } else { 0.99 },
                    ambiguous,
                },
                side_to_move: SideToMoveInference::AssumedFromBottom(luft_core::Color::White),
                squares,
                light_on_right: true,
                overall_confidence: if low_sq.is_some() { 0.84 } else { 0.99 },
                localization: None,
                board_rect: None,
            }
        };

    // 1. High-confidence paste loads straight onto MainWindow (preserving Black-bottom flip)
    //    WITHOUT opening Board Editor.
    let fast_fen = "r1bqk2r/pppp1ppp/2n2n2/2b1p3/2B1P3/5N2/PPPP1PPP/RNBQ1RK1 w kq - 0 1";
    window.invoke_menu_action("smart-paste".into());
    vision_events.borrow_mut().push(VisionEvent::Recognized {
        request_id: 1,
        source: VisionImageSource::Clipboard,
        image: Arc::clone(&sample_img),
        result: Box::new(make_result(
            fast_fen,
            BoardOrientation::BlackBottom,
            false,
            None,
        )),
    });
    controller.borrow_mut().poll_vision(&window);

    assert!(!controller.borrow().board_editor_visible);
    assert_eq!(
        controller.borrow().state.current_position().to_fen(),
        fast_fen
    );
    assert!(controller.borrow().state.board_flipped());
    assert!(menu_row(&window, "flip-board").checked);
    assert!(
        window
            .get_status_banner_text()
            .as_str()
            .contains("Loaded position from clipboard image")
    );

    // The picture does not tell the side to move, so the first button gives it to the other side.
    let labels = || {
        (
            window.get_status_banner_action_label().to_string(),
            window.get_status_banner_second_label().to_string(),
        )
    };
    let buttons = |first: &str, second: &str| (first.to_owned(), second.to_owned());
    assert_eq!(labels(), buttons("Black to move", "Review"));
    assert!(!controller.borrow().is_banner_timer_running());
    window.invoke_status_banner_action_clicked();
    assert_eq!(labels(), buttons("White to move", "Review"));
    assert_eq!(
        controller.borrow().state.current_position().turn(),
        luft_core::Color::Black
    );

    // "Review" opens the Board Editor with this side, and the message stays.
    window.invoke_status_banner_second_clicked();
    assert!(controller.borrow().board_editor_visible);
    assert_eq!(
        editor_win.get_fen_text().as_str(),
        fast_fen.replace(" w ", " b ")
    );
    assert_eq!(editor_win.get_vision_turn_source().as_str(), "");
    assert_eq!(labels(), buttons("White to move", "Review"));
    editor_win.invoke_close_requested();
    assert!(!controller.borrow().board_editor_visible);
    window.invoke_status_banner_action_clicked();
    assert_eq!(
        controller.borrow().state.current_position().to_fen(),
        fast_fen
    );

    // It describes the position on the board, so a move takes it away.
    controller
        .borrow_mut()
        .dispatch(&window, Action::PlayUciMove("d2d3".to_owned()));
    assert_eq!(window.get_status_banner_text().as_str(), "");
    assert_eq!(labels(), buttons("", ""));
    controller.borrow_mut().dispatch(&window, Action::Undo);

    // 2. Uncertain (low-confidence square) paste falls back to opening Board Editor without
    //    overwriting the main board.
    let uncertain_fen = "4k3/8/8/8/3Q4/8/8/4K3 w - - 0 1";
    window.invoke_menu_action("smart-paste".into());
    vision_events.borrow_mut().push(VisionEvent::Recognized {
        request_id: 2,
        source: VisionImageSource::Clipboard,
        image: Arc::clone(&sample_img),
        result: Box::new(make_result(
            uncertain_fen,
            BoardOrientation::WhiteBottom,
            false,
            Some(Square::D4),
        )),
    });
    controller.borrow_mut().poll_vision(&window);

    assert!(controller.borrow().board_editor_visible);
    assert_eq!(editor_win.get_fen_text().as_str(), uncertain_fen);
    assert_eq!(editor_win.get_vision_low_confidence_count(), 1);
    assert_eq!(
        controller.borrow().state.current_position().to_fen(),
        fast_fen,
        "uncertain fallback must leave main board intact until reviewed"
    );

    // Toggle Fast image paste back OFF -> persists false.
    pref.invoke_fast_image_paste_toggled(false);
    assert!(!pref.get_fast_image_paste());
    let reloaded = luft::load_config_from_path(&cfg_path);
    assert!(!reloaded.config.general.fast_image_paste);
    // A saved value counts more than the default, also after the next change of a setting.
    assert!(
        !ConfigStore::load_from_path(cfg_path)
            .config()
            .general
            .fast_image_paste
    );

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_linked_picture_is_downloaded_unless_the_clipboard_has_the_picture_itself() {
    init_headless_slint_platform();
    let dir = make_temp_test_dir("linked_picture");
    let pieces_dir = locate_piece_set_dir(DEFAULT_PIECE_SET).expect("bundled cburnett pieces");
    let clip_image = Rc::new(RefCell::new(None::<RgbaImage>));
    let vision_requests = Rc::new(RefCell::new(Vec::<(u64, VisionRequest)>::new()));
    let link_events = Rc::new(RefCell::new(Vec::new()));
    let links = RecordingLinkImport::new(Rc::default(), Rc::clone(&link_events));
    let downloads = Rc::clone(&links.pictures);
    let controller = Rc::new(RefCell::new(
        UiController::with_sinks(
            load_piece_images(&pieces_dir).expect("load pieces"),
            ConfigStore::load_from_path(dir.join("config.toml")),
            Box::new(RecordingClipboard {
                next_read: Rc::new(RefCell::new(Some(
                    "https://i.imgur.com/abcdefg.png".to_owned(),
                ))),
                next_image: Rc::clone(&clip_image),
                ..RecordingClipboard::default()
            }),
            Box::new(RecordingFileIo {
                requests: Rc::default(),
                events: Rc::default(),
            }),
        )
        .with_link_import(Box::new(links))
        .with_vision(Box::new(RecordingVision::new(
            Rc::clone(&vision_requests),
            Rc::default(),
            Rc::default(),
        ))),
    ));
    let window = MainWindow::new().expect("main window");
    wire_ui_callbacks(&window, Rc::clone(&controller));
    controller.borrow_mut().sync_all(&window);
    let picture = RgbaImage::from_rgba(4, 4, vec![180; 4 * 4 * 4]).expect("picture");

    // "Copy Image" in a browser gives the address and the picture.
    *clip_image.borrow_mut() = Some(picture.clone());
    window.invoke_menu_action("smart-paste".into());
    assert!(downloads.borrow().is_empty());
    assert_eq!(vision_requests.borrow().len(), 1);

    // The address alone is downloaded, and the window names the website.
    *clip_image.borrow_mut() = None;
    window.invoke_menu_action("smart-paste".into());
    assert_eq!(downloads.borrow().len(), 1);
    assert!(window.get_link_import_running());
    assert_eq!(
        window.get_link_import_status().as_str(),
        "Fetching the picture from i.imgur.com..."
    );
    let image = Arc::new(picture);
    let loaded = |request_id: u64| {
        link_events
            .borrow_mut()
            .push(LinkImportEvent::PictureLoaded {
                request_id,
                host: "i.imgur.com".to_owned(),
                image: Arc::clone(&image),
            });
        controller.borrow_mut().poll_link_import(&window);
    };
    loaded(downloads.borrow()[0].0);
    assert!(!window.get_link_import_running());
    let expected = VisionRequest::RecognizeImage {
        source: VisionImageSource::Link {
            host: "i.imgur.com".to_owned(),
        },
        image: Arc::clone(&image),
    };
    assert_eq!(vision_requests.borrow()[1].1, expected);
    assert_eq!(
        window.get_status_banner_text().as_str(),
        "Recognizing chessboard from i.imgur.com picture..."
    );

    // A cancelled download is ignored when it arrives after all.
    window.invoke_menu_action("smart-paste".into());
    window.invoke_link_import_cancelled();
    loaded(downloads.borrow()[1].0);
    assert_eq!(vision_requests.borrow().len(), 2);

    // The import dialog takes the same links.
    window.invoke_menu_action("import-link".into());
    window.invoke_link_import_paste_requested();
    assert!(window.get_link_import_can_submit());
    assert_eq!(
        window.get_link_import_hint().as_str(),
        "Will download the picture from i.imgur.com and read its board"
    );
    window.invoke_link_import_submitted();
    assert!(!window.get_link_import_open() && window.get_link_import_running());
    loaded(downloads.borrow()[2].0);
    assert_eq!(vision_requests.borrow()[2].1, expected);

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn copied_files_go_before_the_text_and_the_icon_that_come_with_them() {
    init_headless_slint_platform();
    let dir = make_temp_test_dir("copied_files");
    let pieces_dir = locate_piece_set_dir(DEFAULT_PIECE_SET).expect("bundled cburnett pieces");
    let clip_text = Rc::new(RefCell::new(None));
    let clip_files = Rc::new(RefCell::new(Vec::new()));
    let vision_requests = Rc::new(RefCell::new(Vec::<(u64, VisionRequest)>::new()));
    let vision_events = Rc::new(RefCell::new(Vec::new()));
    // Finder offers the icon of a copied file as a picture.
    let icon = RgbaImage::from_rgba(4, 4, vec![180; 4 * 4 * 4]).expect("picture");
    let controller = Rc::new(RefCell::new(
        UiController::with_sinks(
            load_piece_images(&pieces_dir).expect("load pieces"),
            ConfigStore::load_from_path(dir.join("config.toml")),
            Box::new(RecordingClipboard {
                next_read: Rc::clone(&clip_text),
                next_image: Rc::new(RefCell::new(Some(icon.clone()))),
                next_files: Rc::clone(&clip_files),
                ..RecordingClipboard::default()
            }),
            Box::new(luft::FileIoWorker::new()),
        )
        .with_vision(Box::new(RecordingVision::new(
            Rc::clone(&vision_requests),
            Rc::clone(&vision_events),
            Rc::default(),
        ))),
    ));
    let window = MainWindow::new().expect("main window");
    let editor_win = BoardEditorWindow::new().expect("board editor");
    controller.borrow_mut().board_editor_window = Some(editor_win.as_weak());
    wire_ui_callbacks(&window, Rc::clone(&controller));
    wire_board_editor_callbacks(&window, &editor_win, Rc::clone(&controller));
    controller.borrow_mut().sync_all(&window);

    let paste = |files: &[&Path]| {
        let names = files.iter().filter_map(|path| path.file_name());
        let names: Vec<_> = names.map(|name| name.to_string_lossy()).collect();
        *clip_text.borrow_mut() = Some(names.join("\n"));
        *clip_files.borrow_mut() = files.iter().map(|path| path.to_path_buf()).collect();
        window.invoke_menu_action("smart-paste".into());
    };
    let wait_for_file = || {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while controller.borrow().file_io.has_pending_work() {
            assert!(
                std::time::Instant::now() < deadline,
                "the file worker hangs"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
            controller.borrow_mut().poll_file_io(&window);
        }
    };
    let banner = || window.get_status_banner_text().to_string();

    // A copied game opens like File -> Open: Save writes to its file.
    let club = dir.join("club night.pgn");
    std::fs::write(&club, "[White \"Anna\"]\n\n1. e4 e5 *\n").expect("write PGN");
    paste(&[&club]);
    wait_for_file();
    assert_eq!(banner(), "Opened club night.pgn");
    let store_path = |controller: &UiController| {
        let path = controller.state.store().file_path();
        path.map(Path::to_path_buf)
    };
    assert_eq!(store_path(&controller.borrow()), Some(club.clone()));
    let recent = controller.borrow().config.config().recent_files.clone();
    assert_eq!(recent, std::slice::from_ref(&club));
    for action in [
        Action::NextMove,
        Action::SetMoveNag(Some(luft_core::Nag::GOOD)),
        Action::SavePgn,
    ] {
        controller.borrow_mut().dispatch(&window, action);
    }
    wait_for_file();
    assert_eq!(banner(), "Saved club night.pgn");
    let saved = std::fs::read_to_string(&club).expect("saved PGN");
    assert!(saved.contains("1. e4 $1 e5"), "{saved}");

    // With several files, the first game or picture opens, and the message counts the others.
    let notes = dir.join("notes.txt");
    let board = dir.join("board.png");
    paste(&[&notes, &club, &board]);
    wait_for_file();
    assert_eq!(
        banner(),
        "Opened club night.pgn — the other 2 files were left out"
    );
    assert!(!window.get_status_banner_is_error());
    paste(&[&club]);
    wait_for_file();
    assert_eq!(banner(), "Opened club night.pgn");

    // Files that Luft cannot read say so, and neither their icon nor their name is used.
    paste(&[&notes]);
    assert!(window.get_status_banner_is_error());
    assert!(banner().starts_with("`notes.txt` is not a PGN file"));
    paste(&[&dir.join("gone.pgn")]);
    wait_for_file();
    assert!(
        banner().contains("file or folder not found"),
        "{}",
        banner()
    );
    assert!(vision_requests.borrow().is_empty());

    // A copied picture is recognized, and the board editor counts the other files too.
    let not_found = |request_id: u64| {
        vision_events.borrow_mut().push(VisionEvent::Failed {
            request_id,
            source: VisionImageSource::File(board.clone()),
            image: Some(Arc::new(icon.clone())),
            board_not_found: true,
            error: "No chessboard".to_owned(),
        });
        controller.borrow_mut().poll_vision(&window);
    };
    let request = VisionRequest::RecognizeFile {
        path: board.clone(),
    };
    paste(&[&board, &club]);
    assert_eq!(vision_requests.borrow().last(), Some(&(1, request.clone())));
    not_found(1);
    assert!(banner().ends_with("Board Editor — the other file was left out"));
    let notice = || editor_win.get_validation_message().to_string();
    assert_eq!(notice(), "No chessboard — the other file was left out");

    // Pasting inside the board editor takes copied pictures, but no games.
    let paste_in_editor = |files: &[&Path]| {
        *clip_files.borrow_mut() = files.iter().map(|path| path.to_path_buf()).collect();
        let is_macos = cfg!(target_os = "macos");
        assert!(editor_win.invoke_editor_key_pressed(
            SharedString::from("v"),
            !is_macos,
            is_macos,
            false,
            false,
            false,
        ));
    };
    paste_in_editor(&[&club]);
    assert_eq!(
        notice(),
        "`club night.pgn` is not a picture (PNG, JPEG, WebP)"
    );
    paste_in_editor(&[&club, &board, &notes]);
    assert_eq!(vision_requests.borrow().last(), Some(&(2, request)));
    not_found(2);
    assert_eq!(notice(), "No chessboard — the other 2 files were left out");
    assert_eq!(vision_requests.borrow().len(), 2);

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_page_of_boards_opens_as_a_list_whose_unsure_boards_go_to_the_editor() {
    use luft_vision::{
        BoardOrientation, OrientationEstimate, PieceClass, SideToMoveInference, SquareRecognition,
    };

    init_headless_slint_platform();
    let dir = make_temp_test_dir("picture_list");
    let pieces_dir = locate_piece_set_dir(DEFAULT_PIECE_SET).expect("bundled cburnett pieces");
    let events = Rc::new(RefCell::new(Vec::<VisionEvent>::new()));
    let controller = Rc::new(RefCell::new(
        UiController::with_sinks(
            load_piece_images(&pieces_dir).expect("load pieces"),
            ConfigStore::load_from_path(dir.join("config.toml")),
            Box::new(RecordingClipboard::default()),
            Box::new(RecordingFileIo {
                requests: Rc::default(),
                events: Rc::default(),
            }),
        )
        .with_vision(Box::new(RecordingVision::new(
            Rc::default(),
            Rc::clone(&events),
            Rc::default(),
        ))),
    ));
    let window = MainWindow::new().expect("MainWindow");
    let editor_win = BoardEditorWindow::new().expect("BoardEditorWindow");
    controller.borrow_mut().board_editor_window = Some(editor_win.as_weak());
    wire_ui_callbacks(&window, Rc::clone(&controller));
    wire_board_editor_callbacks(&window, &editor_win, Rc::clone(&controller));
    controller.borrow_mut().sync_all(&window);

    // Two boards of 40 pixels side by side, the left one black and the right one white.
    let pixels = (0..40 * 80).flat_map(|n| {
        let shade = if n % 80 < 40 { 0 } else { 255 };
        [shade, shade, shade, 255]
    });
    let page = Arc::new(RgbaImage::from_rgba(80, 40, pixels.collect()).expect("page"));
    let result = |fen: &str, x: u32, sure: bool| {
        let draft =
            luft_core::PositionDraft::from_fen_smart(fen, CastlingMode::Standard).expect("fen");
        let confidence = if sure { 0.99 } else { 0.4 };
        RecognitionResult {
            squares: Box::new(std::array::from_fn(|index| {
                let class = PieceClass::from_piece(draft.piece_at(Square::ALL[index]));
                SquareRecognition {
                    square: Square::ALL[index],
                    raw_class: class,
                    raw_confidence: confidence,
                    final_class: class,
                    confidence,
                    margin: 0.9,
                    repaired: false,
                    repair_reason: None,
                    low_confidence: !sure,
                }
            })),
            draft,
            orientation: OrientationEstimate {
                orientation: BoardOrientation::WhiteBottom,
                white_bottom_score: 5.0,
                black_bottom_score: 1.0,
                confidence: 0.99,
                ambiguous: false,
            },
            side_to_move: SideToMoveInference::AssumedFromBottom(luft_core::Color::White),
            light_on_right: true,
            overall_confidence: confidence,
            localization: None,
            board_rect: Some(BoardRect {
                x,
                y: 0,
                width: 40,
                height: 40,
            }),
        }
    };
    let queen = "4k3/8/8/8/8/8/3Q4/4K3 w - - 0 1";
    let rook = "4k3/8/8/8/8/8/3R4/4K3 w - - 0 1";
    let recognized = || VisionEvent::RecognizedSeveral {
        request_id: 7,
        source: VisionImageSource::Clipboard,
        image: Arc::clone(&page),
        results: vec![result(queen, 0, true), result(rook, 40, false)],
    };
    let current = || {
        let controller = controller.borrow();
        controller.state.current_position().to_fen()
    };
    let recognize = |from_editor: bool| {
        let mut controller = controller.borrow_mut();
        controller.active_vision = Some(crate::ActiveVision {
            request_id: 7,
            from_editor,
        });
        events.borrow_mut().push(recognized());
        controller.poll_vision(&window);
    };

    recognize(false);
    assert!(window.get_game_picker_open());
    assert_eq!(window.get_game_picker_pictures(), 2);
    assert_eq!(
        window.get_game_picker_subtitle(),
        "2 positions · 1 to check"
    );
    assert!(!controller.borrow().board_editor_visible);
    assert_eq!(current(), queen);
    let rows: Vec<_> = window.get_game_picker_items().iter().collect();
    assert_eq!(rows.len(), 2);
    assert_eq!((rows[0].needs_check, rows[1].needs_check), (false, true));
    for (row, shade) in rows.iter().zip([0, 255]) {
        let picture = row.picture.to_rgba8().expect("the board of the page");
        assert!(picture.as_slice().iter().all(|pixel| pixel.r == shade));
    }

    // The board that is not sure opens in the editor, beside its part of the picture.
    window.invoke_game_picker_selection_moved(1);
    window.invoke_game_picker_accepted();
    assert!(!window.get_game_picker_open());
    assert!(controller.borrow().board_editor_visible);
    assert_eq!(editor_win.get_fen_text(), rook);
    assert_eq!(current(), queen);
    editor_win.invoke_load_position_requested();
    assert_eq!(current(), rook);
    assert_eq!(window.get_game_badge_label(), "Game 2/2");

    // The list is still there, and nothing is left to check.
    window.invoke_game_picker_requested();
    assert_eq!(window.get_game_picker_subtitle(), "2 positions");
    let rows: Vec<_> = window.get_game_picker_items().iter().collect();
    assert!(rows.iter().all(|row| !row.needs_check));
    window.invoke_game_picker_selected(0);
    assert_eq!(current(), queen);

    // Setting up the displayed position again changes only this one, for example its side to move.
    controller
        .borrow_mut()
        .dispatch(&window, Action::OpenBoardEditor);
    editor_win.invoke_load_position_requested();
    assert_eq!(controller.borrow().state.game_count(), 2);

    // The editor itself holds one position: the first board, with a remark about the others.
    controller
        .borrow_mut()
        .dispatch(&window, Action::OpenBoardEditor);
    recognize(true);
    assert!(!window.get_game_picker_open());
    assert_eq!(editor_win.get_fen_text(), queen);
    let notice = editor_win.get_validation_message();
    assert!(notice.contains("first of 2 boards"), "{notice}");
    editor_win.invoke_load_position_requested();
    assert_eq!(controller.borrow().state.game_count(), 1);

    let _ = std::fs::remove_dir_all(dir);
}

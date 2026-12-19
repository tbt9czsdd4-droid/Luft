//! Offline pure-Rust CNN inference, fixture accuracy, lazy loading, and error-handling tests.

use std::path::{Path, PathBuf};

use luft_vision::{
    DEFAULT_MODEL_REL_PATH, LazyPieceClassifier, LvisModel, NUM_PIECE_CLASSES, PieceClass,
    PieceClassifier, RgbTile, RgbaImage, VisionError, extract_64_tiles, localize_board, softmax_13,
};

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .to_path_buf()
}

fn bundled_model_path() -> PathBuf {
    workspace_root().join("assets").join(DEFAULT_MODEL_REL_PATH)
}

fn fixture_path(name: &str) -> PathBuf {
    workspace_root().join("tests/fixtures/vision").join(name)
}

fn crc32_ieee(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFF_u32;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            if (crc & 1) != 0 {
                crc = (crc >> 1) ^ 0xEDB8_8320;
            } else {
                crc >>= 1;
            }
        }
    }
    !crc
}

fn patch_crc(buf: &mut [u8]) {
    let payload_len = buf.len() - 4;
    let crc = crc32_ieee(&buf[..payload_len]);
    buf[payload_len..].copy_from_slice(&crc.to_le_bytes());
}

#[test]
fn loads_bundled_lvis_model_and_validates_metadata() {
    let model = LvisModel::from_file(bundled_model_path()).expect("load bundled model");
    assert_eq!(model.tile_size(), 48);
    assert_eq!(model.in_channels(), 3);
    assert_eq!(model.num_classes(), NUM_PIECE_CLASSES);
    assert_eq!(model.layer_count(), 24);
    assert!(model.metadata_json().contains("luft-chess-piece-cnn-v1"));
    assert!(model.metadata_json().contains(".PNBRQKpnbrqk"));
}

#[test]
fn pure_rust_forward_pass_matches_python_reference_logits() {
    let model = LvisModel::from_file(bundled_model_path()).expect("load bundled model");
    let mut rgb = Vec::with_capacity(48 * 48 * 3);
    for y in 0..48_u32 {
        for x in 0..48_u32 {
            rgb.push(((x * 5) % 256) as u8);
            rgb.push(((y * 5) % 256) as u8);
            rgb.push((((x + y) * 3) % 256) as u8);
        }
    }
    let tile = RgbTile::from_rgb(48, rgb).expect("valid tile");
    let logits = model.predict_tile_logits(&tile).expect("forward pass");

    // Reference logits computed by `tools/train_vision/format_lvis.py::run_lvis_numpy`.
    let expected = [
        5.22688_f32,
        -0.80297,
        -1.06394,
        -1.00168,
        -0.99139,
        -0.90043,
        -0.93485,
        -0.96603,
        -0.88686,
        -1.00667,
        -1.04566,
        -0.95787,
        -0.91008,
    ];
    for (i, (&got, &exp)) in logits.iter().zip(expected.iter()).enumerate() {
        assert!(
            (got - exp).abs() < 1e-4,
            "class {i}: rust logit {got} differed from python reference {exp}"
        );
    }
}

#[test]
fn piece_class_conversions_and_softmax_stability() {
    for (idx, &cls) in PieceClass::ALL.iter().enumerate() {
        assert_eq!(cls.index(), idx);
        assert_eq!(PieceClass::from_index(idx), Some(cls));
        assert_eq!(PieceClass::from_fen_char(cls.fen_char()), Some(cls));
        if idx == 0 {
            assert!(cls.is_empty() && !cls.is_white() && !cls.is_black());
        } else if idx <= 6 {
            assert!(cls.is_white() && !cls.is_black() && !cls.is_empty());
        } else {
            assert!(cls.is_black() && !cls.is_white() && !cls.is_empty());
        }
    }
    assert_eq!(PieceClass::from_index(13), None);
    assert_eq!(PieceClass::from_fen_char('x'), None);

    let mut huge = [-1000.0_f32; NUM_PIECE_CLASSES];
    huge[6] = 1000.0;
    let probs = softmax_13(huge);
    assert!((probs[6] - 1.0).abs() < 1e-6);
    let sum: f32 = probs.iter().sum();
    assert!((sum - 1.0).abs() < 1e-6);

    // Horizontal tile flip mirrors columns cleanly and is an involution.
    let tiny = RgbTile::from_rgb(2, vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12]).expect("2x2 tile");
    let mirrored = tiny.flipped_horizontal();
    assert_eq!(mirrored.pixel_clamped(0, 0), [4, 5, 6]);
    assert_eq!(mirrored.pixel_clamped(1, 0), [1, 2, 3]);
    assert_eq!(mirrored.pixel_clamped(0, 1), [10, 11, 12]);
    assert_eq!(mirrored.pixel_clamped(1, 1), [7, 8, 9]);
    assert_eq!(mirrored.flipped_horizontal(), tiny);
}

#[test]
fn end_to_end_stage1_localization_and_stage2_cnn_recognize_all_five_vision_fixtures() {
    let classifier = PieceClassifier::from_file(bundled_model_path()).expect("load classifier");
    let cases = [
        (
            "cropped_brown_startpos.png",
            "rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR",
        ),
        (
            "cluttered_fullscreen_green.png",
            "r1bqk2r/pppp1ppp/2n2n2/2b1p3/2B1P3/5N2/PPPP1PPP/RNBQ1RK1",
        ),
        (
            "textured_wood_embedded.jpg",
            "2r2rk1/pp2qppp/2n1pn2/3p4/3P4/2NBPN2/PP3PPP/R2Q1RK1",
        ),
        (
            "book_diagram_hatched.png",
            "8/5pk1/6p1/3P3p/2Q4P/6P1/5PK1/4q3",
        ),
        (
            "small_board_corner.png",
            "r2q1rk1/ppp2ppp/2np1n2/2b1p3/2B1P1b1/2NP1N2/PPP2PPP/R1BQ1RK1",
        ),
    ];

    for (name, expected_fen) in cases {
        let img = RgbaImage::from_file(fixture_path(name))
            .unwrap_or_else(|err| panic!("failed to load {name}: {err}"));
        let loc = localize_board(&img)
            .unwrap_or_else(|err| panic!("Stage 1 localization failed for {name}: {err}"));
        let board = classifier
            .classify_board(&img, loc.rect)
            .unwrap_or_else(|err| panic!("Stage 2 classification failed for {name}: {err}"));

        assert_eq!(board.tile_size, 48);
        for (idx, sq) in board.squares.iter().enumerate() {
            let sum: f32 = sq.probs.iter().sum();
            assert!(
                (sum - 1.0).abs() < 1e-4,
                "{name} square {idx}: softmax sum={sum}"
            );
            let (second_cls, second_p) = sq.second_best();
            assert_ne!(second_cls, sq.top_class());
            assert!(sq.top_prob() >= second_p);
            assert!(
                sq.top_prob() >= 0.90,
                "{name} square {idx}: low confidence {:.3} for {:?}",
                sq.top_prob(),
                sq.top_class()
            );
        }

        let got_fen = board.naive_piece_placement_fen();
        assert_eq!(
            got_fen, expected_fen,
            "fixture {name}: expected {expected_fen}, got {got_fen} (rect={:?})",
            loc.rect
        );
    }
}

#[test]
fn lazy_classifier_defers_disk_io_and_handles_missing_weights_gracefully() {
    let missing_path = workspace_root().join("assets/models/does_not_exist.lvis");
    let mut missing = LazyPieceClassifier::new(&missing_path);
    assert!(!missing.is_loaded());
    assert_eq!(missing.model_path(), missing_path.as_path());
    assert!(matches!(
        missing.ensure_loaded(),
        Err(VisionError::ModelIo { .. })
    ));
    assert!(!missing.is_loaded());

    let mut lazy = LazyPieceClassifier::new(bundled_model_path());
    assert!(!lazy.is_loaded());

    let img = RgbaImage::from_file(fixture_path("cropped_brown_startpos.png")).expect("fixture");
    let loc = localize_board(&img).expect("localize");
    let board = lazy
        .classify_board(&img, loc.rect)
        .expect("lazy classify first call");
    assert!(lazy.is_loaded());
    assert_eq!(
        board.naive_piece_placement_fen(),
        "rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR"
    );

    // Second call reuses the already-loaded model.
    let board2 = lazy
        .classify_board(&img, loc.rect)
        .expect("lazy classify second call");
    assert_eq!(board, board2);
}

#[test]
fn rejects_corrupt_truncated_and_incompatible_model_files_gracefully() {
    let valid_bytes = std::fs::read(bundled_model_path()).expect("read bundled model bytes");

    // 1. Too small / truncated
    assert!(matches!(
        LvisModel::from_bytes(&valid_bytes[..32]),
        Err(VisionError::InvalidModel(_))
    ));
    assert!(matches!(
        LvisModel::from_bytes(&valid_bytes[..valid_bytes.len() - 10]),
        Err(VisionError::InvalidModel(_))
    ));

    // 2. Single bit flip triggers CRC-32 mismatch
    let mut flipped = valid_bytes.clone();
    flipped[100] ^= 0x01;
    let err = LvisModel::from_bytes(&flipped).expect_err("bit flip should fail CRC");
    assert!(err.to_string().contains("CRC-32"), "unexpected err: {err}");

    // 3. Bad magic (even with valid CRC)
    let mut bad_magic = valid_bytes.clone();
    bad_magic[0..4].copy_from_slice(b"NOPE");
    patch_crc(&mut bad_magic);
    assert!(matches!(
        LvisModel::from_bytes(&bad_magic),
        Err(VisionError::InvalidModel(_))
    ));

    // 4. Unsupported format version (even with valid CRC)
    let mut bad_ver = valid_bytes.clone();
    bad_ver[4..8].copy_from_slice(&99_u32.to_le_bytes());
    patch_crc(&mut bad_ver);
    assert!(matches!(
        LvisModel::from_bytes(&bad_ver),
        Err(VisionError::InvalidModel(_))
    ));

    // 5. Non-finite weight (NaN) even with valid CRC
    let mut nan_weight = valid_bytes.clone();
    let last_weight_pos = nan_weight.len() - 8;
    nan_weight[last_weight_pos..last_weight_pos + 4].copy_from_slice(&f32::NAN.to_le_bytes());
    patch_crc(&mut nan_weight);
    let err = LvisModel::from_bytes(&nan_weight).expect_err("NaN weight should be rejected");
    assert!(
        err.to_string().contains("non-finite"),
        "unexpected err: {err}"
    );
}

#[test]
fn rejects_wrong_tile_count_and_tile_resolution() {
    let classifier = PieceClassifier::from_file(bundled_model_path()).expect("load classifier");
    let img = RgbaImage::from_file(fixture_path("cropped_brown_startpos.png")).expect("fixture");
    let loc = localize_board(&img).expect("localize");

    let tiles_48 = extract_64_tiles(&img, loc.rect, 48).expect("64 tiles");
    assert!(matches!(
        classifier.classify_64_tiles(&tiles_48[..63]),
        Err(VisionError::Expected64Tiles { actual: 63 })
    ));

    let tiles_32 = extract_64_tiles(&img, loc.rect, 32).expect("32px tiles");
    assert!(matches!(
        classifier.classify_64_tiles(&tiles_32),
        Err(VisionError::TileSizeMismatch {
            expected: 48,
            actual: 32
        })
    ));
}

#[test]
#[ignore = "benchmark test; run with `cargo test -p luft-vision --release -- --ignored --nocapture`"]
fn benchmark_64_tile_cpu_inference_latency() {
    use std::time::Instant;

    let t_load = Instant::now();
    let classifier = PieceClassifier::from_file(bundled_model_path()).expect("load classifier");
    let load_ms = t_load.elapsed().as_secs_f64() * 1000.0;

    let img =
        RgbaImage::from_file(fixture_path("cluttered_fullscreen_green.png")).expect("fixture");
    let loc = localize_board(&img).expect("localize");
    let tiles = extract_64_tiles(&img, loc.rect, classifier.tile_size()).expect("tiles");

    // Warmup
    let _ = classifier.classify_64_tiles(&tiles).expect("warmup");

    let iters = 20;
    let t0 = Instant::now();
    for _ in 0..iters {
        let board = classifier.classify_64_tiles(&tiles).expect("classify");
        assert_eq!(board.squares.len(), 64);
    }
    let avg_ms = t0.elapsed().as_secs_f64() * 1000.0 / f64::from(iters);
    println!("LVIS model load: {load_ms:.2} ms | 64-tile CNN forward pass: {avg_ms:.2} ms/board");
}

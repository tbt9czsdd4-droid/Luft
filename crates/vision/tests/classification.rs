//! Offline pure-Rust CNN inference, fixture accuracy, lazy loading, and error-handling tests.

use std::path::{Path, PathBuf};

use luft_core::{Piece, PositionDraft, Square};
use luft_vision::{
    BoardClassification, LazyPieceClassifier, LvisModel, NUM_PIECE_CLASSES, PieceClass,
    PieceClassifier, RgbaImage, VisionError, extract_64_tiles, localize_board, softmax_13,
};

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .to_path_buf()
}

fn bundled_model_path() -> PathBuf {
    workspace_root().join("assets/models/chess_piece_cnn_v1.lvis")
}

fn fixture_path(name: &str) -> PathBuf {
    workspace_root().join("tests/fixtures/vision").join(name)
}

/// Piece placement field of the most likely classes, seen from White's side.
fn piece_placement(board: &BoardClassification) -> String {
    let mut draft = PositionDraft::empty();
    for (sq, predictions) in Square::ALL.into_iter().zip(board.squares.iter()) {
        draft.set_piece(sq.flip_vertical(), predictions.top_class().to_piece());
    }
    draft.board().to_string()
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
fn loads_bundled_lvis_model() {
    let model = LvisModel::from_file(bundled_model_path()).expect("load bundled model");
    assert_eq!(model.tile_size(), 48);
}

#[test]
fn piece_class_conversions_and_softmax_stability() {
    for (idx, &cls) in PieceClass::ALL.iter().enumerate() {
        assert_eq!(cls.index(), idx);
        // The order the model was trained with.
        let piece = Piece::from_char(char::from(b".PNBRQKpnbrqk"[idx]));
        assert_eq!(cls.to_piece(), piece);
        assert_eq!(PieceClass::from_piece(piece), cls);
        assert_eq!(cls.is_empty(), piece.is_none());
        assert_eq!(cls.is_white(), piece.is_some_and(|p| p.color.is_white()));
    }

    let mut huge = [-1000.0_f32; NUM_PIECE_CLASSES];
    huge[6] = 1000.0;
    let probs = softmax_13(huge);
    assert!((probs[6] - 1.0).abs() < 1e-6);
    let sum: f32 = probs.iter().sum();
    assert!((sum - 1.0).abs() < 1e-6);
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

    let check = |name: &str, expected_fen: &str| {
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
            let top_prob = sq.prob(sq.top_class());
            assert!(top_prob >= second_p);
            assert!(
                top_prob >= 0.90,
                "{name} square {idx}: low confidence {:.3} for {:?}",
                top_prob,
                sq.top_class()
            );
        }

        let got_fen = piece_placement(&board);
        assert_eq!(
            got_fen, expected_fen,
            "fixture {name}: expected {expected_fen}, got {got_fen} (rect={:?})",
            loc.rect
        );
    };
    // All at once, because each picture takes seconds without optimisation.
    std::thread::scope(|scope| {
        for (name, expected_fen) in cases {
            let check = &check;
            scope.spawn(move || check(name, expected_fen));
        }
    });
}

#[test]
fn lazy_classifier_defers_disk_io_and_handles_missing_weights_gracefully() {
    let missing_path = workspace_root().join("assets/models/does_not_exist.lvis");
    let mut missing = LazyPieceClassifier::new(&missing_path);
    assert!(!missing.is_loaded());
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
        .ensure_loaded()
        .and_then(|classifier| classifier.classify_board(&img, loc.rect))
        .expect("lazy classify first call");
    assert!(lazy.is_loaded());
    assert_eq!(
        piece_placement(&board),
        "rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR"
    );

    // Second call reuses the already-loaded model.
    let board2 = lazy
        .ensure_loaded()
        .and_then(|classifier| classifier.classify_board(&img, loc.rect))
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
fn reads_files_of_version_1_and_rejects_a_wrong_board_layer() {
    let bytes = std::fs::read(bundled_model_path()).expect("read bundled model bytes");
    assert_eq!(bytes[4..8], 2_u32.to_le_bytes());
    // Two looks with 64 values in 4 heads, for squares with 128 features, as in `format_lvis.py`.
    let (c, d) = (128, 64);
    let look = 4 * c + (3 * d * c + 3 * d) + (d * c + c) + 2 * (c * c + c);
    let floats = 2 * look + 2 * c + (c * NUM_PIECE_CLASSES + NUM_PIECE_CLASSES);
    let start = bytes.len() - 4 - (12 + 4 * floats);
    assert_eq!(bytes[start..start + 4], 2_u32.to_le_bytes());

    // Version 1 is the same file without the layer.
    let mut old = bytes[..start].to_vec();
    old[4..8].copy_from_slice(&1_u32.to_le_bytes());
    old.extend([0; 4]);
    patch_crc(&mut old);
    let path = std::env::temp_dir().join(format!("luft-vision-v1-{}.lvis", std::process::id()));
    std::fs::write(&path, &old).expect("write old model");
    let classifier = PieceClassifier::from_file(&path);
    std::fs::remove_file(&path).expect("remove old model");
    let img = RgbaImage::from_file(fixture_path("cropped_brown_startpos.png")).expect("fixture");
    let loc = localize_board(&img).expect("localize");
    let board = classifier
        .and_then(|classifier| classifier.classify_board(&img, loc.rect))
        .expect("classify with an old model");
    assert_eq!(
        piece_placement(&board),
        "rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR"
    );

    // (looks, values, heads) that do not fit, and a version 2 without the layer.
    for (position, value) in [(0, 9_u32), (4, 0), (4, 4096), (8, 0), (8, 5)] {
        let mut wrong = bytes.clone();
        wrong[start + position..start + position + 4].copy_from_slice(&value.to_le_bytes());
        patch_crc(&mut wrong);
        assert!(matches!(
            LvisModel::from_bytes(&wrong),
            Err(VisionError::InvalidModel(_))
        ));
    }
    old[4..8].copy_from_slice(&2_u32.to_le_bytes());
    patch_crc(&mut old);
    assert!(matches!(
        LvisModel::from_bytes(&old),
        Err(VisionError::InvalidModel(_))
    ));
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

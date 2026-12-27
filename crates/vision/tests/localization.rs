//! Offline localization and 64-tile extraction tests for `luft-vision`.

use std::path::{Path, PathBuf};

use luft_vision::{
    BoardRect, CheckerboardPolarity, RgbTile, RgbaImage, VisionError, extract_64_tiles,
    localize_board, localize_boards,
};

fn fixture_path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/vision")
        .join(name)
}

/// Shared area of two rectangles as a fraction of the area they cover together.
fn overlap(a: BoardRect, b: BoardRect) -> f32 {
    let width = a.right().min(b.right()).saturating_sub(a.x.max(b.x));
    let height = a.bottom().min(b.bottom()).saturating_sub(a.y.max(b.y));
    let shared = width * height;
    let covered = a.width * a.height + b.width * b.height - shared;
    shared as f32 / covered as f32
}

/// Mean brightness from 0 to 255 (Rec. 601).
fn mean_luma(tile: &RgbTile) -> f32 {
    let pixels = tile.as_rgb().as_chunks::<3>().0;
    let count = pixels.len() as f32;
    let luma =
        |[r, g, b]: &[u8; 3]| 0.299 * f32::from(*r) + 0.587 * f32::from(*g) + 0.114 * f32::from(*b);
    pixels.iter().map(luma).sum::<f32>() / count
}

fn assert_localizes_fixture(name: &str, expected: BoardRect, min_iou: f32) {
    let img = RgbaImage::from_file(fixture_path(name))
        .unwrap_or_else(|err| panic!("failed to load fixture {name}: {err}"));
    let result =
        localize_board(&img).unwrap_or_else(|err| panic!("localization failed on {name}: {err}"));
    let iou = overlap(result.rect, expected);
    assert!(
        iou >= min_iou,
        "fixture {name}: expected {expected:?}, got {:?} (IoU = {iou:.3}, conf = {:.3}, polarity = {:?}, alternates = {:?})",
        result.rect,
        result.confidence,
        result.polarity,
        result.alternates
    );
    assert_eq!(
        result.polarity,
        CheckerboardPolarity::LightTopLeft,
        "fixture {name}: expected LightTopLeft polarity"
    );
    assert!(
        result.confidence >= 0.55,
        "fixture {name}: expected confidence >= 0.55, got {:.3}",
        result.confidence
    );
}

#[test]
fn localizes_tightly_cropped_brown_board_with_pieces_coords_and_highlights() {
    assert_localizes_fixture(
        "cropped_brown_startpos.png",
        BoardRect {
            x: 0,
            y: 0,
            width: 384,
            height: 384,
        },
        0.95,
    );
}

#[test]
fn localizes_cluttered_fullscreen_green_board_with_arrow_and_ui_chrome() {
    assert_localizes_fixture(
        "cluttered_fullscreen_green.png",
        BoardRect {
            x: 148,
            y: 112,
            width: 320,
            height: 320,
        },
        0.92,
    );
}

#[test]
fn localizes_textured_wood_jpeg_board_with_outer_frame_and_check_highlight() {
    assert_localizes_fixture(
        "textured_wood_embedded.jpg",
        BoardRect {
            x: 220,
            y: 96,
            width: 400,
            height: 400,
        },
        0.92,
    );
}

#[test]
fn localizes_monochrome_hatched_book_diagram_inside_page() {
    assert_localizes_fixture(
        "book_diagram_hatched.png",
        BoardRect {
            x: 108,
            y: 168,
            width: 304,
            height: 304,
        },
        0.90,
    );
}

#[test]
fn localizes_small_board_in_corner_of_busy_dashboard() {
    assert_localizes_fixture(
        "small_board_corner.png",
        BoardRect {
            x: 680,
            y: 340,
            width: 224,
            height: 224,
        },
        0.90,
    );
}

#[test]
fn rejects_non_board_ui_table_and_gradient_images() {
    for name in ["negative_non_board_ui.png", "negative_gradient_photo.png"] {
        let img = RgbaImage::from_file(fixture_path(name))
            .unwrap_or_else(|err| panic!("failed to load {name}: {err}"));
        let res = localize_board(&img);
        assert!(
            matches!(res, Err(VisionError::BoardNotFound { .. })),
            "expected BoardNotFound for {name}, got {res:?}"
        );
    }
}

#[test]
fn rejects_tiny_images_and_malformed_buffers() {
    let tiny = RgbaImage::from_rgba(32, 32, vec![128; 32 * 32 * 4]).expect("valid tiny RGBA");
    assert!(matches!(
        localize_board(&tiny),
        Err(VisionError::ImageTooSmall { .. })
    ));

    assert!(matches!(
        RgbaImage::from_rgba(0, 10, Vec::new()),
        Err(VisionError::InvalidImageDimensions { .. })
    ));
    assert!(matches!(
        RgbaImage::from_rgba(4, 4, vec![0; 10]),
        Err(VisionError::BufferLengthMismatch {
            expected: 64,
            actual: 10
        })
    ));
}

#[test]
fn localizes_large_hidpi_image_by_downscaling_and_mapping_back() {
    // Construct a 1920x1200 HiDPI image (> MAX_WORK_SIDE=1024) with a 640x640 board at (480, 260).
    let width = 1920_u32;
    let height = 1200_u32;
    let mut rgba = vec![34_u8; width as usize * height as usize * 4];
    for px in rgba.as_chunks_mut::<4>().0.iter_mut() {
        px[3] = 255;
    }

    let bx = 480_u32;
    let by = 260_u32;
    let sq = 80_u32;
    for r in 0..8_u32 {
        for c in 0..8_u32 {
            let color: [u8; 4] = if (r + c) % 2 == 0 {
                [238, 238, 210, 255]
            } else {
                [118, 150, 86, 255]
            };
            for dy in 0..sq {
                let y = (by + r * sq + dy) as usize;
                for dx in 0..sq {
                    let x = (bx + c * sq + dx) as usize;
                    let idx = (y * width as usize + x) * 4;
                    rgba[idx..idx + 4].copy_from_slice(&color);
                }
            }
        }
    }

    let img = RgbaImage::from_rgba(width, height, rgba).expect("valid HiDPI image");
    let res = localize_board(&img).expect("HiDPI board must localize");
    let expected = BoardRect {
        x: bx,
        y: by,
        width: sq * 8,
        height: sq * 8,
    };
    let iou = overlap(res.rect, expected);
    assert!(
        iou >= 0.95,
        "HiDPI board IoU too low: expected {expected:?}, got {:?} (IoU = {iou:.3})",
        res.rect
    );
}

#[test]
fn extract_64_tiles_preserves_square_ordering_and_resamples_both_directions() {
    // 160x160 checkerboard (20 px per square) -> test both upscaling (32x32) and downscaling (16x16).
    let size = 160_u32;
    let sq = 20_u32;
    let mut rgba = vec![255_u8; size as usize * size as usize * 4];
    for r in 0..8_u32 {
        for c in 0..8_u32 {
            let color: [u8; 4] = if (r + c) % 2 == 0 {
                [240, 220, 190, 255]
            } else {
                [100, 80, 60, 255]
            };
            for dy in 0..sq {
                let y = (r * sq + dy) as usize;
                for dx in 0..sq {
                    let x = (c * sq + dx) as usize;
                    let idx = (y * size as usize + x) * 4;
                    rgba[idx..idx + 4].copy_from_slice(&color);
                }
            }
        }
    }
    let img = RgbaImage::from_rgba(size, size, rgba).expect("valid synthetic board");
    let rect = BoardRect {
        x: 0,
        y: 0,
        width: size,
        height: size,
    };

    for tile_size in [16_u32, 32_u32] {
        let tiles = extract_64_tiles(&img, rect, tile_size).expect("tile extraction must succeed");
        assert_eq!(tiles.len(), 64);
        for r in 0..8_usize {
            for c in 0..8_usize {
                let tile = &tiles[r * 8 + c];
                assert_eq!(tile.size(), tile_size);
                assert_eq!(tile.as_rgb().len(), (tile_size * tile_size * 3) as usize);
                let luma = mean_luma(tile);
                if (r + c) % 2 == 0 {
                    assert!(
                        luma > 200.0,
                        "light square ({r},{c}) at tile_size={tile_size} had luma {luma}"
                    );
                } else {
                    assert!(
                        luma < 105.0,
                        "dark square ({r},{c}) at tile_size={tile_size} had luma {luma}"
                    );
                }
            }
        }
    }

    assert!(matches!(
        extract_64_tiles(&img, rect, 0),
        Err(VisionError::InvalidTileSize)
    ));
    assert!(matches!(
        extract_64_tiles(
            &img,
            BoardRect {
                x: 100,
                y: 0,
                width: 80,
                height: 80,
            },
            32
        ),
        Err(VisionError::InvalidBoardRect { .. })
    ));
}

#[test]
fn localizes_asymmetric_snip_low_contrast_and_slightly_stretched_boards() {
    // 1. Asymmetric snipping-tool crop: 19 px left, 27 px top, 11 px right, 7 px bottom around a 320x320 low-contrast gray board.
    let img_w = 19 + 320 + 11;
    let img_h = 27 + 320 + 7;
    let mut rgba = vec![245_u8; img_w * img_h * 4];
    for px in rgba.as_chunks_mut::<4>().0.iter_mut() {
        px[3] = 255;
    }
    for r in 0..8_usize {
        for c in 0..8_usize {
            let color: [u8; 4] = if (r + c) % 2 == 0 {
                [218, 220, 222, 255]
            } else {
                [178, 182, 186, 255]
            };
            for dy in 0..40_usize {
                let y = 27 + r * 40 + dy;
                for dx in 0..40_usize {
                    let x = 19 + c * 40 + dx;
                    let idx = (y * img_w + x) * 4;
                    rgba[idx..idx + 4].copy_from_slice(&color);
                }
            }
        }
    }
    let img = RgbaImage::from_rgba(img_w as u32, img_h as u32, rgba).expect("valid snip image");
    let res = localize_board(&img).expect("asymmetric low-contrast snip must localize");
    let expected = BoardRect {
        x: 19,
        y: 27,
        width: 320,
        height: 320,
    };
    let iou = overlap(res.rect, expected);
    assert!(
        iou >= 0.94,
        "asymmetric low-contrast snip IoU too low: expected {expected:?}, got {:?} (IoU = {iou:.3})",
        res.rect
    );
    assert_eq!(res.polarity, CheckerboardPolarity::LightTopLeft);

    // 2. Slightly stretched video-capture board (368x344, aspect ratio ~1.07) embedded in a 600x480 frame.
    let vw = 600_usize;
    let vh = 480_usize;
    let mut vrgba = vec![22_u8; vw * vh * 4];
    for px in vrgba.as_chunks_mut::<4>().0.iter_mut() {
        px[3] = 255;
    }
    let vx0 = 112_usize;
    let vy0 = 64_usize;
    let sq_w = 46_usize;
    let sq_h = 43_usize;
    for r in 0..8_usize {
        for c in 0..8_usize {
            let color: [u8; 4] = if (r + c) % 2 == 0 {
                [235, 224, 200, 255]
            } else {
                [150, 118, 92, 255]
            };
            for dy in 0..sq_h {
                let y = vy0 + r * sq_h + dy;
                for dx in 0..sq_w {
                    let x = vx0 + c * sq_w + dx;
                    let idx = (y * vw + x) * 4;
                    vrgba[idx..idx + 4].copy_from_slice(&color);
                }
            }
        }
    }
    let vimg = RgbaImage::from_rgba(vw as u32, vh as u32, vrgba).expect("valid stretched image");
    let vres = localize_board(&vimg).expect("slightly stretched board must localize");
    let vexpected = BoardRect {
        x: vx0 as u32,
        y: vy0 as u32,
        width: (sq_w * 8) as u32,
        height: (sq_h * 8) as u32,
    };
    let viou = overlap(vres.rect, vexpected);
    assert!(
        viou >= 0.94,
        "stretched board IoU too low: expected {vexpected:?}, got {:?} (IoU = {viou:.3})",
        vres.rect
    );
}

#[test]
fn rejects_small_4x4_checkerboard_icon_and_solid_images() {
    // Solid flat image.
    let solid = RgbaImage::from_rgba(256, 256, vec![200; 256 * 256 * 4]).expect("valid solid");
    assert!(matches!(
        localize_board(&solid),
        Err(VisionError::BoardNotFound { .. })
    ));

    // Only a 4x4 checkerboard inside a 320x320 frame (must not hallucinate an 8x8 chessboard).
    let size = 320_usize;
    let mut rgba = vec![40_u8; size * size * 4];
    for px in rgba.as_chunks_mut::<4>().0.iter_mut() {
        px[3] = 255;
    }
    for r in 0..4_usize {
        for c in 0..4_usize {
            let color: [u8; 4] = if (r + c) % 2 == 0 {
                [230, 230, 230, 255]
            } else {
                [80, 80, 80, 255]
            };
            for dy in 0..32_usize {
                let y = 96 + r * 32 + dy;
                for dx in 0..32_usize {
                    let x = 96 + c * 32 + dx;
                    let idx = (y * size + x) * 4;
                    rgba[idx..idx + 4].copy_from_slice(&color);
                }
            }
        }
    }
    let icon = RgbaImage::from_rgba(size as u32, size as u32, rgba).expect("valid 4x4 image");
    assert!(matches!(
        localize_board(&icon),
        Err(VisionError::BoardNotFound { .. })
    ));
}

#[test]
fn board_rect_geometry_helpers_are_exact() {
    let a = BoardRect {
        x: 10,
        y: 20,
        width: 80,
        height: 80,
    };
    let b = BoardRect {
        x: 50,
        y: 20,
        width: 80,
        height: 80,
    };
    assert_eq!(a.right(), 90);
    assert_eq!(a.bottom(), 100);
    assert!((a.aspect_ratio() - 1.0).abs() < 1e-6);
    assert!((overlap(a, a) - 1.0).abs() < 1e-6);
    // Overlap is 40x80 = 3200; union is 6400 + 6400 - 3200 = 9600 => 1/3.
    assert!((overlap(a, b) - (1.0 / 3.0)).abs() < 1e-5);
}

/// A white page with empty printed boards at these places, each `(x, y, size of a square)`.
fn page_with_boards(width: u32, height: u32, boards: &[(u32, u32, u32)]) -> RgbaImage {
    let mut rgba = vec![255_u8; width as usize * height as usize * 4];
    let mut paint = |x0: u32, y0: u32, side: u32, shade: u8| {
        for y in y0..y0 + side {
            for x in x0..x0 + side {
                let at = (y as usize * width as usize + x as usize) * 4;
                rgba[at..at + 3].fill(shade);
            }
        }
    };
    for &(x, y, square) in boards {
        paint(x - 2, y - 2, 8 * square + 4, 20);
        for row in 0..8 {
            for column in 0..8 {
                let shade = if (row + column) % 2 == 0 { 255 } else { 190 };
                paint(x + column * square, y + row * square, square, shade);
                // Something like a pawn, so that the squares are not all alike.
                if row == 1 || row == 6 {
                    let side = square / 3;
                    let shade = if row == 1 { 30 } else { 235 };
                    paint(
                        x + column * square + side,
                        y + row * square + side,
                        side,
                        shade,
                    );
                }
            }
        }
    }
    RgbaImage::from_rgba(width, height, rgba).unwrap_or_else(|err| panic!("page: {err}"))
}

fn assert_found_in_order(page: &RgbaImage, expected: &[(u32, u32, u32)]) {
    let found = localize_boards(page).unwrap_or_else(|err| panic!("no boards: {err}"));
    let places: Vec<BoardRect> = found.iter().map(|board| board.rect).collect();
    assert_eq!(places.len(), expected.len(), "{places:?}");
    for (place, &(x, y, square)) in places.iter().zip(expected) {
        let (width, height) = (8 * square, 8 * square);
        let board = BoardRect {
            x,
            y,
            width,
            height,
        };
        assert!(
            overlap(*place, board) > 0.9,
            "{board:?} is not next in {places:?}"
        );
    }
}

#[test]
fn a_page_of_boards_is_read_row_by_row() {
    let boards = [
        (60, 60, 24),
        (320, 62, 24),
        (58, 330, 24),
        (320, 330, 24),
        (60, 600, 24),
    ];
    let mut mixed = boards;
    mixed.reverse();
    assert_found_in_order(&page_with_boards(580, 860, &mixed), &boards);
}

#[test]
fn boards_in_columns_of_text_are_read_one_column_after_the_other() {
    // The right column starts higher up, and no two boards are side by side.
    let boards = [(60, 180, 24), (60, 560, 24), (330, 60, 24), (330, 370, 24)];
    assert_found_in_order(&page_with_boards(590, 820, &boards), &boards);
}

#[test]
fn small_previews_beside_a_board_do_not_count() {
    let board = (40, 60, 56);
    let page = page_with_boards(
        860,
        560,
        &[(540, 60, 16), (700, 60, 16), board, (540, 230, 16)],
    );
    assert_found_in_order(&page, &[board]);
}

#[test]
fn a_picture_with_one_board_gives_the_same_board_as_before() {
    for name in [
        "cropped_brown_startpos.png",
        "cluttered_fullscreen_green.png",
        "textured_wood_embedded.jpg",
        "book_diagram_hatched.png",
        "small_board_corner.png",
    ] {
        let image = RgbaImage::from_file(fixture_path(name)).expect(name);
        let one = localize_board(&image).expect(name);
        let all = localize_boards(&image).expect(name);
        assert_eq!(all.len(), 1, "{name}");
        assert_eq!(all[0].rect, one.rect, "{name}");
    }
    for name in ["negative_gradient_photo.png", "negative_non_board_ui.png"] {
        let image = RgbaImage::from_file(fixture_path(name)).expect(name);
        assert!(localize_boards(&image).is_err(), "{name}");
    }
}

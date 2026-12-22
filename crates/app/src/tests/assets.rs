//! Bundled piece sets, board themes, icons, and the initial board model.

use super::*;

#[test]
fn workspace_links() {
    assert_eq!(luft_core::CRATE_NAME, luft_engine::core_crate_name());
}

#[test]
fn every_bundled_piece_set_and_board_texture_loads() {
    let roots = AssetRoots {
        bundled: luft::locate_bundled_assets(),
        user: None,
    };
    let sets = luft::find_piece_sets(&roots);
    assert!(sets.iter().any(|set| set.id == DEFAULT_PIECE_SET));
    for set in &sets {
        let images = load_piece_images(&set.dir)
            .unwrap_or_else(|err| panic!("piece set `{}`: {err:#}", set.id));
        assert_eq!(images.len(), 12);
        for image in images.values() {
            assert!(
                image.size().width > 0,
                "piece set `{}` has an empty SVG",
                set.id
            );
        }
    }
    let (themes, warnings) = luft::find_board_themes(&roots);
    assert!(warnings.is_empty(), "{warnings:?}");
    for theme in &themes {
        let Some(path) = theme.texture.as_deref() else {
            continue;
        };
        let image = Image::load_from_path(path)
            .unwrap_or_else(|_| panic!("texture of `{}` must load", theme.id));
        assert!(
            image.size().width >= 512,
            "texture of `{}` too small",
            theme.id
        );
    }
}

#[test]
fn unknown_piece_set_falls_back_to_default_with_warning() {
    let roots = AssetRoots {
        bundled: luft::locate_bundled_assets(),
        user: None,
    };
    let mut warnings = Vec::new();
    let images = load_configured_pieces(&roots, "no-such-set", &mut warnings)
        .expect("falls back to cburnett");
    assert_eq!(images.len(), 12);
    assert_eq!(warnings.len(), 1, "{warnings:?}");

    warnings.clear();
    assert!(load_configured_pieces(&AssetRoots::default(), "x", &mut warnings).is_err());
}

#[test]
fn initial_board_has_64_squares_and_32_pieces() {
    let dir = locate_piece_set_dir(DEFAULT_PIECE_SET).expect("cburnett directory must exist");
    let images = load_piece_images(&dir).expect("all 12 cburnett SVGs must load");
    let state = AppState::new();
    let pointer = BoardPointerController::new();
    let squares = build_board_squares(&state, &pointer, None, None, &images);

    assert_eq!(squares.len(), 64);
    assert_eq!(squares.iter().filter(|sq| sq.has_piece).count(), 32);

    // a8 (col 0, row 0) is a light square with rank label "8"; h8 (col 7, row 0) is dark.
    assert!(squares[0].is_light);
    assert_eq!(squares[0].rank_label.as_str(), "8");
    assert!(!squares[7].is_light);
    // a1 (col 0, row 7) is dark with rank "1" and file "a"; h1 (col 7, row 7) is light with file "h".
    assert!(!squares[56].is_light);
    assert_eq!(squares[56].rank_label.as_str(), "1");
    assert_eq!(squares[56].file_label.as_str(), "a");
    assert!(squares[63].is_light);
    assert_eq!(squares[63].file_label.as_str(), "h");
}

#[test]
fn downsample_texture_swatch_caps_large_images_and_keeps_small_ones() {
    let mut large_buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(512, 256);
    for px in large_buf.make_mut_slice() {
        *px = slint::Rgba8Pixel::new(120, 80, 40, 255);
    }
    let large = Image::from_rgba8(large_buf);
    let swatch = downsample_texture_swatch(&large, BOARD_SWATCH_MAX_PX);
    assert_eq!(swatch.size().width, BOARD_SWATCH_MAX_PX);
    assert_eq!(swatch.size().height, BOARD_SWATCH_MAX_PX / 2);
    let rgba = swatch.to_rgba8().expect("swatch must have RGBA pixels");
    assert_eq!(rgba.as_slice()[0], slint::Rgba8Pixel::new(120, 80, 40, 255));

    let small_buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(32, 32);
    let small = Image::from_rgba8(small_buf);
    let unchanged = downsample_texture_swatch(&small, BOARD_SWATCH_MAX_PX);
    assert_eq!(unchanged.size().width, 32);
    assert_eq!(unchanged.size().height, 32);
}

#[test]
fn bundled_app_icon_assets_and_desktop_targets_are_valid() {
    let assets = luft::locate_bundled_assets().expect("bundled assets directory");
    let icons_dir = assets.join("icons");

    // Master SVG loads in Slint and renders non-empty pixels.
    let svg_path = icons_dir.join("luft.svg");
    let svg_image = Image::load_from_path(&svg_path).expect("load luft.svg in Slint");
    assert_eq!(
        (svg_image.size().width, svg_image.size().height),
        (512, 512)
    );
    let rgba = svg_image
        .to_rgba8()
        .expect("Slint must rasterize luft.svg to RGBA8");
    assert!(
        rgba.as_slice().iter().any(|px| px.a > 200),
        "rendered SVG icon must have opaque pixels"
    );

    // Freedesktop hicolor PNG sizes have valid PNG headers and exact dimensions.
    for size in [16_u32, 32, 48, 64, 128, 256, 512] {
        let png_path = icons_dir.join("png").join(format!("luft-{size}.png"));
        let bytes =
            std::fs::read(&png_path).unwrap_or_else(|e| panic!("read {}: {e}", png_path.display()));
        assert!(bytes.len() >= 24, "{} too short", png_path.display());
        assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n", "PNG signature");
        let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
        let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
        assert_eq!((w, h), (size, size), "PNG dimensions for {size}");
    }

    // Windows .ico header: reserved=0, type=1, 7 frames (16..256).
    let ico = std::fs::read(icons_dir.join("luft.ico")).expect("read luft.ico");
    assert!(ico.len() > 6 + 7 * 16);
    assert_eq!(u16::from_le_bytes([ico[0], ico[1]]), 0);
    assert_eq!(u16::from_le_bytes([ico[2], ico[3]]), 1);
    assert_eq!(u16::from_le_bytes([ico[4], ico[5]]), 7);

    // macOS .icns header: "icns" magic + exact file length + PNG chunks.
    let icns = std::fs::read(icons_dir.join("luft.icns")).expect("read luft.icns");
    assert!(icns.len() > 16);
    assert_eq!(&icns[..4], b"icns");
    assert_eq!(
        u32::from_be_bytes([icns[4], icns[5], icns[6], icns[7]]) as usize,
        icns.len()
    );

    // Desktop/release target files wire the icon consistently.
    let desktop =
        std::fs::read_to_string(assets.join("desktop/luft.desktop")).expect("read .desktop");
    assert!(desktop.contains(&format!("Icon={APP_ID}")));
    assert!(desktop.contains(&format!("StartupWMClass={APP_ID}")));
    assert!(desktop.contains("Exec=luft"));

    let plist = std::fs::read_to_string(assets.join("macos/Info.plist")).expect("read Info.plist");
    assert!(plist.contains("<string>luft.icns</string>"));
    assert!(plist.contains("<string>luft</string>"));

    let rc = std::fs::read_to_string(assets.join("windows/luft.rc")).expect("read luft.rc");
    assert!(rc.contains("../icons/luft.ico"));
}

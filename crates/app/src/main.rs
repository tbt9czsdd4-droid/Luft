//! Luft desktop chess analysis GUI.

#[cfg(all(feature = "dev-mcp", not(debug_assertions)))]
compile_error!("The `dev-mcp` feature is debug-only and must not be enabled in release builds.");

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use anyhow::{Context, Result};
use slint::{ComponentHandle, Image, ModelRc, VecModel};

mod spike_draw;
mod spike_engine;

#[allow(clippy::unwrap_used, clippy::expect_used)]
mod ui {
    slint::include_modules!();
}

use ui::{BoardSquare, MainWindow};

const DEFAULT_PIECE_SET: &str = "cburnett";

const PIECE_CODES: [&str; 12] = [
    "wK", "wQ", "wR", "wB", "wN", "wP", "bK", "bQ", "bR", "bB", "bN", "bP",
];

/// Starting chess position from rank 8 (row 0) down to rank 1 (row 7),
/// file a (col 0) to file h (col 7).
const INITIAL_BOARD: [[Option<&str>; 8]; 8] = [
    [
        Some("bR"),
        Some("bN"),
        Some("bB"),
        Some("bQ"),
        Some("bK"),
        Some("bB"),
        Some("bN"),
        Some("bR"),
    ],
    [Some("bP"); 8],
    [None; 8],
    [None; 8],
    [None; 8],
    [None; 8],
    [Some("wP"); 8],
    [
        Some("wR"),
        Some("wN"),
        Some("wB"),
        Some("wQ"),
        Some("wK"),
        Some("wB"),
        Some("wN"),
        Some("wR"),
    ],
];

fn locate_piece_set_dir(set_name: &str) -> Result<PathBuf> {
    let relative = Path::new("assets").join("pieces").join(set_name);
    if relative.is_dir() {
        return Ok(relative);
    }

    if let Ok(exe) = std::env::current_exe()
        && let Some(exe_dir) = exe.parent()
    {
        let beside_exe = exe_dir.join(&relative);
        if beside_exe.is_dir() {
            return Ok(beside_exe);
        }
    }

    let workspace_assets = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(&relative);
    if workspace_assets.is_dir() {
        return Ok(workspace_assets);
    }

    anyhow::bail!(
        "Could not locate bundled piece set directory `{}`",
        relative.display()
    );
}

fn load_piece_images(dir: &Path) -> Result<HashMap<&'static str, Image>> {
    let mut images = HashMap::with_capacity(PIECE_CODES.len());
    for code in PIECE_CODES {
        let svg_path = dir.join(format!("{code}.svg"));
        let image = Image::load_from_path(&svg_path)
            .with_context(|| format!("failed to load piece SVG `{}`", svg_path.display()))?;
        images.insert(code, image);
    }
    Ok(images)
}

fn build_initial_squares(pieces: &HashMap<&'static str, Image>) -> Vec<BoardSquare> {
    let mut squares = Vec::with_capacity(64);
    for (row, rank_pieces) in INITIAL_BOARD.iter().enumerate() {
        for (col, piece_code) in rank_pieces.iter().enumerate() {
            let is_light = (row + col).is_multiple_of(2);
            let piece_image = piece_code.and_then(|code| pieces.get(code).cloned());
            squares.push(BoardSquare {
                col: col as i32,
                row: row as i32,
                is_light,
                has_piece: piece_image.is_some(),
                piece: piece_image.unwrap_or_default(),
            });
        }
    }
    squares
}

fn main() -> Result<()> {
    let _core = luft_core::CRATE_NAME;
    let _engine_core = luft_engine::core_crate_name();

    let cli = spike_engine::parse_cli_args(std::env::args().skip(1))?;

    let piece_dir = locate_piece_set_dir(DEFAULT_PIECE_SET)?;
    let pieces = load_piece_images(&piece_dir)?;
    let squares = build_initial_squares(&pieces);

    let window = MainWindow::new().context("failed to create Slint main window")?;
    window.set_squares(ModelRc::from(Rc::new(VecModel::from(squares))));

    // Keep temporary M0.3/M0.4 guards alive for the duration of `window.run()`.
    let _spike_draw_timer = if cli.spike_draw {
        Some(spike_draw::attach(&window))
    } else {
        None
    };
    let _spike_engine_guard = if let Some(ref engine_cli) = cli.spike_engine {
        Some(spike_engine::attach(&window, engine_cli)?)
    } else {
        None
    };

    window.run().context("Slint event loop exited with error")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_links() {
        assert_eq!(luft_core::CRATE_NAME, luft_engine::core_crate_name());
    }

    #[test]
    fn bundled_cburnett_assets_and_licence_exist() {
        let dir = locate_piece_set_dir(DEFAULT_PIECE_SET).expect("cburnett directory must exist");
        assert!(dir.join("LICENSE").is_file(), "missing cburnett LICENSE");

        let images = load_piece_images(&dir).expect("all 12 cburnett SVGs must load");
        assert_eq!(images.len(), 12);
    }

    #[test]
    fn initial_board_has_64_squares_and_32_pieces() {
        let dir = locate_piece_set_dir(DEFAULT_PIECE_SET).expect("cburnett directory must exist");
        let images = load_piece_images(&dir).expect("all 12 cburnett SVGs must load");
        let squares = build_initial_squares(&images);

        assert_eq!(squares.len(), 64);
        assert_eq!(squares.iter().filter(|sq| sq.has_piece).count(), 32);

        // a8 (col 0, row 0) is a light square; h8 (col 7, row 0) is dark.
        assert!(squares[0].is_light);
        assert!(!squares[7].is_light);
        // a1 (col 0, row 7) is dark; h1 (col 7, row 7) is light.
        assert!(!squares[56].is_light);
        assert!(squares[63].is_light);
    }
}

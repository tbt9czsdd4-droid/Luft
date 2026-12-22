//! Piece sets, board themes, and the lazily loaded asset catalog.

use std::collections::HashMap;
use std::path::Path;

use anyhow::{Context, Result};
use luft::{
    AssetRoots, BoardTheme, DEFAULT_PIECE_SET, PIECE_CODES, find_board_themes, find_piece_sets,
    resolve_piece_set,
};
use slint::Image;

use super::slint_color;
use crate::ui::MainWindow;
use crate::{
    AssetCatalog, BoardThemeEntry, LoadedAssetCatalog, PieceAtlas, PieceSetEntry, UiController,
};

/// Maximum pixel side of board-theme texture swatches kept in [`AssetCatalog`] (~36 KiB each vs
/// ~3–4 MiB per full-resolution texture).
pub(crate) const BOARD_SWATCH_MAX_PX: u32 = 96;

/// Downsample a full-resolution board texture into a compact `Send`-safe pixel buffer via box
/// filtering so Preferences can decode textures off the UI thread and avoid holding dozens of MiB
/// of full-res textures in RAM.
#[allow(clippy::cast_possible_truncation)]
fn downsample_texture_swatch_buffer(
    image: &Image,
    max_side: u32,
) -> Option<slint::SharedPixelBuffer<slint::Rgba8Pixel>> {
    let src = image.to_rgba8()?;
    let sw = src.width();
    let sh = src.height();
    if sw == 0 || sh == 0 || (sw <= max_side && sh <= max_side) {
        return Some(src);
    }
    let (dw, dh) = if sw >= sh {
        (
            max_side,
            ((u64::from(sh) * u64::from(max_side)) / u64::from(sw)).max(1) as u32,
        )
    } else {
        (
            ((u64::from(sw) * u64::from(max_side)) / u64::from(sh)).max(1) as u32,
            max_side,
        )
    };
    let mut dst = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(dw, dh);
    let src_px = src.as_slice();
    let dst_px = dst.make_mut_slice();
    for y in 0..dh {
        let sy0 = (u64::from(y) * u64::from(sh) / u64::from(dh)) as u32;
        let sy1 = ((u64::from(y + 1) * u64::from(sh) / u64::from(dh)) as u32)
            .max(sy0 + 1)
            .min(sh);
        for x in 0..dw {
            let sx0 = (u64::from(x) * u64::from(sw) / u64::from(dw)) as u32;
            let sx1 = ((u64::from(x + 1) * u64::from(sw) / u64::from(dw)) as u32)
                .max(sx0 + 1)
                .min(sw);
            let mut r = 0u64;
            let mut g = 0u64;
            let mut b = 0u64;
            let mut a = 0u64;
            let mut count = 0u64;
            let step_y = ((sy1 - sy0) / 4).max(1);
            let step_x = ((sx1 - sx0) / 4).max(1);
            let mut sy = sy0;
            while sy < sy1 {
                let row = (sy * sw) as usize;
                let mut sx = sx0;
                while sx < sx1 {
                    let p = src_px[row + sx as usize];
                    r += u64::from(p.r);
                    g += u64::from(p.g);
                    b += u64::from(p.b);
                    a += u64::from(p.a);
                    count += 1;
                    sx += step_x;
                }
                sy += step_y;
            }
            let count = count.max(1);
            dst_px[(y * dw + x) as usize] = slint::Rgba8Pixel::new(
                (r / count) as u8,
                (g / count) as u8,
                (b / count) as u8,
                (a / count) as u8,
            );
        }
    }
    Some(dst)
}

#[cfg(test)]
pub(crate) fn downsample_texture_swatch(image: &Image, max_side: u32) -> Image {
    downsample_texture_swatch_buffer(image, max_side)
        .map_or_else(|| image.clone(), Image::from_rgba8)
}

impl AssetCatalog {
    fn discover_off_thread(roots: &AssetRoots) -> LoadedAssetCatalog {
        let piece_sets = find_piece_sets(roots);
        let (themes, _warnings) = find_board_themes(roots);
        let board_themes = themes
            .into_iter()
            .map(|theme| {
                let swatch = theme.texture.as_deref().and_then(|path| {
                    Image::load_from_path(path)
                        .ok()
                        .and_then(|img| downsample_texture_swatch_buffer(&img, BOARD_SWATCH_MAX_PX))
                });
                (theme, swatch)
            })
            .collect();
        LoadedAssetCatalog {
            piece_sets,
            board_themes,
        }
    }

    fn from_loaded(loaded: LoadedAssetCatalog) -> Self {
        let piece_sets = loaded
            .piece_sets
            .into_iter()
            .map(|set| {
                let preview_light =
                    Image::load_from_path(&set.dir.join("wN.svg")).unwrap_or_default();
                let preview_dark =
                    Image::load_from_path(&set.dir.join("bQ.svg")).unwrap_or_default();
                PieceSetEntry {
                    set,
                    preview_light,
                    preview_dark,
                }
            })
            .collect();
        let board_themes = loaded
            .board_themes
            .into_iter()
            .map(|(theme, swatch)| BoardThemeEntry {
                theme,
                texture: swatch.map(Image::from_rgba8),
            })
            .collect();
        Self {
            piece_sets,
            board_themes,
        }
    }

    #[cfg(test)]
    pub(crate) fn discover(roots: &AssetRoots) -> Self {
        Self::from_loaded(Self::discover_off_thread(roots))
    }
}

/// Load the configured piece set, falling back to [`DEFAULT_PIECE_SET`] (with a warning) if it
/// is missing or fails to load.
pub(crate) fn load_configured_pieces(
    roots: &AssetRoots,
    wanted: &str,
    warnings: &mut Vec<String>,
) -> Result<PieceAtlas> {
    let (set, resolve_warnings) = resolve_piece_set(roots, wanted);
    warnings.extend(resolve_warnings);
    if let Some(set) = &set {
        match load_piece_images(&set.dir) {
            Ok(images) => return Ok(images),
            Err(err) if set.id != DEFAULT_PIECE_SET => {
                warnings.push(format!("{err:#}; using `{DEFAULT_PIECE_SET}`"));
            }
            Err(err) => return Err(err),
        }
    }
    let (fallback, _) = resolve_piece_set(roots, DEFAULT_PIECE_SET);
    let fallback = fallback.with_context(|| {
        format!("could not find the bundled `{DEFAULT_PIECE_SET}` piece set (assets/pieces/)")
    })?;
    load_piece_images(&fallback.dir)
}

/// Show `theme` on the board; returns the loaded texture image (if any) and a warning if its
/// configured texture failed to load (the theme's colours are used then).
pub(crate) fn apply_board_theme(
    window: &MainWindow,
    theme: &BoardTheme,
    preloaded_texture: Option<Image>,
) -> (Option<Image>, Option<String>) {
    window.set_light_square_color(slint_color(theme.light));
    window.set_dark_square_color(slint_color(theme.dark));
    let (image, warning) = if let Some(img) = preloaded_texture {
        (Some(img), None)
    } else {
        match theme.texture.as_deref() {
            Some(path) => match Image::load_from_path(path) {
                Ok(img) => (Some(img), None),
                Err(_) => (
                    None,
                    Some(format!(
                        "could not load board texture `{}`; using the theme's colours",
                        path.display()
                    )),
                ),
            },
            None => (None, None),
        }
    };
    window.set_board_textured(image.is_some());
    window.set_board_texture(image.clone().unwrap_or_default());
    (image, warning)
}

pub(crate) fn load_piece_images(dir: &Path) -> Result<PieceAtlas> {
    let mut images = HashMap::with_capacity(PIECE_CODES.len());
    for code in PIECE_CODES {
        let svg_path = dir.join(format!("{code}.svg"));
        let image = Image::load_from_path(&svg_path)
            .with_context(|| format!("failed to load piece SVG `{}`", svg_path.display()))?;
        images.insert(code, image);
    }
    Ok(images)
}

impl UiController {
    pub(crate) fn set_active_theme(&mut self, theme: BoardTheme, texture: Option<Image>) {
        self.active_theme = theme;
        self.active_theme_texture = texture;
    }

    #[cfg(test)]
    pub(crate) fn ensure_asset_catalog(&mut self) -> &AssetCatalog {
        let roots = &self.asset_roots;
        self.asset_catalog
            .get_or_insert_with(|| AssetCatalog::discover(roots))
    }

    pub(super) fn start_asset_catalog_load(&mut self) {
        if self.asset_catalog.is_some() || self.asset_catalog_rx.is_some() {
            return;
        }
        let roots = self.asset_roots.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        self.asset_catalog_rx = Some(rx);
        let spawn = std::thread::Builder::new()
            .name("luft-asset-catalog".to_owned())
            .spawn(move || {
                let loaded = AssetCatalog::discover_off_thread(&roots);
                let _ = tx.send(loaded);
            });
        if spawn.is_err() {
            self.asset_catalog_rx = None;
        } else {
            self.sync_background_poll_timer();
        }
    }

    pub(crate) fn poll_asset_catalog(&mut self) -> bool {
        let Some(rx) = &self.asset_catalog_rx else {
            return false;
        };
        match rx.try_recv() {
            Ok(loaded) => {
                self.asset_catalog_rx = None;
                self.asset_catalog = Some(AssetCatalog::from_loaded(loaded));
                self.board_catalog_synced_selection = None;
                if let Some(pref) = self.preferences.as_ref().and_then(slint::Weak::upgrade) {
                    self.sync_board_preferences(&pref, false);
                }
                true
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => false,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.asset_catalog_rx = None;
                false
            }
        }
    }
}

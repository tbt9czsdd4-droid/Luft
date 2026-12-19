//! 64-square tile extraction with area/bilinear resampling.

use crate::{BoardRect, RgbaImage, VisionError};

/// Single square tile extracted from a localized chessboard in row-major RGB8 format.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RgbTile {
    size: u32,
    rgb: Vec<u8>,
}

impl RgbTile {
    /// Construct a tile directly from a row-major RGB8 buffer (`size * size * 3` bytes).
    pub fn from_rgb(size: u32, rgb: Vec<u8>) -> Result<Self, VisionError> {
        if size == 0 {
            return Err(VisionError::InvalidTileSize);
        }
        let expected = (size as usize)
            .checked_mul(size as usize)
            .and_then(|px| px.checked_mul(3))
            .ok_or(VisionError::InvalidTileSize)?;
        if rgb.len() != expected {
            return Err(VisionError::BufferLengthMismatch {
                expected,
                actual: rgb.len(),
            });
        }
        Ok(Self { size, rgb })
    }

    /// Width and height of this square tile in pixels.
    #[must_use]
    pub const fn size(&self) -> u32 {
        self.size
    }

    /// Row-major RGB8 pixel bytes (`size * size * 3`).
    #[must_use]
    pub fn as_rgb(&self) -> &[u8] {
        &self.rgb
    }

    /// Read RGB triplet at `(x, y)` clamped to tile bounds.
    #[must_use]
    pub fn pixel_clamped(&self, x: u32, y: u32) -> [u8; 3] {
        let cx = x.min(self.size.saturating_sub(1)) as usize;
        let cy = y.min(self.size.saturating_sub(1)) as usize;
        let idx = (cy * self.size as usize + cx) * 3;
        [self.rgb[idx], self.rgb[idx + 1], self.rgb[idx + 2]]
    }

    /// Mean Rec.601 luminance of the tile in `[0.0, 255.0]`.
    #[must_use]
    pub fn mean_luma(&self) -> f32 {
        if self.rgb.is_empty() {
            return 0.0;
        }
        let mut sum = 0.0_f64;
        let pixels = self.rgb.len() / 3;
        for chunk in self.rgb.as_chunks::<3>().0 {
            sum += 0.299 * f64::from(chunk[0])
                + 0.587 * f64::from(chunk[1])
                + 0.114 * f64::from(chunk[2]);
        }
        (sum / pixels as f64) as f32
    }

    /// Return a horizontally mirrored copy of this RGB8 tile (left <-> right).
    #[must_use]
    pub fn flipped_horizontal(&self) -> Self {
        let side = self.size as usize;
        let row_bytes = side * 3;
        let mut flipped = vec![0_u8; self.rgb.len()];
        for y in 0..side {
            let src_row = &self.rgb[y * row_bytes..(y + 1) * row_bytes];
            let dst_row = &mut flipped[y * row_bytes..(y + 1) * row_bytes];
            for x in 0..side {
                let src_off = (side - 1 - x) * 3;
                let dst_off = x * 3;
                dst_row[dst_off..dst_off + 3].copy_from_slice(&src_row[src_off..src_off + 3]);
            }
        }
        Self {
            size: self.size,
            rgb: flipped,
        }
    }
}

/// Slice `rect` inside `image` into 64 row-major square tiles (`row 0` = top rank, `col 0` = left file),
/// each resized to `tile_size x tile_size` RGB8.
pub fn extract_64_tiles(
    image: &RgbaImage,
    rect: BoardRect,
    tile_size: u32,
) -> Result<Vec<RgbTile>, VisionError> {
    rect.validate_in(image.width(), image.height())?;
    if tile_size == 0 {
        return Err(VisionError::InvalidTileSize);
    }

    let mut tiles = Vec::with_capacity(64);
    let sq_w = rect.width as f32 / 8.0;
    let sq_h = rect.height as f32 / 8.0;

    for row in 0..8_u32 {
        let sy0 = rect.y as f32 + row as f32 * sq_h;
        let sy1 = rect.y as f32 + (row + 1) as f32 * sq_h;
        for col in 0..8_u32 {
            let sx0 = rect.x as f32 + col as f32 * sq_w;
            let sx1 = rect.x as f32 + (col + 1) as f32 * sq_w;
            let rgb = resample_square(image, sx0, sy0, sx1, sy1, tile_size);
            tiles.push(RgbTile {
                size: tile_size,
                rgb,
            });
        }
    }

    Ok(tiles)
}

fn resample_square(
    image: &RgbaImage,
    sx0: f32,
    sy0: f32,
    sx1: f32,
    sy1: f32,
    tile_size: u32,
) -> Vec<u8> {
    let src_w = (sx1 - sx0).max(1.0);
    let src_h = (sy1 - sy0).max(1.0);
    let out_len = tile_size as usize * tile_size as usize * 3;
    let mut out = vec![0_u8; out_len];

    let downscale_x = src_w > tile_size as f32;
    let downscale_y = src_h > tile_size as f32;

    if downscale_x || downscale_y {
        // Box/area averaging prevents aliasing when shrinking HiDPI/4K screenshots.
        let step_x = src_w / tile_size as f32;
        let step_y = src_h / tile_size as f32;
        for ty in 0..tile_size {
            let y_start = sy0 + ty as f32 * step_y;
            let y_end = (sy0 + (ty + 1) as f32 * step_y).max(y_start + 1e-4);
            let iy0 = (y_start.floor().max(0.0) as u32).min(image.height() - 1);
            let iy1 = (y_end.ceil().max(1.0) as u32).min(image.height());

            for tx in 0..tile_size {
                let x_start = sx0 + tx as f32 * step_x;
                let x_end = (sx0 + (tx + 1) as f32 * step_x).max(x_start + 1e-4);
                let ix0 = (x_start.floor().max(0.0) as u32).min(image.width() - 1);
                let ix1 = (x_end.ceil().max(1.0) as u32).min(image.width());

                let mut r_acc = 0.0_f32;
                let mut g_acc = 0.0_f32;
                let mut b_acc = 0.0_f32;
                let mut w_acc = 0.0_f32;

                for iy in iy0..iy1.max(iy0 + 1) {
                    let wy = (y_end.min((iy + 1) as f32) - y_start.max(iy as f32)).max(0.0);
                    if wy <= 0.0 {
                        continue;
                    }
                    for ix in ix0..ix1.max(ix0 + 1) {
                        let wx = (x_end.min((ix + 1) as f32) - x_start.max(ix as f32)).max(0.0);
                        let w = wx * wy;
                        if w <= 0.0 {
                            continue;
                        }
                        let [r, g, b] = composite_rgb(image.pixel_clamped(ix, iy));
                        r_acc += r * w;
                        g_acc += g * w;
                        b_acc += b * w;
                        w_acc += w;
                    }
                }

                let idx = (ty as usize * tile_size as usize + tx as usize) * 3;
                if w_acc > 0.0 {
                    out[idx] = (r_acc / w_acc).round().clamp(0.0, 255.0) as u8;
                    out[idx + 1] = (g_acc / w_acc).round().clamp(0.0, 255.0) as u8;
                    out[idx + 2] = (b_acc / w_acc).round().clamp(0.0, 255.0) as u8;
                }
            }
        }
    } else {
        // Bilinear interpolation when enlarging small boards.
        let scale_x = src_w / tile_size as f32;
        let scale_y = src_h / tile_size as f32;
        for ty in 0..tile_size {
            let fy = (sy0 + (ty as f32 + 0.5) * scale_y - 0.5)
                .clamp(0.0, (image.height().saturating_sub(1)) as f32);
            let y0 = fy.floor() as u32;
            let y1 = (y0 + 1).min(image.height() - 1);
            let wy = fy - y0 as f32;

            for tx in 0..tile_size {
                let fx = (sx0 + (tx as f32 + 0.5) * scale_x - 0.5)
                    .clamp(0.0, (image.width().saturating_sub(1)) as f32);
                let x0 = fx.floor() as u32;
                let x1 = (x0 + 1).min(image.width() - 1);
                let wx = fx - x0 as f32;

                let p00 = composite_rgb(image.pixel_clamped(x0, y0));
                let p10 = composite_rgb(image.pixel_clamped(x1, y0));
                let p01 = composite_rgb(image.pixel_clamped(x0, y1));
                let p11 = composite_rgb(image.pixel_clamped(x1, y1));

                let idx = (ty as usize * tile_size as usize + tx as usize) * 3;
                for c in 0..3 {
                    let top = p00[c] * (1.0 - wx) + p10[c] * wx;
                    let bot = p01[c] * (1.0 - wx) + p11[c] * wx;
                    let val = top * (1.0 - wy) + bot * wy;
                    out[idx + c] = val.round().clamp(0.0, 255.0) as u8;
                }
            }
        }
    }

    out
}

#[inline]
fn composite_rgb(rgba: [u8; 4]) -> [f32; 3] {
    if rgba[3] == 255 {
        [f32::from(rgba[0]), f32::from(rgba[1]), f32::from(rgba[2])]
    } else {
        let a = f32::from(rgba[3]) / 255.0;
        let bg = 128.0 * (1.0 - a);
        [
            f32::from(rgba[0]) * a + bg,
            f32::from(rgba[1]) * a + bg,
            f32::from(rgba[2]) * a + bg,
        ]
    }
}

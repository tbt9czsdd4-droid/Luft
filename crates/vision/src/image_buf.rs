//! Owned RGBA image container and pixel geometry helpers.

use std::path::Path;

use crate::VisionError;

/// Minimum image width/height (in pixels) required to attempt board localization.
pub const MIN_IMAGE_SIDE: u32 = 64;

/// Owned row-major 8-bit RGBA image buffer (`width * height * 4` bytes).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RgbaImage {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

impl RgbaImage {
    /// Construct an [`RgbaImage`] from raw row-major RGBA8 pixels.
    pub fn from_rgba(width: u32, height: u32, rgba: Vec<u8>) -> Result<Self, VisionError> {
        if width == 0 || height == 0 {
            return Err(VisionError::InvalidImageDimensions { width, height });
        }
        let expected = (width as usize)
            .checked_mul(height as usize)
            .and_then(|pixels| pixels.checked_mul(4))
            .ok_or(VisionError::InvalidImageDimensions { width, height })?;
        if rgba.len() != expected {
            return Err(VisionError::BufferLengthMismatch {
                expected,
                actual: rgba.len(),
            });
        }
        Ok(Self {
            width,
            height,
            rgba,
        })
    }

    /// Decode PNG, JPEG, or WebP bytes into an [`RgbaImage`].
    pub fn from_encoded_bytes(bytes: &[u8]) -> Result<Self, VisionError> {
        let decoded = image::load_from_memory(bytes)
            .map_err(|err| VisionError::Decode(err.to_string()))?
            .to_rgba8();
        let (width, height) = decoded.dimensions();
        Self::from_rgba(width, height, decoded.into_raw())
    }

    /// Load and decode a PNG, JPEG, or WebP image file from disk.
    pub fn from_file(path: impl AsRef<Path>) -> Result<Self, VisionError> {
        let path = path.as_ref();
        let bytes = std::fs::read(path).map_err(|source| VisionError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        Self::from_encoded_bytes(&bytes)
    }

    /// Image width in pixels.
    #[must_use]
    pub const fn width(&self) -> u32 {
        self.width
    }

    /// Image height in pixels.
    #[must_use]
    pub const fn height(&self) -> u32 {
        self.height
    }

    /// Raw row-major RGBA8 pixel bytes.
    #[must_use]
    pub fn as_rgba(&self) -> &[u8] {
        &self.rgba
    }

    /// Read a single RGBA pixel at `(x, y)` clamped to image bounds.
    #[must_use]
    pub fn pixel_clamped(&self, x: u32, y: u32) -> [u8; 4] {
        let cx = x.min(self.width.saturating_sub(1)) as usize;
        let cy = y.min(self.height.saturating_sub(1)) as usize;
        let idx = (cy * self.width as usize + cx) * 4;
        [
            self.rgba[idx],
            self.rgba[idx + 1],
            self.rgba[idx + 2],
            self.rgba[idx + 3],
        ]
    }
}

/// Axis-aligned pixel bounding box of a localized 8x8 chessboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BoardRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl BoardRect {
    /// Right edge (`x + width`).
    #[must_use]
    pub const fn right(self) -> u32 {
        self.x.saturating_add(self.width)
    }

    /// Bottom edge (`y + height`).
    #[must_use]
    pub const fn bottom(self) -> u32 {
        self.y.saturating_add(self.height)
    }

    /// Average `(square_width, square_height)` in pixels.
    #[must_use]
    pub fn square_size(self) -> (f32, f32) {
        (self.width as f32 / 8.0, self.height as f32 / 8.0)
    }

    /// Aspect ratio (`width / height`), or `0.0` if degenerate.
    #[must_use]
    pub fn aspect_ratio(self) -> f32 {
        if self.height == 0 {
            0.0
        } else {
            self.width as f32 / self.height as f32
        }
    }

    /// Validate that this rectangle is non-empty and fits inside `img_width x img_height`.
    pub fn validate_in(self, img_width: u32, img_height: u32) -> Result<(), VisionError> {
        if self.width < 8
            || self.height < 8
            || self.x.checked_add(self.width).is_none_or(|r| r > img_width)
            || self
                .y
                .checked_add(self.height)
                .is_none_or(|b| b > img_height)
        {
            return Err(VisionError::InvalidBoardRect {
                x: self.x,
                y: self.y,
                width: self.width,
                height: self.height,
                img_width,
                img_height,
            });
        }
        Ok(())
    }

    /// Intersection-over-Union (IoU) in `[0.0, 1.0]` with another rectangle.
    #[must_use]
    pub fn iou(self, other: Self) -> f32 {
        let ix0 = self.x.max(other.x);
        let iy0 = self.y.max(other.y);
        let ix1 = self.right().min(other.right());
        let iy1 = self.bottom().min(other.bottom());

        let inter_w = ix1.saturating_sub(ix0) as u64;
        let inter_h = iy1.saturating_sub(iy0) as u64;
        let inter = inter_w * inter_h;
        if inter == 0 {
            return 0.0;
        }
        let area_a = u64::from(self.width) * u64::from(self.height);
        let area_b = u64::from(other.width) * u64::from(other.height);
        let union = area_a + area_b - inter;
        if union == 0 {
            0.0
        } else {
            inter as f32 / union as f32
        }
    }
}

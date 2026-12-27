//! Pure-Rust LVIS binary model loader and CPU CNN forward pass.
//!
//! Zero external ML or FFI dependencies: parses Luft's compact `LVIS` format
//! (folded `f32` weights + JSON metadata + IEEE CRC-32), validates all shapes
//! and numeric invariants up front, and runs cache-friendly `HWC` (channels-last)
//! inference designed to auto-vectorize cleanly under LLVM. Version 1 judges every square alone;
//! version 2 adds a [`BoardLayer`] that compares the squares.

use std::fs;
use std::path::Path;

use crate::board_layer::BoardLayer;
use crate::{RgbTile, VisionError};

const LVIS_MAGIC: &[u8; 4] = b"LVIS";
/// The newest version. Version 1 has no board layer.
const LVIS_VERSION: u32 = 2;
const MIN_FILE_BYTES: usize = 4 + 48 + 4;
const MAX_META_BYTES: usize = 1024 * 1024;
const MAX_LAYERS: usize = 256;
const MAX_TILE_SIZE: u32 = 256;

const OP_CONV3X3: u8 = 1;
const OP_DWCONV3X3: u8 = 2;
const OP_PWCONV1X1: u8 = 3;
const OP_GLOBAL_AVG_MAX_POOL: u8 = 4;
const OP_LINEAR: u8 = 5;

const FLAG_RELU: u8 = 1 << 0;
const FLAG_SAVE_SKIP: u8 = 1 << 1;
const FLAG_ADD_SKIP: u8 = 1 << 2;
const KNOWN_FLAGS_MASK: u8 = FLAG_RELU | FLAG_SAVE_SKIP | FLAG_ADD_SKIP;

/// Expected number of piece classes (`Empty` + 12 chess pieces).
pub const NUM_PIECE_CLASSES: usize = 13;

/// Raw answer of the network for one square, before [`softmax_13`].
pub(crate) type SquareLogits = [f32; NUM_PIECE_CLASSES];

/// Validated, ready-to-run `LVIS` convolutional neural network.
#[derive(Debug, Clone)]
pub struct LvisModel {
    tile_size: u32,
    norm_lut: [[f32; 256]; 3],
    layers: Vec<Layer>,
    /// Length of the input of the last layer: what the network knows about a square.
    features: usize,
    board_layer: Option<BoardLayer>,
    max_activation_len: usize,
}

#[derive(Debug, Clone)]
struct Layer {
    op: LayerOp,
    relu: bool,
    save_skip: bool,
    add_skip: bool,
}

#[derive(Debug, Clone)]
enum LayerOp {
    /// Standard 3x3 conv (pad=1), weights pre-transposed to `[9, in_c, out_c]`.
    Conv3x3 {
        in_c: usize,
        out_c: usize,
        stride: usize,
        weights_t: Vec<f32>,
        biases: Vec<f32>,
    },
    /// Depthwise 3x3 conv (pad=1), weights pre-transposed to `[9, c]`.
    DwConv3x3 {
        channels: usize,
        stride: usize,
        weights_t: Vec<f32>,
        biases: Vec<f32>,
    },
    /// Pointwise 1x1 conv, weights pre-transposed to `[in_c, out_c]`.
    PwConv1x1 {
        in_c: usize,
        out_c: usize,
        weights_t: Vec<f32>,
        biases: Vec<f32>,
    },
    /// Spatial average + max pooling concatenated along channels (`C -> 2*C`).
    GlobalAvgMaxPool { channels: usize },
    /// Fully connected layer, weights in `[out_f, in_f]`.
    Linear {
        in_f: usize,
        out_f: usize,
        weights: Vec<f32>,
        biases: Vec<f32>,
    },
}

/// Reusable scratch buffers for zero-allocation-per-tile inference.
#[derive(Debug, Default)]
struct InferenceScratch {
    buf_a: Vec<f32>,
    buf_b: Vec<f32>,
    skip_buf: Vec<f32>,
}

impl InferenceScratch {
    fn with_capacity(max_len: usize) -> Self {
        Self {
            buf_a: vec![0.0; max_len],
            buf_b: vec![0.0; max_len],
            skip_buf: vec![0.0; max_len],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TensorShape {
    Spatial { h: usize, w: usize, c: usize },
    Flat { len: usize },
}

impl TensorShape {
    fn len(self) -> usize {
        match self {
            Self::Spatial { h, w, c } => h * w * c,
            Self::Flat { len } => len,
        }
    }
}

impl LvisModel {
    /// Load and validate an `LVIS` model file from disk.
    pub fn from_file(path: impl AsRef<Path>) -> Result<Self, VisionError> {
        let path_ref = path.as_ref();
        let bytes = fs::read(path_ref).map_err(|source| VisionError::ModelIo {
            path: path_ref.to_path_buf(),
            source,
        })?;
        Self::from_bytes(&bytes)
    }

    /// Parse and validate an `LVIS` model from an in-memory byte slice.
    pub fn from_bytes(data: &[u8]) -> Result<Self, VisionError> {
        if data.len() < MIN_FILE_BYTES {
            return Err(VisionError::InvalidModel(format!(
                "file too small ({} bytes; minimum header+footer is {MIN_FILE_BYTES} bytes)",
                data.len()
            )));
        }

        let payload_len = data.len() - 4;
        let expected_crc = read_u32_at(data, payload_len)?;
        let actual_crc = crc32_ieee(&data[..payload_len]);
        if actual_crc != expected_crc {
            return Err(VisionError::InvalidModel(format!(
                "CRC-32 checksum mismatch (expected {expected_crc:#010x}, got {actual_crc:#010x})"
            )));
        }

        if &data[..4] != LVIS_MAGIC {
            return Err(VisionError::InvalidModel(
                "invalid magic bytes (expected 'LVIS')".to_owned(),
            ));
        }

        let mut cursor = ByteCursor::new(&data[4..payload_len]);
        let version = cursor.read_u32()?;
        if !(1..=LVIS_VERSION).contains(&version) {
            return Err(VisionError::InvalidModel(format!(
                "unsupported LVIS format version {version} (expected at most {LVIS_VERSION})"
            )));
        }

        let tile_size = cursor.read_u32()?;
        if tile_size == 0 || tile_size > MAX_TILE_SIZE {
            return Err(VisionError::InvalidModel(format!(
                "invalid tile_size {tile_size} (must be in 1..={MAX_TILE_SIZE})"
            )));
        }

        let in_channels = cursor.read_u32()? as usize;
        if in_channels != 3 {
            return Err(VisionError::InvalidModel(format!(
                "unsupported in_channels {in_channels} (expected 3 RGB channels)"
            )));
        }

        let num_classes = cursor.read_u32()? as usize;
        if num_classes != NUM_PIECE_CLASSES {
            return Err(VisionError::InvalidModel(format!(
                "unsupported num_classes {num_classes} (expected {NUM_PIECE_CLASSES})"
            )));
        }

        let norm_mean = [cursor.read_f32()?, cursor.read_f32()?, cursor.read_f32()?];
        let norm_std = [cursor.read_f32()?, cursor.read_f32()?, cursor.read_f32()?];
        let mut norm_lut = [[0.0_f32; 256]; 3];
        for c in 0..3 {
            if !norm_mean[c].is_finite() || !norm_std[c].is_finite() || norm_std[c].abs() < 1e-12 {
                return Err(VisionError::InvalidModel(format!(
                    "invalid normalization parameters for channel {c}"
                )));
            }
            for (v, slot) in norm_lut[c].iter_mut().enumerate() {
                *slot = (v as f32 / 255.0 - norm_mean[c]) / norm_std[c];
            }
        }

        let num_layers = cursor.read_u32()? as usize;
        if num_layers == 0 || num_layers > MAX_LAYERS {
            return Err(VisionError::InvalidModel(format!(
                "invalid layer count {num_layers} (must be in 1..={MAX_LAYERS})"
            )));
        }

        let meta_len = cursor.read_u32()? as usize;
        if meta_len > MAX_META_BYTES {
            return Err(VisionError::InvalidModel(format!(
                "metadata block too large ({meta_len} bytes)"
            )));
        }
        let meta_bytes = cursor.read_bytes(meta_len)?;
        std::str::from_utf8(meta_bytes).map_err(|err| {
            VisionError::InvalidModel(format!("metadata is not valid UTF-8: {err}"))
        })?;

        let mut layers = Vec::with_capacity(num_layers);
        let mut shape = TensorShape::Spatial {
            h: tile_size as usize,
            w: tile_size as usize,
            c: in_channels,
        };
        let mut skip_shape: Option<TensorShape> = None;
        let mut max_activation_len = shape.len();
        let mut features = 0;

        for layer_idx in 0..num_layers {
            let op_code = cursor.read_u8()?;
            let flags = cursor.read_u8()?;
            let stride = cursor.read_u8()? as usize;
            let _reserved = cursor.read_u8()?;
            let in_dim = cursor.read_u32()? as usize;
            let out_dim = cursor.read_u32()? as usize;
            let weight_len = cursor.read_u32()? as usize;
            let bias_len = cursor.read_u32()? as usize;

            if (flags & !KNOWN_FLAGS_MASK) != 0 {
                return Err(VisionError::InvalidModel(format!(
                    "layer {layer_idx}: unknown flags {flags:#04x}"
                )));
            }
            let relu = (flags & FLAG_RELU) != 0;
            let save_skip = (flags & FLAG_SAVE_SKIP) != 0;
            let add_skip = (flags & FLAG_ADD_SKIP) != 0;

            if save_skip {
                skip_shape = Some(shape);
            }

            let raw_weights = cursor.read_f32_vec(weight_len)?;
            let biases = cursor.read_f32_vec(bias_len)?;

            let (op, next_shape) = match op_code {
                OP_CONV3X3 => {
                    let TensorShape::Spatial { h, w, c } = shape else {
                        return Err(VisionError::InvalidModel(format!(
                            "layer {layer_idx} Conv3x3 expects spatial input"
                        )));
                    };
                    if stride != 1 && stride != 2 {
                        return Err(VisionError::InvalidModel(format!(
                            "layer {layer_idx} Conv3x3 invalid stride {stride}"
                        )));
                    }
                    if in_dim != c || out_dim == 0 {
                        return Err(VisionError::InvalidModel(format!(
                            "layer {layer_idx} Conv3x3 channel mismatch (tensor C={c}, in_dim={in_dim}, out_dim={out_dim})"
                        )));
                    }
                    let expected_w = out_dim
                        .checked_mul(in_dim)
                        .and_then(|v| v.checked_mul(9))
                        .ok_or_else(|| {
                            VisionError::InvalidModel("weight size overflow".to_owned())
                        })?;
                    if weight_len != expected_w || bias_len != out_dim {
                        return Err(VisionError::InvalidModel(format!(
                            "layer {layer_idx} Conv3x3 weight/bias length mismatch"
                        )));
                    }
                    let weights_t = transpose_conv3x3(&raw_weights, out_dim, in_dim);
                    let next = TensorShape::Spatial {
                        h: conv_out_dim(h, stride),
                        w: conv_out_dim(w, stride),
                        c: out_dim,
                    };
                    (
                        LayerOp::Conv3x3 {
                            in_c: in_dim,
                            out_c: out_dim,
                            stride,
                            weights_t,
                            biases,
                        },
                        next,
                    )
                }
                OP_DWCONV3X3 => {
                    let TensorShape::Spatial { h, w, c } = shape else {
                        return Err(VisionError::InvalidModel(format!(
                            "layer {layer_idx} DwConv3x3 expects spatial input"
                        )));
                    };
                    if stride != 1 && stride != 2 {
                        return Err(VisionError::InvalidModel(format!(
                            "layer {layer_idx} DwConv3x3 invalid stride {stride}"
                        )));
                    }
                    if in_dim != c || out_dim != c || c == 0 {
                        return Err(VisionError::InvalidModel(format!(
                            "layer {layer_idx} DwConv3x3 channel mismatch (tensor C={c}, in={in_dim}, out={out_dim})"
                        )));
                    }
                    let expected_w = c.checked_mul(9).ok_or_else(|| {
                        VisionError::InvalidModel("weight size overflow".to_owned())
                    })?;
                    if weight_len != expected_w || bias_len != c {
                        return Err(VisionError::InvalidModel(format!(
                            "layer {layer_idx} DwConv3x3 weight/bias length mismatch"
                        )));
                    }
                    let weights_t = transpose_dwconv3x3(&raw_weights, c);
                    let next = TensorShape::Spatial {
                        h: conv_out_dim(h, stride),
                        w: conv_out_dim(w, stride),
                        c,
                    };
                    (
                        LayerOp::DwConv3x3 {
                            channels: c,
                            stride,
                            weights_t,
                            biases,
                        },
                        next,
                    )
                }
                OP_PWCONV1X1 => {
                    let TensorShape::Spatial { h, w, c } = shape else {
                        return Err(VisionError::InvalidModel(format!(
                            "layer {layer_idx} PwConv1x1 expects spatial input"
                        )));
                    };
                    if stride != 1 {
                        return Err(VisionError::InvalidModel(format!(
                            "layer {layer_idx} PwConv1x1 invalid stride {stride}"
                        )));
                    }
                    if in_dim != c || out_dim == 0 {
                        return Err(VisionError::InvalidModel(format!(
                            "layer {layer_idx} PwConv1x1 channel mismatch (tensor C={c}, in={in_dim}, out={out_dim})"
                        )));
                    }
                    let expected_w = out_dim.checked_mul(in_dim).ok_or_else(|| {
                        VisionError::InvalidModel("weight size overflow".to_owned())
                    })?;
                    if weight_len != expected_w || bias_len != out_dim {
                        return Err(VisionError::InvalidModel(format!(
                            "layer {layer_idx} PwConv1x1 weight/bias length mismatch"
                        )));
                    }
                    let weights_t = transpose_pwconv1x1(&raw_weights, out_dim, in_dim);
                    let next = TensorShape::Spatial { h, w, c: out_dim };
                    (
                        LayerOp::PwConv1x1 {
                            in_c: in_dim,
                            out_c: out_dim,
                            weights_t,
                            biases,
                        },
                        next,
                    )
                }
                OP_GLOBAL_AVG_MAX_POOL => {
                    let TensorShape::Spatial { h, w, c } = shape else {
                        return Err(VisionError::InvalidModel(format!(
                            "layer {layer_idx} GlobalAvgMaxPool expects spatial input"
                        )));
                    };
                    if h == 0 || w == 0 || in_dim != c || out_dim != c * 2 {
                        return Err(VisionError::InvalidModel(format!(
                            "layer {layer_idx} GlobalAvgMaxPool dimension mismatch"
                        )));
                    }
                    if weight_len != 0 || bias_len != 0 {
                        return Err(VisionError::InvalidModel(format!(
                            "layer {layer_idx} GlobalAvgMaxPool must have zero weights/biases"
                        )));
                    }
                    (
                        LayerOp::GlobalAvgMaxPool { channels: c },
                        TensorShape::Flat { len: out_dim },
                    )
                }
                OP_LINEAR => {
                    let TensorShape::Flat { len } = shape else {
                        return Err(VisionError::InvalidModel(format!(
                            "layer {layer_idx} Linear expects flattened 1D input"
                        )));
                    };
                    if in_dim != len || out_dim == 0 {
                        return Err(VisionError::InvalidModel(format!(
                            "layer {layer_idx} Linear feature mismatch (input={len}, in={in_dim}, out={out_dim})"
                        )));
                    }
                    let expected_w = out_dim.checked_mul(in_dim).ok_or_else(|| {
                        VisionError::InvalidModel("weight size overflow".to_owned())
                    })?;
                    if weight_len != expected_w || bias_len != out_dim {
                        return Err(VisionError::InvalidModel(format!(
                            "layer {layer_idx} Linear weight/bias length mismatch"
                        )));
                    }
                    (
                        LayerOp::Linear {
                            in_f: in_dim,
                            out_f: out_dim,
                            weights: raw_weights,
                            biases,
                        },
                        TensorShape::Flat { len: out_dim },
                    )
                }
                other => {
                    return Err(VisionError::InvalidModel(format!(
                        "layer {layer_idx}: unsupported op_code {other}"
                    )));
                }
            };

            if add_skip {
                match skip_shape.take() {
                    Some(saved) if saved == next_shape => {}
                    Some(saved) => {
                        return Err(VisionError::InvalidModel(format!(
                            "layer {layer_idx}: residual skip shape mismatch ({saved:?} vs {next_shape:?})"
                        )));
                    }
                    None => {
                        return Err(VisionError::InvalidModel(format!(
                            "layer {layer_idx}: FLAG_ADD_SKIP without saved skip tensor"
                        )));
                    }
                }
            }

            features = shape.len();
            shape = next_shape;
            max_activation_len = max_activation_len.max(shape.len());
            layers.push(Layer {
                op,
                relu,
                save_skip,
                add_skip,
            });
        }

        let board_layer = if version >= 2 {
            Some(BoardLayer::read(&mut cursor, features)?)
        } else {
            None
        };

        if cursor.remaining() != 0 {
            return Err(VisionError::InvalidModel(format!(
                "trailing unparsed payload bytes: {} remaining",
                cursor.remaining()
            )));
        }

        if shape != (TensorShape::Flat { len: num_classes }) {
            return Err(VisionError::InvalidModel(format!(
                "model output shape {shape:?} does not match num_classes={num_classes}"
            )));
        }

        Ok(Self {
            tile_size,
            norm_lut,
            layers,
            features,
            board_layer,
            max_activation_len,
        })
    }

    /// Required square tile side in pixels (e.g. `48`).
    #[must_use]
    pub const fn tile_size(&self) -> u32 {
        self.tile_size
    }

    /// Allocate a scratch workspace sized for this model.
    fn new_scratch(&self) -> InferenceScratch {
        InferenceScratch::with_capacity(self.max_activation_len)
    }

    /// Compute raw logits for the 64 tiles of a board.
    pub(crate) fn forward_board(
        &self,
        tiles: &[RgbTile],
    ) -> Result<[SquareLogits; 64], VisionError> {
        if tiles.len() != 64 {
            return Err(VisionError::Expected64Tiles {
                actual: tiles.len(),
            });
        }
        let mut scratch = self.new_scratch();
        let mut logits = [[0.0_f32; NUM_PIECE_CLASSES]; 64];
        let mut features = Vec::with_capacity(64 * self.features);
        for (slot, tile) in logits.iter_mut().zip(tiles) {
            *slot = self.forward_tile(tile, &mut scratch, &mut features)?;
        }
        if let Some(layer) = &self.board_layer {
            layer.correct(features, &mut logits);
        }
        Ok(logits)
    }

    /// Compute raw logits for a single RGB tile using reusable scratch buffers, and append its
    /// features for the board layer.
    fn forward_tile(
        &self,
        tile: &RgbTile,
        scratch: &mut InferenceScratch,
        features: &mut Vec<f32>,
    ) -> Result<SquareLogits, VisionError> {
        if tile.size() != self.tile_size {
            return Err(VisionError::TileSizeMismatch {
                expected: self.tile_size,
                actual: tile.size(),
            });
        }
        let side = self.tile_size as usize;
        let expected_rgb = side * side * 3;
        let rgb = tile.as_rgb();
        if rgb.len() != expected_rgb {
            return Err(VisionError::BufferLengthMismatch {
                expected: expected_rgb,
                actual: rgb.len(),
            });
        }

        // Convert RGB8 HWC -> normalized f32 HWC via precomputed LUT.
        let lut0 = &self.norm_lut[0];
        let lut1 = &self.norm_lut[1];
        let lut2 = &self.norm_lut[2];
        let dst = &mut scratch.buf_a[..expected_rgb];
        for (src_px, dst_px) in rgb
            .as_chunks::<3>()
            .0
            .iter()
            .zip(dst.as_chunks_mut::<3>().0.iter_mut())
        {
            dst_px[0] = lut0[usize::from(src_px[0])];
            dst_px[1] = lut1[usize::from(src_px[1])];
            dst_px[2] = lut2[usize::from(src_px[2])];
        }

        let mut cur_in_a = true;
        let mut h = side;
        let mut w = side;
        let mut cur_len = expected_rgb;

        for (index, layer) in self.layers.iter().enumerate() {
            let (src, dst) = if cur_in_a {
                (&scratch.buf_a[..cur_len], &mut scratch.buf_b[..])
            } else {
                (&scratch.buf_b[..cur_len], &mut scratch.buf_a[..])
            };
            if index + 1 == self.layers.len() {
                features.extend_from_slice(src);
            }

            if layer.save_skip {
                scratch.skip_buf[..cur_len].copy_from_slice(src);
            }

            let out_len = match &layer.op {
                LayerOp::Conv3x3 {
                    in_c,
                    out_c,
                    stride,
                    weights_t,
                    biases,
                } => {
                    let out_h = conv_out_dim(h, *stride);
                    let out_w = conv_out_dim(w, *stride);
                    let len = out_h * out_w * *out_c;
                    run_conv3x3_hwc(
                        src,
                        h,
                        w,
                        *in_c,
                        &mut dst[..len],
                        out_h,
                        out_w,
                        *out_c,
                        *stride,
                        weights_t,
                        biases,
                    );
                    h = out_h;
                    w = out_w;
                    len
                }
                LayerOp::DwConv3x3 {
                    channels,
                    stride,
                    weights_t,
                    biases,
                } => {
                    let out_h = conv_out_dim(h, *stride);
                    let out_w = conv_out_dim(w, *stride);
                    let len = out_h * out_w * *channels;
                    run_dwconv3x3_hwc(
                        src,
                        h,
                        w,
                        &mut dst[..len],
                        out_h,
                        out_w,
                        *channels,
                        *stride,
                        weights_t,
                        biases,
                    );
                    h = out_h;
                    w = out_w;
                    len
                }
                LayerOp::PwConv1x1 {
                    in_c,
                    out_c,
                    weights_t,
                    biases,
                } => {
                    let pixels = h * w;
                    let len = pixels * *out_c;
                    run_pwconv1x1_hwc(
                        src,
                        pixels,
                        *in_c,
                        &mut dst[..len],
                        *out_c,
                        weights_t,
                        biases,
                    );
                    len
                }
                LayerOp::GlobalAvgMaxPool { channels } => {
                    let pixels = h * w;
                    let len = *channels * 2;
                    run_global_avg_max_pool_hwc(src, pixels, *channels, &mut dst[..len]);
                    h = 1;
                    w = 1;
                    len
                }
                LayerOp::Linear {
                    in_f,
                    out_f,
                    weights,
                    biases,
                } => {
                    run_linear(src, *in_f, &mut dst[..*out_f], *out_f, weights, biases);
                    *out_f
                }
            };

            let out_slice = &mut dst[..out_len];
            if layer.add_skip {
                let skip = &scratch.skip_buf[..out_len];
                for (o, &s) in out_slice.iter_mut().zip(skip.iter()) {
                    *o += s;
                }
            }
            if layer.relu {
                for o in out_slice.iter_mut() {
                    *o = o.max(0.0);
                }
            }

            cur_len = out_len;
            cur_in_a = !cur_in_a;
        }

        let final_buf = if cur_in_a {
            &scratch.buf_a[..NUM_PIECE_CLASSES]
        } else {
            &scratch.buf_b[..NUM_PIECE_CLASSES]
        };
        let mut logits = [0.0_f32; NUM_PIECE_CLASSES];
        logits.copy_from_slice(final_buf);
        Ok(logits)
    }
}

/// Numerically stable softmax over the 13 piece classes.
#[must_use]
pub fn softmax_13(logits: [f32; NUM_PIECE_CLASSES]) -> [f32; NUM_PIECE_CLASSES] {
    let mut max_v = f32::NEG_INFINITY;
    for v in logits {
        if v > max_v {
            max_v = v;
        }
    }
    let mut exps = [0.0_f32; NUM_PIECE_CLASSES];
    let mut sum = 0.0_f32;
    for i in 0..NUM_PIECE_CLASSES {
        let e = (logits[i] - max_v).exp();
        exps[i] = e;
        sum += e;
    }
    if sum > 0.0 && sum.is_finite() {
        let inv = 1.0 / sum;
        for e in &mut exps {
            *e *= inv;
        }
    }
    exps
}

#[inline]
const fn conv_out_dim(dim: usize, stride: usize) -> usize {
    (dim.saturating_sub(1)) / stride + 1
}

/// Standard 3x3 convolution (padding = 1) in HWC layout.
/// `weights_t` has layout `[9, in_c, out_c]`.
#[allow(clippy::too_many_arguments)]
fn run_conv3x3_hwc(
    input: &[f32],
    in_h: usize,
    in_w: usize,
    in_c: usize,
    output: &mut [f32],
    out_h: usize,
    out_w: usize,
    out_c: usize,
    stride: usize,
    weights_t: &[f32],
    biases: &[f32],
) {
    let biases = &biases[..out_c];
    for oy in 0..out_h {
        let iy_base = oy * stride;
        for ox in 0..out_w {
            let ix_base = ox * stride;
            let out_off = (oy * out_w + ox) * out_c;
            let out_px = &mut output[out_off..out_off + out_c];
            out_px.copy_from_slice(biases);

            for ky in 0..3_usize {
                let Some(iy) = (iy_base + ky).checked_sub(1) else {
                    continue;
                };
                if iy >= in_h {
                    continue;
                }
                for kx in 0..3_usize {
                    let Some(ix) = (ix_base + kx).checked_sub(1) else {
                        continue;
                    };
                    if ix >= in_w {
                        continue;
                    }
                    let in_off = (iy * in_w + ix) * in_c;
                    let in_px = &input[in_off..in_off + in_c];
                    let k_idx = ky * 3 + kx;
                    for (ic, &xv) in in_px.iter().enumerate() {
                        let w_off = (k_idx * in_c + ic) * out_c;
                        let w_row = &weights_t[w_off..w_off + out_c];
                        for oc in 0..out_c {
                            out_px[oc] += xv * w_row[oc];
                        }
                    }
                }
            }
        }
    }
}

/// Depthwise 3x3 convolution (padding = 1) in HWC layout.
/// `weights_t` has layout `[9, channels]`.
#[allow(clippy::too_many_arguments)]
fn run_dwconv3x3_hwc(
    input: &[f32],
    in_h: usize,
    in_w: usize,
    output: &mut [f32],
    out_h: usize,
    out_w: usize,
    channels: usize,
    stride: usize,
    weights_t: &[f32],
    biases: &[f32],
) {
    let biases = &biases[..channels];
    for oy in 0..out_h {
        let iy_base = oy * stride;
        for ox in 0..out_w {
            let ix_base = ox * stride;
            let out_off = (oy * out_w + ox) * channels;
            let out_px = &mut output[out_off..out_off + channels];
            out_px.copy_from_slice(biases);

            for ky in 0..3_usize {
                let Some(iy) = (iy_base + ky).checked_sub(1) else {
                    continue;
                };
                if iy >= in_h {
                    continue;
                }
                for kx in 0..3_usize {
                    let Some(ix) = (ix_base + kx).checked_sub(1) else {
                        continue;
                    };
                    if ix >= in_w {
                        continue;
                    }
                    let in_off = (iy * in_w + ix) * channels;
                    let in_px = &input[in_off..in_off + channels];
                    let w_off = (ky * 3 + kx) * channels;
                    let w_k = &weights_t[w_off..w_off + channels];
                    for ch in 0..channels {
                        out_px[ch] += in_px[ch] * w_k[ch];
                    }
                }
            }
        }
    }
}

/// 4-pixel blocked pointwise 1x1 convolution in HWC layout.
/// `weights_t` has layout `[in_c, out_c]` so each `w_row` is contiguous along `out_c`
/// and reused across 4 spatial pixels simultaneously for high FMA throughput.
pub(crate) fn run_pwconv1x1_hwc(
    input: &[f32],
    pixels: usize,
    in_c: usize,
    output: &mut [f32],
    out_c: usize,
    weights_t: &[f32],
    biases: &[f32],
) {
    let biases = &biases[..out_c];
    let blocks4 = pixels / 4;
    let main_pixels = blocks4 * 4;

    for b in 0..blocks4 {
        let p = b * 4;
        let in_base = p * in_c;
        let in0 = &input[in_base..in_base + in_c];
        let in1 = &input[in_base + in_c..in_base + 2 * in_c];
        let in2 = &input[in_base + 2 * in_c..in_base + 3 * in_c];
        let in3 = &input[in_base + 3 * in_c..in_base + 4 * in_c];

        let out_base = p * out_c;
        let (o0, rest) = output[out_base..out_base + 4 * out_c].split_at_mut(out_c);
        let (o1, rest) = rest.split_at_mut(out_c);
        let (o2, o3) = rest.split_at_mut(out_c);
        o0.copy_from_slice(biases);
        o1.copy_from_slice(biases);
        o2.copy_from_slice(biases);
        o3.copy_from_slice(biases);

        for ic in 0..in_c {
            let x0 = in0[ic];
            let x1 = in1[ic];
            let x2 = in2[ic];
            let x3 = in3[ic];
            let w_row = &weights_t[ic * out_c..(ic + 1) * out_c];
            for oc in 0..out_c {
                let wv = w_row[oc];
                o0[oc] += x0 * wv;
                o1[oc] += x1 * wv;
                o2[oc] += x2 * wv;
                o3[oc] += x3 * wv;
            }
        }
    }

    // Remainder tail (`pixels % 4`).
    for p in main_pixels..pixels {
        let in_px = &input[p * in_c..(p + 1) * in_c];
        let out_px = &mut output[p * out_c..(p + 1) * out_c];
        out_px.copy_from_slice(biases);
        for (ic, &xv) in in_px.iter().enumerate() {
            let w_row = &weights_t[ic * out_c..(ic + 1) * out_c];
            for oc in 0..out_c {
                out_px[oc] += xv * w_row[oc];
            }
        }
    }
}

/// Concatenate spatial average pooling and spatial max pooling (`C -> 2*C`).
fn run_global_avg_max_pool_hwc(input: &[f32], pixels: usize, channels: usize, output: &mut [f32]) {
    let (avg_out, max_out) = output[..channels * 2].split_at_mut(channels);
    avg_out.fill(0.0);
    max_out.fill(f32::NEG_INFINITY);

    for p in 0..pixels {
        let px = &input[p * channels..(p + 1) * channels];
        for ch in 0..channels {
            let v = px[ch];
            avg_out[ch] += v;
            if v > max_out[ch] {
                max_out[ch] = v;
            }
        }
    }

    let inv_pixels = 1.0 / (pixels as f32);
    for v in avg_out.iter_mut() {
        *v *= inv_pixels;
    }
}

/// Fully connected layer (`weights` in `[out_f, in_f]`).
fn run_linear(
    input: &[f32],
    in_f: usize,
    output: &mut [f32],
    out_f: usize,
    weights: &[f32],
    biases: &[f32],
) {
    let inp = &input[..in_f];
    for of in 0..out_f {
        let w_row = &weights[of * in_f..(of + 1) * in_f];
        let mut acc = biases[of];
        for i in 0..in_f {
            acc += inp[i] * w_row[i];
        }
        output[of] = acc;
    }
}

/// Transpose `[out_c, in_c, 3, 3]` -> `[9, in_c, out_c]`.
fn transpose_conv3x3(raw: &[f32], out_c: usize, in_c: usize) -> Vec<f32> {
    let mut out = vec![0.0_f32; raw.len()];
    for oc in 0..out_c {
        for ic in 0..in_c {
            for k in 0..9 {
                let src = ((oc * in_c + ic) * 9) + k;
                let dst = (k * in_c + ic) * out_c + oc;
                out[dst] = raw[src];
            }
        }
    }
    out
}

/// Transpose `[channels, 3, 3]` -> `[9, channels]`.
fn transpose_dwconv3x3(raw: &[f32], channels: usize) -> Vec<f32> {
    let mut out = vec![0.0_f32; raw.len()];
    for ch in 0..channels {
        for k in 0..9 {
            out[k * channels + ch] = raw[ch * 9 + k];
        }
    }
    out
}

/// Transpose `[out_c, in_c]` -> `[in_c, out_c]`.
pub(crate) fn transpose_pwconv1x1(raw: &[f32], out_c: usize, in_c: usize) -> Vec<f32> {
    let mut out = vec![0.0_f32; raw.len()];
    for oc in 0..out_c {
        for ic in 0..in_c {
            out[ic * out_c + oc] = raw[oc * in_c + ic];
        }
    }
    out
}

/// Little-endian cursor with checked bounds and non-finite float rejection.
pub(crate) struct ByteCursor<'a> {
    data: &'a [u8],
    offset: usize,
}

impl<'a> ByteCursor<'a> {
    const fn new(data: &'a [u8]) -> Self {
        Self { data, offset: 0 }
    }

    const fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.offset)
    }

    fn read_bytes(&mut self, len: usize) -> Result<&'a [u8], VisionError> {
        let end = self
            .offset
            .checked_add(len)
            .ok_or_else(|| VisionError::InvalidModel("offset overflow".to_owned()))?;
        if end > self.data.len() {
            return Err(VisionError::InvalidModel(format!(
                "unexpected EOF while reading {len} bytes at offset {}",
                self.offset
            )));
        }
        let slice = &self.data[self.offset..end];
        self.offset = end;
        Ok(slice)
    }

    fn read_u8(&mut self) -> Result<u8, VisionError> {
        Ok(self.read_bytes(1)?[0])
    }

    pub(crate) fn read_u32(&mut self) -> Result<u32, VisionError> {
        let b = self.read_bytes(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn read_f32(&mut self) -> Result<f32, VisionError> {
        let b = self.read_bytes(4)?;
        Ok(f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    pub(crate) fn read_f32_vec(&mut self, count: usize) -> Result<Vec<f32>, VisionError> {
        let byte_len = count
            .checked_mul(4)
            .ok_or_else(|| VisionError::InvalidModel("float array length overflow".to_owned()))?;
        let bytes = self.read_bytes(byte_len)?;
        let mut out = Vec::with_capacity(count);
        for chunk in bytes.as_chunks::<4>().0 {
            let val = f32::from_le_bytes(*chunk);
            if !val.is_finite() {
                return Err(VisionError::InvalidModel(
                    "non-finite weight or bias encountered".to_owned(),
                ));
            }
            out.push(val);
        }
        Ok(out)
    }
}

fn read_u32_at(data: &[u8], offset: usize) -> Result<u32, VisionError> {
    let end = offset
        .checked_add(4)
        .ok_or_else(|| VisionError::InvalidModel("offset overflow".to_owned()))?;
    if end > data.len() {
        return Err(VisionError::InvalidModel("unexpected EOF".to_owned()));
    }
    Ok(u32::from_le_bytes([
        data[offset],
        data[offset + 1],
        data[offset + 2],
        data[offset + 3],
    ]))
}

/// Compile-time IEEE 802.3 CRC-32 table (polynomial `0xEDB8_8320`, matching Python `zlib.crc32`).
const CRC32_TABLE: [u32; 256] = {
    let mut table = [0_u32; 256];
    let mut i = 0_usize;
    while i < 256 {
        let mut crc = i as u32;
        let mut bit = 0;
        while bit < 8 {
            if (crc & 1) != 0 {
                crc = (crc >> 1) ^ 0xEDB8_8320;
            } else {
                crc >>= 1;
            }
            bit += 1;
        }
        table[i] = crc;
        i += 1;
    }
    table
};

/// Compute standard IEEE 802.3 CRC-32 checksum.
#[must_use]
pub(crate) fn crc32_ieee(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFF_u32;
    for &b in bytes {
        let idx = ((crc ^ u32::from(b)) & 0xFF) as usize;
        crc = (crc >> 8) ^ CRC32_TABLE[idx];
    }
    !crc
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc32_matches_ieee_standard_check_vector() {
        assert_eq!(crc32_ieee(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32_ieee(b""), 0x0000_0000);
    }

    #[test]
    fn pure_rust_forward_pass_matches_python_reference_logits() {
        let bundled_model = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/models/chess_piece_cnn_v1.lvis"
        );
        let model = LvisModel::from_file(bundled_model).expect("load bundled model");
        let mut rgb = Vec::with_capacity(48 * 48 * 3);
        for y in 0..48_u32 {
            for x in 0..48_u32 {
                rgb.push(((x * 5) % 256) as u8);
                rgb.push(((y * 5) % 256) as u8);
                rgb.push((((x + y) * 3) % 256) as u8);
            }
        }
        let tile = RgbTile::from_rgb(48, rgb);
        // The mirrored tile on every third square, so that the squares have something to compare.
        let mirrored = tile.flipped_horizontal();
        let tiles: Vec<RgbTile> = (0..64)
            .map(|i| if i % 3 == 0 { &mirrored } else { &tile })
            .cloned()
            .collect();
        let alone = model
            .forward_tile(&tile, &mut model.new_scratch(), &mut Vec::new())
            .expect("forward pass");
        let board = model.forward_board(&tiles).expect("forward pass");

        // Reference logits computed by `tools/train_vision/format_lvis.py::run_lvis_numpy`.
        const REF_ALONE: SquareLogits = [
            3.00982, -2.64518, -2.60512, -2.68609, -2.84572, -2.02519, -2.29762, -2.35968,
            -2.65162, -2.49481, -2.36591, -2.12638, -2.43111,
        ];
        const REF_BOARD: SquareLogits = [
            2.38098, -1.65719, -3.19844, -3.69256, -3.02399, -3.03366, -1.95167, -1.47762,
            -3.49512, -2.61659, -3.06393, -2.99918, -1.63115,
        ];
        let references = [
            ("alone", alone, REF_ALONE),
            ("on the board", board[1], REF_BOARD),
        ];
        for (name, logits, expected) in references {
            for (i, (got, exp)) in logits.into_iter().zip(expected).enumerate() {
                assert!(
                    (got - exp).abs() < 1e-3,
                    "{name}, class {i}: rust logit {got} differed from python reference {exp}"
                );
            }
        }
    }
}

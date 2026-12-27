"""Binary weight format (`LVIS`) for Luft's pure-Rust CPU board-vision CNN.

Format layout (all multi-byte integers and floats are little-endian):
  - magic:          4 bytes  b"LVIS"
  - format_version: u32      1, or 2 with a board layer
  - tile_size:      u32      48 (square RGB input side in pixels)
  - in_channels:    u32      3
  - num_classes:    u32      13
  - norm_mean:      3 x f32  [0.5, 0.5, 0.5]
  - norm_std:       3 x f32  [0.5, 0.5, 0.5]
  - num_layers:     u32
  - meta_len:       u32
  - meta_bytes:     UTF-8 JSON metadata
  - layers[num_layers]:
      - op_code:    u8  (1=Conv3x3, 2=DwConv3x3, 3=PwConv1x1, 4=GlobalAvgMaxPool, 5=Linear)
      - flags:      u8  (bit0=ReLU, bit1=SaveSkipBeforeOp, bit2=AddSkipBeforeAct)
      - stride:     u8  (1 or 2 for conv ops, 0 otherwise)
      - reserved:   u8  (0)
      - in_dim:     u32
      - out_dim:    u32
      - weight_len: u32 (count of f32 values)
      - bias_len:   u32 (count of f32 values)
      - weights:    weight_len x f32
      - biases:     bias_len x f32
  - board layer (only version 2): the whole board compares its squares, see `run_board_layer`
      - looks, inner, heads: u32
      - arrays of `BoardLayer.arrays`, f32, in this order. Their sizes follow from the numbers above
        and from the input of the last layer (`features`).
  - footer_crc32:   u32      IEEE CRC-32 of all preceding bytes
"""

from __future__ import annotations

import json
import struct
import zlib
from dataclasses import dataclass
from pathlib import Path
from typing import Any

import numpy as np

LVIS_MAGIC = b"LVIS"

OP_CONV3X3 = 1
OP_DWCONV3X3 = 2
OP_PWCONV1X1 = 3
OP_GLOBAL_AVG_MAX_POOL = 4
OP_LINEAR = 5

FLAG_RELU = 1 << 0
FLAG_SAVE_SKIP = 1 << 1
FLAG_ADD_SKIP = 1 << 2

CLASS_CHARS = ".PNBRQKpnbrqk"
CLASS_NAMES = [
    "empty",
    "wP",
    "wN",
    "wB",
    "wR",
    "wQ",
    "wK",
    "bP",
    "bN",
    "bB",
    "bR",
    "bQ",
    "bK",
]
CHAR_TO_CLASS = {ch: idx for idx, ch in enumerate(CLASS_CHARS)}


@dataclass
class ExportedLayer:
    op_code: int
    flags: int
    stride: int
    in_dim: int
    out_dim: int
    weights: np.ndarray  # float32, 1D or ND (flattened on save)
    biases: np.ndarray   # float32, 1D


@dataclass
class BoardLayer:
    """Weights in the order of the file, with the shapes of `board_layer_shapes`."""

    looks: int
    inner: int
    heads: int
    arrays: list[np.ndarray]


def board_layer_shapes(features: int, looks: int, inner: int) -> list[tuple[int, ...]]:
    c = features
    norm = [(c,), (c,)]
    look = [*norm, (3 * inner, c), (3 * inner,), (c, inner), (c,), *norm, (c, c), (c,), (c, c), (c,)]
    return look * looks + [*norm, (len(CLASS_CHARS), c), (len(CLASS_CHARS),)]


@dataclass
class LvisModelData:
    tile_size: int
    in_channels: int
    num_classes: int
    norm_mean: tuple[float, float, float]
    norm_std: tuple[float, float, float]
    metadata: dict[str, Any]
    layers: list[ExportedLayer]
    board: BoardLayer | None = None


def fold_conv_bn(
    conv_weight: np.ndarray,
    conv_bias: np.ndarray | None,
    bn_weight: np.ndarray,
    bn_bias: np.ndarray,
    bn_mean: np.ndarray,
    bn_var: np.ndarray,
    bn_eps: float,
) -> tuple[np.ndarray, np.ndarray]:
    """Algebraically fold BatchNorm2d into a preceding Conv2d layer."""
    w = conv_weight.astype(np.float64)
    out_c = w.shape[0]
    b = (
        np.zeros(out_c, dtype=np.float64)
        if conv_bias is None
        else conv_bias.astype(np.float64)
    )
    gamma = bn_weight.astype(np.float64)
    beta = bn_bias.astype(np.float64)
    mean = bn_mean.astype(np.float64)
    var = bn_var.astype(np.float64)

    scale = gamma / np.sqrt(var + bn_eps)
    reshape_dims = (out_c,) + (1,) * (w.ndim - 1)
    w_fused = w * scale.reshape(reshape_dims)
    b_fused = (b - mean) * scale + beta
    return w_fused.astype(np.float32), b_fused.astype(np.float32)


def write_lvis(path: Path, model: LvisModelData) -> int:
    """Serialize `model` to `path` in LVIS format and return total bytes written."""
    meta_bytes = json.dumps(model.metadata, sort_keys=True, separators=(",", ":")).encode("utf-8")
    buf = bytearray()
    buf += LVIS_MAGIC
    buf += struct.pack(
        "<IIII3f3fII",
        2 if model.board else 1,
        model.tile_size,
        model.in_channels,
        model.num_classes,
        *model.norm_mean,
        *model.norm_std,
        len(model.layers),
        len(meta_bytes),
    )
    buf += meta_bytes

    for layer in model.layers:
        w = np.ascontiguousarray(layer.weights, dtype="<f4").ravel()
        b = np.ascontiguousarray(layer.biases, dtype="<f4").ravel()
        if not np.all(np.isfinite(w)) or not np.all(np.isfinite(b)):
            raise ValueError(f"Non-finite weights/biases in layer op={layer.op_code}")
        buf += struct.pack(
            "<BBBBIIII",
            layer.op_code,
            layer.flags,
            layer.stride,
            0,
            layer.in_dim,
            layer.out_dim,
            int(w.size),
            int(b.size),
        )
        buf += w.tobytes()
        buf += b.tobytes()

    if model.board:
        board = model.board
        shapes = board_layer_shapes(model.layers[-1].in_dim, board.looks, board.inner)
        if [a.shape for a in board.arrays] != shapes or not all(np.all(np.isfinite(a)) for a in board.arrays):
            raise ValueError("Wrong shapes or non-finite weights in the board layer")
        buf += struct.pack("<III", board.looks, board.inner, board.heads)
        for array in board.arrays:
            buf += np.ascontiguousarray(array, dtype="<f4").tobytes()

    crc = zlib.crc32(buf) & 0xFFFFFFFF
    buf += struct.pack("<I", crc)

    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(buf)
    return len(buf)


def read_lvis(path: Path) -> LvisModelData:
    """Read and validate an LVIS binary model file (including CRC-32)."""
    data = path.read_bytes()
    if len(data) < 4 + 48 + 4:
        raise ValueError("LVIS file too small")

    expected_crc = struct.unpack_from("<I", data, len(data) - 4)[0]
    actual_crc = zlib.crc32(data[:-4]) & 0xFFFFFFFF
    if actual_crc != expected_crc:
        raise ValueError(f"LVIS CRC-32 mismatch: expected {expected_crc:#x}, got {actual_crc:#x}")

    if data[:4] != LVIS_MAGIC:
        raise ValueError(f"Invalid LVIS magic: {data[:4]!r}")

    offset = 4
    header_fmt = "<IIII3f3fII"
    header_size = struct.calcsize(header_fmt)
    (
        version,
        tile_size,
        in_channels,
        num_classes,
        m0,
        m1,
        m2,
        s0,
        s1,
        s2,
        num_layers,
        meta_len,
    ) = struct.unpack_from(header_fmt, data, offset)
    offset += header_size

    if version not in (1, 2):
        raise ValueError(f"Unsupported LVIS format version: {version}")

    meta_bytes = data[offset : offset + meta_len]
    offset += meta_len
    metadata = json.loads(meta_bytes.decode("utf-8"))

    layers: list[ExportedLayer] = []
    layer_hdr_fmt = "<BBBBIIII"
    layer_hdr_size = struct.calcsize(layer_hdr_fmt)
    for _ in range(num_layers):
        op_code, flags, stride, _reserved, in_dim, out_dim, w_len, b_len = struct.unpack_from(
            layer_hdr_fmt, data, offset
        )
        offset += layer_hdr_size
        w_bytes = w_len * 4
        b_bytes = b_len * 4
        w = np.frombuffer(data, dtype="<f4", count=w_len, offset=offset).copy()
        offset += w_bytes
        b = np.frombuffer(data, dtype="<f4", count=b_len, offset=offset).copy()
        offset += b_bytes
        layers.append(
            ExportedLayer(
                op_code=op_code,
                flags=flags,
                stride=stride,
                in_dim=in_dim,
                out_dim=out_dim,
                weights=w,
                biases=b,
            )
        )

    board = None
    if version == 2:
        looks, inner, heads = struct.unpack_from("<III", data, offset)
        offset += 12
        arrays = []
        for shape in board_layer_shapes(layers[-1].in_dim, looks, inner):
            count = int(np.prod(shape))
            arrays.append(np.frombuffer(data, dtype="<f4", count=count, offset=offset).reshape(shape).copy())
            offset += 4 * count
        board = BoardLayer(looks, inner, heads, arrays)

    if offset != len(data) - 4:
        raise ValueError(f"Trailing bytes in LVIS file: parsed {offset}, expected {len(data) - 4}")

    return LvisModelData(
        tile_size=tile_size,
        in_channels=in_channels,
        num_classes=num_classes,
        norm_mean=(m0, m1, m2),
        norm_std=(s0, s1, s2),
        metadata=metadata,
        layers=layers,
        board=board,
    )


def _conv3x3_nchw(x: np.ndarray, w: np.ndarray, b: np.ndarray, stride: int) -> np.ndarray:
    n, c_in, h, w_in = x.shape
    c_out = w.shape[0]
    h_out = (h + 2 - 3) // stride + 1
    w_out = (w_in + 2 - 3) // stride + 1
    x_pad = np.pad(x, ((0, 0), (0, 0), (1, 1), (1, 1)), mode="constant")
    # Vectorized im2col-free accumulation over the 3x3 kernel offsets.
    out = np.broadcast_to(b.reshape(1, c_out, 1, 1), (n, c_out, h_out, w_out)).copy()
    w_mat = w.reshape(c_out, c_in, 3, 3)
    for ky in range(3):
        ys = slice(ky, ky + h_out * stride, stride)
        for kx in range(3):
            xs = slice(kx, kx + w_out * stride, stride)
            patch = x_pad[:, :, ys, xs]  # (N, C_in, H_out, W_out)
            out += np.einsum("nihw,oi->nohw", patch, w_mat[:, :, ky, kx], optimize=True)
    return out


def _dwconv3x3_nchw(x: np.ndarray, w: np.ndarray, b: np.ndarray, stride: int) -> np.ndarray:
    n, c, h, w_in = x.shape
    h_out = (h + 2 - 3) // stride + 1
    w_out = (w_in + 2 - 3) // stride + 1
    x_pad = np.pad(x, ((0, 0), (0, 0), (1, 1), (1, 1)), mode="constant")
    out = np.broadcast_to(b.reshape(1, c, 1, 1), (n, c, h_out, w_out)).copy()
    w_k = w.reshape(c, 3, 3)
    for ky in range(3):
        ys = slice(ky, ky + h_out * stride, stride)
        for kx in range(3):
            xs = slice(kx, kx + w_out * stride, stride)
            out += x_pad[:, :, ys, xs] * w_k[:, ky, kx].reshape(1, c, 1, 1)
    return out


def _pwconv1x1_nchw(x: np.ndarray, w: np.ndarray, b: np.ndarray) -> np.ndarray:
    c_out, c_in = w.shape
    out = np.einsum("nihw,oi->nohw", x, w, optimize=True)
    out += b.reshape(1, c_out, 1, 1)
    return out


def run_lvis_numpy(model: LvisModelData, rgb_u8_batch: np.ndarray, whole_board: bool = False) -> np.ndarray:
    """Reference CPU forward pass for an LVIS model on `(N, H, W, 3)` uint8 RGB tiles.

    Returns float32 logits of shape `(N, num_classes)`. Each tile is judged alone, unless they are the
    64 tiles of a `whole_board` and the model has a board layer.
    """
    if rgb_u8_batch.ndim != 4 or rgb_u8_batch.shape[-1] != 3:
        raise ValueError(f"Expected (N, H, W, 3) uint8 batch, got {rgb_u8_batch.shape}")
    mean = np.array(model.norm_mean, dtype=np.float32).reshape(1, 3, 1, 1)
    std = np.array(model.norm_std, dtype=np.float32).reshape(1, 3, 1, 1)
    x = rgb_u8_batch.astype(np.float32).transpose(0, 3, 1, 2) / 255.0
    x = (x - mean) / std

    skip: np.ndarray | None = None
    for layer in model.layers:
        features = x
        if layer.flags & FLAG_SAVE_SKIP:
            skip = x
        if layer.op_code == OP_CONV3X3:
            w = layer.weights.reshape(layer.out_dim, layer.in_dim, 3, 3)
            x = _conv3x3_nchw(x, w, layer.biases, layer.stride)
        elif layer.op_code == OP_DWCONV3X3:
            w = layer.weights.reshape(layer.out_dim, 3, 3)
            x = _dwconv3x3_nchw(x, w, layer.biases, layer.stride)
        elif layer.op_code == OP_PWCONV1X1:
            w = layer.weights.reshape(layer.out_dim, layer.in_dim)
            x = _pwconv1x1_nchw(x, w, layer.biases)
        elif layer.op_code == OP_GLOBAL_AVG_MAX_POOL:
            avg_p = x.mean(axis=(2, 3))
            max_p = x.max(axis=(2, 3))
            x = np.concatenate([avg_p, max_p], axis=1)
        elif layer.op_code == OP_LINEAR:
            w = layer.weights.reshape(layer.out_dim, layer.in_dim)
            x = x @ w.T + layer.biases.reshape(1, layer.out_dim)
        else:
            raise ValueError(f"Unknown LVIS op_code: {layer.op_code}")

        if layer.flags & FLAG_ADD_SKIP:
            if skip is None:
                raise ValueError("FLAG_ADD_SKIP without saved skip tensor")
            x = x + skip
            skip = None
        if layer.flags & FLAG_RELU:
            x = np.maximum(x, 0.0)

    if model.board and whole_board:
        x = x + run_board_layer(model.board, features)
    return x.astype(np.float32)


def run_board_layer(board: BoardLayer, x: np.ndarray) -> np.ndarray:
    """What the features (64, C) of a whole board change in the logits of its squares."""
    arrays = iter(board.arrays)

    def norm(v: np.ndarray) -> np.ndarray:
        scale, shift = next(arrays), next(arrays)
        return (v - v.mean(-1, keepdims=True)) / np.sqrt(v.var(-1, keepdims=True) + 1e-5) * scale + shift

    def dense(v: np.ndarray) -> np.ndarray:
        weights, biases = next(arrays), next(arrays)
        return v @ weights.T + biases

    for _ in range(board.looks):
        asked = dense(norm(x)).reshape(64, 3, board.heads, -1)
        question, key, value = (asked[:, i].swapaxes(0, 1) for i in range(3))  # (heads, 64, size)
        fit = softmax_np(question @ key.swapaxes(1, 2) / np.sqrt(question.shape[-1]))
        x = x + dense((fit @ value).swapaxes(0, 1).reshape(64, -1))
        x = x + dense(np.maximum(dense(norm(x)), 0.0))
    return dense(norm(x))


def softmax_np(logits: np.ndarray) -> np.ndarray:
    shifted = logits - logits.max(axis=-1, keepdims=True)
    exps = np.exp(shifted)
    return exps / exps.sum(axis=-1, keepdims=True)

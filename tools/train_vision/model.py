"""Compact depthwise-separable CNN for 64-square 2D chess piece recognition.

Designed specifically to map 1-to-1 onto Luft's minimal pure-Rust CPU inference
engine (`crates/vision`, M12.3) using only 5 primitives (Conv3x3, DwConv3x3,
PwConv1x1, GlobalAvgMaxPool, Linear) + optional residual skip + ReLU, with all
BatchNorm2d layers algebraically folded into the preceding convolutions on export.
"""

from __future__ import annotations

from typing import Any

import numpy as np
import torch
import torch.nn as nn

from format_lvis import (
    CLASS_CHARS,
    CLASS_NAMES,
    FLAG_ADD_SKIP,
    FLAG_RELU,
    FLAG_SAVE_SKIP,
    OP_CONV3X3,
    OP_DWCONV3X3,
    OP_GLOBAL_AVG_MAX_POOL,
    OP_LINEAR,
    OP_PWCONV1X1,
    ExportedLayer,
    LvisModelData,
    fold_conv_bn,
)


class DwSepBlock(nn.Module):
    """Depthwise 3x3 conv + BN + ReLU followed by pointwise 1x1 conv + BN (+ residual) + ReLU."""

    def __init__(self, in_c: int, out_c: int, stride: int = 1, residual: bool = False) -> None:
        super().__init__()
        if residual and (stride != 1 or in_c != out_c):
            raise ValueError("Residual DwSepBlock requires stride=1 and in_c==out_c")
        self.in_c = in_c
        self.out_c = out_c
        self.stride = stride
        self.residual = residual

        self.dw = nn.Conv2d(in_c, in_c, kernel_size=3, stride=stride, padding=1, groups=in_c, bias=False)
        self.dw_bn = nn.BatchNorm2d(in_c)
        self.pw = nn.Conv2d(in_c, out_c, kernel_size=1, stride=1, padding=0, bias=False)
        self.pw_bn = nn.BatchNorm2d(out_c)
        self.relu = nn.ReLU(inplace=True)

    def forward(self, x: torch.Tensor) -> torch.Tensor:
        out = self.relu(self.dw_bn(self.dw(x)))
        out = self.pw_bn(self.pw(out))
        if self.residual:
            out = out + x
        return self.relu(out)

    def export_layers(self) -> list[ExportedLayer]:
        dw_w, dw_b = fold_conv_bn(
            self.dw.weight.detach().cpu().numpy().reshape(self.in_c, 3, 3),
            None,
            self.dw_bn.weight.detach().cpu().numpy(),
            self.dw_bn.bias.detach().cpu().numpy(),
            self.dw_bn.running_mean.detach().cpu().numpy(),
            self.dw_bn.running_var.detach().cpu().numpy(),
            self.dw_bn.eps,
        )
        pw_w, pw_b = fold_conv_bn(
            self.pw.weight.detach().cpu().numpy().reshape(self.out_c, self.in_c),
            None,
            self.pw_bn.weight.detach().cpu().numpy(),
            self.pw_bn.bias.detach().cpu().numpy(),
            self.pw_bn.running_mean.detach().cpu().numpy(),
            self.pw_bn.running_var.detach().cpu().numpy(),
            self.pw_bn.eps,
        )
        dw_flags = FLAG_RELU | (FLAG_SAVE_SKIP if self.residual else 0)
        pw_flags = FLAG_RELU | (FLAG_ADD_SKIP if self.residual else 0)
        return [
            ExportedLayer(
                op_code=OP_DWCONV3X3,
                flags=dw_flags,
                stride=self.stride,
                in_dim=self.in_c,
                out_dim=self.in_c,
                weights=dw_w,
                biases=dw_b,
            ),
            ExportedLayer(
                op_code=OP_PWCONV1X1,
                flags=pw_flags,
                stride=1,
                in_dim=self.in_c,
                out_dim=self.out_c,
                weights=pw_w,
                biases=pw_b,
            ),
        ]


class LuftPieceCnn(nn.Module):
    """Compact ~339k-parameter (~1.3 MiB f32) residual DwSep CNN for 48x48 RGB chess tiles."""

    TILE_SIZE = 48
    IN_CHANNELS = 3
    NUM_CLASSES = 13

    def __init__(self, dropout: float = 0.20) -> None:
        super().__init__()
        self.stem_conv = nn.Conv2d(3, 32, kernel_size=3, stride=2, padding=1, bias=False)
        self.stem_bn = nn.BatchNorm2d(32)
        self.relu = nn.ReLU(inplace=True)

        self.blocks = nn.ModuleList(
            [
                DwSepBlock(32, 64, stride=1, residual=False),    # 24x24
                DwSepBlock(64, 64, stride=1, residual=True),     # 24x24 (fine top-of-piece detail)
                DwSepBlock(64, 128, stride=2, residual=False),   # 12x12
                DwSepBlock(128, 128, stride=1, residual=True),   # 12x12
                DwSepBlock(128, 128, stride=1, residual=True),   # 12x12
                DwSepBlock(128, 192, stride=2, residual=False),  # 6x6
                DwSepBlock(192, 192, stride=1, residual=True),   # 6x6
                DwSepBlock(192, 192, stride=1, residual=True),   # 6x6
                DwSepBlock(192, 256, stride=2, residual=False),  # 3x3
                DwSepBlock(256, 256, stride=1, residual=True),   # 3x3 (full-tile context)
            ]
        )

        self.fc1 = nn.Linear(256 * 2, 128)
        self.drop = nn.Dropout(p=dropout)
        self.fc2 = nn.Linear(128, self.NUM_CLASSES)

        self._init_weights()

    def _init_weights(self) -> None:
        for m in self.modules():
            if isinstance(m, nn.Conv2d):
                nn.init.kaiming_normal_(m.weight, mode="fan_out", nonlinearity="relu")
            elif isinstance(m, nn.BatchNorm2d):
                nn.init.ones_(m.weight)
                nn.init.zeros_(m.bias)
            elif isinstance(m, nn.Linear):
                nn.init.kaiming_uniform_(m.weight, a=0.0, nonlinearity="relu")
                nn.init.zeros_(m.bias)

    def forward(self, x: torch.Tensor) -> torch.Tensor:
        x = self.relu(self.stem_bn(self.stem_conv(x)))
        for block in self.blocks:
            x = block(x)
        avg_p = x.mean(dim=(2, 3))
        max_p = x.amax(dim=(2, 3))
        feat = torch.cat([avg_p, max_p], dim=1)
        feat = self.drop(self.relu(self.fc1(feat)))
        return self.fc2(feat)

    def export_lvis(self, extra_metadata: dict[str, Any] | None = None) -> LvisModelData:
        self.eval()
        layers: list[ExportedLayer] = []

        stem_w, stem_b = fold_conv_bn(
            self.stem_conv.weight.detach().cpu().numpy(),
            None,
            self.stem_bn.weight.detach().cpu().numpy(),
            self.stem_bn.bias.detach().cpu().numpy(),
            self.stem_bn.running_mean.detach().cpu().numpy(),
            self.stem_bn.running_var.detach().cpu().numpy(),
            self.stem_bn.eps,
        )
        layers.append(
            ExportedLayer(
                op_code=OP_CONV3X3,
                flags=FLAG_RELU,
                stride=2,
                in_dim=3,
                out_dim=32,
                weights=stem_w,
                biases=stem_b,
            )
        )

        for block in self.blocks:
            assert isinstance(block, DwSepBlock)
            layers.extend(block.export_layers())

        layers.append(
            ExportedLayer(
                op_code=OP_GLOBAL_AVG_MAX_POOL,
                flags=0,
                stride=0,
                in_dim=256,
                out_dim=512,
                weights=np.zeros(0, dtype=np.float32),
                biases=np.zeros(0, dtype=np.float32),
            )
        )

        layers.append(
            ExportedLayer(
                op_code=OP_LINEAR,
                flags=FLAG_RELU,
                stride=0,
                in_dim=512,
                out_dim=128,
                weights=self.fc1.weight.detach().cpu().numpy().astype(np.float32),
                biases=self.fc1.bias.detach().cpu().numpy().astype(np.float32),
            )
        )
        layers.append(
            ExportedLayer(
                op_code=OP_LINEAR,
                flags=0,
                stride=0,
                in_dim=128,
                out_dim=self.NUM_CLASSES,
                weights=self.fc2.weight.detach().cpu().numpy().astype(np.float32),
                biases=self.fc2.bias.detach().cpu().numpy().astype(np.float32),
            )
        )

        param_count = sum(l.weights.size + l.biases.size for l in layers)
        metadata: dict[str, Any] = {
            "name": "luft-chess-piece-cnn-v1",
            "architecture": "LuftPieceCnn-DwSep-48-v2",
            "model_revision": 2,
            "classes": CLASS_CHARS,
            "class_names": CLASS_NAMES,
            "fused_params": int(param_count),
            "license": "GPL-3.0-or-later",
        }
        if extra_metadata:
            metadata.update(extra_metadata)

        return LvisModelData(
            tile_size=self.TILE_SIZE,
            in_channels=self.IN_CHANNELS,
            num_classes=self.NUM_CLASSES,
            norm_mean=(0.5, 0.5, 0.5),
            norm_std=(0.5, 0.5, 0.5),
            metadata=metadata,
            layers=layers,
        )

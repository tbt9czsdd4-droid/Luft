#!/usr/bin/env bash
set -euo pipefail

# Build and package a portable Linux release archive (.tar.gz) containing the
# release binary, bundled assets, desktop entry, hicolor icons, and install.sh.
#
# Environment overrides:
#   VERSION     Package version (defaults to workspace version in Cargo.toml)
#   TARGET      Optional Rust target triple (e.g. x86_64-unknown-linux-gnu)
#   SKIP_BUILD  Set to 1 to package an already-built release binary

ROOT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

VERSION="${VERSION:-$(sed -n 's/^version = "\([^"]*\)"/\1/p' Cargo.toml | head -n1)}"
TARGET="${TARGET:-}"
SKIP_BUILD="${SKIP_BUILD:-0}"

if [[ -z "$VERSION" ]]; then
    echo "error: could not determine version from Cargo.toml" >&2
    exit 1
fi

if [[ -n "$TARGET" ]]; then
    ARCH="${TARGET%%-*}"
    BIN_PATH="$ROOT_DIR/target/$TARGET/release/luft"
else
    ARCH="$(uname -m)"
    BIN_PATH="$ROOT_DIR/target/release/luft"
fi

if [[ "$SKIP_BUILD" != "1" ]]; then
    if [[ -n "$TARGET" ]]; then
        cargo build --release -p luft --target "$TARGET"
    else
        cargo build --release -p luft
    fi
fi

if [[ ! -f "$BIN_PATH" ]]; then
    echo "error: release binary not found at $BIN_PATH" >&2
    exit 1
fi

PKG_NAME="luft-${VERSION}-linux-${ARCH}"
DIST_DIR="$ROOT_DIR/dist"
STAGE_DIR="$DIST_DIR/$PKG_NAME"
ARCHIVE_PATH="$DIST_DIR/${PKG_NAME}.tar.gz"

rm -rf "$STAGE_DIR" "$ARCHIVE_PATH"
mkdir -p "$STAGE_DIR/assets" "$STAGE_DIR/share/applications"

install -Dm755 "$BIN_PATH" "$STAGE_DIR/luft"
if [[ -z "$TARGET" || "$ARCH" == "$(uname -m)" ]] && command -v strip >/dev/null 2>&1; then
    strip "$STAGE_DIR/luft" || true
fi

cp -R "$ROOT_DIR/assets/pieces" "$STAGE_DIR/assets/pieces"
cp -R "$ROOT_DIR/assets/boards" "$STAGE_DIR/assets/boards"
cp -R "$ROOT_DIR/assets/models" "$STAGE_DIR/assets/models"
cp -R "$ROOT_DIR/assets/openings" "$STAGE_DIR/assets/openings"
cp -R "$ROOT_DIR/assets/licenses" "$STAGE_DIR/assets/licenses"

if [[ ! -f "$STAGE_DIR/assets/models/chess_piece_cnn_v1.lvis" || ! -f "$STAGE_DIR/assets/models/LICENSE" ]]; then
    echo "error: bundled vision model or LICENSE missing from staged assets/models" >&2
    exit 1
fi
for vol in a b c d e; do
    if [[ ! -f "$STAGE_DIR/assets/openings/${vol}.tsv" ]]; then
        echo "error: bundled ECO opening volume ${vol}.tsv missing from staged assets/openings" >&2
        exit 1
    fi
done
if [[ ! -f "$STAGE_DIR/assets/openings/LICENSE" || ! -f "$STAGE_DIR/assets/licenses/CC0-1.0.txt" ]]; then
    echo "error: bundled ECO openings LICENSE or CC0-1.0.txt missing from staged assets" >&2
    exit 1
fi

install -Dm644 "$ROOT_DIR/assets/desktop/luft.desktop" \
    "$STAGE_DIR/share/applications/luft.desktop"

for size in 16 32 48 64 128 256 512; do
    install -Dm644 "$ROOT_DIR/assets/icons/png/luft-${size}.png" \
        "$STAGE_DIR/share/icons/hicolor/${size}x${size}/apps/luft.png"
done
install -Dm644 "$ROOT_DIR/assets/icons/luft.svg" \
    "$STAGE_DIR/share/icons/hicolor/scalable/apps/luft.svg"

install -Dm755 "$ROOT_DIR/scripts/install-linux.sh" "$STAGE_DIR/install.sh"
install -Dm644 "$ROOT_DIR/LICENSE" "$STAGE_DIR/LICENSE"
install -Dm644 "$ROOT_DIR/README.md" "$STAGE_DIR/README.md"

tar -C "$DIST_DIR" -czf "$ARCHIVE_PATH" "$PKG_NAME"
rm -rf "$STAGE_DIR"

echo "Created $ARCHIVE_PATH"

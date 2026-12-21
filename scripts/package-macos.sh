#!/usr/bin/env bash
set -euo pipefail

# Build and package a macOS Luft.app bundle (ad-hoc signed) into a .zip archive.
#
# Environment overrides:
#   VERSION     Package version (defaults to workspace version in Cargo.toml)
#   TARGET      Optional Rust target triple (e.g. aarch64-apple-darwin or x86_64-apple-darwin)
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
    RAW_ARCH="${TARGET%%-*}"
    BIN_PATH="$ROOT_DIR/target/$TARGET/release/luft"
else
    RAW_ARCH="$(uname -m)"
    BIN_PATH="$ROOT_DIR/target/release/luft"
fi

case "$RAW_ARCH" in
    aarch64|arm64) ARCH="arm64" ;;
    x86_64) ARCH="x86_64" ;;
    *) ARCH="$RAW_ARCH" ;;
esac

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

DIST_DIR="$ROOT_DIR/dist"
STAGE_DIR="$DIST_DIR/macos-${ARCH}-stage"
APP_DIR="$STAGE_DIR/Luft.app"
ARCHIVE_PATH="$DIST_DIR/luft-${VERSION}-macos-${ARCH}.zip"

rm -rf "$STAGE_DIR" "$ARCHIVE_PATH"
mkdir -p "$APP_DIR/Contents/MacOS" "$APP_DIR/Contents/Resources/assets"

cp "$BIN_PATH" "$APP_DIR/Contents/MacOS/luft"
chmod 755 "$APP_DIR/Contents/MacOS/luft"
if [[ -z "$TARGET" || "$RAW_ARCH" == "$(uname -m)" ]] && command -v strip >/dev/null 2>&1; then
    strip -x "$APP_DIR/Contents/MacOS/luft" || true
fi

cp "$ROOT_DIR/assets/macos/Info.plist" "$APP_DIR/Contents/Info.plist"
if command -v /usr/libexec/PlistBuddy >/dev/null 2>&1; then
    /usr/libexec/PlistBuddy -c "Set :CFBundleShortVersionString $VERSION" "$APP_DIR/Contents/Info.plist"
    /usr/libexec/PlistBuddy -c "Set :CFBundleVersion $VERSION" "$APP_DIR/Contents/Info.plist"
fi

cp "$ROOT_DIR/assets/icons/luft.icns" "$APP_DIR/Contents/Resources/luft.icns"
cp "$ROOT_DIR/LICENSE" "$APP_DIR/Contents/Resources/LICENSE"
cp -R "$ROOT_DIR/assets/pieces" "$APP_DIR/Contents/Resources/assets/pieces"
cp -R "$ROOT_DIR/assets/boards" "$APP_DIR/Contents/Resources/assets/boards"
cp -R "$ROOT_DIR/assets/models" "$APP_DIR/Contents/Resources/assets/models"
cp -R "$ROOT_DIR/assets/openings" "$APP_DIR/Contents/Resources/assets/openings"
cp -R "$ROOT_DIR/assets/licenses" "$APP_DIR/Contents/Resources/assets/licenses"

if [[ ! -f "$APP_DIR/Contents/Resources/assets/models/chess_piece_cnn_v1.lvis" || ! -f "$APP_DIR/Contents/Resources/assets/models/LICENSE" ]]; then
    echo "error: bundled vision model or LICENSE missing from staged Luft.app assets/models" >&2
    exit 1
fi
for vol in a b c d e; do
    if [[ ! -f "$APP_DIR/Contents/Resources/assets/openings/${vol}.tsv" ]]; then
        echo "error: bundled ECO opening volume ${vol}.tsv missing from staged Luft.app assets/openings" >&2
        exit 1
    fi
done
if [[ ! -f "$APP_DIR/Contents/Resources/assets/openings/LICENSE" || ! -f "$APP_DIR/Contents/Resources/assets/licenses/CC0-1.0.txt" ]]; then
    echo "error: bundled ECO openings LICENSE or CC0-1.0.txt missing from staged Luft.app assets" >&2
    exit 1
fi

if command -v codesign >/dev/null 2>&1; then
    codesign --force --deep --sign - "$APP_DIR"
fi

if command -v ditto >/dev/null 2>&1; then
    ditto -c -k --sequesterRsrc --keepParent "$APP_DIR" "$ARCHIVE_PATH"
else
    (cd "$STAGE_DIR" && zip -r -y "$ARCHIVE_PATH" "Luft.app")
fi

rm -rf "$STAGE_DIR"
echo "Created $ARCHIVE_PATH"

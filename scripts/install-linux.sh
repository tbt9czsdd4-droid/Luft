#!/usr/bin/env bash
set -euo pipefail

# Install (or uninstall) Luft on Linux from either an extracted release archive
# or a built source checkout (`cargo build --release`).
#
# Usage:
#   ./install.sh                  # installs to ~/.local (or $PREFIX)
#   PREFIX=/usr/local sudo -E ./install.sh
#   ./install.sh --uninstall      # removes installed files from $PREFIX

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
PREFIX="${PREFIX:-$HOME/.local}"
UNINSTALL=0

usage() {
    cat <<'EOF'
Usage: install.sh [--prefix DIR] [--uninstall] [-h|--help]

Installs the Luft binary, bundled assets, desktop entry, and hicolor icons.
Default prefix: ~/.local (override with PREFIX=... or --prefix DIR).
EOF
}

while [[ $# -gt 0 ]]; do
    case "$1" in
        --prefix)
            [[ $# -ge 2 ]] || { echo "error: --prefix requires a directory" >&2; exit 2; }
            PREFIX="$2"
            shift 2
            ;;
        --prefix=*)
            PREFIX="${1#*=}"
            shift
            ;;
        --uninstall)
            UNINSTALL=1
            shift
            ;;
        -h|--help)
            usage
            exit 0
            ;;
        *)
            echo "error: unknown argument: $1" >&2
            usage >&2
            exit 2
            ;;
    esac
done

BIN_DIR="$PREFIX/bin"
SHARE_DIR="$PREFIX/share"
APP_ASSETS_DIR="$SHARE_DIR/luft/assets"
DESKTOP_DIR="$SHARE_DIR/applications"
ICON_ROOT="$SHARE_DIR/icons/hicolor"
ICON_SIZES=(16 32 48 64 128 256 512)

refresh_desktop_caches() {
    if command -v update-desktop-database >/dev/null 2>&1; then
        update-desktop-database "$DESKTOP_DIR" >/dev/null 2>&1 || true
    fi
    if command -v gtk-update-icon-cache >/dev/null 2>&1 && [[ -d "$ICON_ROOT" ]]; then
        gtk-update-icon-cache -f -t "$ICON_ROOT" >/dev/null 2>&1 || true
    fi
}

if [[ "$UNINSTALL" -eq 1 ]]; then
    rm -f "$BIN_DIR/luft"
    rm -f "$DESKTOP_DIR/luft.desktop"
    rm -rf "$SHARE_DIR/luft"
    for size in "${ICON_SIZES[@]}"; do
        rm -f "$ICON_ROOT/${size}x${size}/apps/luft.png"
    done
    rm -f "$ICON_ROOT/scalable/apps/luft.svg"
    refresh_desktop_caches
    echo "Uninstalled Luft from $PREFIX"
    exit 0
fi

# Detect whether we are running from an extracted release archive or a git checkout.
if [[ -f "$SCRIPT_DIR/luft" && -d "$SCRIPT_DIR/assets/pieces" ]]; then
    SOURCE_MODE="bundle"
    BIN_SRC="$SCRIPT_DIR/luft"
    ASSETS_SRC="$SCRIPT_DIR/assets"
    DESKTOP_SRC="$SCRIPT_DIR/share/applications/luft.desktop"
    ICONS_BUNDLE_ROOT="$SCRIPT_DIR/share/icons/hicolor"
elif [[ -d "$SCRIPT_DIR/../assets/pieces" ]]; then
    SOURCE_MODE="repo"
    REPO_ROOT="$(cd -- "$SCRIPT_DIR/.." && pwd)"
    BIN_SRC="$REPO_ROOT/target/release/luft"
    ASSETS_SRC="$REPO_ROOT/assets"
    DESKTOP_SRC="$REPO_ROOT/assets/desktop/luft.desktop"
    ICONS_REPO_ROOT="$REPO_ROOT/assets/icons"
    if [[ ! -x "$BIN_SRC" ]]; then
        echo "error: release binary not found at $BIN_SRC" >&2
        echo "Run 'cargo build --release' first, then re-run this script." >&2
        exit 1
    fi
else
    echo "error: could not locate Luft binary and assets relative to $SCRIPT_DIR" >&2
    exit 1
fi

install -Dm755 "$BIN_SRC" "$BIN_DIR/luft"

rm -rf "$APP_ASSETS_DIR"
mkdir -p "$APP_ASSETS_DIR"
cp -R "$ASSETS_SRC/pieces" "$APP_ASSETS_DIR/pieces"
cp -R "$ASSETS_SRC/boards" "$APP_ASSETS_DIR/boards"
if [[ -d "$ASSETS_SRC/models" ]]; then
    cp -R "$ASSETS_SRC/models" "$APP_ASSETS_DIR/models"
fi
if [[ ! -f "$APP_ASSETS_DIR/models/chess_piece_cnn_v1.lvis" || ! -f "$APP_ASSETS_DIR/models/LICENSE" ]]; then
    echo "error: bundled vision model or LICENSE missing from $APP_ASSETS_DIR/models" >&2
    exit 1
fi
if [[ -d "$ASSETS_SRC/openings" ]]; then
    cp -R "$ASSETS_SRC/openings" "$APP_ASSETS_DIR/openings"
fi
for vol in a b c d e; do
    if [[ ! -f "$APP_ASSETS_DIR/openings/${vol}.tsv" ]]; then
        echo "error: bundled ECO opening volume ${vol}.tsv missing from $APP_ASSETS_DIR/openings" >&2
        exit 1
    fi
done
if [[ ! -f "$APP_ASSETS_DIR/openings/LICENSE" ]]; then
    echo "error: bundled ECO openings LICENSE missing from $APP_ASSETS_DIR/openings" >&2
    exit 1
fi
cp -R "$ASSETS_SRC/licenses" "$APP_ASSETS_DIR/licenses"
if [[ ! -f "$APP_ASSETS_DIR/licenses/CC0-1.0.txt" ]]; then
    echo "error: CC0-1.0.txt missing from $APP_ASSETS_DIR/licenses" >&2
    exit 1
fi

mkdir -p "$DESKTOP_DIR"
# Use an absolute Exec path for non-system prefixes so desktop launchers find Luft
# even when ~/.local/bin is not on the graphical session PATH.
if [[ "$PREFIX" == "/usr" || "$PREFIX" == "/usr/local" ]]; then
    install -Dm644 "$DESKTOP_SRC" "$DESKTOP_DIR/luft.desktop"
else
    ESCAPED_EXEC="${BIN_DIR//\\/\\\\}"
    ESCAPED_EXEC="${ESCAPED_EXEC//&/\\&}"
    ESCAPED_EXEC="${ESCAPED_EXEC//|/\\|}"
    sed "s|^Exec=luft|Exec=${ESCAPED_EXEC}/luft|" "$DESKTOP_SRC" > "$DESKTOP_DIR/luft.desktop"
    chmod 644 "$DESKTOP_DIR/luft.desktop"
fi

if [[ "$SOURCE_MODE" == "bundle" ]]; then
    for size in "${ICON_SIZES[@]}"; do
        install -Dm644 "$ICONS_BUNDLE_ROOT/${size}x${size}/apps/luft.png" \
            "$ICON_ROOT/${size}x${size}/apps/luft.png"
    done
    install -Dm644 "$ICONS_BUNDLE_ROOT/scalable/apps/luft.svg" \
        "$ICON_ROOT/scalable/apps/luft.svg"
else
    for size in "${ICON_SIZES[@]}"; do
        install -Dm644 "$ICONS_REPO_ROOT/png/luft-${size}.png" \
            "$ICON_ROOT/${size}x${size}/apps/luft.png"
    done
    install -Dm644 "$ICONS_REPO_ROOT/luft.svg" \
        "$ICON_ROOT/scalable/apps/luft.svg"
fi

refresh_desktop_caches

echo "Installed Luft to $PREFIX"
echo "  Binary:  $BIN_DIR/luft"
echo "  Assets:  $APP_ASSETS_DIR"
echo "  Desktop: $DESKTOP_DIR/luft.desktop"
case ":${PATH:-}:" in
    *":$BIN_DIR:"*) ;;
    *)
        echo "Note: add $BIN_DIR to your PATH to launch 'luft' from a terminal."
        ;;
esac

#!/usr/bin/env bash
# Installs OttrTerm on Linux with its application icon and menu entry.
#
#   ./install.sh                         # per user, into ~/.local
#   sudo PREFIX=/usr/local ./install.sh  # system wide
#   ./install.sh --uninstall             # remove (same PREFIX as installed with)
#
# Works from a source checkout (after `cargo build --release`) and from the
# Linux download produced by CI, which ships this script as install.sh.
#
# Linux desktops find a window's icon through the .desktop file whose name
# matches the app ID gpui reports (dev.ottrterm.OttrTerm), so both the file
# and the icons must be installed for the icon to show.
set -euo pipefail

APP_ID="dev.ottrterm.OttrTerm"
BIN_NAME="ottrterm-rs"
PREFIX="${PREFIX:-$HOME/.local}"

HERE="$(cd "$(dirname "$0")" && pwd)"
if [[ -f "$HERE/bin/$BIN_NAME" ]]; then
    # CI download layout: bin/, share/applications/, share/icons/hicolor/
    BIN_SRC="$HERE/bin/$BIN_NAME"
    DESKTOP_SRC="$HERE/share/applications/$APP_ID.desktop"
    ICONS_SRC="$HERE/share/icons/hicolor"
else
    # Source checkout: this script lives in scripts/
    ROOT="$(cd "$HERE/.." && pwd)"
    BIN_SRC="$ROOT/target/release/$BIN_NAME"
    DESKTOP_SRC="$ROOT/assets/app-icons/linux/$APP_ID.desktop"
    ICONS_SRC="$ROOT/assets/app-icons/linux/hicolor"
fi

BIN_DIR="$PREFIX/bin"
APPS_DIR="$PREFIX/share/applications"
ICONS_DIR="$PREFIX/share/icons/hicolor"

refresh_caches() {
    # Best effort: not every desktop ships these tools, and a per-user
    # hicolor folder has no index.theme for gtk-update-icon-cache.
    if command -v gtk-update-icon-cache >/dev/null && [[ -f "$ICONS_DIR/index.theme" ]]; then
        gtk-update-icon-cache -q -t "$ICONS_DIR" || true
    fi
    if command -v update-desktop-database >/dev/null; then
        update-desktop-database -q "$APPS_DIR" || true
    fi
}

if [[ "${1:-}" == "--uninstall" ]]; then
    rm -f "$BIN_DIR/$BIN_NAME" "$APPS_DIR/$APP_ID.desktop"
    find "$ICONS_DIR" -path "*/apps/$BIN_NAME.*" -delete 2>/dev/null || true
    refresh_caches
    echo "Removed OttrTerm from $PREFIX"
    exit 0
fi

if [[ ! -f "$BIN_SRC" ]]; then
    echo "Cannot find $BIN_SRC. Run 'cargo build --release' first." >&2
    exit 1
fi

install -Dm755 "$BIN_SRC" "$BIN_DIR/$BIN_NAME"

# Every size the icon set provides, plus the scalable SVG.
(cd "$ICONS_SRC" && find . -path "*/apps/$BIN_NAME.*" -type f) | while read -r icon; do
    install -Dm644 "$ICONS_SRC/$icon" "$ICONS_DIR/$icon"
done

# Point Exec at the installed binary: menus don't always search ~/.local/bin.
mkdir -p "$APPS_DIR"
sed "s|^Exec=.*|Exec=$BIN_DIR/$BIN_NAME|" "$DESKTOP_SRC" > "$APPS_DIR/$APP_ID.desktop"
chmod 644 "$APPS_DIR/$APP_ID.desktop"

refresh_caches
echo "Installed OttrTerm to $PREFIX"
echo "It is in your applications menu; you may need to log out and back in for the icon to appear."

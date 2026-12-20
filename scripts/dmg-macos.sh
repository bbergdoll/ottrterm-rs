#!/usr/bin/env bash
# Package OttrTerm.app as a disk image that opens to a window with the app, an
# arrow and a shortcut to Applications to drag it onto, and sign the image.
#
#   scripts/dmg-macos.sh target/release/bundle/OttrTerm.app dist/OttrTerm.dmg
#   SIGN_IDENTITY="Developer ID Application: ..." scripts/dmg-macos.sh APP OUT.dmg
#
# Without SIGN_IDENTITY the image is left unsigned. Notarize and staple the app
# first, so the copy in Applications also opens without a network connection, then
# notarize the image with scripts/notarize-macos.sh OUT.dmg PROFILE.
#
# The window layout is written by dmgbuild (scripts/dmg-requirements.txt), which
# needs Python 3.11 or newer: `brew install python`, or set PYTHON to one.
# The background is assets/dmg/background.svg; see that file to change it.
set -euo pipefail

if [[ $# -ne 2 || ! -d "$1" ]]; then
    echo "usage: $0 path/to/OttrTerm.app OUT.dmg" >&2
    exit 2
fi
app="$1"
out="$2"
name=$(basename "$app" .app)
root="$(cd "$(dirname "$0")/.." && pwd)"

python=""
# macOS's own python3 is too old, so also look where Homebrew installs one.
for candidate in ${PYTHON:-} python3 /opt/homebrew/bin/python3 /usr/local/bin/python3; do
    if command -v "$candidate" >/dev/null 2>&1 &&
        "$candidate" -c 'import sys; sys.exit(sys.version_info < (3, 11))' 2>/dev/null; then
        python=$(command -v "$candidate")
        break
    fi
done
if [[ -z "$python" ]]; then
    echo "error: dmgbuild needs Python 3.11 or newer. Install it with: brew install python" >&2
    exit 1
fi

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

echo "Installing dmgbuild with $python ($("$python" --version))"
"$python" -m venv "$tmp/venv"
"$tmp/venv/bin/python" -m pip install --quiet --disable-pip-version-check \
    --require-hashes --only-binary :all: -r "$root/scripts/dmg-requirements.txt"

# One .tiff with both sizes, so the background is sharp on Retina screens.
tiffutil -cathidpicheck "$root/assets/dmg/background.png" \
    "$root/assets/dmg/background@2x.png" -out "$tmp/background.tiff"

rm -f "$out"
"$tmp/venv/bin/python" -m dmgbuild -s "$root/scripts/dmg-settings.py" \
    -D app="$app" -D background="$tmp/background.tiff" \
    -D icon="$root/assets/app-icons/macos/ottrterm-rs.icns" \
    "$name" "$out"

if [[ -n "${SIGN_IDENTITY:-}" ]]; then
    echo "Signing $out with: $SIGN_IDENTITY"
    codesign --force --timestamp --sign "$SIGN_IDENTITY" "$out"
    codesign --verify --strict --verbose=2 "$out"
fi
hdiutil verify "$out"
echo "Built $out"

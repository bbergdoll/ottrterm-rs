#!/usr/bin/env bash
# Builds OttrTerm.app and code-signs it.
#
#   scripts/bundle-macos.sh                 # sign with the first code-signing identity
#   SIGN_IDENTITY="Developer ID Application: ..." scripts/bundle-macos.sh
#   SIGN_IDENTITY=- scripts/bundle-macos.sh # ad-hoc signature (runs on this Mac only)
#
# Output: target/release/bundle/OttrTerm.app
set -euo pipefail

cd "$(dirname "$0")/.."

APP_NAME="OttrTerm"
BUNDLE_ID="dev.OttrTerm.OttrTerm"
BIN_NAME="ottrterm-rs"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n1)"

cargo build --release

APP="target/release/bundle/$APP_NAME.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "target/release/$BIN_NAME" "$APP/Contents/MacOS/$BIN_NAME"

ICON_KEY=""
if [[ -f assets/app-icons/macos/ottrterm-rs.icns ]]; then
    cp assets/app-icons/macos/ottrterm-rs.icns "$APP/Contents/Resources/AppIcon.icns"
    ICON_KEY="<key>CFBundleIconFile</key><string>AppIcon</string>"
fi

cat > "$APP/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key><string>$APP_NAME</string>
    <key>CFBundleDisplayName</key><string>$APP_NAME</string>
    <key>CFBundleIdentifier</key><string>$BUNDLE_ID</string>
    <key>CFBundleExecutable</key><string>$BIN_NAME</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>$VERSION</string>
    <key>CFBundleVersion</key><string>$VERSION</string>
    <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
    <key>LSMinimumSystemVersion</key><string>11.0</string>
    <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
    <key>NSHighResolutionCapable</key><true/>
    <key>NSHumanReadableCopyright</key><string>Copyright © Brant Bergdoll. MIT License.</string>
    $ICON_KEY
</dict>
</plist>
EOF

if [[ -z "${SIGN_IDENTITY:-}" ]]; then
    SIGN_IDENTITY="$(security find-identity -v -p codesigning | sed -n 's/^ *1) [0-9A-F]* "\(.*\)"$/\1/p')"
    SIGN_IDENTITY="${SIGN_IDENTITY:--}"
fi

SIGN_ARGS=(--force --sign "$SIGN_IDENTITY")
if [[ "$SIGN_IDENTITY" != "-" ]]; then
    # Hardened runtime + secure timestamp; both are required for notarization.
    SIGN_ARGS+=(--options runtime --timestamp)
fi

echo "Signing with: $SIGN_IDENTITY"
codesign "${SIGN_ARGS[@]}" "$APP"
codesign --verify --strict --verbose=2 "$APP"

echo "Built $APP"

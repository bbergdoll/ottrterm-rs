#!/usr/bin/env bash
# Notarize a signed OttrTerm.app or disk image with Apple and staple the ticket, so
# it opens on other Macs without Gatekeeper warnings.
#
#   SIGN_IDENTITY="Developer ID Application: ..." scripts/bundle-macos.sh
#   scripts/notarize-macos.sh target/release/bundle/OttrTerm.app PROFILE
#   scripts/notarize-macos.sh dist/OttrTerm.dmg PROFILE
#
# PROFILE is a name saved with `xcrun notarytool store-credentials PROFILE`.
set -euo pipefail

if [[ $# -ne 2 || ! ( -d "$1" || "$1" == *.dmg && -f "$1" ) ]]; then
    echo "usage: $0 path/to/OttrTerm.app|path/to/OttrTerm.dmg PROFILE" >&2
    exit 2
fi
app="$1"
profile="$2"

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
if [[ "$app" == *.dmg ]]; then
    # A disk image is submitted as it is.
    upload="$app"
else
    # An app has to be zipped to be sent.
    upload="$tmp/notarize.zip"
    ditto -c -k --keepParent "$app" "$upload"
fi

echo "Submitting to Apple's notary service (this usually takes a few minutes)..."
xcrun notarytool submit "$upload" --keychain-profile "$profile" --wait \
    --output-format json | tee "$tmp/result.json"
if ! grep -q '"status" *: *"Accepted"' "$tmp/result.json"; then
    id=$(sed -n 's/.*"id" *: *"\([^"]*\)".*/\1/p' "$tmp/result.json" | head -n 1)
    echo "error: notarization was not accepted." >&2
    if [[ -n "$id" ]]; then
        xcrun notarytool log "$id" --keychain-profile "$profile" >&2 || true
    fi
    exit 1
fi

xcrun stapler staple "$app"
# What Gatekeeper will decide on another Mac.
if [[ "$app" == *.dmg ]]; then
    spctl --assess --type open --context context:primary-signature --verbose=2 "$app"
else
    spctl --assess --type execute --verbose=2 "$app"
fi

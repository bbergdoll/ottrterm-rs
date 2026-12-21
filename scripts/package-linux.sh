#!/usr/bin/env bash
# Package target/release/ottrterm-rs as a .deb and an .rpm, and check both.
#
#   scripts/package-linux.sh OUT    writes OUT.deb and OUT.rpm
#
# Run on Debian or Ubuntu x64, after `cargo build --release`. What goes in the packages
# is set in Cargo.toml. Needs dpkg-dev and rpm, whose scanners find the libraries the
# program links to, and the two Cargo tools:
#
#   scripts/ci/install-linux-deps.sh rpm
#   scripts/package-linux.sh --install-tools
set -euo pipefail

if [[ "${1:-}" == "--install-tools" ]]; then
    exec cargo install --locked cargo-deb@3.8.0 cargo-generate-rpm@0.21.1
fi

out="${1:?usage: $0 OUT | --install-tools}"
mkdir -p "$(dirname "$out")"
out="$(cd "$(dirname "$out")" && pwd)/$(basename "$out")"
cd "$(dirname "$0")/.."

# The program is packaged as it is, so every Linux download has the same one.
cargo deb --no-build --no-strip --output "$out.deb"
# Named, because without rpm's scanner the tool would quietly use a cruder one.
cargo generate-rpm --auto-req find-requires --output "$out.rpm"

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
{
    echo /usr/bin/ottrterm-rs
    echo /usr/share/applications/dev.ottrterm.OttrTerm.desktop
    echo /usr/share/doc/ottrterm-rs/README.md
    (cd assets/app-icons/linux && find hicolor -type f) | sed 's|^|/usr/share/icons/|'
} > "$tmp/both"
check() { # NAME LICENSE, with the package's files on standard input
    sort > "$tmp/files"
    { cat "$tmp/both"; echo "$2"; } | sort > "$tmp/expected"
    if ! diff -u "$tmp/expected" "$tmp/files"; then
        echo "::error::$1 does not contain the files it should." >&2
        exit 1
    fi
}
dpkg-deb --fsys-tarfile "$out.deb" | tar -t | sed -n '/[^/]$/s|^\./|/|p' |
    check "The .deb" /usr/share/doc/ottrterm-rs/copyright
rpm -qpl "$out.rpm" | check "The .rpm" /usr/share/licenses/ottrterm-rs/LICENSE

# cargo-deb only warns when it can't scan the program, and leaves the libraries out.
if ! dpkg-deb --field "$out.deb" Depends | grep -q 'libc6 '; then
    echo "::error::The .deb does not depend on the libraries the program links to." >&2
    exit 1
fi

echo "== $(basename "$out").deb"
dpkg-deb --info "$out.deb"
# Changes nothing, and fails if this system can't provide what the package depends on.
apt-get install --simulate --no-install-recommends "$out.deb"
echo "== $(basename "$out").rpm"
rpm -qpi "$out.rpm"
rpm -qp --requires "$out.rpm"

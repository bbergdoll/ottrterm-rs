#!/usr/bin/env bash
# Keep the build machine's folders, and so its user name, out of the binaries.
#
#   strip-build-paths.sh flags [--persistent]  set up the CI steps that follow
#   strip-build-paths.sh check FILE            fail if FILE names this machine's home folder
#
# Run `flags` after Rust is installed and before anything is compiled.
#
# --persistent keeps compiled dependencies in a build folder that outlives the run,
# so the next run on this runner only rebuilds what changed. The finished program
# still goes to target/.
set -euo pipefail

case "${1:-}" in
flags)
    persistent=false
    if [[ "${2:-}" == "--persistent" ]]; then persistent=true; fi
    cargo="${CARGO_HOME:-$HOME/.cargo}"
    rustup="${RUSTUP_HOME:-$HOME/.rustup}"
    source="$PWD"
    source_as=/ottrterm-rs
    if $persistent; then
        # The runner checks out into a new folder on every run, inside one work
        # folder. Any change to RUSTFLAGS makes Cargo rebuild everything, so remap
        # that work folder, which stays the same, instead of the checkout.
        source=$(dirname "$(dirname "$PWD")")
        source_as=/ci
        build="$source/ottrterm-rs-build"
        # Apple's shader compiler records its folder and ignores RUSTFLAGS (see
        # below), so on macOS the folder must not name the user.
        if [[ "${RUNNER_OS:-}" == "macOS" ]]; then build=/Users/Shared/ottrterm-rs-build; fi
        # Start over when the compiler changes, since nothing old can be reused,
        # and when the folder grows past 20 GB from old versions of dependencies.
        rustc_version=$(rustc -vV)
        if [[ -d "$build" ]]; then
            if [[ "$(cat "$build.rustc" 2>/dev/null)" != "$rustc_version" ]]; then
                echo "Rust changed; emptying $build"
                rm -rf "$build"
            elif (( $(du -sk "$build" | cut -f1) > 20 * 1024 * 1024 )); then
                echo "$build is over 20 GB; emptying it"
                rm -rf "$build"
            fi
        fi
        mkdir -p "$build"
        chmod 700 "$build"
        printf '%s\n' "$rustc_version" > "$build.rustc"
    fi
    if [[ "${RUNNER_OS:-}" == "Windows" ]]; then
        # rustc sees C:\... paths, while Git Bash shows /c/...
        cargo=$(cygpath -w "$cargo")
        rustup=$(cygpath -w "$rustup")
        source=$(cygpath -w "$source")
        if $persistent; then build=$(cygpath -w "$build"); fi
    fi
    # The last match wins, so the source folder comes last.
    flags="--remap-path-prefix=$rustup=/rustup --remap-path-prefix=$cargo=/cargo"
    flags+=" --remap-path-prefix=$source=$source_as"
    if [[ "${RUNNER_OS:-}" == "Windows" ]]; then
        # The linker also records where the .pdb file is.
        flags+=" -Clink-arg=/PDBALTPATH:%_PDB%"
    fi
    if $persistent; then
        echo "CARGO_BUILD_BUILD_DIR=$build" >> "$GITHUB_ENV"
        echo "CARGO_BUILD_BUILD_DIR=$build"
    elif [[ "${RUNNER_OS:-}" == "macOS" ]]; then
        # Apple's shader compiler records the folder it runs in, which gpui makes a
        # build folder, and has no RUSTFLAGS. So build in a folder with a neutral
        # name; the finished program still goes to target/. Start it empty, since
        # macOS deletes old files from /tmp one by one.
        build=/private/tmp/ottrterm-build
        rm -rf "$build"
        mkdir -m 700 "$build"
        echo "CARGO_BUILD_BUILD_DIR=$build" >> "$GITHUB_ENV"
    fi
    echo "RUSTFLAGS=$flags" >> "$GITHUB_ENV"
    echo "RUSTFLAGS=$flags"
    ;;
check)
    home="$HOME"
    if [[ "${RUNNER_OS:-}" == "Windows" ]]; then home=$(cygpath -w "$HOME"); fi
    # Also with forward slashes, which some Windows tools write.
    if LC_ALL=C grep -aoiF -e "$home" -e "${home//\\//}" "$2" | sort | uniq -c | grep .; then
        echo "::error::$2 contains paths from this machine. See scripts/ci/strip-build-paths.sh." >&2
        LC_ALL=C grep -aoiE "(/Users/|/home/|[A-Z]:[\\/]+Users[\\/]+)[A-Za-z0-9_.@/\\ -]{1,150}" "$2" | sort | uniq -c | sort -rn | head -20 >&2 || true
        exit 1
    fi
    echo "$2 contains no paths from this machine."
    ;;
*)
    echo "usage: $0 flags | check FILE" >&2
    exit 2
    ;;
esac

#!/usr/bin/env bash
# Print the absolute path of the directory that contains a
# `Chromium Embedded Framework.framework` suitable for AgentMux to
# load on macOS.
#
# Why this script exists
# ----------------------
# cef-rs's LibraryLoader resolves the framework relative to the host
# executable via `../Frameworks/Chromium Embedded Framework.framework/
# Chromium Embedded Framework` and `.canonicalize().unwrap()`s — so if
# the framework isn't on disk in the expected layout, the host panics
# the instant it starts. `task bundle:darwin` calls this script to
# locate a usable framework and then `ditto`s it into `dist/Frameworks/`.
#
# Resolution order
# ----------------
#   1. $AGENTMUX_CEF_RUNTIME_DIR_DARWIN — explicit override
#      (set when bundling a custom or patched framework).
#   2. The pinned runtime in scripts/cef-build/cef-runtime-pins.sh:
#        a. $HOME/cef-build/darwin/<arch>/, the cef-build standard layout,
#           if its framework embeds the pinned version (a local build of the
#           pin);
#        b. the cached download of the pinned release (fetched on first use)
#           under ${XDG_CACHE_HOME:-$HOME/.cache}/agentmux/cef-runtime/<tag>/.
#      A local tree whose version does NOT match the pin is not used: bundling
#      it against newer bindings makes the host die at launch.
#      Set AGENTMUX_CEF_ALLOW_LOCAL_BUILD=1 to use it anyway.
#
# The pin is an Apple silicon framework. On an Intel Mac there is nothing to
# download, so a local build there is used whatever its version, with a warning.
# cargo's target/ is not a source: the build takes its CEF headers from an SDK
# kit that carries no framework, so a framework found there is a leftover of an
# older CEF.
#
# Each candidate is validated by checking for
# `<candidate>/Chromium Embedded Framework.framework/Chromium Embedded Framework`.
#
# Testing
# -------
# scripts/resolve-cef-runtime-darwin.test.sh drives this script against fake
# trees and a fake release archive. It needs no CEF, no Mac and no network
# (AGENTMUX_CEF_SKIP_FETCH=1, AGENTMUX_CEF_RUNTIME_ARCHIVE, a temp cache, a
# temp pin file).
#
# Output
# ------
# stdout: absolute path of the chosen directory (the one that contains
#         the .framework — not the .framework itself).
# stderr: progress info + actionable errors.
# exit 0 on success, 1 if no candidate had the framework.
#
# Used by Taskfile.yml::bundle:darwin. See
# docs/specs/SPEC_MACOS_CEF_FRAMEWORK_BUNDLING_2026_05_28.md.

set -euo pipefail

REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
PINS_FILE="${AGENTMUX_CEF_PINS_FILE:-$REPO_ROOT/scripts/cef-build/cef-runtime-pins.sh}"
CACHE_ROOT="${AGENTMUX_CEF_RUNTIME_CACHE_DIR:-${XDG_CACHE_HOME:-$HOME/.cache}/agentmux/cef-runtime}"
FRAMEWORK="Chromium Embedded Framework.framework"
BINARY="Chromium Embedded Framework"

# `cef-build` names the arch as Rust does (`aarch64`), not as Apple does
# (`arm64`): the directory under ~/cef-build/darwin/ follows it.
case "$(uname -m)" in
    arm64)   ARCH="aarch64" ;;
    x86_64)  ARCH="x86_64"  ;;
    *) echo "❌ unsupported macOS arch: $(uname -m)" >&2; exit 1 ;;
esac

PIN_TAG=""
if [ -f "$PINS_FILE" ]; then
    # shellcheck source=/dev/null
    source "$PINS_FILE"
    PIN_TAG="${CEF_MACOS_RUNTIME_TAG:-}"
fi
PIN_VERSION=""
if [ -n "$PIN_TAG" ]; then
    PIN_VERSION="$(printf '%s' "$PIN_TAG" | sed -n 's/^cef-macos-arm64-\([0-9][0-9]*\.[0-9][0-9]*\.[0-9][0-9]*\(\.[0-9][0-9]*\)\{0,1\}\).*$/\1/p')"
fi
# Whether the pinned release is one this Mac can run.
PIN_FETCHABLE=0
case "$PIN_TAG" in
    cef-macos-arm64-*) if [ "$ARCH" = "aarch64" ]; then PIN_FETCHABLE=1; fi ;;
esac

TMP_DIR=""
cleanup() {
    if [ -n "$TMP_DIR" ] && [ -d "$TMP_DIR" ]; then
        rm -rf "$TMP_DIR"
    fi
    return 0
}
trap cleanup EXIT

say() {
    echo "[resolve-cef-runtime-darwin] $*" >&2
}

# `usable <dir>` — 0 when it holds a framework.
usable() {
    [ -f "$1/$FRAMEWORK/$BINARY" ]
}

# `has_pinned_version <dir>` — the framework embeds the pinned version.
has_pinned_version() {
    [ -n "$PIN_VERSION" ] && grep -a -q -F "$PIN_VERSION" "$1/$FRAMEWORK/$BINARY" 2>/dev/null
}

# `use_dir <dir> <why>` — print the path on stdout, the reason on stderr.
use_dir() {
    say "using $2: $1"
    printf '%s\n' "$1"
    exit 0
}

# --- 1. Explicit override. A set value that does not work is an error: falling
#     through would bundle another runtime than the one asked for.
if [ -n "${AGENTMUX_CEF_RUNTIME_DIR_DARWIN:-}" ]; then
    if usable "$AGENTMUX_CEF_RUNTIME_DIR_DARWIN"; then
        use_dir "$AGENTMUX_CEF_RUNTIME_DIR_DARWIN" "AGENTMUX_CEF_RUNTIME_DIR_DARWIN"
    fi
    echo "❌ AGENTMUX_CEF_RUNTIME_DIR_DARWIN is set but the framework is missing:" >&2
    echo "   expected: $AGENTMUX_CEF_RUNTIME_DIR_DARWIN/$FRAMEWORK/$BINARY" >&2
    exit 1
fi

# --- 2a. A local ~/cef-build tree, when it is the pinned version.
LOCAL_DIR="$HOME/cef-build/darwin/$ARCH"
if usable "$LOCAL_DIR"; then
    if has_pinned_version "$LOCAL_DIR"; then
        use_dir "$LOCAL_DIR" "the local build (matches pin $PIN_VERSION)"
    fi
    if [ -z "$PIN_VERSION" ]; then
        use_dir "$LOCAL_DIR" "the local build (no pin to check against)"
    fi
    if [ "$PIN_FETCHABLE" != "1" ] || [ "${AGENTMUX_CEF_ALLOW_LOCAL_BUILD:-0}" = "1" ]; then
        echo "WARNING: the framework at $LOCAL_DIR is not the pinned CEF $PIN_VERSION." >&2
        echo "         If it is older than the bindings, the host will not start." >&2
        use_dir "$LOCAL_DIR" "the local build (not the pinned version)"
    fi
    say "the local build at $LOCAL_DIR is not the pinned CEF $PIN_VERSION; not using it"
fi

# --- 2b. The pinned runtime, downloaded once into a cache keyed by its tag.
fetch_pin() {
    local dest="$CACHE_ROOT/$PIN_TAG" archive="${AGENTMUX_CEF_RUNTIME_ARCHIVE:-}"
    if [ -z "$archive" ] && [ "${AGENTMUX_CEF_SKIP_FETCH:-0}" = "1" ]; then
        return 1
    fi
    # Unpacked inside the cache, so the final move stays on one filesystem.
    mkdir -p "$CACHE_ROOT"
    TMP_DIR="$(mktemp -d "$CACHE_ROOT/.fetch.XXXXXX")"
    if [ -z "$archive" ]; then
        archive="$TMP_DIR/runtime.tar.gz"
        local url="https://github.com/agentmuxai/cef/releases/download/$PIN_TAG/$PIN_TAG.tar.gz"
        say "downloading pinned runtime $PIN_TAG"
        if ! curl --proto '=https' --tlsv1.2 --retry 3 --location --silent --show-error --fail \
            --output "$archive" "$url"; then
            say "download failed: $url"
            return 1
        fi
    fi
    bash "$REPO_ROOT/scripts/cef-build/verify-runtime-archive.sh" "$archive" "$PIN_TAG" "$PINS_FILE" >&2 || return 1
    mkdir -p "$TMP_DIR/unpacked"
    if ! tar -xzf "$archive" -C "$TMP_DIR/unpacked"; then
        say "ERROR: could not unpack $archive"
        return 1
    fi
    local fw src
    fw="$(find "$TMP_DIR/unpacked" -maxdepth 3 -type d -name "$FRAMEWORK" | head -n 1)"
    if [ -z "$fw" ]; then
        say "ERROR: no $FRAMEWORK inside the $PIN_TAG archive"
        return 1
    fi
    src="$(dirname "$fw")"
    if ! has_pinned_version "$src"; then
        say "ERROR: the framework in $PIN_TAG does not embed pinned version ${PIN_VERSION:-unknown}"
        return 1
    fi
    rm -rf "$dest"
    mkdir -p "$dest"
    # A rename: the framework's Versions/ symlinks stay as the archive made them.
    mv "$fw" "$dest/"
}

if [ "$PIN_FETCHABLE" = "1" ]; then
    CACHED="$CACHE_ROOT/$PIN_TAG"
    if usable "$CACHED" && has_pinned_version "$CACHED"; then
        use_dir "$CACHED" "pinned runtime $PIN_TAG (cached)"
    fi
    if fetch_pin; then
        use_dir "$CACHED" "pinned runtime $PIN_TAG"
    fi
    say "could not obtain pinned runtime $PIN_TAG"
fi

echo "❌ No usable Chromium Embedded Framework.framework:" >&2
echo "   1. \$AGENTMUX_CEF_RUNTIME_DIR_DARWIN (unset)" >&2
echo "   2. $LOCAL_DIR (absent, or not the pinned version)" >&2
echo "   3. pinned runtime ${PIN_TAG:-no pin in $PINS_FILE} (cache: $CACHE_ROOT)" >&2
echo "" >&2
echo "   Allow the download from github.com, or set AGENTMUX_CEF_RUNTIME_DIR_DARWIN" >&2
echo "   to a directory containing the framework" >&2
echo "   (docs/cef-build/build-patched-framework-macos.md)." >&2
exit 1

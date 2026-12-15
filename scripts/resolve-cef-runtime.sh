#!/usr/bin/env bash
# Print the absolute path of the directory that holds libcef.so + the CEF
# runtime files (paks, snapshot data, GL libs, locales, etc.) that the
# AgentMux build pipeline should bundle.
#
# Why this script exists
# ----------------------
# Linux AgentMux needs a libcef.so built from `agentmux/7680-drag-rightclick-and-transparency`
# (a5af/cef fork) — it adds `CefWindow::BeginWindowDrag()` which AgentMux PR #663 calls
# via raw FFI for left-click window drag on Wayland. The cef-dll-sys cargo cache holds
# the upstream prebuilt libcef.so, which lacks that slot — when bundled, runtime falls
# back to no-op (drag silently broken). We need a way to inject the patched libcef.so
# into `task bundle:linux` without forking cef-dll-sys.
#
# Resolution order
# ----------------
#   1. $AGENTMUX_CEF_RUNTIME_DIR — explicit override (when set + non-empty + readable).
#   2. The pinned runtime in scripts/cef-build/cef-runtime-pins.sh:
#        a. $HOME/cef-build/chromium_git/chromium/src/out/Release_GN_x64, if its
#           libcef.so embeds the pinned version (a local build of the pin);
#        b. the cached download of the pinned release (fetched on first use)
#           under ${XDG_CACHE_HOME:-$HOME/.cache}/agentmux/cef-runtime/<tag>/.
#      A local ~/cef-build tree whose version does NOT match the pin is not a
#      candidate: it is how `task dev` used to bundle a stale CEF and die at
#      launch with "Request for unsupported CEF API version" (#50232).
#      Set AGENTMUX_CEF_ALLOW_LOCAL_BUILD=1 to use it anyway.
#   3. Cargo cef-dll-sys cache: the first match of
#      <repo>/target/{debug,release}/build/cef-dll-sys-*/out/cef_linux_x86_64.
#      This is the upstream prebuilt fallback (no BeginWindowDrag patch); its
#      version is checked by major against the pin, but its provenance warns.
#
# Each candidate is validated by checking for libcef.so + icudtl.dat (necessary
# minimum for a usable CEF runtime). The pin is checked against the Chromium
# version string embedded in libcef.so, the same technique
# scripts/verify-angle-libs.sh uses for binary inspection.
#
# Testing
# -------
# scripts/resolve-cef-runtime.test.sh drives this script against fake trees:
# a local one matching the pin, a mismatched one, and none. It needs no CEF and
# no network (AGENTMUX_CEF_SKIP_FETCH=1, a temp cache, a temp pin file).
#
# Output
# ------
# stdout: absolute path of the chosen directory.
# stderr: which runtime was chosen and why, plus warnings/actionable errors.
# exit 0 on success, 1 if no candidate had libcef.so + icudtl.dat.
#
# Used by Taskfile.yml::bundle:linux. See docs/specs/patched-libcef-bundling-2026-05-08.md
# for the original design.

set -euo pipefail

REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
PINS_FILE="${AGENTMUX_CEF_PINS_FILE:-$REPO_ROOT/scripts/cef-build/cef-runtime-pins.sh}"
CACHE_ROOT="${AGENTMUX_CEF_RUNTIME_CACHE_DIR:-${XDG_CACHE_HOME:-$HOME/.cache}/agentmux/cef-runtime}"
CEF_BUILD_DIR="$HOME/cef-build/chromium_git/chromium/src/out/Release_GN_x64"

# The release the CI builds fetch. A local tree is only "the pinned runtime"
# when its embedded version is this; a cache dir is keyed by the tag, so a pin
# bump can never reuse the old runtime.
PIN_TAG=""
PIN_SHA=""
if [ -f "$PINS_FILE" ]; then
    # shellcheck source=/dev/null
    source "$PINS_FILE"
    PIN_TAG="${CEF_LINUX_RUNTIME_TAG:-}"
    PIN_SHA="${CEF_LINUX_RUNTIME_SHA256:-}"
fi
PIN_VERSION=""
if [ -n "$PIN_TAG" ]; then
    PIN_VERSION="$(printf '%s' "$PIN_TAG" | sed -n 's/^cef-linux-x86_64-\([0-9][0-9]*\.[0-9][0-9]*\.[0-9][0-9]*\(\.[0-9][0-9]*\)\?\).*$/\1/p')"
fi
PIN_MAJOR="${PIN_VERSION%%.*}"

TMP_DIR=""
FETCHED_PIN_DIR=""
cleanup() {
    if [ -n "$TMP_DIR" ] && [ -d "$TMP_DIR" ]; then
        rm -rf "$TMP_DIR"
    fi
    return 0
}
trap cleanup EXIT

say() {
    echo "resolve-cef-runtime: $*" >&2
}

# `usable <dir>` — 0 when it holds the minimum files.
usable() {
    [ -f "$1/libcef.so" ] && [ -f "$1/icudtl.dat" ]
}

# `runtime_version <dir>` — the full Chromium version embedded in libcef.so
# (e.g. 156.0.8078.129). The pin tag carries the same four-component version.
runtime_version() {
    grep -a -o -E '[1-9][0-9]{2}\.[0-9]+\.[0-9]+\.[0-9]+' "$1/libcef.so" 2>/dev/null | head -1 || true
}

# `has_pinned_version <dir>` — the exact pinned version is embedded.
has_pinned_version() {
    [ -n "$PIN_VERSION" ] && grep -a -q -F "$PIN_VERSION" "$1/libcef.so" 2>/dev/null
}

# Diagnostics for a usable directory. `cargo-cache` is the real alarm: that
# prebuilt never carries AgentMux's BeginWindowDrag patch, regardless of size.
# A local/override tree over 1 GB is an unstripped build, which is normal.
describe_dir() {
    local dir="$1" kind="$2"
    if [ "$kind" = "cargo-cache" ]; then
        echo "WARNING: resolved libcef.so to the cef-dll-sys cargo cache at $dir." >&2
        echo "         This is the upstream prebuilt CEF — it lacks AgentMux's BeginWindowDrag" >&2
        echo "         patch, so left-click window drag will silently no-op. Build the patched" >&2
        echo "         libcef (docs/cef-build/build-patched-libcef.md) or let this script fetch" >&2
        echo "         the pinned runtime." >&2
    else
        local size_bytes
        size_bytes=$(stat -c %s "$dir/libcef.so" 2>/dev/null || stat -f %z "$dir/libcef.so" 2>/dev/null || echo 0)
        if [ "$size_bytes" -gt 1073741824 ]; then
            local size_mb=$((size_bytes / 1024 / 1024))
            echo "INFO: libcef.so at $dir is ${size_mb} MB — an unstripped build; the AppImage" >&2
            echo "      packager strips it to ~260 MB at bundle time (expected, not a problem)." >&2
        fi
    fi
}

# `use_dir <dir> <kind> <why>` — print the path on stdout and the reason on
# stderr, then exit 0.
use_dir() {
    describe_dir "$1" "$2"
    say "using $3"
    printf '%s\n' "$1"
    exit 0
}

# --- 1. Explicit override. STRICT: if the env var is set, we trust the operator
#     knew what they wanted. A typo or missing file is a hard error — do NOT
#     silently fall through to another runtime, because in CI / release
#     packaging the env var is the only signal that the patched libcef should
#     be used. (Codex P2 on PR #743.)
if [ -n "${AGENTMUX_CEF_RUNTIME_DIR:-}" ]; then
    if usable "$AGENTMUX_CEF_RUNTIME_DIR"; then
        use_dir "$AGENTMUX_CEF_RUNTIME_DIR" override \
            "AGENTMUX_CEF_RUNTIME_DIR (explicit override, version $(runtime_version "$AGENTMUX_CEF_RUNTIME_DIR" || echo unknown))"
    fi
    echo "ERROR: AGENTMUX_CEF_RUNTIME_DIR=$AGENTMUX_CEF_RUNTIME_DIR" >&2
    echo "       is set but does not contain libcef.so + icudtl.dat." >&2
    echo "       Treating an explicit override as a hard requirement so a typo" >&2
    echo "       in CI / release packaging doesn't silently regress to another" >&2
    echo "       runtime. Fix the path or unset the env var to use the pin." >&2
    exit 1
fi

# --- 2a. A local ~/cef-build tree, only when it is the pinned version (or the
#      operator explicitly allows it). This is the guard that keeps a stale
#      local tree from being bundled against a newer pinned CEF.
LOCAL_USABLE=0
LOCAL_VERSION=""
if usable "$CEF_BUILD_DIR"; then
    LOCAL_USABLE=1
    LOCAL_VERSION="$(runtime_version "$CEF_BUILD_DIR")"
    if has_pinned_version "$CEF_BUILD_DIR"; then
        use_dir "$CEF_BUILD_DIR" cef-build "local build at $CEF_BUILD_DIR (matches pin ${PIN_VERSION:-unknown})"
    fi
    if [ -z "$PIN_VERSION" ]; then
        # No pin to compare against: a local build is the only candidate, so
        # keep the historical behaviour rather than refuse everything.
        use_dir "$CEF_BUILD_DIR" cef-build "local build at $CEF_BUILD_DIR (no pin to check against)"
    fi
    if [ "${AGENTMUX_CEF_ALLOW_LOCAL_BUILD:-0}" = "1" ]; then
        echo "WARNING: AGENTMUX_CEF_ALLOW_LOCAL_BUILD=1 uses $CEF_BUILD_DIR" >&2
        echo "         (version ${LOCAL_VERSION:-unknown}) although this checkout pins ${PIN_VERSION:-unknown}." >&2
        use_dir "$CEF_BUILD_DIR" cef-build "local build at $CEF_BUILD_DIR (allowed by AGENTMUX_CEF_ALLOW_LOCAL_BUILD)"
    fi
    say "local build at $CEF_BUILD_DIR is version ${LOCAL_VERSION:-unknown}, not pin ${PIN_VERSION:-unknown}; not using it"
fi

# --- 2b. The pinned runtime, downloaded once into a cache keyed by its tag.
use_cached_pin() {
    [ -n "$PIN_TAG" ] || return 1
    local dir="$CACHE_ROOT/$PIN_TAG"
    usable "$dir" || return 1
    has_pinned_version "$dir" || return 1
    printf '%s\n' "$dir"
}

# `fetch_pin` — populate the cache and set FETCHED_PIN_DIR. It is NOT called
# through command substitution: `TMP_DIR` must stay in this shell so the EXIT
# trap above removes the extraction directory on every path.
fetch_pin() {
    [ -n "$PIN_TAG" ] || return 1
    FETCHED_PIN_DIR=""
    local archive="${AGENTMUX_CEF_RUNTIME_ARCHIVE:-}"
    if [ -z "$archive" ]; then
        [ "${AGENTMUX_CEF_SKIP_FETCH:-0}" = "1" ] && return 1
        mkdir -p "$CACHE_ROOT"
        archive="$CACHE_ROOT/.$PIN_TAG.tar.gz.$$"
        local url="https://github.com/agentmuxai/cef/releases/download/$PIN_TAG/$PIN_TAG.tar.gz"
        say "downloading pinned runtime $PIN_TAG"
        if ! curl --proto '=https' --tlsv1.2 --retry 3 --location --silent --show-error --fail \
            --output "$archive" "$url"; then
            say "download failed: $url"
            rm -f "$archive"
            return 1
        fi
    elif [ ! -f "$archive" ]; then
        say "AGENTMUX_CEF_RUNTIME_ARCHIVE=$archive does not exist"
        return 1
    fi

    if [ -n "$PIN_SHA" ]; then
        local got
        got="$(sha256sum < "$archive" | cut -d' ' -f1)"
        if [ "$got" != "$PIN_SHA" ]; then
            say "ERROR: $PIN_TAG archive has sha256 $got, the pin says $PIN_SHA"
            [ -z "${AGENTMUX_CEF_RUNTIME_ARCHIVE:-}" ] && rm -f "$archive"
            return 1
        fi
    fi

    TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/agentmux-cef-runtime.XXXXXX")"
    if ! tar -xzf "$archive" -C "$TMP_DIR"; then
        say "ERROR: could not unpack $archive"
        return 1
    fi
    local lib src
    lib="$(find "$TMP_DIR" -name libcef.so -type f | head -1)"
    if [ -z "$lib" ]; then
        say "ERROR: no libcef.so inside the $PIN_TAG archive"
        return 1
    fi
    src="$(dirname "$lib")"
    if [ ! -f "$src/icudtl.dat" ]; then
        say "ERROR: $PIN_TAG archive has libcef.so but no icudtl.dat"
        return 1
    fi
    if ! has_pinned_version "$src"; then
        say "ERROR: the runtime in $PIN_TAG does not embed pinned version ${PIN_VERSION:-unknown}"
        return 1
    fi
    local dest="$CACHE_ROOT/$PIN_TAG"
    mkdir -p "$CACHE_ROOT"
    rm -rf "$dest"
    # /tmp and $HOME can be different filesystems; a plain mv fails there.
    if ! mv "$src" "$dest" 2>/dev/null; then
        mkdir -p "$dest"
        cp -R "$src/." "$dest/"
    fi
    [ -z "${AGENTMUX_CEF_RUNTIME_ARCHIVE:-}" ] && rm -f "$archive"
    FETCHED_PIN_DIR="$dest"
}

if [ -n "$PIN_TAG" ]; then
    if pinned_dir="$(use_cached_pin)"; then
        use_dir "$pinned_dir" pinned "pinned runtime $PIN_TAG (cached)"
    fi
    if fetch_pin; then
        use_dir "$FETCHED_PIN_DIR" pinned "pinned runtime $PIN_TAG"
    fi
    say "could not obtain pinned runtime $PIN_TAG"
fi

# --- 3. Cargo cef-dll-sys cache — the upstream prebuilt fallback. It is built
#      from the cef crate in Cargo.lock, so it matches the host's major by
#      construction; a stale copy from an older CEF major is skipped.
cargo_candidates=()
while IFS= read -r d; do
    cargo_candidates+=("$d")
done < <(find "${CARGO_TARGET_DIR:-$REPO_ROOT/target}" -maxdepth 6 -type d -name 'cef_linux_x86_64' 2>/dev/null)

for dir in "${cargo_candidates[@]}"; do
    usable "$dir" || continue
    if [ -n "$PIN_MAJOR" ]; then
        cargo_major="$(runtime_version "$dir")"
        cargo_major="${cargo_major%%.*}"
        if [ -n "$cargo_major" ] && [ "$cargo_major" != "$PIN_MAJOR" ]; then
            say "skipping $dir: CEF major $cargo_major, pin is $PIN_MAJOR"
            continue
        fi
    fi
    use_dir "$dir" cargo-cache "cef-dll-sys cargo cache at $dir"
done

# No candidate. The local-mismatch case gets the actionable message: it is the
# one that used to end as an opaque CEF API error at launch.
if [ "$LOCAL_USABLE" = "1" ]; then
    echo "ERROR: no usable CEF runtime. The local build at $CEF_BUILD_DIR is version" >&2
    echo "       ${LOCAL_VERSION:-unknown}, but this checkout pins ${PIN_VERSION:-unknown} ($PIN_TAG)." >&2
    echo "       Refusing to bundle a runtime the host will reject at launch with" >&2
    echo "       'Request for unsupported CEF API version'." >&2
    echo "       Let this script fetch the pin (network access to github.com), or set" >&2
    echo "       AGENTMUX_CEF_ALLOW_LOCAL_BUILD=1 to use the local tree anyway." >&2
else
    echo "ERROR: could not find libcef.so + icudtl.dat in any of these locations:" >&2
    echo "  - pinned runtime ${PIN_TAG:-no pin in $PINS_FILE} (cache: $CACHE_ROOT)" >&2
    echo "  - $CEF_BUILD_DIR" >&2
    for c in "${cargo_candidates[@]}"; do echo "  - $c" >&2; done
    echo "Fetch the pin (network access to github.com), build the patched libcef" >&2
    echo "(see docs/cef-build/build-patched-libcef.md), or run \`cargo build -p agentmux-cef\`" >&2
    echo "to populate the cef-dll-sys fallback cache." >&2
fi
exit 1
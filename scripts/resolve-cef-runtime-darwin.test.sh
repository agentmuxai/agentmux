#!/usr/bin/env bash
# resolve-cef-runtime-darwin.sh against fake trees and a fake release archive.
# No CEF, no Mac and no network: a stand-in `uname`, a temp HOME, cache and pins.
set -uo pipefail

SCRIPT="$(cd "$(dirname "$0")" && pwd)/resolve-cef-runtime-darwin.sh"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

PIN=160.0.8195.45
OLD=156.0.8078.129
TAG="cef-macos-arm64-$PIN-codecs-r1"
FW="Chromium Embedded Framework.framework"

# `framework <dir> <version>` — a framework whose binary embeds that version.
framework() {
    mkdir -p "$1/$FW"
    printf 'cef\0%s\0' "$2" > "$1/$FW/Chromium Embedded Framework"
}

mkdir -p "$TMP/bin"
printf '#!/bin/sh\necho "${FAKE_UNAME:-arm64}"\n' > "$TMP/bin/uname"
chmod +x "$TMP/bin/uname"

framework "$TMP/release" "$PIN"
tar -czf "$TMP/$TAG.tar.gz" -C "$TMP/release" "$FW"
SHA="$(sha256sum < "$TMP/$TAG.tar.gz" | cut -d' ' -f1)"
printf 'CEF_MACOS_RUNTIME_TAG="%s"\nCEF_MACOS_RUNTIME_SHA256="%s"\n' "$TAG" "$SHA" > "$TMP/pins.sh"

# A leftover of an older build in cargo's target/.
framework "$TMP/target/release/build/cef-dll-sys-abc/out/cef_macos_aarch64" "$OLD"

fails=0
# `check <name> <home> <want: a path part, or FAIL> [VAR=value...]`
check() {
    local name="$1" home="$2" want="$3" out code
    shift 3
    mkdir -p "$home"
    out="$(env -u AGENTMUX_CEF_RUNTIME_DIR_DARWIN -u AGENTMUX_CEF_ALLOW_LOCAL_BUILD \
        PATH="$TMP/bin:$PATH" HOME="$home" XDG_CACHE_HOME="$home/.cache" \
        CARGO_TARGET_DIR="$TMP/target" AGENTMUX_CEF_PINS_FILE="$TMP/pins.sh" \
        AGENTMUX_CEF_SKIP_FETCH=1 "$@" bash "$SCRIPT" 2>"$TMP/err")"
    code=$?
    if { [ "$want" = FAIL ] && [ "$code" != 0 ] && [ -z "$out" ]; } \
        || { [ "$want" != FAIL ] && [ "$code" = 0 ] && [[ "$out" == *"$want" ]]; }; then
        echo "PASS  $name"
    else
        echo "FAIL  $name (exit $code, printed '$out')"
        sed 's/^/        /' "$TMP/err"
        fails=$((fails + 1))
    fi
}

ARCHIVE="AGENTMUX_CEF_RUNTIME_ARCHIVE=$TMP/$TAG.tar.gz"

check "a clean checkout gets the pinned runtime" "$TMP/h1" "cef-runtime/$TAG" "$ARCHIVE"
check "the downloaded runtime is kept for the next run" "$TMP/h1" "cef-runtime/$TAG"

framework "$TMP/h2/cef-build/darwin/aarch64" "$OLD"
check "a local tree of an older CEF is passed over for the pin" "$TMP/h2" "cef-runtime/$TAG" "$ARCHIVE"

check "a framework left in cargo's target is never used" "$TMP/h3" FAIL

framework "$TMP/h4/cef-build/darwin/aarch64" "$PIN"
check "a local build of the pinned version is used" "$TMP/h4" "cef-build/darwin/aarch64"

printf 'CEF_MACOS_RUNTIME_TAG="%s"\nCEF_MACOS_RUNTIME_SHA256="%s"\n' "$TAG" 0000 > "$TMP/bad.sh"
check "an archive that is not the pinned one is refused" "$TMP/h5" FAIL "$ARCHIVE" AGENTMUX_CEF_PINS_FILE="$TMP/bad.sh"

if [ "$fails" != 0 ]; then
    echo "$fails failed"
    exit 1
fi
echo "all passed"

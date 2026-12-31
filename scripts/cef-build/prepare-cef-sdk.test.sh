#!/usr/bin/env bash
# prepare-cef-sdk.sh against a made-up SDK kit (CEF_SDK_FILE), so no network and no CEF.
set -uo pipefail

SCRIPT="$(cd "$(dirname "$0")" && pwd)/prepare-cef-sdk.sh"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

# `kit <name> <launcher...>` — a kit archive whose Release/ holds those launchers.
kit() {
    local top="$TMP/$1/$1"
    shift
    mkdir -p "$top/Release" "$top/include" "$top/cmake" "$top/libcef_dll"
    : > "$top/CMakeLists.txt"
    : > "$top/include/cef_api_versions.h"
    printf '#define CEF_VERSION "160.1.0+gabc+chromium-160.0.1.2"\n#define CEF_VERSION_MAJOR 160\n' > "$top/include/cef_version.h"
    : > "$top/cmake/x.cmake"
    : > "$top/libcef_dll/x.cc"
    local f
    for f in "$@"; do : > "$top/Release/$f"; done
    tar -czf "$TMP/${top##*/}.tar.gz" -C "${top%/*}" "${top##*/}"
}
kit whole bootstrap.exe bootstrapc.exe
kit nolauncher bootstrap.exe

printf 'CEF_SDK_TAG="t"\n' > "$TMP/pins.sh"
fails=0
ok() { echo "PASS  $1"; }
no() { echo "FAIL  $1"; fails=$((fails + 1)); }
run() { CEF_PINS_FILE="$TMP/pins.sh" CEF_SDK_FILE="$TMP/$1.tar.gz" bash "$SCRIPT" windows "$TMP/$2" >"$TMP/out" 2>&1; }

if ! run whole dest; then
    sed 's/^/        /' "$TMP/out"
    no "a kit with both launchers assembles"
else
    ok "a kit with both launchers assembles"
fi

# The bindings watch the directory: a second run with the same inputs must not write in it.
sleep 1
touch "$TMP/mark"
sleep 1
if run whole dest && [ -z "$(find "$TMP/dest" -newer "$TMP/mark")" ]; then
    ok "a second run with the same inputs touches nothing"
else
    no "a second run with the same inputs touches nothing"
fi

printf 'CEF_SDK_TAG="t2"\n' > "$TMP/pins.sh"
if run whole dest && [ -n "$(find "$TMP/dest" -newer "$TMP/mark")" ]; then
    ok "a changed pin assembles it again"
else
    no "a changed pin assembles it again"
fi

rm -f "$TMP/dest/bootstrapc.exe"
if run whole dest && [ -f "$TMP/dest/bootstrapc.exe" ]; then
    ok "a directory with a file gone is assembled again"
else
    no "a directory with a file gone is assembled again"
fi

if run nolauncher other; then no "a kit without a launcher is refused"; else ok "a kit without a launcher is refused"; fi

if [ "$fails" != 0 ]; then
    echo "$fails failed"
    exit 1
fi
echo "all passed"

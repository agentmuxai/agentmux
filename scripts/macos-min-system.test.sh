#!/usr/bin/env bash
# Copyright 2026, AgentMux Corp.
# SPDX-License-Identifier: Apache-2.0
#
# macos-min-system.test.sh: the macOS app's plists name the oldest system its Chromium runs on.
# `otool` is a stand-in, so these run on any host.
#
# Usage: bash scripts/macos-min-system.test.sh   (exit 0 = all pass)
set -uo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
SUT="$HERE/macos-min-system.sh"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
PASS=0; FAIL=0
ok() { PASS=$((PASS + 1)); }
bad() { FAIL=$((FAIL + 1)); echo "FAIL: $1"; }

mkdir -p "$TMP/bin"
printf '#!/bin/sh\ncat "$OTOOL_OUT"\n' >"$TMP/bin/otool"; chmod +x "$TMP/bin/otool"
export PATH="$TMP/bin:$PATH" OTOOL_OUT="$TMP/otool.out"
: >"$TMP/framework"

build_version() { printf 'Load command 9\n      cmd LC_BUILD_VERSION\n  cmdsize 32\n platform 1\n    minos %s\n      sdk 15.0\n' "$1"; }
version_min() { printf 'Load command 9\n      cmd LC_VERSION_MIN_MACOSX\n  cmdsize 16\n  version %s\n      sdk 10.15\n' "$1"; }
other() { printf 'Load command 10\n      cmd LC_SOURCE_VERSION\n  cmdsize 16\n  version 99.0\n'; }

# 1. The minimum is read from the binary's load commands, the newer of two architectures' when it has two.
reads() { # <wanted> <what>
  local got; got=$(bash "$SUT" "$TMP/framework" 2>&1)
  [ "$got" = "$1" ] && ok || bad "$2: got [$got], wanted $1"
}
{ build_version 13.0; other; } >"$OTOOL_OUT"; reads 13.0 "LC_BUILD_VERSION"
{ version_min 10.13; other; } >"$OTOOL_OUT"; reads 10.13 "LC_VERSION_MIN_MACOSX"
{ build_version 11.0; build_version 13.0; } >"$OTOOL_OUT"; reads 13.0 "two architectures"
other >"$OTOOL_OUT"
if bash "$SUT" "$TMP/framework" >/dev/null 2>&1; then bad "a binary with no minimum passed"; else ok; fi

# 2. --check: every plist in the app (its own and its helpers') must say at least the binary's minimum.
plist() { # <path> <version, or none>
  mkdir -p "$(dirname "$1")"
  { echo '<plist version="1.0"><dict>'
    [ "$2" = none ] || echo "    <key>LSMinimumSystemVersion</key><string>$2</string>"
    echo '</dict></plist>'; } >"$1"
}
APP="$TMP/A Mux.app"
app() { # <main> <tool helper> <cef helper>
  rm -rf "$APP"
  plist "$APP/Contents/Info.plist" "$1"
  plist "$APP/Contents/Helpers/Some Server.app/Contents/Info.plist" "$2"
  plist "$APP/Contents/Frameworks/Some Helper.app/Contents/Info.plist" "$3"
}
build_version 13.0 >"$OTOOL_OUT"
checks() { bash "$SUT" --check "$TMP/framework" "$APP" 2>&1; }
app 13.0 13.0 13.3
out=$(checks) && ok || bad "plists at or above the minimum failed: $out"
app 11.0 13.0 13.0
out=$(checks) && bad "the app's own plist at 11.0 passed" || ok
grep -q "Contents/Info.plist: 11.0" <<< "$out" && ok || bad "the failure did not name the app's plist: $out"
app 13.0 13.0 11.0
out=$(checks) && bad "a CEF helper's plist at 11.0 passed" || ok
grep -q "Some Helper.app" <<< "$out" && ok || bad "the failure did not name the helper: $out"
app 13.0 none 13.0
out=$(checks) && bad "a plist that says nothing passed" || ok
rm -f "$APP/Contents/Info.plist"
out=$(checks) && bad "an app with no Info.plist passed" || ok

# 3. The package script writes that minimum into all three plists it makes, and checks the app.
PKG="$HERE/package-macos.sh"
n=$(grep -c '<key>LSMinimumSystemVersion</key><string>${MIN_SYSTEM}</string>' "$PKG")
[ "$n" = 3 ] && ok || bad "package-macos.sh writes the minimum in $n plists, wanted 3"
grep -q '<key>LSMinimumSystemVersion</key><string>[0-9]' "$PKG" && bad "package-macos.sh still writes a fixed minimum" || ok
grep -q 'macos-min-system.sh --check' "$PKG" && ok || bad "package-macos.sh does not check the assembled app"

echo "macos-min-system.test.sh: $PASS passed, $FAIL failed"
[ "$FAIL" = 0 ]

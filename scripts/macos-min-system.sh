#!/usr/bin/env bash
# Copyright 2026, AgentMux Corp.
# SPDX-License-Identifier: Apache-2.0
#
# The oldest macOS an AgentMux.app can run on is the one its Chromium was built for. macOS goes by each
# plist's LSMinimumSystemVersion: one that says less lets the app start on a system where the framework
# can't load.
#
#   macos-min-system.sh <binary>                 print the binary's minimum system version
#   macos-min-system.sh --check <binary> <app>   fail unless every plist in the app says at least that
set -euo pipefail

minimum_of() { # <Mach-O binary>
    local min
    min="$(otool -l "$1" | awk '
        $1 == "cmd" { key = $2 == "LC_BUILD_VERSION" ? "minos" : $2 == "LC_VERSION_MIN_MACOSX" ? "version" : ""; next }
        key != "" && $1 == key { print $2; key = "" }' | sort -t. -k1,1n -k2,2n -k3,3n | tail -n 1)"
    [ -n "$min" ] || { echo "❌ no minimum system version in $1" >&2; return 1; }
    echo "$min"
}

older() { # <a> <b> -> 0 when a is an older system than b
    awk -v a="$1" -v b="$2" 'BEGIN { split(a, x, "."); split(b, y, ".")
        for (i = 1; i <= 3; i++) { if (x[i] + 0 < y[i] + 0) exit 0; if (x[i] + 0 > y[i] + 0) exit 1 }
        exit 1 }'
}

check() { # <binary> <app>
    local min plist says failed=0
    min="$(minimum_of "$1")"
    [ -f "$2/Contents/Info.plist" ] || { echo "❌ no Info.plist in $2" >&2; return 1; }
    for plist in "$2/Contents/Info.plist" "$2"/Contents/Helpers/*.app/Contents/Info.plist \
                 "$2"/Contents/Frameworks/*.app/Contents/Info.plist; do
        [ -f "$plist" ] || continue   # a pattern that matched nothing
        says="$(tr -d '\n' < "$plist" | sed -n 's|.*<key>LSMinimumSystemVersion</key>[[:space:]]*<string>\([0-9.]*\)</string>.*|\1|p')"
        if [ -z "$says" ] || older "$says" "$min"; then
            echo "❌ ${plist#"$2"/}: ${says:-nothing}, but the framework needs macOS $min" >&2
            failed=1
        fi
    done
    return "$failed"
}

if [ "${1:-}" = "--check" ]; then
    check "${2:?binary}" "${3:?app}"
else
    minimum_of "${1:?binary}"
fi

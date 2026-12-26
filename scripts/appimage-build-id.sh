#!/usr/bin/env bash
# Copyright 2026, AgentMux Corp.
# SPDX-License-Identifier: Apache-2.0
#
# appimage-build-id.sh <AppDir> [build label]
#
# Writes <AppDir>/usr/share/agentmux/BUILD_ID, the name AppRun unpacks the package
# under (linux-apprun.sh), and prints it: the build label (else the version) and a
# digest of every file and link in the AppDir. Two packages that differ in any of
# them unpack to two folders, even under one version number; the same content
# reuses one. Run it after the AppDir is complete.

set -euo pipefail

appdir="$1"
stamp="usr/share/agentmux/BUILD_ID"
name="${2:-}"
[ -n "$name" ] || name="$(cat "$appdir/usr/share/agentmux/VERSION")"
digest="$(
    cd "$appdir"
    {
        find . -type f ! -path "./$stamp" -print0 | LC_ALL=C sort -z | xargs -0 sha256sum
        find . -type l -printf '%p -> %l\n' | LC_ALL=C sort
    } | sha256sum | cut -c1-12
)"
id="$(printf '%s' "$name" | tr -c 'A-Za-z0-9._+-' '_')-$digest"
mkdir -p "$appdir/usr/share/agentmux"
printf '%s' "$id" > "$appdir/$stamp"
printf '%s\n' "$id"

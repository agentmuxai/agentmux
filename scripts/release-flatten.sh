#!/usr/bin/env bash
# Flatten a release's downloaded artifacts into the one folder the manifest is made from and the release is published from.
#
# Usage:  release-flatten.sh <artifacts directory> <output directory>
# Env:    MACOS_DMG_SHA256  the digest(s) build-macos.yml's publish job reported for the DMG it uploaded (space separated);
#                           empty when the macOS build did not run.
#
# The sign-release job and the publish job of release-core.yml both run this, so the file set the manifest covers is the file
# set that is published; the release rehearsal (release-rehearsal.yml) runs it over a finished build run's artifacts, so a change
# to what a build uploads is proved here before a release finds it.
#
# Each package file is taken from the artifact that makes it and no other (a build job runs the built commit's code and can upload
# an artifact of its own): scripts/release-collect-files.sh has the list (including the landing demo's
# agentmux-demo-<version>.tar.gz from landing-demo). A package file anywhere else stops the release.
# The macOS DMG is the one in the artifact named macos-dmg, which only build-macos.yml's publish job uploads, after it has checked
# the DMG's signature, its stapled ticket and its team. A .dmg in any other artifact is not taken: it stops the release instead.
# The install scripts are release assets too, so the signed manifest covers them: as agentmux-install.sh and
# agentmux-install.ps1 only (docs/specs/SPEC_ONE_COMMAND_INSTALL_ALL_PLATFORMS_2026_11_01.md).
#
# Exit: 0 flattened; 1 a package file in the wrong artifact, a DMG that is not the one reported, or bad arguments.
set -euo pipefail

SRC="${1:-}"
OUT="${2:-}"
[ -d "$SRC" ] && [ -n "$OUT" ] || { echo "usage: release-flatten.sh <artifacts directory> <output directory>" >&2; exit 1; }
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

mkdir -p "$OUT"
bash "$HERE/release-collect-files.sh" "$SRC" "$OUT"

if [ -n "$(find "$SRC" -type f -name '*.dmg' ! -path "$SRC/macos-dmg/*" -print -quit)" ]; then
    echo "::error::a .dmg came in an artifact other than macos-dmg"; exit 1
fi
# ...and it is the file the publish job reported the digest of (none reported when the macOS build did not run).
have=""
if [ -d "$SRC/macos-dmg" ]; then
    have="$(find "$SRC/macos-dmg" -type f -name '*.dmg' -print0 | xargs -0 -r node -e 'for (const f of process.argv.slice(1)) console.log(require("crypto").createHash("sha256").update(require("fs").readFileSync(f)).digest("hex"))' | sort | tr '\n' ' ')"
fi
if [ "$have" != "${MACOS_DMG_SHA256:+$MACOS_DMG_SHA256 }" ]; then
    echo "::error::the macOS DMG is not the one build-macos.yml published (digest reported: '${MACOS_DMG_SHA256:-none}')"; exit 1
fi
if [ -d "$SRC/macos-dmg" ]; then find "$SRC/macos-dmg" -type f -name "*.dmg" -exec cp {} "$OUT/" \; ; fi
for f in install.sh install.ps1; do if [ -f "$HERE/install/$f" ]; then cp "$HERE/install/$f" "$OUT/agentmux-$f"; fi; done
echo "--- Release artifacts ---"
ls -lh "$OUT/"

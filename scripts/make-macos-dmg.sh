#!/usr/bin/env bash
# Make the drag-to-install disk image from an AgentMux.app (unsigned image; signing and notarization are separate).
#
# Usage:  make-macos-dmg.sh <AgentMux.app> <output.dmg>
#
# The .app goes in as it is: signed and, for a release, already stapled (see scripts/notarize-macos.sh), so the
# ticket stapled to the app is inside the image. The image itself is signed and notarized by the caller after
# this, and the ticket for it is stapled last.
set -euo pipefail

APP="${1:-}"
DMG="${2:-}"
[ -d "$APP/Contents" ] || { echo "❌ dmg: not an .app: ${APP:-<none>}" >&2; exit 1; }
[ -n "$DMG" ] || { echo "usage: make-macos-dmg.sh <AgentMux.app> <output.dmg>" >&2; exit 1; }

# hdiutil fails now and then for a reason that is gone a few seconds later: a volume Finder or Spotlight still holds,
# a disk image the system has not finished with ("convert failed - Resource temporarily unavailable"). Each hdiutil
# step is tried up to three times, DMG_RETRY_SLEEP seconds apart; the last failure fails the script.
DMG_RETRY_SLEEP="${DMG_RETRY_SLEEP:-5}"
retry() {
    local what="$1" n=1
    shift
    until "$@"; do
        if [ "$n" -ge 3 ]; then
            echo "❌ dmg: $what failed $n times" >&2
            return 1
        fi
        echo "  ⚠ $what failed (try $n of 3); trying again in ${DMG_RETRY_SLEEP}s" >&2
        sleep "$DMG_RETRY_SLEEP"
        n=$((n + 1))
    done
}
# The read-write image is detached before it is converted. A detach that fails (the volume is still busy after the
# Finder layout) is tried again, and the last try is forced. What cannot be detached is the convert's to report: it
# fails, after its own tries, on an image that is still attached.
detach_rw() {
    local n
    for n in 1 2 3; do
        hdiutil detach "$RWMNT" >/dev/null && return 0
        echo "  ⚠ detach of $RWMNT failed (try $n of 3); trying again in ${DMG_RETRY_SLEEP}s" >&2
        sleep "$DMG_RETRY_SLEEP"
    done
    echo "  ⚠ detach of $RWMNT still failing; forcing it" >&2
    hdiutil detach -force "$RWMNT" >/dev/null
}
# `convert -o` does not overwrite: a file a failed try left is taken away first.
convert_to_dmg() {
    rm -f "$DMG"
    hdiutil convert "$RW" -format ULFO -o "$DMG"
}

echo "==> Creating DMG (icon-view drag-to-install layout)"
mkdir -p "$(dirname "$DMG")"
rm -f "$DMG"
DMG_VOL="AgentMux"
STAGE="$(mktemp -d)/dmg"; mkdir -p "$STAGE"
ditto "$APP" "$STAGE/AgentMux.app"
ln -s /Applications "$STAGE/Applications"
# Build a READ-WRITE DMG first so we can set the Finder window (icon view, the
# AgentMux app icon on the left + an /Applications drop-target on the right —
# the standard drag-to-install UX), then compress it read-only. Without this a
# plain DMG opens in whatever view Finder last used (list/column), showing the
# bundle as folders. Falls back to a plain DMG if Finder automation is
# unavailable (headless / no TCC grant).
RW="$(mktemp -u).dmg"
# Use APFS (not HFS+) for the intermediate read-write volume. macOS 26 Tahoe
# has a regression in HFS+ transparent file decompression (decmpfs, the `z`
# attribute that hdiutil applies automatically to compressible files like JS/HTML
# when building an HFS+ image). On the mounted HFS+ DMG, reading those files
# fails with ENOTTY / Input/output error — the IPC server sets Content-Length
# from file metadata but then can't stream the body, causing ERR_CONTENT_LENGTH_MISMATCH
# in CEF. APFS images get the same `z` attribute but their decompressor is
# unaffected on macOS 26, so switching here fixes the bug. APFS DMGs have been
# mountable since macOS 10.14 and we target 11+, so this is safe.
retry "hdiutil create" hdiutil create -volname "$DMG_VOL" -srcfolder "$STAGE" -ov -format UDRW -fs APFS "$RW" >/dev/null
RWMNT="$(hdiutil attach "$RW" -nobrowse -noautoopen 2>/dev/null | sed -n 's/.*\(\/Volumes\/.*\)/\1/p' | tail -1)"
if [ -n "$RWMNT" ]; then
    osascript >/dev/null 2>&1 <<OSA || echo "  ⚠ Finder layout skipped (automation unavailable) — DMG uses default view"
tell application "Finder"
    tell disk "$DMG_VOL"
        open
        set current view of container window to icon view
        set toolbar visible of container window to false
        set statusbar visible of container window to false
        set the bounds of container window to {300, 150, 880, 520}
        set vopts to the icon view options of container window
        set arrangement of vopts to not arranged
        set icon size of vopts to 128
        set position of item "AgentMux.app" of container window to {150, 195}
        set position of item "Applications" of container window to {430, 195}
        update without registering applications
        delay 1
        close
    end tell
end tell
OSA
    sync
    detach_rw || echo "  ⚠ $RWMNT could not be detached; the convert below reports it if it matters" >&2
fi
# ULFO (LZFSE) compression. Every page of the app read from a mounted DMG is
# decompressed on the way in: the first launch from a fresh mount, and the
# copy into /Applications. ULMO (LZMA) made that slow: on 0.59.20 (M2), reading
# the 309 MB Chromium framework from a fresh mount took 4.2 s with ULMO and
# 0.4 s with ULFO, and a cold launch from the mount 16.1 s vs 10.1 s. The cost
# is size: ULMO 170 MB, ULFO 223 MB (UDZO/zlib was ~248 MB). ULFO mounts on
# macOS 10.11+ (we target 11+).
# A try that failed may have left a part of the image: the script does not leave it where a caller looks for the DMG.
retry "hdiutil convert" convert_to_dmg >/dev/null || { rm -f "$DMG"; exit 1; }
rm -f "$RW"
rm -rf "$(dirname "$STAGE")"
echo "✓ DMG: $DMG"

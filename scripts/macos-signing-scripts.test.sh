#!/usr/bin/env bash
# macos-signing-scripts.test.sh — tests for the scripts the release's signing job runs on an app that came out of
# another job: unpack-macos-app.sh, sign-macos-app.sh, verify-srv-identity-darwin.sh, verify-app-identity-darwin.sh, notarize-macos.sh and
# make-macos-dmg.sh.
#
# Two rules, both because the app (and the zip it came in) is input from code that ran with no credentials, while
# these scripts run with them:
#   1. the unpack step refuses a zip that writes outside its folder, a second top-level item, a non-regular file and a
#      symlink that leaves the app;
#   2. none of the scripts starts anything that is in the app: they sign, notarize, staple and pack it, and read its
#      signature. The signing steps run here against an app whose every file is a program that leaves a mark when it
#      is started, with the tools (codesign, security, xcrun, hdiutil, ditto, osascript) replaced by stand-ins that
#      only record what they were asked: no mark may appear.
#
# Runs anywhere (the tools are stand-ins; the unpack tests need ditto and zipinfo and are skipped without them).
# Usage: bash scripts/macos-signing-scripts.test.sh    (exit 0 = all pass)

set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
pass=0; fail=0
ok()   { pass=$((pass+1)); printf '  PASS  %s\n' "$1"; }
bad()  { fail=$((fail+1)); printf '  FAIL  %s\n     -> %s\n' "$1" "${2:-}"; }
# A section that cannot run is a failure under CI: a skipped test must not look like a passed one.
skip() { if [ -n "${CI:-}" ]; then bad "$1" "skipped in CI"; else printf '  SKIP  %s\n' "$1"; fi; }

SCRIPTS=(unpack-macos-app.sh sign-macos-app.sh verify-srv-identity-darwin.sh verify-app-identity-darwin.sh notarize-macos.sh make-macos-dmg.sh)

# ── 1. The unpack step ────────────────────────────────────────────────────────
# ditto is macOS's. Where it is missing (the Linux CI runner) a stand-in writes and reads zips with python's zipfile,
# symlinks and modes included, so the same cases run: the refusals come before any extraction, and the cases that do
# extract (a good app, a symlink that leaves) exercise the script's checks of the unpacked tree.
if ! command -v ditto > /dev/null 2>&1 && command -v python3 > /dev/null 2>&1; then
    mkdir -p "$TMP/shim"
    cat > "$TMP/shim/ditto" <<'SHIM'
#!/usr/bin/env python3
import os, stat, sys, zipfile
a = [x for x in sys.argv[1:] if x not in ("--keepParent", "--sequesterRsrc", "-k")]
if a[0] == "-c":
    src, zp = a[1], a[2]
    with zipfile.ZipFile(zp, "w") as z:
        top = os.path.basename(src.rstrip("/"))
        for root, dirs, files in os.walk(src):
            for n in dirs + files:
                path = os.path.join(root, n)
                rel = os.path.join(top, os.path.relpath(path, src))
                st = os.lstat(path)
                zi = zipfile.ZipInfo(rel + ("/" if stat.S_ISDIR(st.st_mode) else ""))
                zi.external_attr = st.st_mode << 16
                data = os.readlink(path).encode() if stat.S_ISLNK(st.st_mode) else (b"" if stat.S_ISDIR(st.st_mode) else open(path, "rb").read())
                z.writestr(zi, data)
else:
    zp, dest = a[1], a[2]
    with zipfile.ZipFile(zp) as z:
        for info in z.infolist():
            path = os.path.join(dest, info.filename)
            mode = info.external_attr >> 16
            if info.filename.endswith("/"):
                os.makedirs(path, exist_ok=True)
            elif stat.S_ISLNK(mode):
                os.makedirs(os.path.dirname(path), exist_ok=True)
                os.symlink(z.read(info).decode(), path)
            else:
                os.makedirs(os.path.dirname(path), exist_ok=True)
                open(path, "wb").write(z.read(info))
SHIM
    chmod +x "$TMP/shim/ditto"
    export PATH="$TMP/shim:$PATH"
fi

if command -v ditto > /dev/null 2>&1 && command -v python3 > /dev/null 2>&1; then
    unpack() { bash "$HERE/unpack-macos-app.sh" "$1" "$2" > "$TMP/unpack.out" 2>&1; }
    mkzip() { # <zip> <name>... : a zip with those entry names (empty files), written by python so any name goes in
        local zip="$1"; shift
        python3 -I - "$zip" "$@" <<'PY'
import sys, zipfile
with zipfile.ZipFile(sys.argv[1], "w") as z:
    for name in sys.argv[2:]:
        z.writestr(name, b"x")
PY
    }
    refuses() { # <label> <zip>
        local dest="$TMP/dest-$RANDOM"
        if unpack "$2" "$dest"; then bad "$1" "the zip was accepted"; else ok "$1"; fi
        [ ! -e "$dest/AgentMux.app" ] || bad "$1 (nothing left unpacked)" "AgentMux.app remains"
    }

    # A good app: the layout's relative links, a framework with its Versions/Current chain.
    good="$TMP/good/AgentMux.app"
    mkdir -p "$good/Contents/MacOS" "$good/Contents/Helpers/S.app/Contents/MacOS" "$good/Contents/Resources/frontend" \
        "$good/Contents/Frameworks/F.framework/Versions/A"
    echo '<plist/>' > "$good/Contents/Info.plist"
    : > "$good/Contents/Helpers/S.app/Contents/MacOS/agentmux-srv"
    ln -s "../Helpers/S.app/Contents/MacOS/agentmux-srv" "$good/Contents/MacOS/agentmux-srv-1"
    ln -s "../Resources/frontend" "$good/Contents/MacOS/frontend"
    ln -s A "$good/Contents/Frameworks/F.framework/Versions/Current"
    (cd "$TMP/good" && ditto -c -k --keepParent --sequesterRsrc AgentMux.app "$TMP/good.zip")
    if unpack "$TMP/good.zip" "$TMP/dest-good" && [ -L "$TMP/dest-good/AgentMux.app/Contents/MacOS/frontend" ]; then
        ok "a good app unpacks with its relative symlinks"
    else
        bad "a good app unpacks with its relative symlinks" "$(cat "$TMP/unpack.out")"
    fi

    mkzip "$TMP/dotdot.zip" "AgentMux.app/Contents/Info.plist" "../evil"
    refuses "refuses an entry with .. at the start" "$TMP/dotdot.zip"
    mkzip "$TMP/mid.zip" "AgentMux.app/Contents/Info.plist" "AgentMux.app/Contents/../../evil"
    refuses "refuses an entry with .. in the middle" "$TMP/mid.zip"
    mkzip "$TMP/abs.zip" "AgentMux.app/Contents/Info.plist" "/tmp/evil"
    refuses "refuses an absolute entry" "$TMP/abs.zip"
    mkzip "$TMP/other.zip" "AgentMux.app/Contents/Info.plist" "evil.sh"
    refuses "refuses a second top-level item" "$TMP/other.zip"
    mkzip "$TMP/prefix.zip" "AgentMux.app/Contents/Info.plist" "AgentMux.app.evil/x"
    refuses "refuses a folder that only starts like AgentMux.app" "$TMP/prefix.zip"
    mkzip "$TMP/bs.zip" "AgentMux.app/Contents/Info.plist" 'AgentMux.app\..\evil'
    refuses "refuses an entry with a backslash" "$TMP/bs.zip"
    mkzip "$TMP/noplist.zip" "AgentMux.app/Contents/MacOS/x"
    refuses "refuses an app with no Info.plist" "$TMP/noplist.zip"

    # Entries whose names are clean but whose records are not: a file written through a symlink the same zip made, a
    # duplicate, a special file. The check is on the zip's own records, so nothing may be written outside the destination.
    mkrec() { # <zip> <kind>
        python3 -I - "$1" "$2" "$TMP/outside-target" <<'PY'
import sys, zipfile
zip_path, kind, outside = sys.argv[1:4]
def entry(z, name, data=b"x", mode=0o100644):
    zi = zipfile.ZipInfo(name); zi.external_attr = mode << 16; z.writestr(zi, data)
with zipfile.ZipFile(zip_path, "w") as z:
    entry(z, "AgentMux.app/Contents/Info.plist")
    if kind == "through-link":
        entry(z, "AgentMux.app/Contents/l", outside.encode(), 0o120777)
        entry(z, "AgentMux.app/Contents/l/x")
    elif kind == "through-link-first":
        entry(z, "AgentMux.app/Contents/l/x")
        entry(z, "AgentMux.app/Contents/l", outside.encode(), 0o120777)
    elif kind == "through-link-dot":
        entry(z, "AgentMux.app/Contents/l", outside.encode(), 0o120777)
        entry(z, "AgentMux.app/Contents/./l/x")
    elif kind == "through-link-case":
        entry(z, "AgentMux.app/Contents/l", outside.encode(), 0o120777)
        entry(z, "AgentMux.app/Contents/L/x")
    elif kind == "through-link-unicode":
        entry(z, "AgentMux.app/Contents/\u00e9", outside.encode(), 0o120777)
        entry(z, "AgentMux.app/Contents/e\u0301/x")
    elif kind == "duplicate-case":
        entry(z, "AgentMux.app/Contents/a"); entry(z, "AgentMux.app/Contents/A", b"y")
    elif kind == "duplicate":
        entry(z, "AgentMux.app/Contents/a"); entry(z, "AgentMux.app/Contents/a", b"y")
    elif kind == "fifo":
        entry(z, "AgentMux.app/Contents/pipe", b"", 0o010644)
PY
    }
    for kind in through-link through-link-first through-link-dot through-link-case through-link-unicode duplicate duplicate-case fifo; do
        mkdir -p "$TMP/outside-target"
        mkrec "$TMP/rec-$kind.zip" "$kind"
        refuses "refuses a zip with a $kind record" "$TMP/rec-$kind.zip"
        if [ -z "$(ls -A "$TMP/outside-target")" ]; then ok "nothing was written outside the destination ($kind)"
        else bad "nothing was written outside the destination ($kind)" "$(ls -A "$TMP/outside-target")"; fi
    done

    # Symlinks that leave: absolute, relative past the top, and a chain whose first hop stays inside.
    for kind in absolute relative chain; do
        bd="$TMP/link-$kind/AgentMux.app"
        mkdir -p "$bd/Contents/MacOS"
        echo '<plist/>' > "$bd/Contents/Info.plist"
        case "$kind" in
            absolute) ln -s /etc "$bd/Contents/out" ;;
            relative) ln -s ../../../../outside "$bd/Contents/out" ;;
            chain) ln -s ../.. "$bd/Contents/hop"; ln -s hop/../../outside "$bd/Contents/out" ;;
        esac
        (cd "$TMP/link-$kind" && ditto -c -k --keepParent --sequesterRsrc AgentMux.app "$TMP/link-$kind.zip")
        refuses "refuses a $kind symlink that leaves the app" "$TMP/link-$kind.zip"
    done
else
    skip "unpack tests (need python3, and ditto or its stand-in)"
fi

# ── 2. Nothing in the app is started ──────────────────────────────────────────
STUBS="$TMP/stubs"; mkdir -p "$STUBS"
CANARY="$TMP/canary"
RECORD="$TMP/record"; : > "$RECORD"
for tool in codesign security xcrun hdiutil osascript strip sips; do
    cat > "$STUBS/$tool" <<'STUB'
#!/usr/bin/env bash
echo "$(basename "$0") $*" >> "$RECORD"
case "$(basename "$0")" in
    codesign)
        # codesign -d -r- <path>: the designated requirement the srv identity check reads.
        case " $* " in *" -d "*) echo "designated => identifier \"ai.agentmux.srv\" and anchor apple generic and certificate leaf[subject.OU] = \"ABCDE12345\"" ;; esac ;;
    xcrun)
        case "$*" in *"notarytool submit"*) echo "  status: Accepted" ;; esac ;;
    hdiutil)
        # create <...> <out>, convert <in> -o <out>: leave a file where the script expects one.
        case "$1" in
            create) for last; do :; done; : > "$last" ;;
            convert) while [ $# -gt 0 ]; do [ "$1" = "-o" ] && { : > "$2"; break; }; shift; done ;;
        esac ;;
esac
exit 0
STUB
    chmod +x "$STUBS/$tool"
done
# ditto: copy (the app into the DMG stage) or make an empty zip; both just move bytes, as the real one does.
cat > "$STUBS/ditto" <<'STUB'
#!/usr/bin/env bash
echo "ditto $*" >> "$RECORD"
if [ "$1" = "-c" ]; then for last; do :; done; : > "$last"; else cp -R "$1" "$2"; fi
STUB
chmod +x "$STUBS/ditto"

# An app whose every file is a program that leaves a mark when it is started.
app="$TMP/canary-app/AgentMux.app"
plant() { mkdir -p "$(dirname "$1")"; printf '#!/bin/sh\ntouch "%s"\n' "$CANARY" > "$1"; chmod +x "$1"; }
plant "$app/Contents/MacOS/agentmux-cef"
plant "$app/Contents/MacOS/agentmux-launcher"
plant "$app/Contents/MacOS/libGLESv2.dylib"
plant "$app/Contents/MacOS/tools/remote/aarch64-apple-darwin/agentmux-remote"
plant "$app/Contents/Helpers/AgentMux Server.app/Contents/MacOS/agentmux-srv"
plant "$app/Contents/Helpers/AgentMux MCP.app/Contents/MacOS/agentmux-mcp"
plant "$app/Contents/Helpers/AgentMux Shell Wrapper.app/Contents/MacOS/agentmux-bashwrap"
for h in "AgentMux Helper" "AgentMux Helper (GPU)" "AgentMux Helper (Renderer)"; do
    plant "$app/Contents/Frameworks/$h.app/Contents/MacOS/$h"
    plant "$app/Contents/Frameworks/$h.app/Contents/MacOS/libEGL.dylib"
done
plant "$app/Contents/Frameworks/Chromium Embedded Framework.framework/Libraries/libvk_swiftshader.dylib"
plant "$app/Contents/Frameworks/Chromium Embedded Framework.framework/Versions/A/Chromium Embedded Framework"
# A per-version id of a local channel: the app identity check leaves it alone (the stable id has its own tests).
printf '<plist><dict><key>CFBundleIdentifier</key><string>ai.agentmux.local-test.0.0.1</string></dict></plist>\n' > "$app/Contents/Info.plist"
ENT="$TMP/entitlements.plist"; echo '<plist/>' > "$ENT"

run_with_stubs() { PATH="$STUBS:$PATH" RECORD="$RECORD" EXPECTED_TEAM_ID=ABCDE12345 "$@" > "$TMP/run.out" 2>&1; }

if run_with_stubs bash "$HERE/sign-macos-app.sh" "$app" "$ENT" "Test Cert" && [ ! -e "$CANARY" ]; then
    ok "signing the app starts nothing in it"
else
    bad "signing the app starts nothing in it" "exit or mark: $(tail -3 "$TMP/run.out") $([ -e "$CANARY" ] && echo 'A PROGRAM IN THE APP WAS STARTED')"
fi
grep -q 'ai.agentmux.srv' "$RECORD" && ok "the stand-in codesign was asked to sign srv under its fixed identifier" \
    || bad "the stand-in codesign was asked to sign srv under its fixed identifier" "$(head -3 "$RECORD")"

if run_with_stubs bash "$HERE/notarize-macos.sh" app "$app" && [ ! -e "$CANARY" ]; then
    ok "notarizing and stapling the app starts nothing in it"
else
    bad "notarizing and stapling the app starts nothing in it" "$(tail -3 "$TMP/run.out")"
fi
grep -q 'stapler staple' "$RECORD" && grep -q 'stapler validate' "$RECORD" \
    && ok "the app is stapled and the staple is validated" || bad "the app is stapled and the staple is validated" "$(cat "$RECORD" | tail -5)"

if run_with_stubs bash "$HERE/make-macos-dmg.sh" "$app" "$TMP/out/AgentMux_0.0.0_arm64.dmg" && [ ! -e "$CANARY" ]; then
    ok "packing the app into the DMG starts nothing in it"
else
    bad "packing the app into the DMG starts nothing in it" "$(tail -3 "$TMP/run.out")"
fi

# hdiutil fails now and then for a reason that is gone seconds later. A stand-in whose first N calls of one verb
# fail ("convert failed - Resource temporarily unavailable"): the image step tries again, never starts anything in the
# app, and still fails when the last try does.
HD="$TMP/hd-stubs"; mkdir -p "$HD"; cp "$STUBS"/* "$HD"/
cat > "$HD/hdiutil" <<'STUB'
#!/usr/bin/env bash
echo "hdiutil $*" >> "$RECORD"
verb="$1"
n=$(cat "$HDSTATE.$verb" 2>/dev/null || echo 0); n=$((n + 1)); echo "$n" > "$HDSTATE.$verb"
case "$verb" in
    create) limit="${HD_FAIL_CREATE:-0}" ;;
    convert) limit="${HD_FAIL_CONVERT:-0}" ;;
    *) limit=0 ;;
esac
out=""
case "$verb" in
    create) for out; do :; done ;;
    convert) while [ $# -gt 0 ]; do [ "$1" = "-o" ] && { out="$2"; break; }; shift; done ;;
esac
if [ "$n" -le "$limit" ]; then
    # What a failed try can leave behind: a file at the output.
    [ -n "$out" ] && : > "$out"
    echo "hdiutil: $verb failed - Resource temporarily unavailable" >&2
    exit 1
fi
case "$verb" in
    create) : > "$out" ;;
    attach)
        : > "$HDSTATE.attached"
        printf '/dev/disk9\tGUID_partition_scheme\t\n/dev/disk9s1\tApple_APFS\t/Volumes/AgentMux\n' ;;
    info)
        # The disks that are attached now, as the real one lists them (the device, then its kind).
        [ -e "$HDSTATE.attached" ] && printf 'framework       : 700\n/dev/disk9          \tGUID_partition_scheme\n' ;;
    convert)
        # An image that is still attached cannot be converted.
        if [ "${HD_CONVERT_NEEDS_DETACH:-0}" = 1 ] && [ -e "$HDSTATE.attached" ]; then
            echo "hdiutil: convert failed - Resource temporarily unavailable" >&2
            exit 1
        fi
        # Like the real one, it does not overwrite.
        [ -e "$out" ] && { echo "hdiutil: convert failed - File exists" >&2; exit 1; }
        : > "$out" ;;
    detach)
        forced=0; [ "${2:-}" = "-force" ] && forced=1
        busy() { echo "hdiutil: couldn't eject \"disk9\" - Resource busy" >&2; exit 16; }
        # The first detach fails, and the system lets go of the volume a moment later: the device is gone, the mount point too.
        if [ "${HD_ASYNC_EJECT:-0}" = 1 ] && [ "$n" = 1 ]; then rm -f "$HDSTATE.attached"; busy; fi
        if [ "${HD_BUSY_UNTIL_FORCED:-0}" = 1 ] && [ "$forced" = 0 ]; then busy; fi
        if [ "${HD_FIRST_FORCE_FAILS:-0}" = 1 ] && [ "$forced" = 1 ] && [ ! -e "$HDSTATE.forcetried" ]; then : > "$HDSTATE.forcetried"; busy; fi
        rm -f "$HDSTATE.attached" ;;
esac
exit 0
STUB
chmod +x "$HD/hdiutil"
dmg_run() { # <failures of create> <failures of convert> <busy until forced> -> exit status of the script
    rm -f "$TMP"/hdstate.* "$TMP/out/Retry.dmg"; : > "$RECORD"
    PATH="$HD:$PATH" RECORD="$RECORD" HDSTATE="$TMP/hdstate" DMG_RETRY_SLEEP=0 HD_FAIL_CREATE="$1" HD_FAIL_CONVERT="$2" HD_BUSY_UNTIL_FORCED="$3" \
        bash "$HERE/make-macos-dmg.sh" "$app" "$TMP/out/Retry.dmg" > "$TMP/run.out" 2>&1
}
count() { grep -c "^hdiutil $1" "$RECORD" || true; }

if dmg_run 0 1 0 && [ -e "$TMP/out/Retry.dmg" ] && [ "$(count convert)" = 2 ] && grep -q 'hdiutil convert failed (try 1 of 3)' "$TMP/run.out" && [ ! -e "$CANARY" ]; then
    ok "a convert that fails once is tried again, and the image is made"
else
    bad "a convert that fails once is tried again, and the image is made" "converts=$(count convert) $(tail -4 "$TMP/run.out")"
fi
if dmg_run 1 0 0 && [ -e "$TMP/out/Retry.dmg" ] && [ "$(count create)" = 2 ]; then
    ok "a create that fails once is tried again, and the image is made"
else
    bad "a create that fails once is tried again, and the image is made" "creates=$(count create) $(tail -4 "$TMP/run.out")"
fi
if dmg_run 0 2 0 && [ -e "$TMP/out/Retry.dmg" ] && [ "$(count convert)" = 3 ]; then
    ok "a convert that fails twice is made on the third try, though each failed try left a file at the output"
else
    bad "a convert that fails twice is made on the third try, though each failed try left a file at the output" "converts=$(count convert) $(tail -4 "$TMP/run.out")"
fi
if dmg_run 0 99 0; then
    bad "a convert that always fails fails the script" "exit 0"
elif [ "$(count convert)" = 3 ] && [ ! -e "$TMP/out/Retry.dmg" ] && grep -q 'hdiutil convert failed 3 times' "$TMP/run.out"; then
    ok "a convert that always fails fails the script after three tries, with no image left"
else
    bad "a convert that always fails fails the script after three tries, with no image left" "converts=$(count convert) $(tail -4 "$TMP/run.out")"
fi
if dmg_run 99 0 0; then
    bad "a create that always fails fails the script" "exit 0"
elif [ "$(count create)" = 3 ] && [ "$(count convert)" = 0 ]; then
    ok "a create that always fails fails the script after three tries, and nothing is converted"
else
    bad "a create that always fails fails the script after three tries, and nothing is converted" "creates=$(count create) converts=$(count convert)"
fi
if dmg_run 0 0 1 && [ -e "$TMP/out/Retry.dmg" ] && [ "$(count 'detach /dev/disk9')" = 3 ] && [ "$(count 'detach -force')" = 1 ] \
    && [ "$(grep -n '^hdiutil detach -force' "$RECORD" | cut -d: -f1)" -lt "$(grep -n '^hdiutil convert' "$RECORD" | cut -d: -f1)" ]; then
    ok "a volume that stays busy is detached by its device three times, then forced, before the convert"
else
    bad "a volume that stays busy is detached by its device three times, then forced, before the convert" "$(grep '^hdiutil' "$RECORD")"
fi
# The run that failed a release: the first detach said "Resource busy", the system let go of the volume a moment
# later, so every detach by the mount point said "No such file or directory" while the image was still attached, and the
# convert failed three times. Detached by the device, a detach that failed but took effect is the end of it.
if HD_ASYNC_EJECT=1 HD_CONVERT_NEEDS_DETACH=1 dmg_run 0 0 0 && [ -e "$TMP/out/Retry.dmg" ] && [ "$(count 'detach /dev/disk9')" = 1 ] \
    && [ "$(count 'detach -force')" = 0 ] && ! grep -q '/Volumes/AgentMux' <(grep '^hdiutil detach' "$RECORD"); then
    ok "a detach that fails but takes effect is not repeated, and is never aimed at the mount point"
else
    bad "a detach that fails but takes effect is not repeated, and is never aimed at the mount point" "$(grep '^hdiutil' "$RECORD") $(tail -3 "$TMP/run.out")"
fi
# An image no detach could get off is forced off before the convert, and the convert is made on its first try.
if HD_CONVERT_NEEDS_DETACH=1 HD_FIRST_FORCE_FAILS=1 dmg_run 0 0 1 && [ -e "$TMP/out/Retry.dmg" ] && [ "$(count 'detach -force')" = 2 ] \
    && [ "$(count convert)" = 1 ] && grep -q 'still attached; forcing it off' "$TMP/run.out"; then
    ok "an image still attached at the convert is forced off first, and converts"
else
    bad "an image still attached at the convert is forced off first, and converts" "$(grep '^hdiutil' "$RECORD") $(tail -4 "$TMP/run.out")"
fi
if dmg_run 0 0 0 && [ "$(count 'detach /dev/disk9')" = 1 ] && [ "$(count 'detach -force')" = 0 ] && ! grep -q 'trying again' "$TMP/run.out"; then
    ok "a detach that works the first time is not repeated or forced"
else
    bad "a detach that works the first time is not repeated or forced" "$(grep '^hdiutil' "$RECORD")"
fi

# A refused notarization is exit 2 and nothing is stapled.
: > "$RECORD"
cat > "$STUBS/xcrun" <<'STUB'
#!/usr/bin/env bash
echo "xcrun $*" >> "$RECORD"
case "$*" in *"notarytool submit"*) echo "  status: Invalid" ;; esac
exit 0
STUB
if PATH="$STUBS:$PATH" RECORD="$RECORD" bash "$HERE/notarize-macos.sh" app "$app" > "$TMP/run.out" 2>&1; then
    bad "a notarization Apple does not accept fails" "exit 0"
elif [ "$?" -eq 2 ] && ! grep -q 'stapler' "$RECORD"; then
    ok "a notarization Apple does not accept fails (exit 2) and staples nothing"
else
    bad "a notarization Apple does not accept fails (exit 2) and staples nothing" "$(cat "$RECORD")"
fi

# ── 3. No command in these scripts is a path in the app ───────────────────────
# The marks above catch a run; this catches the line that would start one: a script, `source`, `exec`, `open` or a
# bare path in the command position whose first word is a variable that holds a path in the app.
APPVARS='APP|FW|SRV_APP_BIN|MCP_APP_BIN|BASHWRAP_APP_BIN|ha|ta|helper|dy|TARGETS'
offending=""
for s in "${SCRIPTS[@]}"; do
    hit="$(grep -nE "^[[:space:]]*(\"?\\\$\{?($APPVARS)\}?|(bash|sh|source|\\.|exec|eval|open|xargs|python3?|node)[[:space:]]+\"?\\\$\{?($APPVARS)\}?)" "$HERE/$s" \
        | grep -vE '^[0-9]+:[[:space:]]*#' | grep -vE '^[0-9]+:[[:space:]]*"\$\{SIGN\[@\]\}"' || true)"
    [ -z "$hit" ] || offending="$offending $s: $hit"
done
if [ -z "$offending" ]; then
    ok "no script has a command that is a path in the app"
else
    bad "no script has a command that is a path in the app" "$offending"
fi

printf '\n%d passed, %d failed\n' "$pass" "$fail"
[ "$fail" -eq 0 ]

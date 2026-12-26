#!/usr/bin/env bash
# linux-apprun.test.sh — tests for the extract-once cache in scripts/linux-apprun.sh.
#
# Covers two real defects:
#
# 1. The cache used to be keyed on VERSION alone. `task package` deliberately
#    does not bump the version, so every local build of a version shared one
#    extraction dir — and since the guard is "does a launcher already exist
#    there", the FIRST build extracted won permanently. Later builds silently
#    re-exec'd the older binary along with the per-build data-dir channel baked
#    into it. Reproduced with two local 0.56.3 builds: the second launch ran the
#    first's binary in the first's channel, so a fix that had just been built
#    was never actually exercised — and looked like "works in dev, broken in the
#    portable", indefinitely, across rebuilds.
#
# 2. Keying per build makes these dirs turn over on every package, which turns
#    the pre-existing "keep the 2 most recent" prune into a hazard: it would
#    delete the ~400MB tree a RUNNING instance is still lazily reading its
#    binaries, .pak files and libcef.so out of. Pruning must skip anything a
#    live process is executing from.
#
# Usage: bash scripts/linux-apprun.test.sh    (exit 0 = all pass)

set -uo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
APPRUN="$HERE/linux-apprun.sh"
TMP="$(mktemp -d)"
cleanup() { [ -n "${SLEEPER_PID:-}" ] && kill "$SLEEPER_PID" 2>/dev/null; rm -rf "$TMP"; }
trap cleanup EXIT
pass=0; fail=0

ok()  { pass=$((pass+1)); printf '  PASS  %s\n' "$1"; }
bad() { fail=$((fail+1)); printf '  FAIL  %s\n     -> %s\n' "$1" "${2:-}"; }

# ── 1. The cache key is the build, not the version ──────────────────────
# Asserted against the script's source: two AppDirs with the same VERSION but
# different BUILD_ID must not resolve to the same extraction dir.
# Resolve the key by sourcing the SCRIPT'S OWN lines, not a copy of them —
# an earlier revision of this test reimplemented the resolution here and
# therefore passed against the very code it was meant to reject.
KEYBLOCK="$TMP/keyblock.sh"
sed -n '/^VERSION="\$(cat "\$this_dir/,/^EXTRACT_DIR=/p' "$APPRUN" > "$KEYBLOCK"
[ -s "$KEYBLOCK" ] || { echo "  FAIL  could not extract key block from $APPRUN"; exit 1; }

key_for() { # $1 = version, $2 = build id ("" for none) -> prints EXTRACT_DIR
    local d="$TMP/appdir-$1-${2:-none}-$RANDOM/usr/share/agentmux"
    mkdir -p "$d"
    printf '%s' "$1" > "$d/VERSION"
    [ -n "$2" ] && printf '%s' "$2" > "$d/BUILD_ID"
    (
        set +u
        this_dir="${d%/usr/share/agentmux}"
        HOME="$TMP/home"
        # shellcheck disable=SC1090
        . "$KEYBLOCK"
        printf '%s' "$EXTRACT_DIR"
    )
}

a="$(key_for 0.56.3 '0.56.3+gAAAAAAA.20260917T010101.111')"
b="$(key_for 0.56.3 '0.56.3+gBBBBBBB.20260917T020202.222')"
if [ "$a" != "$b" ]; then
    ok "two builds of the same version extract to different dirs"
else
    bad "two builds of the same version extract to different dirs" "both resolved to '$a'"
fi

r="$(key_for 0.56.3 '')"
case "$r" in
    */0.56.3) ok "a release build with no BUILD_ID falls back to VERSION" ;;
    *) bad "a release build with no BUILD_ID falls back to VERSION" "got '$r'" ;;
esac

# The script must actually read BUILD_ID — guards against the fallback being
# silently dropped back to VERSION-only keying.
if grep -q 'BUILD_ID="\$(cat "\$this_dir/usr/share/agentmux/BUILD_ID"' "$APPRUN" \
   && grep -q 'CACHE_KEY="\${BUILD_ID:-\$VERSION}"' "$APPRUN"; then
    ok "linux-apprun.sh keys EXTRACT_DIR on BUILD_ID with a VERSION fallback"
else
    bad "linux-apprun.sh keys EXTRACT_DIR on BUILD_ID with a VERSION fallback" \
        "expected BUILD_ID read + CACHE_KEY fallback in $APPRUN"
fi

# ── 1b. An inherited AGENTMUX_EXTRACTED_RUN must not short-circuit ──────
# The running app exports this into its own terminal panes, so anything
# launched from a pane inherits it. As a bare "1" it made a freshly built
# AppImage skip extraction and run mounted, silently reusing nothing and
# checking nothing.
if grep -q 'AGENTMUX_EXTRACTED_RUN:-}" = "\$this_dir"' "$APPRUN"; then
    ok "the extracted-run marker is compared against this_dir, not truthiness"
else
    bad "the extracted-run marker is compared against this_dir, not truthiness" \
        "a bare =1 check is inherited by every child process"
fi
if grep -q 'export AGENTMUX_EXTRACTED_RUN="\$EXTRACT_DIR"' "$APPRUN"; then
    ok "the marker is exported as a path so a stale inherited one is ignored"
else
    bad "the marker is exported as a path so a stale inherited one is ignored" \
        "expected export AGENTMUX_EXTRACTED_RUN=\"\$EXTRACT_DIR\""
fi

# ── 2. Pruning must never delete a tree that is in use ───────────────────
# Extract the real prune block out of the script so this cannot drift.
PRUNE="$TMP/prune-block.sh"
awk '/^            \($/,/^            \) \|\| true$/' "$APPRUN" | sed 's/^            //' > "$PRUNE"
if [ ! -s "$PRUNE" ]; then
    bad "prune block extracted from linux-apprun.sh" "awk found no block"
else
    base="$TMP/extracted"
    mkdir -p "$base"/{build-OLDEST,build-INUSE,build-PREV,build-NEW}
    EXTRACT_DIR="$base/build-NEW"
    CACHE_KEY=build-NEW
    # Pre-fix block referenced $VERSION; define it so that revision RUNS
    # (and deletes build-INUSE) instead of aborting on an unbound variable
    # and passing this test for the wrong reason.
    VERSION=build-NEW

    # A genuinely live process whose *exe* is inside build-INUSE. Note bash is
    # used rather than `sleep`: coreutils' multi-call binary refuses to run
    # under another name, and `bash -c "sleep N"` exec's sleep and replaces
    # itself — both make the process's exe point somewhere else and the test
    # would pass for the wrong reason.
    cp /bin/bash "$base/build-INUSE/runner"
    "$base/build-INUSE/runner" -c "sleep 30; :" &
    SLEEPER_PID=$!
    sleep 0.3

    touch -d "-40 minutes" "$base/build-OLDEST"
    touch -d "-30 minutes" "$base/build-INUSE"
    touch -d "-10 minutes" "$base/build-PREV"
    touch "$base/build-NEW"

    # shellcheck disable=SC1090
    . "$PRUNE"

    [ -d "$base/build-INUSE" ] \
        && ok "a dir a live process is executing from survives pruning" \
        || bad "a dir a live process is executing from survives pruning" "build-INUSE was deleted"
    [ -d "$base/build-NEW" ] && [ -d "$base/build-PREV" ] \
        && ok "the two most recent dirs are kept" \
        || bad "the two most recent dirs are kept" "one of build-NEW/build-PREV was deleted"
    [ ! -d "$base/build-OLDEST" ] \
        && ok "a stale, unused dir is pruned" \
        || bad "a stale, unused dir is pruned" "build-OLDEST survived; cache would grow ~400MB per build"
fi

# ── 3. --version answers before anything is extracted or started ────────
# The real script, in a tiny AppDir with a staged VERSION: the flag must print the version,
# exit 0, and leave no extraction cache behind (a first run would otherwise copy ~400MB).
AD="$TMP/vdir"
mkdir -p "$AD/usr/share/agentmux" "$TMP/vhome"
cp "$APPRUN" "$AD/AppRun"
printf '9.9.9' > "$AD/usr/share/agentmux/VERSION"
for flag in --version -V; do
    out="$(HOME="$TMP/vhome" bash "$AD/AppRun" "$flag" 2>&1)"; rc=$?
    if [ "$rc" -eq 0 ] && [ "$out" = "AgentMux 9.9.9" ]; then
        ok "AppRun $flag prints the version and exits 0"
    else
        bad "AppRun $flag prints the version and exits 0" "rc=$rc out='$out'"
    fi
done
if [ ! -e "$TMP/vhome/.local" ]; then
    ok "AppRun --version extracts and registers nothing"
else
    bad "AppRun --version extracts and registers nothing" "found $(ls -A "$TMP/vhome/.local")"
fi

# ── 4. The desktop entry is registered under the channel the host advertises ──
# After an in-app upgrade of a local-build channel the host keeps the recorded
# channel (<AppImage>.agentmux-channel) while the shipped CHANNEL says stable;
# registering the stable name left GNOME showing its cog. Extract the script's
# own function so this cannot drift from it.
CHFN="$TMP/channel-fn.sh"
sed -n '/^desktop_channel() {/,/^}/p' "$APPRUN" > "$CHFN"
[ -s "$CHFN" ] || { echo "  FAIL  could not extract desktop_channel from $APPRUN"; exit 1; }
CD="$TMP/chdir"
mkdir -p "$CD/usr/share/agentmux"
printf 'stable\n' > "$CD/usr/share/agentmux/CHANNEL"
chan() { # $1 = AGENTMUX_CHANNEL ("" unset), $2 = APPIMAGE ("" unset)
    (
        unset AGENTMUX_CHANNEL APPIMAGE
        [ -n "$1" ] && export AGENTMUX_CHANNEL="$1"
        [ -n "$2" ] && export APPIMAGE="$2"
        this_dir="$CD"
        # shellcheck disable=SC1090
        . "$CHFN"
        desktop_channel
    )
}
AI="$TMP/AgentMux_9.9.9_amd64.AppImage"
check_chan() { # name expected actual
    if [ "$2" = "$3" ]; then ok "$1"; else bad "$1" "expected '$2', got '$3'"; fi
}
check_chan "no record: the build's own channel" stable "$(chan "" "$AI")"
printf 'local-main-b28b7a-00a205a6\n' > "$AI.agentmux-channel"
check_chan "an upgrade's record beside the AppImage wins over the build's" local-main-b28b7a-00a205a6 "$(chan "" "$AI")"
check_chan "an explicit AGENTMUX_CHANNEL wins over the record" custom "$(chan custom "$AI")"
printf '../evil/x\n' > "$AI.agentmux-channel"
check_chan "a record that is not a plain channel name is ignored" stable "$(chan "" "$AI")"
check_chan "outside an AppImage the record is not looked for" stable "$(chan "" "")"
if grep -q 'CHANNEL="\$(desktop_channel)"' "$APPRUN"; then
    ok "run_normally registers the desktop entry with desktop_channel"
else
    bad "run_normally registers the desktop entry with desktop_channel" "expected CHANNEL=\"\$(desktop_channel)\""
fi

if grep -q 'AGENTMUX_PRUNE_OLD_ENTRIES=1 bash "\$this_dir/install-linux-desktop.sh"' "$APPRUN"; then
    ok "run_normally has the install script remove an older version's entry (one launcher entry per install)"
else
    bad "run_normally has the install script remove an older version's entry (one launcher entry per install)" "AGENTMUX_PRUNE_OLD_ENTRIES=1 is not passed"
fi

# ── 5. A rebuilt package of one version unpacks again ────────────────────
# A release build has no label, and a release candidate (or a release) can be
# built twice under one version number. Keyed on the version, the second
# package ran the first one's unpacked binaries. The build stamps BUILD_ID
# with a digest of what the package holds.
STAMP="$HERE/appimage-build-id.sh"
package() { # $1 = dir name, $2 = launcher content, $3 = build label ("" for a release) -> the unpack dir AppRun picks
    local d="$TMP/pkg-$1"
    mkdir -p "$d/usr/share/agentmux" "$d/usr/bin"
    printf '1.2.3' > "$d/usr/share/agentmux/VERSION"
    printf '%s' "$2" > "$d/usr/bin/agentmux-launcher"
    bash "$STAMP" "$d" "$3" > /dev/null || return 1
    (
        set +u
        this_dir="$d"
        HOME="$TMP/home"
        # shellcheck disable=SC1090
        . "$KEYBLOCK"
        printf '%s' "${EXTRACT_DIR##*/}"
    )
}
first="$(package first 'build one' '')"
again="$(package again 'build one' '')"
rebuilt="$(package rebuilt 'build two' '')"
case "$first" in
    1.2.3-?*) ok "a release package unpacks under its version and a digest of its content" ;;
    *) bad "a release package unpacks under its version and a digest of its content" "got '$first'" ;;
esac
[ -n "$first" ] && [ "$first" != "$rebuilt" ] \
    && ok "a rebuilt package of the same version unpacks to another dir" \
    || bad "a rebuilt package of the same version unpacks to another dir" "both '$first'"
[ -n "$first" ] && [ "$first" = "$again" ] \
    && ok "the same content reuses the dir" \
    || bad "the same content reuses the dir" "'$first' then '$again'"
labelled="$(package labelled 'build one' '1.2.3+gABC dirty/1')"
case "$labelled" in
    1.2.3+gABC_dirty_1-?*) ok "a local build keeps its label, made safe for a folder name" ;;
    *) bad "a local build keeps its label, made safe for a folder name" "got '$labelled'" ;;
esac
# Stamping twice must not count the stamp itself.
bash "$STAMP" "$TMP/pkg-first" "" > /dev/null
[ -n "$first" ] && [ "$(cat "$TMP/pkg-first/usr/share/agentmux/BUILD_ID" 2>/dev/null)" = "$first" ] \
    && ok "stamping again gives the same id" \
    || bad "stamping again gives the same id" "'$(cat "$TMP/pkg-first/usr/share/agentmux/BUILD_ID" 2>/dev/null)' != '$first'"
if grep -q '^bash "\$REPO_ROOT/scripts/appimage-build-id.sh" "\$APPDIR" "\${AGENTMUX_BUILD_LABEL:-}"$' "$HERE/build-appimage-linux.sh"; then
    ok "the AppImage build stamps the finished AppDir"
else
    bad "the AppImage build stamps the finished AppDir" "build-appimage-linux.sh does not call appimage-build-id.sh"
fi

# ── 6. A link in the path to the cache ───────────────────────────────────
# With HOME (or a folder below it) a link, the unpacked copy compared its real path with the one through the link and ran
# itself again without end. The launcher here writes that it was reached; AppRun may run twice, the package's and the copy's.
starts_once() { # $1 = name, $2 = HOME, $3 = the real cache folder -> what the launcher was reached as
    local d="$TMP/app-$1" runs="$TMP/runs-$1"
    mkdir -p "$d/usr/bin" "$d/usr/share/agentmux"
    printf '9.9.9' > "$d/usr/share/agentmux/VERSION"
    printf '#!/bin/sh\nreadlink -f "$0" > "%s.reached"\n' "$runs" > "$d/usr/bin/agentmux-launcher"
    { sed -n 1p "$APPRUN"; printf 'echo run >> "%s"; [ "$(wc -l < "%s")" -gt 5 ] && exit 9\n' "$runs" "$runs"; sed 1d "$APPRUN"; } > "$d/AppRun"
    chmod +x "$d/AppRun" "$d/usr/bin/agentmux-launcher"
    env -u APPIMAGE -u AGENTMUX_EXTRACTED_RUN HOME="$2" timeout 20 "$d/AppRun" > /dev/null 2>&1
    [ "$(cat "$runs.reached" 2>/dev/null)" = "$3/9.9.9/usr/bin/agentmux-launcher" ] && [ "$(wc -l < "$runs")" -eq 2 ]
}
mkdir -p "$TMP/real-home" "$TMP/plain-home" "$TMP/part-home/.local" "$TMP/other-disk/share"
ln -s "$TMP/real-home" "$TMP/linked-home"
ln -s "$TMP/other-disk/share" "$TMP/part-home/.local/share"
real_tmp="$(readlink -f "$TMP")"
for c in "plain|plain-home|plain-home/.local/share" "linked|linked-home|real-home/.local/share" "part|part-home|other-disk/share"; do
    IFS='|' read -r name home cache <<< "$c"
    starts_once "$name" "$TMP/$home" "$real_tmp/$cache/agentmux/extracted" \
        && ok "the app starts from its unpacked copy ($name home)" \
        || bad "the app starts from its unpacked copy ($name home)" "AppRun ran $(wc -l < "$TMP/runs-$name" 2>/dev/null) times"
done

printf '\n%d passed, %d failed\n' "$pass" "$fail"
[ "$fail" -eq 0 ]

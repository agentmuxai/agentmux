#!/usr/bin/env bash
# Headless upgrade harness: a Headless install (direct start, as in a container: no systemd --user) upgrades itself with
# `agentmux update --yes`, the way a person's terminal does (docs/specs/SPEC_HEADLESS_UPGRADES_ITSELF_2026_12_03.md section 9).
#
#   run.sh real  <from> <to>      the published Headless <from> upgrades to the published release <to> (the real signed manifest)
#   run.sh built <folder>         the test-only builds of build-test-packages.sh against a local release server: the upgrade
#                                 passes, a package changed after it was signed is refused, a release signed by another key is
#                                 refused, a program that will not start is refused, and a new version that never answers is
#                                 rolled back
#   run.sh rehearsal <from> <to> <from package> <release folder>
#                                 the pre-publish rehearsal (scripts/upgrade-rehearsal/rehearse.sh runs it, and sets the
#                                 network up first): the previous release's unmodified package <from package> upgrades to the
#                                 real signed candidate <to>, whose files are in <release folder> and are served under GitHub's own
#                                 host names, so the program under test is the one people run. Three cases: the upgrade passes, a
#                                 changed file is refused, and a candidate whose server never answers is rolled back. It needs
#                                 REHEARSAL_TAMPER_FLAG: the file whose existence makes that server change the candidate's package.
#
# Needs Linux x64 or macOS arm64 (the rehearsal only; the other modes Linux x64), curl, tar and (for `built`) node. Everything runs in a temporary HOME; nothing outside it is touched. It prints
# `PASS`/`FAIL` lines and exits 1 when a case fails. `HARNESS_PORT` (default 7391) is the server's web port.
set -uo pipefail

# macOS has no `timeout`: a perl alarm stands in for it (the alarm outlives the exec).
if ! command -v timeout >/dev/null 2>&1; then
    timeout() { local limit="$1"; shift; perl -e 'alarm shift; exec @ARGV or exit 127' "$limit" "$@"; }
fi
case "$(uname -s)-$(uname -m)" in
    Darwin-arm64) PLATFORM="macos-arm64" ;;
    *) PLATFORM="linux-x64" ;;
esac

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$HERE/../.." && pwd)"
MODE="${1:-}"
PORT="${HARNESS_PORT:-7391}"
RELEASE_PORT=47391
ORIGIN="http://127.0.0.1:$RELEASE_PORT"
FAILED=0
T="$(mktemp -d)"
export HOME="$T/home"
mkdir -p "$HOME" "$T/unpack"
B="$HOME/.agentmux/headless"
H=(--channel ci --home "$T/data")
SERVE_PID=""

# The program the rollback case stages in place of the candidate's server: it never answers. Its sleep has a length no other process
# uses, so the cleanup can find it by its command line.
HANG_SECONDS=100017

cleanup() {
    "$B/current/bin/agentmux" "${H[@]}" stop --force >/dev/null 2>&1 || true
    [ -z "$SERVE_PID" ] || kill "$SERVE_PID" 2>/dev/null || true
    # What is still running from this run (a server the helper started, the stand-in that never answers) would hold the job's output
    # open and keep the step from ending: list it, then stop it.
    local left; left="$(ps -axo pid,command 2>/dev/null | grep -F -e "$T/" -e "sleep $HANG_SECONDS" | grep -v grep || true)"
    if [ -n "$left" ]; then echo "left running at the end, stopped now:"; echo "$left" | cut -c1-200; fi
    pkill -f "$T/" 2>/dev/null || true
    pkill -f "sleep $HANG_SECONDS" 2>/dev/null || true
    rm -rf "$T"
}
trap cleanup EXIT

pass() { echo "  PASS $1"; }
fail() { echo "  FAIL $1"; FAILED=$((FAILED + 1)); }
ag() { "$B/current/bin/agentmux" "${H[@]}" "$@"; }
# `update --yes --now`, bounded: the command follows an upgrade for up to 30 minutes, and a hung one must not hold the job.
upd() { local limit="$1"; shift; timeout "$limit" "$B/current/bin/agentmux" "${H[@]}" update --yes --now "$@"; }
# What the helper and the server said, for a case that failed.
dump_logs() { echo "--- helper.log"; cat "$B/upgrade/helper.log" 2>/dev/null; echo "--- server log"; ag logs --lines 60 2>&1; }
# The version `status` reports, only while the server answers (a server that is up but not answering exits 1).
version_now() { local out; out="$(ag status 2>&1)" || return 1; printf '%s\n' "$out" | grep -oE '[0-9]+\.[0-9]+\.[0-9]+' | head -n 1; }
current_is() { [ "$(basename "$(readlink "$B/current" 2>/dev/null)")" = "$1" ]; }
result_is() { grep -q "\"outcome\": *\"$1\"" "$B/upgrade/result.json" 2>/dev/null; }
# The helper writes its result a moment after the server answers, and the command can see the server first: wait for the report.
wait_result() { # outcome
    local n=0
    while [ "$n" -lt 60 ]; do
        result_is "$1" && return 0
        sleep 2; n=$((n + 2))
    done
    return 1
}

wait_version() { # version seconds
    local n=0
    while [ "$n" -lt "$2" ]; do
        [ "$(version_now)" = "$1" ] && return 0
        sleep 2; n=$((n + 2))
    done
    return 1
}

# Unpack a package into <base>/<version> and make it `current`.
install_package() { # tarball version
    rm -rf "$T/unpack" && mkdir -p "$T/unpack" "$B"
    tar -xzf "$1" -C "$T/unpack" || return 1
    mv "$T/unpack"/agentmux-headless-* "$B/$2" && ln -sfn "$B/$2" "$B/current"
}

start_server() { # expected version
    ag start --port "$PORT" --secret-store file >"$T/start.log" 2>&1 || { cat "$T/start.log"; return 1; }
    wait_version "$1" 120
}

# A server keeps the release it last checked (by tag) until it restarts, so each case that publishes a release starts a fresh server.
fresh_server() { # version
    ag stop --force >/dev/null 2>&1
    start_server "$1"
}

# The state a refused upgrade must leave: the old version answering, `current` unchanged, no half-unpacked folder.
untouched() { # version
    [ "$(version_now)" = "$1" ] && current_is "$1" && ! grep -q '\.new$' <<< "$(ls "$B")"
}

real() {
    local from="$1" to="$2"
    local tarball="agentmux-headless-$from-linux-x64.tar.gz"
    echo "== real: $from -> $to"
    curl -fsSL -o "$T/$tarball" "https://github.com/agentmuxai/agentmux/releases/download/v$from/$tarball" || { fail "download $tarball"; return; }
    install_package "$T/$tarball" "$from" || { fail "unpack $tarball"; return; }
    start_server "$from" && pass "the previous release's Headless runs as $from" || { fail "the previous release's Headless did not start"; return; }
    ag update --check >"$T/check.log" 2>&1 && grep -q "$from -> $to" "$T/check.log" && pass "update --check finds $to" || { fail "update --check did not find $to"; cat "$T/check.log"; }
    upd 900 --version "$to" >"$T/update.log" 2>&1
    local code=$?
    cat "$T/update.log"
    [ "$code" -eq 0 ] && pass "update --yes ended well" || { fail "update --yes exited $code"; dump_logs; }
    wait_version "$to" 60 && pass "the server answers as $to" || fail "the server does not answer as $to"
    current_is "$to" && pass "current leads to $to" || fail "current does not lead to $to"
    wait_result ok && pass "the result says ok" || fail "the result does not say ok"
    [ "$(cat "$B/upgrade/previous" 2>/dev/null)" = "$from" ] && pass "the previous version is recorded" || fail "the previous version is not $from"
}

# A copy of the W package named as version X (refused before anything runs, so its contents do not matter), published to the local source.
publish() { # folder tarball key-folder
    node "$ROOT/scripts/test-release/make-release.mjs" --origin "$ORIGIN" --private-key "$3/release-private.pem" --out "$1" "$2" >"$T/make-release.log" 2>&1 \
        || { cat "$T/make-release.log"; return 1; }
}

renamed_package() { # from-tarball new-version out-tarball
    local from="$1" ver="$2" out="$3" top="agentmux-headless-$2-linux-x64"
    rm -rf "$T/rename" && mkdir -p "$T/rename" && tar -xzf "$from" -C "$T/rename" || return 1
    mv "$T/rename"/agentmux-headless-* "$T/rename/$top" && printf '%s\n' "$ver" >"$T/rename/$top/VERSION"
    tar -czf "$out" -C "$T/rename" "$top"
}

built() {
    local dir="$1" v w x
    v="$(sed -n 1p "$dir/versions")"; w="$(sed -n 2p "$dir/versions")"
    x="${w%.*}.$(( ${w##*.} + 1 ))"
    echo "== built: $v -> $w (refused releases are $x)"
    local rel="$T/release"; mkdir -p "$rel"
    install_package "$dir/agentmux-headless-$v-linux-x64.tar.gz" "$v" || { fail "unpack the $v package"; return; }
    node "$ROOT/scripts/test-release/serve.mjs" --dir "$rel" --port "$RELEASE_PORT" >"$T/serve.log" 2>&1 &
    SERVE_PID=$!
    sleep 1
    start_server "$v" && pass "$v runs" || { fail "$v did not start"; return; }

    # 1. A package changed after it was signed is refused.
    local pkgx="$T/agentmux-headless-$x-linux-x64.tar.gz"
    renamed_package "$dir/agentmux-headless-$w-linux-x64.tar.gz" "$x" "$pkgx"
    publish "$rel" "$pkgx" "$dir/key" || { fail "make the $x release"; return; }
    printf 'x' >>"$(find "$rel" -name "agentmux-headless-$x-linux-x64.tar.gz" | head -n 1)"
    upd 600 >"$T/tampered.log" 2>&1; local code=$?
    [ "$code" -ne 0 ] && grep -qiE "larger than|size|hash|sha" "$T/tampered.log" && untouched "$v" && pass "a package changed after it was signed is refused" || { fail "a changed package was not refused as one"; cat "$T/tampered.log"; }

    # 2. A release signed by another key is refused.
    fresh_server "$v" || { fail "$v did not start again"; return; }
    rm -rf "$rel" && mkdir -p "$rel"
    publish "$rel" "$pkgx" "$dir/other-key" || { fail "make the $x release with the other key"; return; }
    upd 600 >"$T/otherkey.log" 2>&1; code=$?
    [ "$code" -ne 0 ] && grep -qi "signature" "$T/otherkey.log" && untouched "$v" && pass "a release signed by another key is refused" || { fail "another key's release was not refused as one"; cat "$T/otherkey.log"; }

    # 3. A program that will not start is refused at the start test, before anything stops.
    fresh_server "$v" || { fail "$v did not start again"; return; }
    local top="agentmux-headless-$x-linux-x64"
    rm -rf "$T/nostart" && mkdir -p "$T/nostart" && tar -xzf "$pkgx" -C "$T/nostart"
    printf '#!/bin/sh\nexit 1\n' >"$T/nostart/$top/bin/agentmux" && chmod +x "$T/nostart/$top/bin/agentmux"
    mkdir -p "$T/nostart-out" && tar -czf "$T/nostart-out/$top.tar.gz" -C "$T/nostart" "$top"
    rm -rf "$rel" && mkdir -p "$rel"
    publish "$rel" "$T/nostart-out/$top.tar.gz" "$dir/key" || { fail "make the release with a program that will not start"; return; }
    upd 600 >"$T/nostart.log" 2>&1; code=$?
    [ "$code" -ne 0 ] && grep -qi "will not start" "$T/nostart.log" && untouched "$v" && pass "a program that will not start is refused and $v keeps running" || { fail "a program that will not start was not refused"; cat "$T/nostart.log"; }

    # 4. A new version whose server never answers is rolled back to $v (the helper waits several minutes).
    fresh_server "$v" || { fail "$v did not start again"; return; }
    rm -rf "$T/hang" && mkdir -p "$T/hang" && tar -xzf "$dir/agentmux-headless-$w-linux-x64.tar.gz" -C "$T/hang"
    printf '#!/bin/sh\nexec /bin/sleep 100000\n' >"$T/hang/agentmux-headless-$w-linux-x64/bin/agentmux-srv" && chmod +x "$T/hang/agentmux-headless-$w-linux-x64/bin/agentmux-srv"
    mkdir -p "$T/hang-out" && tar -czf "$T/hang-out/agentmux-headless-$w-linux-x64.tar.gz" -C "$T/hang" "agentmux-headless-$w-linux-x64"
    rm -rf "$rel" && mkdir -p "$rel"
    publish "$rel" "$T/hang-out/agentmux-headless-$w-linux-x64.tar.gz" "$dir/key" || { fail "make the release whose server never answers"; return; }
    upd 1500 >"$T/hang.log" 2>&1
    cat "$T/hang.log"
    wait_version "$v" 900 && current_is "$v" && wait_result rolled_back && pass "a new version that never answers is rolled back to $v" || { fail "no rollback to $v"; cat "$B/upgrade/helper.log" 2>/dev/null; }

    # 5. The upgrade itself passes. The rolled-back folder stays on disk and a staged folder is used as it is, so clear the one case 4
    #    staged with its stand-in server: the good package has to be downloaded and unpacked.
    rm -rf "$B/$w" "$B/$w.new"
    fresh_server "$v" || { fail "$v did not start again"; return; }
    rm -rf "$rel" && mkdir -p "$rel"
    publish "$rel" "$dir/agentmux-headless-$w-linux-x64.tar.gz" "$dir/key" || { fail "make the $w release"; return; }
    upd 900 >"$T/pass.log" 2>&1; code=$?
    cat "$T/pass.log"
    [ "$code" -eq 0 ] && wait_version "$w" 60 && current_is "$w" && wait_result ok && pass "the upgrade to $w passes" || { fail "the upgrade to $w did not pass"; cat "$B/upgrade/helper.log" 2>/dev/null; }
}

# The pre-publish rehearsal: the previous release's program, unmodified, against the real signed candidate that a server (started by
# scripts/upgrade-rehearsal/rehearse.sh) answers for as GitHub. Each case starts from a clean install of the previous release.
# The waits below add up, in the worst case (every case failing at its limit), to about 34 minutes with the server starts and result waits; the
# jobs that run this have a 45-minute limit, so a failing run ends here with its case table and not at the job's limit. A healthy run takes
# about 6 minutes, 5 of them case 3, whose wait is longer than the helper's grace period (about 5 minutes) before it rolls back.
rehearsal() { # from to from-package release-folder
    local from="$1" to="$2" prev="$3" rel="$4"
    local pkg="agentmux-headless-$to-$PLATFORM.tar.gz"
    echo "== rehearsal: $from -> $to"
    [ -f "$prev" ] && [ -f "$rel/$pkg" ] && [ -n "${REHEARSAL_TAMPER_FLAG:-}" ] || { fail "the rehearsal needs the previous package, $rel/$pkg and REHEARSAL_TAMPER_FLAG"; return; }

    # A clean install of the previous release, running as $from.
    clean_install() {
        ag stop --force >/dev/null 2>&1
        rm -rf "$B" "$T/data" "$REHEARSAL_TAMPER_FLAG"
        install_package "$prev" "$from" || { fail "unpack the previous release's package"; return 1; }
        start_server "$from" || { fail "the previous release's Headless did not start as $from"; return 1; }
    }

    # 1. The upgrade: the previous release finds the candidate, verifies its signed manifest and every file it uses, stages it, hands
    #    over, and the candidate answers.
    echo "-- case 1: the upgrade"
    if clean_install; then
        pass "the previous release's Headless runs as $from"
        ag update --check >"$T/check.log" 2>&1 && grep -q "$from -> $to" "$T/check.log" && pass "update --check finds $to as the latest release" || { fail "update --check did not find $to"; cat "$T/check.log"; }
        upd 300 --version "$to" >"$T/update.log" 2>&1
        local code=$?
        cat "$T/update.log"
        [ "$code" -eq 0 ] && pass "update --yes ended well" || { fail "update --yes exited $code"; dump_logs; }
        wait_version "$to" 120 && pass "the candidate answers as $to" || fail "the candidate does not answer as $to"
        current_is "$to" && pass "current leads to $to" || fail "current does not lead to $to"
        wait_result ok && pass "the result says ok" || fail "the result does not say ok"
        [ "$(cat "$B/upgrade/previous" 2>/dev/null)" = "$from" ] && pass "the previous version is recorded" || fail "the previous version is not $from"
        grep -q '\.new$' <<< "$(ls "$B")" && fail "a half-unpacked folder remains" || pass "no half-unpacked folder remains"
    fi

    # 2. A changed file is refused (the case that shows the rehearsal can fail): the server adds a byte to the package it serves, the
    #    release's own answer still names the real size and digest.
    echo "-- case 2: a changed file is refused"
    if clean_install; then
        touch "$REHEARSAL_TAMPER_FLAG"
        upd 120 --version "$to" >"$T/tampered.log" 2>&1; local code=$?
        rm -f "$REHEARSAL_TAMPER_FLAG"
        if [ "$code" -ne 0 ] && grep -qiE "larger than|size|hash|sha" "$T/tampered.log" && untouched "$from"; then
            pass "a changed file is refused, $from keeps answering and nothing is left half-unpacked"
            echo "    the refusal: $(grep -iE 'larger than|size|hash|sha' "$T/tampered.log" | head -n 1 | cut -c1-240)"
        else
            fail "a changed file was not refused as one"; cat "$T/tampered.log"; dump_logs
        fi
    fi

    # 3. Rollback: the candidate's server program is replaced in the staged copy only (a staged folder is used as it is), so the helper
    #    starts a candidate that never answers and puts the previous version back. The helper waits several minutes.
    echo "-- case 3: a candidate whose server never answers is rolled back"
    if clean_install; then
        rm -rf "$T/hang" && mkdir -p "$T/hang" && tar -xzf "$rel/$pkg" -C "$T/hang" || { fail "unpack the candidate's package"; return; }
        mv "$T/hang"/agentmux-headless-* "$B/$to" || { fail "stage the candidate"; return; }
        printf '#!/bin/sh\nexec /bin/sleep %s\n' "$HANG_SECONDS" >"$B/$to/bin/agentmux-srv" && chmod +x "$B/$to/bin/agentmux-srv"
        upd 600 --version "$to" >"$T/hang.log" 2>&1
        cat "$T/hang.log"
        wait_version "$from" 420 && current_is "$from" && wait_result rolled_back && pass "a candidate whose server never answers is rolled back to $from" || { fail "no rollback to $from"; cat "$B/upgrade/helper.log" 2>/dev/null; }
    fi
}

case "$MODE" in
    real) [ $# -eq 3 ] || { echo "usage: run.sh real <from> <to>" >&2; exit 2; }; real "$2" "$3" ;;
    built) [ $# -eq 2 ] && [ -s "$2/versions" ] || { echo "usage: run.sh built <folder made by build-test-packages.sh>" >&2; exit 2; }; built "$2" ;;
    rehearsal) [ $# -eq 5 ] || { echo "usage: run.sh rehearsal <from> <to> <from package> <release folder>" >&2; exit 2; }; rehearsal "$2" "$3" "$4" "$5" ;;
    *) echo "usage: run.sh real <from> <to> | run.sh built <folder> | run.sh rehearsal <from> <to> <from package> <release folder>" >&2; exit 2 ;;
esac

echo
if [ "$FAILED" -eq 0 ]; then echo "all cases passed"; else echo "$FAILED case(s) FAILED"; exit 1; fi

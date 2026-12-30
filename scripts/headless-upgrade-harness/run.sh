#!/usr/bin/env bash
# Headless upgrade harness: a Headless install (direct start, as in a container: no systemd --user) upgrades itself with
# `agentmux update --yes`, from a person's login (docs/specs/SPEC_HEADLESS_UPGRADES_ITSELF_2026_12_03.md section 9).
#
#   run.sh real  <from> <to>      the published Headless <from> upgrades to the published release <to> (the real signed manifest)
#   run.sh built <folder>         the test-only builds of build-test-packages.sh against a local release server: an update from a
#                                 run that is not shown to be the person's starts nothing, the upgrade passes, a package changed
#                                 after it was signed is refused, a release signed by another key is refused, a program that will
#                                 not start is refused, and a new version that never answers is rolled back
#   run.sh rehearsal <from> <to> <from package> <release folder>
#                                 the pre-publish rehearsal (scripts/upgrade-rehearsal/rehearse.sh runs it, and sets the
#                                 network up first): the previous release's unmodified package <from package> upgrades to the
#                                 real signed candidate <to>, whose files are in <release folder> and are served under GitHub's own
#                                 host names, so the program under test is the one people run. Three cases: the upgrade passes, a
#                                 changed file is refused, and a candidate whose server never answers is rolled back. It needs
#                                 REHEARSAL_TAMPER_FLAG: the file whose existence makes that server change the candidate's package.
#
# Needs Linux x64 or macOS arm64 (the rehearsal only; the other modes Linux x64), curl, tar and (for `built`) node. On macOS also a
# desktop session (a GitHub-hosted runner has one): the update is started in Apple's Terminal, because the server takes a run for the
# person's on a Mac only from Terminal or from an ssh login from another computer (crates/srv/src/server/person_run_macos.rs). On Linux also
# sudo, ip, ssh and sshd, and for `built` systemd: the server starts an upgrade only for a run that is shown to be the person's, so
# the update is typed over ssh, on a terminal, to an sshd of this run's own (keys made for the run, stopped at the end). The login
# comes from a network namespace of the run's own, over a veth pair: the server takes no ssh session while this computer has one
# open to itself, so a login over loopback is refused.
# Everything else runs in a temporary HOME; nothing outside it is touched. It prints `PASS`/`FAIL` lines and exits 1 when a case
# fails. `HARNESS_PORT` (default 7391) is the server's web port, `HARNESS_SSH_PORT` (default 47392) the sshd's.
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
SSH_PORT="${HARNESS_SSH_PORT:-47392}"
RELEASE_PORT=47391
# The veth pair of the login (documentation addresses): the sshd listens on this side, the login comes from the namespace's.
NEAR=192.0.2.1
FAR=192.0.2.2
NS="amharness$$"
NS_MADE=""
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
    [ ! -s "$T/ssh/pid" ] || sudo kill "$(cat "$T/ssh/pid")" 2>/dev/null || true
    # The pair goes with its far end.
    [ -z "$NS_MADE" ] || sudo ip netns del "$NS" 2>/dev/null || true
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

# The other end of the login: a namespace joined to this computer by a veth pair.
start_namespace() {
    command -v ip >/dev/null 2>&1 || { echo "ip is needed (iproute2)"; return 1; }
    sudo ip netns add "$NS" && NS_MADE=1 &&
        sudo ip link add "amh$$" type veth peer name "amp$$" && sudo ip link set "amp$$" netns "$NS" &&
        sudo ip addr add "$NEAR/30" dev "amh$$" && sudo ip link set "amh$$" up &&
        sudo ip -n "$NS" addr add "$FAR/30" dev "amp$$" && sudo ip -n "$NS" link set "amp$$" up
}

# Runs a command in that namespace as this user: from_outside <seconds> <command...>. The limit is inside: sudo does not pass on a
# signal from its own process group, so a `timeout` around it would not stop a command that hangs.
from_outside() {
    local limit="$1"; shift
    sudo ip netns exec "$NS" sudo -u "$(id -un)" timeout "$limit" "$@"
}

# An sshd a person can log in to: only this user, only with this run's key.
start_sshd() {
    local d="$T/ssh" me sshd
    me="$(id -un)"; sshd="$(PATH="$PATH:/usr/sbin:/sbin" command -v sshd)" || { echo "sshd is needed (openssh-server)"; return 1; }
    mkdir -m 700 "$d" && ssh-keygen -q -t ed25519 -N '' -f "$d/host" && ssh-keygen -q -t ed25519 -N '' -f "$d/id" || return 1
    start_namespace || return 1
    # The server counts every port root listens on as ssh's when a part of the ssh server's configuration can't be read, and a
    # hosted runner keeps one file of it to root: any root service this computer happens to be connected to then refuses the
    # update. Only on a machine that is thrown away after the job.
    [ "${RUNNER_ENVIRONMENT:-}" != github-hosted ] || sudo chmod a+r /etc/ssh/sshd_config.d/*.conf 2>/dev/null || true
    echo "[$NEAR]:$SSH_PORT $(cut -d' ' -f1,2 "$d/host.pub")" >"$d/known_hosts"
    printf '%s\n' "Port $SSH_PORT" "ListenAddress $NEAR" "HostKey $d/host" "PidFile $d/pid" "AllowUsers $me" "AuthorizedKeysFile $d/id.pub" \
        "AuthenticationMethods publickey" "UsePAM yes" "StrictModes no" >"$d/config"
    sudo mkdir -p /run/sshd && sudo "$sshd" -f "$d/config" -E "$d/log" || return 1
    [ "$(from_outside 60 "${LOGIN[@]}" echo logged in </dev/null)" = "logged in" ] || { echo "no login over ssh:"; sudo cat "$d/log"; return 1; }
}
LOGIN=(ssh -F none -i "$T/ssh/id" -p "$SSH_PORT" -o IdentitiesOnly=yes -o BatchMode=yes -o StrictHostKeyChecking=yes
    -o "UserKnownHostsFile=$T/ssh/known_hosts" -o LogLevel=ERROR "$(id -un)@$NEAR")

# Runs a command in a window of Apple's Terminal, as a person at this Mac does: in_terminal <seconds> <command...>. Terminal is not
# a child of this script, so the command goes into a .command file that writes its output and then its exit code to files. The limit
# is inside that file (a perl alarm, exit 142), and the wait here allows 90 seconds more for Terminal to open. The file gets a new
# login shell's environment, not this script's: the command has to carry what it needs.
in_terminal() {
    local limit="$1"; shift
    local d waited=0
    d="$(mktemp -d "$T/terminal.XXXXXX")" || return 1
    {
        echo '#!/bin/bash'
        printf 'perl -e %q %s %s >%q 2>&1\n' 'alarm shift; exec @ARGV or exit 127' "$limit" "$(printf '%q ' "$@")" "$d/out"
        printf 'echo $? >%q && mv %q %q\n' "$d/code.new" "$d/code.new" "$d/code"
    } >"$d/run.command"
    chmod +x "$d/run.command" && open -a Terminal "$d/run.command" || { echo "Terminal could not be opened"; return 1; }
    while [ ! -f "$d/code" ]; do
        if [ "$waited" -ge $((limit + 90)) ]; then
            echo "no exit code from the command in Terminal after $waited seconds (session: $(launchctl managername 2>&1))"
            cat "$d/out" 2>/dev/null
            ps -axo pid,ppid,user,tty,command | grep -i '[t]erminal' | cut -c1-200
            pkill -f "$d/" 2>/dev/null
            return 124
        fi
        sleep 1; waited=$((waited + 1))
    done
    cat "$d/out"
    return "$(cat "$d/code")"
}

# `update --yes --now`, bounded: the command follows an upgrade for up to 30 minutes, and a hung one must not hold the job. It is
# typed the way the server takes for the person's: on Linux at another machine, in a terminal over ssh; on macOS in Terminal.
upd() {
    local limit="$1"; shift
    local run=(env "HOME=$HOME" "$B/current/bin/agentmux" "${H[@]}" update --yes --now "$@")
    [ "$PLATFORM" != macos-arm64 ] || { in_terminal "$limit" "${run[@]}"; return; }
    from_outside "$limit" "${LOGIN[@]}" -tt "$(printf '%q ' "${run[@]}")" </dev/null | tr -d '\r' | tee "$T/upd.out"
    local code=$?
    ! grep -q "connection from this computer to itself" "$T/upd.out" || why_refused
    return "$code"
}
# What the server reads to decide that (crates/srv-core/src/backend/ssh_from_here.rs), as it stands right after such a refusal. It
# goes to its own file, printed at the end: the cases search a run's output for their own words.
why_refused() {
    {
        echo "--- ssh configuration"; ls -l /etc/ssh/sshd_config /etc/ssh/sshd_config.d/
        echo "--- listening"; sudo ss -Htlnpe
        echo "--- connections, in every state: the check counts more than the established ones"; sudo ss -Htanp
        echo "--- unix sockets naming ssh"; grep -i ssh /proc/net/unix
    } >"$T/refused-why.log" 2>&1
}
# The same command as a job of the system's service manager, as a timer starts one: nothing shows whose it is.
upd_as_a_job() {
    timeout "$1" sudo systemd-run --quiet --collect --pipe --wait --uid="$(id -u)" --gid="$(id -g)" --setenv="HOME=$HOME" \
        "$B/current/bin/agentmux" "${H[@]}" update --yes --now
}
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

    # 1. An update from a run that is not shown to be the person's starts nothing, with a good release there to go to: case 6 is the
    #    same command and the same release, from a login.
    publish "$rel" "$dir/agentmux-headless-$w-linux-x64.tar.gz" "$dir/key" || { fail "make the $w release"; return; }
    upd_as_a_job 300 >"$T/job.log" 2>&1; local code=$?
    sleep 5
    [ "$code" -ne 0 ] && grep -q "could not be tied to the person's own terminal" "$T/job.log" && untouched "$v" && [ ! -e "$B/upgrade/result.json" ] \
        && pass "an update that is not shown to be the person's starts nothing" || { fail "an update from a job (exit $code) was not refused as one that is not the person's"; cat "$T/job.log"; }

    # 2. A package changed after it was signed is refused.
    fresh_server "$v" || { fail "$v did not start again"; return; }
    rm -rf "$rel" "$B/$w" "$B/$w.new" && mkdir -p "$rel"
    local pkgx="$T/agentmux-headless-$x-linux-x64.tar.gz"
    renamed_package "$dir/agentmux-headless-$w-linux-x64.tar.gz" "$x" "$pkgx"
    publish "$rel" "$pkgx" "$dir/key" || { fail "make the $x release"; return; }
    printf 'x' >>"$(find "$rel" -name "agentmux-headless-$x-linux-x64.tar.gz" | head -n 1)"
    upd 600 >"$T/tampered.log" 2>&1; code=$?
    [ "$code" -ne 0 ] && grep -qiE "larger than|size|hash|sha" "$T/tampered.log" && untouched "$v" && pass "a package changed after it was signed is refused" || { fail "a changed package was not refused as one"; cat "$T/tampered.log"; }

    # 3. A release signed by another key is refused.
    fresh_server "$v" || { fail "$v did not start again"; return; }
    rm -rf "$rel" && mkdir -p "$rel"
    publish "$rel" "$pkgx" "$dir/other-key" || { fail "make the $x release with the other key"; return; }
    upd 600 >"$T/otherkey.log" 2>&1; code=$?
    [ "$code" -ne 0 ] && grep -qi "signature" "$T/otherkey.log" && untouched "$v" && pass "a release signed by another key is refused" || { fail "another key's release was not refused as one"; cat "$T/otherkey.log"; }

    # 4. A program that will not start is refused at the start test, before anything stops.
    fresh_server "$v" || { fail "$v did not start again"; return; }
    local top="agentmux-headless-$x-linux-x64"
    rm -rf "$T/nostart" && mkdir -p "$T/nostart" && tar -xzf "$pkgx" -C "$T/nostart"
    printf '#!/bin/sh\nexit 1\n' >"$T/nostart/$top/bin/agentmux" && chmod +x "$T/nostart/$top/bin/agentmux"
    mkdir -p "$T/nostart-out" && tar -czf "$T/nostart-out/$top.tar.gz" -C "$T/nostart" "$top"
    rm -rf "$rel" && mkdir -p "$rel"
    publish "$rel" "$T/nostart-out/$top.tar.gz" "$dir/key" || { fail "make the release with a program that will not start"; return; }
    upd 600 >"$T/nostart.log" 2>&1; code=$?
    [ "$code" -ne 0 ] && grep -qi "will not start" "$T/nostart.log" && untouched "$v" && pass "a program that will not start is refused and $v keeps running" || { fail "a program that will not start was not refused"; cat "$T/nostart.log"; }

    # 5. A new version whose server never answers is rolled back to $v (the helper waits several minutes).
    fresh_server "$v" || { fail "$v did not start again"; return; }
    rm -rf "$T/hang" && mkdir -p "$T/hang" && tar -xzf "$dir/agentmux-headless-$w-linux-x64.tar.gz" -C "$T/hang"
    printf '#!/bin/sh\nexec /bin/sleep 100000\n' >"$T/hang/agentmux-headless-$w-linux-x64/bin/agentmux-srv" && chmod +x "$T/hang/agentmux-headless-$w-linux-x64/bin/agentmux-srv"
    mkdir -p "$T/hang-out" && tar -czf "$T/hang-out/agentmux-headless-$w-linux-x64.tar.gz" -C "$T/hang" "agentmux-headless-$w-linux-x64"
    rm -rf "$rel" && mkdir -p "$rel"
    publish "$rel" "$T/hang-out/agentmux-headless-$w-linux-x64.tar.gz" "$dir/key" || { fail "make the release whose server never answers"; return; }
    upd 1500 >"$T/hang.log" 2>&1
    cat "$T/hang.log"
    wait_version "$v" 900 && current_is "$v" && wait_result rolled_back && pass "a new version that never answers is rolled back to $v" || { fail "no rollback to $v"; cat "$B/upgrade/helper.log" 2>/dev/null; }

    # 6. The upgrade itself passes. The rolled-back folder stays on disk and a staged folder is used as it is, so clear the one case 5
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
# The waits below add up, in the worst case (every case failing at its limit), to about 34 minutes with the server starts and result waits
# (on macOS about 40, with case 4 and the time allowed for Terminal to open); the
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

    # 4. macOS only (on Linux `built` has this case): a run nothing shows to be the person's starts nothing, with the candidate there
    #    to go to: case 1 is the same command from Terminal. Releases before 0.60.98 took any run outside an agent's tree for the
    #    person's on a Mac, so there is nothing to test on them.
    [ "$PLATFORM" = macos-arm64 ] || return 0
    echo "-- case 4: a run that is not shown to be the person's starts nothing"
    if [ "$(printf '%s\n%s\n' 0.60.98 "$from" | sort -V | head -n 1)" != 0.60.98 ]; then
        echo "    not run: v$from is older than 0.60.98"
    elif clean_install; then
        timeout 120 env "HOME=$HOME" "$B/current/bin/agentmux" "${H[@]}" update --yes --now --version "$to" </dev/null >"$T/unshown.log" 2>&1
        local refused=$?
        sleep 5
        if [ "$refused" -ne 0 ] && grep -q "could not be tied to the person's own terminal" "$T/unshown.log" && untouched "$from" && [ ! -e "$B/upgrade/result.json" ]; then
            pass "an update that is not shown to be the person's starts nothing"
        else
            fail "an update that is not the person's (exit $refused) was not refused as one"; cat "$T/unshown.log"
        fi
    fi
}

ready() {
    if [ "$PLATFORM" = macos-arm64 ]; then
        local said; said="$(in_terminal 60 echo ran in Terminal)"
        [ "$said" = "ran in Terminal" ] || { echo "$said"; echo "the harness could not run a command in Terminal, so no case ran"; exit 1; }
    else
        start_sshd || { echo "the harness could not log in over ssh, so no case ran"; exit 1; }
    fi
}
case "$MODE" in
    real) [ $# -eq 3 ] || { echo "usage: run.sh real <from> <to>" >&2; exit 2; }; ready; real "$2" "$3" ;;
    built) [ $# -eq 2 ] && [ -s "$2/versions" ] || { echo "usage: run.sh built <folder made by build-test-packages.sh>" >&2; exit 2; }; ready; built "$2" ;;
    rehearsal) [ $# -eq 5 ] || { echo "usage: run.sh rehearsal <from> <to> <from package> <release folder>" >&2; exit 2; }; ready; rehearsal "$2" "$3" "$4" "$5" ;;
    *) echo "usage: run.sh real <from> <to> | run.sh built <folder> | run.sh rehearsal <from> <to> <from package> <release folder>" >&2; exit 2 ;;
esac

[ ! -s "$T/refused-why.log" ] || { echo "--- what the server reads, after a run it refused"; cat "$T/refused-why.log"; }
echo
if [ "$FAILED" -eq 0 ]; then echo "all cases passed"; else echo "$FAILED case(s) FAILED"; exit 1; fi

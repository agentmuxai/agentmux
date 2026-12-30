#!/usr/bin/env bash
# Copyright 2026, AgentMux Corp.
# SPDX-License-Identifier: Apache-2.0
#
# ci-nextest-run.test.sh — tests for ci-nextest-run.sh: the retry of a stalled attempt, no retry of a failure, the
# memory-pressure rule, the readings the stalled run of 2026-11-14 produced, the sampler, the cargo job limit and the build order. The
# cargo commands are replaced by CI_ATTEMPT_CMD (or a stub cargo) and the monitor is off.
#
# Usage: bash scripts/ci-nextest-run.test.sh   (exit 0 = all pass)
set -uo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
SCRIPT="$HERE/ci-nextest-run.sh"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
pass=0
fail=0
ok() { pass=$((pass + 1)); printf '  PASS  %s\n' "$1"; }
bad() { fail=$((fail + 1)); printf '  FAIL  %s\n     -> %s\n' "$1" "${2:-}"; }

# run <name> <expected exit> <expected attempts> <attempt command> [limit seconds]; leaves $out.
run() {
    local name=$1 want=$2 attempts=$3 cmd=$4 limit=${5:-30}
    local dir="$TMP/$name"
    mkdir -p "$dir"
    out=$(STUB="$dir" CI_MONITOR=0 CI_CEILING=0 CI_TRACE_FILE="$dir/trace" CI_BUILD_LOG="$dir/build" \
        CI_ATTEMPT1_SECONDS=$limit CI_ATTEMPT2_SECONDS=$limit CI_ATTEMPT_CMD="$cmd" bash "$SCRIPT" 2>&1)
    local got=$? n
    n=$(cat "$dir/n" 2>/dev/null || echo 0)
    if [ "$got" = "$want" ] && [ "$n" = "$attempts" ]; then ok "$name"; else bad "$name" "exit $got (want $want), $n attempts (want $attempts): $out"; fi
}

COUNT='n=$(cat "$STUB/n" 2>/dev/null || echo 0); echo $((n + 1)) > "$STUB/n"'

echo "attempts"
run passes 0 1 "$COUNT"
run "a test failure is not retried" 100 1 "$COUNT; exit 100"
run "a compile error is not retried" 101 1 "$COUNT; exit 101"
run "a stalled attempt is retried once and can pass" 0 2 "$COUNT; if [ \$n -eq 0 ]; then sleep 20; fi" 1
run "a stall twice fails with the timeout status" 124 2 "$COUNT; sleep 20" 1
run "a signal (the runner's shutdown) is retried" 0 2 "$COUNT; if [ \$n -eq 0 ]; then exit 143; fi"
grep -q "stalled" <<< "$out" && ok "the retry is announced" || bad "the retry is announced" "$out"

echo "the stall message names where the trace is"
run "a second stall says so" 124 2 "$COUNT; sleep 20" 1
grep -q "stalled twice" <<< "$out" && ok "second stall is named" || bad "second stall is named" "$out"

echo "a starved sampler ends the attempt"
# A beat as old as the epoch is what a sampler that has stopped looks like. The attempt is ended long before its limit,
# and retried.
SECONDS=0
CI_STARVED_CHECK_SECONDS=1 run "a sampler that stopped ends the attempt, which is retried" 0 2 "$COUNT; if [ \$n -eq 0 ]; then echo 1 > \"\$CI_TRACE_FILE.beat\"; sleep 60; fi" 90
[ "$SECONDS" -lt 45 ] && ok "it did not wait for the limit" || bad "it did not wait for the limit" "${SECONDS}s"
grep -q "the machine has starved" <<< "$out" && ok "the reason is said" || bad "the reason is said" "$out"
CI_STARVED_CHECK_SECONDS=1 run "a recent sample leaves the attempt alone" 0 1 "$COUNT; printf '%(%s)T\\n' -1 > \"\$CI_TRACE_FILE.beat\"; sleep 3"
CI_STARVED_CHECK_SECONDS=1 run "no sample at all leaves the attempt alone" 0 1 "$COUNT; sleep 3"

echo "another step under the same guard"
# CI_STEP_NAME puts the step's name in the messages, which say "nextest" when it is not set (the server package build uses it).
out=$(STUB="$TMP/named" CI_STEP_NAME="server package build" CI_MONITOR=0 CI_CEILING=0 CI_TRACE_FILE="$TMP/named.trace" CI_BUILD_LOG="$TMP/named.build" \
    CI_ATTEMPT1_SECONDS=1 CI_ATTEMPT2_SECONDS=1 CI_ATTEMPT_CMD="sleep 20" bash "$SCRIPT" 2>&1)
grep -q "The server package build step stalled twice" <<< "$out" && ok "the step's name is in the stall message" || bad "the step's name is in the stall message" "$out"
grep -q "nextest" <<< "$out" && bad "no stray nextest in the messages" "$out" || ok "no stray nextest in the messages"
run "the default name is nextest" 124 2 "$COUNT; sleep 20" 1
grep -q "The nextest step stalled" <<< "$out" && ok "the default name is nextest" || bad "the default name is nextest" "$out"

echo "memory pressure"
# shellcheck source=ci-nextest-run.sh
source "$SCRIPT"
pressure_high 100 100 && ok "little memory and little swap" || bad "little memory and little swap"
pressure_high 400 8000 && bad "plenty of swap is not pressure above 300 MB" || ok "plenty of swap is not pressure above 300 MB"
pressure_high 299 8000 && ok "under 300 MB is pressure whatever the swap" || bad "under 300 MB is pressure whatever the swap"
pressure_high 300 8000 && bad "300 MB with swap to spare is not pressure" || ok "300 MB with swap to spare is not pressure"
pressure_high 437 12000 && bad "the lowest healthy run (437 MB) is not pressure" || ok "the lowest healthy run (437 MB) is not pressure"
pressure_high 4000 100 && bad "plenty of memory is not pressure" || ok "plenty of memory is not pressure"
pressure_high 511 1023 && ok "just under both limits" || bad "just under both limits"
pressure_high 512 1023 && bad "at the memory limit is not pressure" || ok "at the memory limit is not pressure"

echo "stalled status"
FIRED="$TMP/fired"
for s in 124 137 143; do stalled "$s" && ok "status $s is a stall" || bad "status $s is a stall"; done
for s in 1 100 101; do stalled "$s" && bad "status $s is not a stall" || ok "status $s is not a stall"; done
: > "$FIRED"
stalled 101 && ok "any status after the watchdog fired is a stall" || bad "any status after the watchdog fired is a stall"

echo "the stall of PR 7232 (run 43538724481, 2026-11-14): the readings its trace holds"
# The last samples before the freeze (mem_avail MB, swap_free MB), then the one 20 minutes 49 seconds later. The old rule
# fired on none of them, and neither would any threshold that does not also fire on a healthy run (the lowest of 26
# healthy runs read 338 MB available): the freeze comes between two samples, and the sampler goes dark.
strikes=0
fired=no
for r in "1732 15359" "1289 15359" "1080 15359" "834 15359" "501 14358" "809 12841" "701 12789" "1560 12124" "1278 12139" "1571 12126" "724 11504"; do
    # shellcheck disable=SC2086
    set -- $r
    judge "$strikes" "$1" "$2" 5
    strikes=$STRIKES
    [ "$strikes" -ge 3 ] && fired=yes
done
[ "$fired" = no ] && ok "none of the samples before the freeze reaches the trigger" || bad "none of the samples before the freeze reaches the trigger"
judge 0 816 11199 1249
[ "$STRIKES" -ge 3 ] && ok "a sampler starved for 20 minutes on a machine with 816 MB free fires at once" || bad "a sampler starved for 20 minutes fires at once" "$STRIKES"
judge 0 625 15000 8
[ "$STRIKES" -ge 3 ] && bad "the longest gap of a healthy run (8 s, 625 MB) is not a stall" || ok "the longest gap of a healthy run (8 s, 625 MB) is not a stall"
judge 0 14000 15000 25
[ "$STRIKES" -ge 3 ] && bad "a late sample on an idle machine is not memory" || ok "a late sample on an idle machine is not memory"
judge 2 100 100 5
[ "$STRIKES" -ge 3 ] && ok "the third strike in a row fires" || bad "the third strike in a row fires" "$STRIKES"
judge 2 4000 15000 5
[ "$STRIKES" -eq 0 ] && ok "a good reading clears the strikes" || bad "a good reading clears the strikes" "$STRIKES"

echo "the sampler starts no process and reads real figures"
sample
grep -Eq '^\[resources\] [0-9]{2}:[0-9]{2}:[0-9]{2} mem_avail=[0-9]+MB swap_free=[0-9]+MB mem_used=[0-9]+MB swap_used=[0-9]+MB demand=[0-9]+MB top=[^ ]+:[0-9]+MB top2=[^ ]+:[0-9]+MB psi_full10=[0-9.na]+$' <<< "$SAMPLE" && ok "a sample line has every field" || bad "a sample line has every field" "$SAMPLE"
read_mem
[ "$MEM_AVAIL_MB" -gt 0 ] && [ "$MEM_USED_MB" -gt 0 ] && [ "$SWAP_USED_MB" -ge 0 ] && ok "memory figures are read" || bad "memory figures are read" "$MEM_AVAIL_MB $MEM_USED_MB $SWAP_USED_MB"
top_process
[ -n "$TOP_PID" ] && [ -d "/proc/$TOP_PID" ] && ok "the biggest process exists" || bad "the biggest process exists" "$TOP_PID"
top_process runner-safe
case "$TOP_COMM" in bash | ps | awk | Runner* | dotnet* | systemd* | sshd*) bad "the watchdog never picks a shell or the runner" "$TOP_COMM" ;; *) ok "the watchdog never picks a shell or the runner" ;; esac

# The attempt asks the bindings check after its export tests; here a stub that says it ran stands in for it.
printf 'echo "bindings-check $*"\nexit "${STUB_BINDINGS_STATUS:-0}"\n' > "$TMP/bindings-check.sh"
export CI_BINDINGS_CHECK="$TMP/bindings-check.sh"

echo "the cargo job limit"
STUB_BIN="$TMP/stubbin"
mkdir -p "$STUB_BIN"
printf '#!/usr/bin/env bash\necho "cargo $*: CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-unset}"\n' > "$STUB_BIN/cargo"
chmod +x "$STUB_BIN/cargo"
for mode in pr queue; do
    for jobs in "" 3; do
        log="$TMP/jobs-$mode-$jobs.log"
        in_queue=""
        [ "$mode" = queue ] && in_queue=true
        env PATH="$STUB_BIN:$PATH" IN_QUEUE=$in_queue CI_BUILD_LOG="$log" CI_TRACE_FILE="$TMP/jobs.trace" ${jobs:+CI_CARGO_JOBS=$jobs} bash "$SCRIPT" --attempt > /dev/null 2>&1
        want=${jobs:-2}
        if grep -q "CARGO_BUILD_JOBS=$want" "$log" && ! grep -q "CARGO_BUILD_JOBS=unset" "$log"; then ok "$mode lane builds with $want jobs"; else bad "$mode lane builds with $want jobs" "$(cat "$log")"; fi
    done
done

echo "the last build of a PR attempt (2026-11-16: two rustc at once peaked at 14.5 GB of 15.6)"
log="$TMP/final-pr.log"
rm -f "$log"
env PATH="$STUB_BIN:$PATH" IN_QUEUE="" CI_BUILD_LOG="$log" CI_TRACE_FILE="$TMP/final.trace" bash "$SCRIPT" --attempt > /dev/null 2>&1
if grep -q 'CARGO_BUILD_JOBS=1$' <<< "$(grep -E -- '--no-run --profile ci' "$log")"; then ok "the PR lane's last build runs with one job"; else bad "the PR lane's last build runs with one job" "$(cat "$log")"; fi
if grep -q 'CARGO_BUILD_JOBS=2$' <<< "$(grep -E -- 'nextest run --profile ci' "$log" | grep -v -- '--no-run')"; then ok "the run after it keeps the attempt's jobs"; else bad "the run after it keeps the attempt's jobs" "$(cat "$log")"; fi
rm -f "$log"
env PATH="$STUB_BIN:$PATH" IN_QUEUE="" CI_BUILD_LOG="$log" CI_TRACE_FILE="$TMP/final.trace" CI_FINAL_JOBS=2 bash "$SCRIPT" --attempt > /dev/null 2>&1
if grep -q 'CARGO_BUILD_JOBS=2$' <<< "$(grep -E -- '--no-run --profile ci' "$log")"; then ok "CI_FINAL_JOBS sets the last build's jobs"; else bad "CI_FINAL_JOBS sets the last build's jobs" "$(cat "$log")"; fi
rm -f "$log"
env PATH="$STUB_BIN:$PATH" IN_QUEUE=true CI_BUILD_LOG="$log" CI_TRACE_FILE="$TMP/final.trace" bash "$SCRIPT" --attempt > /dev/null 2>&1
if grep -q 'CARGO_BUILD_JOBS=1$' <<< "$(grep -E -- '--profile queue' "$log")"; then ok "the queue lane's last build runs with one job"; else bad "the queue lane's last build runs with one job" "$(cat "$log")"; fi
if grep -q 'CARGO_BUILD_JOBS=2$' <<< "$(grep -E -- '--no-run .*--bin agentmux-srv:' "$log")"; then ok "the server layer's build before it keeps the attempt's jobs"; else bad "the server layer's build before it keeps the attempt's jobs" "$(cat "$log")"; fi
rm -f "$log"
env PATH="$STUB_BIN:$PATH" IN_QUEUE="" CI_FINAL_JOBS=4 CI_BUILD_LOG="$log" CI_TRACE_FILE="$TMP/final.trace" bash "$SCRIPT" --attempt 1 > /dev/null 2>&1
if ! grep -q 'CARGO_BUILD_JOBS=[24]' "$log" && grep -q 'CARGO_BUILD_JOBS=1' "$log"; then ok "the retry builds everything with one job"; else bad "the retry builds everything with one job" "$(cat "$log")"; fi

echo "the build order"
# cargo builds a dependency with the features of every package named in a call. A build that names fewer packages than
# the run after it is thrown away: the run compiles the core and the server layer again, both at once (2026-11-15).
# So every nextest call of an attempt names the same packages, the core's harness is built first and the server
# layer's second, and the run comes last.
ARGS_BIN="$TMP/argsbin"
mkdir -p "$ARGS_BIN"
printf '#!/usr/bin/env bash\necho "cargo $*"\n' > "$ARGS_BIN/cargo"
chmod +x "$ARGS_BIN/cargo"
packages() { tr ' ' '\n' | grep -A1 -x -e '-p' | grep -v -x -e '-p' -e '--' | sort | tr '\n' ' '; }
for mode in pr queue; do
    log="$TMP/order-$mode.log"
    in_queue=""
    [ "$mode" = queue ] && in_queue=true
    env PATH="$ARGS_BIN:$PATH" IN_QUEUE=$in_queue CI_BUILD_LOG="$log" CI_TRACE_FILE="$TMP/order.trace" bash "$SCRIPT" --attempt > /dev/null 2>&1
    mapfile -t calls < <(grep "^cargo nextest run" "$log")
    sets=$(for call in "${calls[@]}"; do echo "$call" | packages; echo; done | sort -u | grep -c .)
    if [ "$mode" = queue ]; then
        # The queue has no `--lib` call of its own: the run's call builds the core's harness, after the server layer's
        # (2026-11-24: with the `--lib` call first, the core's harness was compiled twice, 3.5 minutes). Two calls: the
        # server layer's build, then the run.
        [ "${#calls[@]}" -eq 2 ] && [ "$sets" = 1 ] && ok "queue lane: the server layer's build and the run name the same packages"             || bad "queue lane: the server layer's build and the run name the same packages" "$(cat "$log")"
        case "${calls[0]:-}" in *"--no-run"*"--bin agentmux-srv") ok "queue lane: the server layer's harness is built first" ;; *) bad "queue lane: the server layer's harness is built first" "${calls[0]:-}" ;; esac
        if grep -q -- "--lib" <<< "$(grep "^cargo nextest run --no-run" "$log")"; then bad "queue lane: no call builds the core's harness on its own" "$(cat "$log")"; else ok "queue lane: no call builds the core's harness on its own"; fi
        case "${calls[1]:-}" in *"--profile queue"*"--lib"*"--bin agentmux-srv"*"--bin agentmux-mcp"*"--test spawn_no_window_inventory"*) ok "queue lane: the run names every target" ;; *) bad "queue lane: the run names every target" "${calls[1]:-}" ;; esac
        want_calls=2
    else
        # A PR attempt builds everything once, with one job, and then runs: the staged builds before it were thrown away
        # (the last build names every target, which changes the features the core and the server layer are built with).
        want_calls=3
        [ "${#calls[@]}" -eq "$want_calls" ] && [ "$sets" = 1 ] && ok "$mode lane: the one build and the runs name the same packages" \
            || bad "$mode lane: the one build and the runs name the same packages" "$(cat "$log")"
        case "${calls[0]:-}" in *"--no-run"*"--profile ci"*) ok "$mode lane: the build is of every target" ;; *) bad "$mode lane: the build is of every target" "${calls[0]:-}" ;; esac
        if grep -q -e "--lib" -e "--bin agentmux-srv" <<< "$(grep "^cargo nextest run --no-run" "$log")"; then bad "$mode lane: no staged build of the core or the server layer alone" "$(cat "$log")"; else ok "$mode lane: no staged build of the core or the server layer alone"; fi
    fi
    last="${calls[$((want_calls - 1))]:-}"
    case "$last" in *"--no-run"*) bad "$mode lane: the run comes last" "$last" ;; *"--profile"*) ok "$mode lane: the run comes last" ;; *) bad "$mode lane: the run comes last" "$last" ;; esac
done
echo "the queue's two legs"
# Each leg is one half of the targets; together they are what one run with no half named builds and runs.
for half in all server core; do
    log="$TMP/half-$half.log"
    rm -f "$log"
    env PATH="$ARGS_BIN:$PATH" IN_QUEUE=true CI_QUEUE_HALF=$half CI_BUILD_LOG="$log" CI_TRACE_FILE="$TMP/order.trace" bash "$SCRIPT" --attempt > /dev/null 2>&1
done
targets() { grep -h -- "--profile queue" "$@" | grep -o -E -e '--lib|--bin [a-z-]+|--test [a-z_]+' | sort | tr '\n' ' '; }
whole=$(targets "$TMP/half-all.log")
both=$(targets "$TMP/half-server.log" "$TMP/half-core.log")
[ -n "$whole" ] && [ "$whole" = "$both" ] && ok "the two legs build what one run does, and no target twice" || bad "the two legs build what one run does" "all: $whole / both: $both"
run_packages() { grep -- "--profile queue" "$1" | packages; }
[ "$(run_packages "$TMP/half-server.log")" = "$(run_packages "$TMP/half-all.log")" ] && [ "$(run_packages "$TMP/half-core.log")" = "$(run_packages "$TMP/half-all.log")" ] \
    && ok "each leg names the same packages" || bad "each leg names the same packages" "$(cat "$TMP"/half-*.log)"
if [ "$(grep -c '^cargo' "$TMP/half-core.log")" -eq 1 ]; then ok "the core leg is one call: no server build, no check"; else bad "the core leg is one call" "$(cat "$TMP/half-core.log")"; fi
if grep -q '^cargo check --tests' "$TMP/half-server.log"; then ok "the server leg checks the other crates"; else bad "the server leg checks the other crates" "$(cat "$TMP/half-server.log")"; fi
env PATH="$ARGS_BIN:$PATH" IN_QUEUE=true CI_QUEUE_HALF=both CI_BUILD_LOG="$TMP/half-bad.log" CI_TRACE_FILE="$TMP/order.trace" bash "$SCRIPT" --attempt > /dev/null 2>&1
[ $? -eq 2 ] && ok "an unknown half fails the step" || bad "an unknown half fails the step"
workflow="$HERE/../.github/workflows/ci-pr.yml"
if grep -q -F 'CI_QUEUE_HALF: ${{ matrix.half }}' "$workflow" && grep -q -F '["server", "integration", "core"]' "$workflow"; then ok "the workflow runs every leg"; else bad "the workflow runs every leg"; fi

echo "a pull request's three legs"
# With no half named: cargo's default targets. A half names its own, in every call, and the two share none.
for half in all server integration core; do
    runs=3
    case "$half" in
        all) want="" ;;
        server) want="--bins --examples" ;;
        integration) want="--test *"; runs=2 ;;
        core) want="--lib" ;;
    esac
    log="$TMP/pr-$half.log"
    rm -f "$log"
    env PATH="$ARGS_BIN:$PATH" IN_QUEUE=false CI_QUEUE_HALF=$half CI_BINDINGS_CHECK=/dev/null CI_BUILD_LOG="$log" CI_TRACE_FILE="$TMP/order.trace" bash "$SCRIPT" --attempt > /dev/null 2>&1
    got=$(grep '^cargo nextest run' "$log" | sed -E 's/^cargo nextest run( --no-run)? --profile ci//; s/ -p [^ ]+//g; s/ -E .*//; s/^ //' | sort -u)
    calls=$(grep -c '^cargo nextest run' "$log")
    [ "$calls" -eq "$runs" ] && [ "$got" = "$want" ] && ok "pull request, $half: its targets, in the build and the runs" || bad "pull request, $half: its targets" "$calls calls: $(cat "$log")"
    # Only the libraries' leg builds the wrapper on its own: the others build it with its integration tests.
    want=0
    [ "$half" = core ] && want=1
    [ "$(grep -c '^cargo build .*--bin agentmux-bashwrap' "$log")" -eq "$want" ] && ok "pull request, $half: $want build of the wrapper" || bad "pull request, $half: the wrapper's build" "$(cat "$log")"
done
env PATH="$ARGS_BIN:$PATH" IN_QUEUE=false CI_QUEUE_HALF=both CI_BUILD_LOG="$TMP/pr-bad.log" CI_TRACE_FILE="$TMP/order.trace" bash "$SCRIPT" --attempt > /dev/null 2>&1
[ $? -eq 2 ] && ok "pull request: an unknown half fails the step" || bad "pull request: an unknown half fails the step"
# The steps that must run on exactly one of the two legs.
grep -q -F "matrix.half == 'server'" <<< "$(grep -A1 -F -- "- name: srv tests in one process (the nightly's way)" "$workflow")" && ok "the one-process run is on the server leg alone" || bad "the one-process run is on the server leg alone"
# The tests and doctests that run in jobs of their own still stop a merge when they fail.
needs=$(grep -E '^    needs: \[changes, docs, docs-index' "$workflow")
grep -q "rust-linux-tests" <<< "$needs" && grep -q "rust-doctests" <<< "$needs" && ok "the test and doctest jobs are required" || bad "the test and doctest jobs are required" "$needs"

log="$TMP/archive.log"
rm -f "$log"
env PATH="$ARGS_BIN:$PATH" IN_QUEUE=false CI_QUEUE_HALF=server CI_PHASE=archive CI_ARCHIVE_FILE="$TMP/a.tar.zst" CI_BINDINGS_CHECK=/dev/null CI_BUILD_LOG="$log" CI_TRACE_FILE="$TMP/order.trace" bash "$SCRIPT" --attempt > /dev/null 2>&1
order=$(grep '^cargo ' "$log" | sed -E 's/ -p [^ ]+//g' | tr '\n' '|')
case "$order" in
    "cargo nextest run --profile ci --bins --examples -E test(export_bindings)|cargo nextest archive --bins --examples --archive-file $TMP/a.tar.zst|") ok "the archive phase makes the types and packs the tests, without building or running them again" ;;
    *) bad "the archive phase makes the types and packs the tests" "$order" ;;
esac

echo "the generated RPC types (said before the tests, not an hour later)"
order=$(grep -E '^(cargo nextest run|bindings-check)' "$TMP/order-pr.log" | sed -E 's/ -p [^ ]+//g' | tr '\n' '|')
case "$order" in
    "cargo nextest run --no-run --profile ci|cargo nextest run --profile ci -E test(export_bindings)|bindings-check --check-only|cargo nextest run --profile ci|") ok "a PR checks the bindings after the export tests and before the run" ;;
    *) bad "a PR checks the bindings after the export tests and before the run" "$order" ;;
esac
if grep -q "bindings-check" "$TMP/order-queue.log"; then bad "the queue's attempt is as before" "$(cat "$TMP/order-queue.log")"; else ok "the queue's attempt is as before"; fi
log="$TMP/stale.log"
rm -f "$log"
env PATH="$ARGS_BIN:$PATH" IN_QUEUE="" STUB_BINDINGS_STATUS=1 CI_BUILD_LOG="$log" CI_TRACE_FILE="$TMP/order.trace" bash "$SCRIPT" --attempt > /dev/null 2>&1
status=$?
if [ "$status" -eq 1 ] && [ "$(grep -c '^cargo nextest run' "$log")" -eq 2 ]; then ok "stale bindings end the attempt before the run"; else bad "stale bindings end the attempt before the run" "status $status: $(cat "$log")"; fi
grep -q "^agentmux-common agentmux-mcp agentmux-srv agentmux-srv-core $" <<< "$(echo "cargo nextest run --profile queue -p agentmux-common -p agentmux-srv-core -p agentmux-srv -p agentmux-mcp" | packages)" \
    && ok "the package list of a call is read" || bad "the package list of a call is read"
grep -q -- "-p agentmux-mcp" "$TMP/order-queue.log" && grep -q -- "-p agentmux-launcher" "$TMP/order-pr.log" && ! grep -q -- "-p agentmux-launcher" <<< "$(grep "^cargo nextest" "$TMP/order-queue.log")" \
    && ok "the queue names its four packages, a PR all of them" || bad "the queue names its four packages, a PR all of them" "$(cat "$TMP/order-queue.log")"

echo "two steps: the build phase, then the test phase"
for mode in pr queue; do
    in_queue=""
    [ "$mode" = queue ] && in_queue=true
    for phase in build test; do
        log="$TMP/phase-$mode-$phase.log"
        env PATH="$ARGS_BIN:$PATH" IN_QUEUE=$in_queue CI_PHASE=$phase CI_BUILD_LOG="$log" CI_TRACE_FILE="$TMP/phase.trace" bash "$SCRIPT" --attempt > /dev/null 2>&1
        order=$(grep -E '^(cargo |bindings-check)' "$log" | sed -E 's/ -p [^ ]+//g' | tr '\n' '|')
        case "$mode-$phase" in
            pr-build) want="cargo nextest run --no-run --profile ci|" ;;
            pr-test) want="cargo nextest run --profile ci -E test(export_bindings)|bindings-check --check-only|cargo nextest run --profile ci|" ;;
            queue-build) want="cargo nextest run --no-run --bin agentmux-srv|cargo check --tests|cargo nextest run --no-run --profile queue --lib --bin agentmux-srv --bin agentmux-mcp --test spawn_no_window_inventory|" ;;
            queue-test) want="cargo nextest run --profile queue --lib --bin agentmux-srv --bin agentmux-mcp --test spawn_no_window_inventory|" ;;
        esac
        [ "$order" = "$want" ] && ok "$mode, $phase phase: its calls" || bad "$mode, $phase phase: its calls" "$order"
    done
    # The test phase must run exactly what the build phase built, or it compiles again.
    built=$(grep -E '^cargo nextest run --no-run --profile' "$TMP/phase-$mode-build.log" | sed 's/ --no-run//')
    run_call=$(grep -E '^cargo nextest run --profile' "$TMP/phase-$mode-test.log" | tail -n 1)
    [ -n "$built" ] && [ "$built" = "$run_call" ] && ok "$mode: the tests run is the build that was made" || bad "$mode: the tests run is the build that was made" "$built / $run_call"
done

# Each leg of the queue, in its two phases: the build is that leg's, and the run is exactly what was built.
for half in server core; do
    for phase in build test; do
        log="$TMP/leg-$half-$phase.log"
        rm -f "$log"
        env PATH="$ARGS_BIN:$PATH" IN_QUEUE=true CI_QUEUE_HALF=$half CI_PHASE=$phase CI_BUILD_LOG="$log" CI_TRACE_FILE="$TMP/phase.trace" bash "$SCRIPT" --attempt > /dev/null 2>&1
        order=$(grep -E '^cargo ' "$log" | sed -E 's/ -p [^ ]+//g' | tr '\n' '|')
        case "$half-$phase" in
            server-build) want="cargo nextest run --no-run --bin agentmux-srv|cargo check --tests|cargo nextest run --no-run --profile queue --bin agentmux-srv --bin agentmux-mcp --test spawn_no_window_inventory|" ;;
            server-test) want="cargo nextest run --profile queue --bin agentmux-srv --bin agentmux-mcp --test spawn_no_window_inventory|" ;;
            core-build) want="cargo nextest run --no-run --profile queue --lib|" ;;
            core-test) want="cargo nextest run --profile queue --lib|" ;;
        esac
        [ "$order" = "$want" ] && ok "queue $half leg, $phase phase: its calls" || bad "queue $half leg, $phase phase: its calls" "$order"
    done
done

phased() { # phased <phase> <dir> <attempt command>: the real script's main for one phase; leaves $out
    out=$(STUB="$2" CI_PHASE="$1" CI_MONITOR=0 CI_CEILING=0 CI_TRACE_FILE="$2/trace" CI_BUILD_LOG="$2/build" CI_ATTEMPT_CMD="$3" bash "$SCRIPT" 2>&1)
}
mkdir -p "$TMP/two"
echo "from an older run" > "$TMP/two/build"
phased build "$TMP/two" 'echo compiled >> "$CI_BUILD_LOG"'
[ "$(cat "$TMP/two/build")" = compiled ] && ok "the build phase starts the log afresh" || bad "the build phase starts the log afresh" "$(cat "$TMP/two/build")"
echo "sample from the build" >> "$TMP/two/trace"
phased test "$TMP/two" 'echo tested >> "$CI_BUILD_LOG"'
[ "$(tr '\n' ' ' < "$TMP/two/build")" = "compiled tested " ] && ok "the test phase keeps the build's log" || bad "the test phase keeps the build's log" "$(cat "$TMP/two/build")"
grep -q "sample from the build" "$TMP/two/trace" && grep -q "phase. test" "$TMP/two/trace" && ok "and its trace, marked" || bad "and its trace, marked" "$(cat "$TMP/two/trace")"
phased tests "$TMP/two" 'true'
status=$?
grep -q "CI_PHASE is build, test, archive or unset" <<< "$out" && ok "an unknown phase is refused" || bad "an unknown phase is refused" "$status: $out"

echo "the memory ceiling"
# A stub sudo: it records its arguments, runs what follows "--" (the build) for systemd-run, and only records for
# systemctl. SUDO_FAIL=1 makes it refuse. Like the real one, it gives TERM=unknown to a caller that has none.
cat > "$STUB_BIN/sudo" <<'STUBEOF'
#!/usr/bin/env bash
echo "sudo $*" >> "$SUDO_LOG"
[ -n "${SUDO_FAIL:-}" ] && { echo "sudo: a password is required" >&2; exit 1; }
printenv TERM > /dev/null || export TERM=unknown
args=("$@")
for i in "${!args[@]}"; do
    if [ "${args[$i]}" = "--" ]; then
        # SUDO_DROP_ENV: a sudo that keeps nothing of the environment.
        [ -n "${SUDO_DROP_ENV:-}" ] && exec env -i "PATH=$PATH" "${args[@]:$((i + 1))}"
        exec "${args[@]:$((i + 1))}"
    fi
done
exit 0
STUBEOF
chmod +x "$STUB_BIN/sudo"
ceiling() { # ceiling <name> [env assignments...]: the real script's main with a stub sudo; leaves $out and $SUDO_LOG
    local name=$1; shift
    local dir="$TMP/c-$name"
    mkdir -p "$dir"
    SUDO_LOG="$dir/sudo.log"
    : > "$SUDO_LOG"
    out=$(env PATH="$STUB_BIN:$PATH" SUDO_LOG="$SUDO_LOG" STUB="$dir" CI_MONITOR=0 CI_TRACE_FILE="$dir/trace" CI_BUILD_LOG="$dir/build" \
        CI_ATTEMPT_CMD='n=$(cat "$STUB/n" 2>/dev/null || echo 0); echo $((n + 1)) > "$STUB/n"' "$@" bash "$SCRIPT" 2>&1)
    CEILING_STATUS=$?
}
ceiling default
[ "$CEILING_STATUS" -eq 0 ] && grep -q "MemoryMax=14G" "$SUDO_LOG" && grep -q "MemorySwapMax=7G" "$SUDO_LOG" && grep -q -- "--unit=ci-nextest-.*-1 " "$SUDO_LOG" \
    && ok "the attempt runs in a scope with 14 GB and 7 GB of swap" || bad "the attempt runs in a scope with 14 GB and 7 GB of swap" "$out / $(cat "$SUDO_LOG")"
grep -q "memory ceiling: the build runs in its own cgroup, 14G" <<< "$out" && ok "the log says the ceiling is on" || bad "the log says the ceiling is on" "$out"
grep -q "systemctl kill --signal=KILL ci-nextest-.*-1.scope" "$SUDO_LOG" && ok "what the attempt left in its scope is killed" || bad "what the attempt left in its scope is killed" "$(cat "$SUDO_LOG")"
grep -q -- "--setenv=PATH=" "$SUDO_LOG" && grep -q -- "--setenv=HOME=" "$SUDO_LOG" && ok "PATH and HOME reach the build through sudo" || bad "PATH and HOME reach the build through sudo" "$(cat "$SUDO_LOG")"
grep -q -- "--preserve-env=[^ ]*CI_NEXTEST_PROBE" "$SUDO_LOG" && ok "the environment's variable names are passed to sudo" || bad "the environment's variable names are passed to sudo" "$(cat "$SUDO_LOG")"
ceiling override CI_MEM_MAX=9G CI_SWAP_MAX=3G
grep -q "MemoryMax=9G" "$SUDO_LOG" && grep -q "MemorySwapMax=3G" "$SUDO_LOG" && ok "CI_MEM_MAX and CI_SWAP_MAX set the ceiling" || bad "CI_MEM_MAX and CI_SWAP_MAX set the ceiling" "$(cat "$SUDO_LOG")"
ceiling refused SUDO_FAIL=1
{ [ "$CEILING_STATUS" -eq 0 ] && [ "$(cat "$TMP/c-refused/n")" = 1 ] && grep -q "memory ceiling not available, the build runs without it: sudo: a password is required" <<< "$out"; } \
    && ok "a refused sudo leaves the step as it was, and says why" || bad "a refused sudo leaves the step as it was, and says why" "$out"
ceiling dropenv SUDO_DROP_ENV=1
{ [ "$CEILING_STATUS" -eq 0 ] && [ "$(cat "$TMP/c-dropenv/n")" = 1 ] && grep -q "memory ceiling not available, the build runs without it: the environment did not arrive in the scope" <<< "$out"; } \
    && ok "a sudo that drops the environment is detected, and the build runs without the ceiling" || bad "a sudo that drops the environment is detected" "$out"
ceiling off CI_CEILING=0
{ grep -q "memory ceiling: off" <<< "$out" && [ ! -s "$SUDO_LOG" ]; } && ok "CI_CEILING=0 starts no sudo" || bad "CI_CEILING=0 starts no sudo" "$out / $(cat "$SUDO_LOG")"
term_cmd='printenv TERM > "$STUB/term" || echo none > "$STUB/term"'
saved_term=${TERM-}
unset TERM
ceiling noterm CI_ATTEMPT_CMD="$term_cmd"
[ "$(cat "$TMP/c-noterm/term")" = none ] && ok "a caller with no TERM has none in the scope" || bad "a caller with no TERM has none in the scope" "$(cat "$TMP/c-noterm/term") / $out"
ceiling term TERM=xterm CI_ATTEMPT_CMD="$term_cmd"
[ "$(cat "$TMP/c-term/term")" = xterm ] && ok "a caller's TERM reaches the scope" || bad "a caller's TERM reaches the scope" "$(cat "$TMP/c-term/term") / $out"
[ -n "$saved_term" ] && export TERM="$saved_term"

echo "the attempt's cgroup in the trace"
CGROOT="$TMP/cgroot"
mkdir -p "$CGROOT/system.slice/run-1.scope"
echo 3221225472 > "$CGROOT/system.slice/run-1.scope/memory.current"
printf 'low 0\nhigh 0\nmax 12\noom 2\noom_kill 1\n' > "$CGROOT/system.slice/run-1.scope/memory.events"
TRACE="$TMP/scope.trace"
echo /system.slice/run-1.scope > "$TRACE.cgroup"
CGROUP_ROOT="$CGROOT"
read_scope
[ "$SCOPE_FIELDS" = " scope=3072MB oom_kill=1" ] && [ "$SCOPE_OOM" = 1 ] && ok "the scope's memory and kills are read" || bad "the scope's memory and kills are read" "$SCOPE_FIELDS / $SCOPE_OOM"
echo /system.slice/gone.scope > "$TRACE.cgroup"
read_scope
[ -z "$SCOPE_FIELDS" ] && [ "$SCOPE_OOM" = 0 ] && ok "a scope that is gone reads as nothing" || bad "a scope that is gone reads as nothing" "$SCOPE_FIELDS"
# The monitor notices a kill by the kernel, says so in the trace, and marks the attempt as stalled so it is retried.
echo /system.slice/run-1.scope > "$TRACE.cgroup"
FIRED="$TRACE.watchdog"
rm -f "$FIRED"
: > "$TRACE"
monitor > /dev/null 2>&1 &
mon=$!
for _ in 1 2 3 4 5 6 7 8 9 10; do [ -e "$FIRED" ] && break; read -r -t 0.3 <> <(:) || true; done
kill "$mon" 2>/dev/null
wait "$mon" 2>/dev/null
{ [ -e "$FIRED" ] && grep -q "the memory ceiling killed 1 process" "$TRACE" && grep -q "scope=3072MB oom_kill=1" "$TRACE"; } \
    && ok "a kill by the kernel in the scope is reported and counts as a stall" || bad "a kill by the kernel in the scope is reported and counts as a stall" "$(cat "$TRACE")"
rm -f "$TRACE.tick"

echo "the workflow's limits (the script ends a stall before its step's limit does, and the steps before the job's)"
# A PR's two attempts fit under each step's limit. The queue's build step only has to hold the first one: its retry has
# room after an early stall and is cut by the step after a long first attempt (ci-pr.yml, beside the limits). The job
# holds both steps. The queue has two Ubuntu legs, the core half and the server half, each checked with its own limits.
WORKFLOW="$HERE/../.github/workflows/ci-pr.yml"
# limits: the queue's core-half and server-half numbers and the PR's one, as "C S P", from a line read from stdin:
# `queue == 'true' && (matrix.half == 'core' && C || S) || P`, or `queue == 'true' && A || P` for both halves.
limits() {
    sed -nE "s/.*queue == 'true' && \(matrix.half == 'core' && ([0-9]+) \|\| ([0-9]+)\) \|\| ([0-9]+).*/\1 \2 \3/p; s/.*queue == 'true' && ([0-9]+) \|\| ([0-9]+).*/\1 \1 \2/p" | head -n 1
}
step_of() { sed -n "/name: $1 (CEF-free crates)\$/,/run: bash scripts\/ci-nextest-run.sh/p" "$WORKFLOW"; }
read -r cjob sjob pjob <<< "$(grep -E "^    timeout-minutes: .*matrix.os == 'ubuntu-latest'" "$WORKFLOW" | limits)"
csum=0 ssum=0 psum=0
for which in "cargo nextest build" "cargo nextest"; do
    read -r c1 s1 p1 <<< "$(step_of "$which" | grep 'CI_ATTEMPT1_SECONDS:' | limits)"
    read -r c2 s2 p2 <<< "$(step_of "$which" | grep 'CI_ATTEMPT2_SECONDS:' | limits)"
    read -r cstep sstep pstep <<< "$(step_of "$which" | grep -E '^ *timeout-minutes:' | limits)"
    csum=$((csum + ${cstep:-0})) ssum=$((ssum + ${sstep:-0})) psum=$((psum + ${pstep:-0}))
    grep -q -F 'CI_QUEUE_HALF: ${{ matrix.half }}' <<< "$(step_of "$which")" && ok "$which is told the queue leg it is" || bad "$which is told the queue leg it is"
    for lane in "queue-core ${c1:-0} ${c2:-0} ${cstep:-0}" "queue-server ${s1:-0} ${s2:-0} ${sstep:-0}" "pr ${p1:-0} ${p2:-0} ${pstep:-0}"; do
        read -r name a1 a2 step <<< "$lane"
        need=$((a1 + a2))
        [[ "$name" = queue-* ]] && [ "$which" = "cargo nextest build" ] && need=$a1
        if [ "$a1" -gt 0 ] && [ "$a2" -gt 0 ] && [ "$need" -lt $((step * 60)) ]; then
            ok "$name lane, $which: ${need}s is under the step's $step min"
        else
            bad "$name lane, $which: the attempts under the step's limit" "a1=$a1 a2=$a2 step=$step"
        fi
    done
done
for lane in "queue-core $csum ${cjob:-0}" "queue-server $ssum ${sjob:-0}" "pr $psum ${pjob:-0}"; do
    read -r name sum job <<< "$lane"
    [ "$sum" -gt 0 ] && [ "$sum" -lt "$job" ] && ok "$name lane: the two steps' $sum min are under the job's $job" \
        || bad "$name lane: the steps under the job's limit" "steps=$sum job=$job"
done

echo
echo "$pass passed, $fail failed"
[ "$fail" -eq 0 ]

#!/usr/bin/env bash
# Copyright 2026, AgentMux Corp.
# SPDX-License-Identifier: Apache-2.0
#
# The Ubuntu leg's cargo-nextest steps of ci-pr.yml: build and run the CEF-free crates' tests.
#
#   scripts/ci-nextest-run.sh              run it: the build and the tests
#   scripts/ci-nextest-run.sh --attempt    one attempt, run by the orchestrator below
#
# CI_PHASE=archive is the test phase of a leg whose tests run elsewhere: it makes and checks the generated RPC types here,
# then packs the built test binaries into CI_ARCHIVE_FILE for the runners that each run a share of them.
#
# CI_PHASE=build compiles what the tests need and CI_PHASE=test runs them, as two steps of one job (ci-pr.yml): a runner
# that stops answering leaves no log, but the job keeps the names and times of the steps it finished, so they say which
# half it was lost in. Each call has its own attempts and time limits. The test phase compiles nothing, and adds to the
# trace and the build log the build phase left. With CI_PHASE unset one call does both (release-core.yml).
#
# How long a healthy run takes is measured in ci-pr.yml, beside the limits. On 2026-11-12 one stalled for 40 minutes on a
# PR that changed no Rust: the log was never uploaded, and the step's own timeout did not end it, because the job's
# 35-minute limit (counted from the job's start) came before the step's 35 (counted from the step's start, two
# minutes later), and a runner that has stopped answering cannot acknowledge a cancel, so the service waited out its
# grace period. This script keeps a stall from costing that:
#
#   1. A resource trace every 5 seconds, written to a file as well as the log (CI_TRACE_FILE), which the workflow
#      uploads when the step fails or is cancelled.
#   2. A watchdog on that trace. The stall is a machine that has run out of memory and spends its time paging: the
#      runner's agent starves with everything else and can neither stream the log nor end the step. Three samples in
#      a row with almost no memory left (under 300 MB available, or under 512 MB with swap nearly full too) kill the
#      biggest process (the rustc that is growing), which is what the kernel's OOM killer would do after a long time
#      paging. The step then fails with the cause printed, the runner stays able to upload the trace, and the step can
#      retry. Each trace line also carries the kernel's memory pressure (psi_full10).
#   3. A time limit per attempt (CI_ATTEMPT1_SECONDS, CI_ATTEMPT2_SECONDS) set near twice the normal run, and one
#      automatic retry of a STALLED attempt (timed out, killed by the watchdog or by a signal). The retry reuses what
#      the first attempt compiled. A failing test or a compile error is not retried.
#
# 2026-11-14: the stall is the srv test compile, and the watchdog above could not catch it. Its last sample before a
# freeze (PR 7232, run 43538724481) read 724 MB available with 11.5 GB of swap free, nowhere near the trigger, and then
# the sampler was starved too: no sample for 20 minutes 49 seconds, until the 25-minute limit killed rustc and the
# machine was fine within 5 seconds. Every healthy run sits at the same edge (26 runs: 338 to 530 MB available at the
# lowest, 15.2 to 15.6 GB used of ~15.6, 2.7 to 5.1 GB swapped, memory pressure peaks of 9 to 69), so no threshold on
# those readings tells a healthy run from the one that is about to freeze. What changed:
#
#   4. The build runs with CARGO_BUILD_JOBS=2 (CI_CARGO_JOBS): the srv test compile holds about 10 GB when type-checking
#      ends and takes 4+ GB more in the parallel LLVM phase, with ~19 GB wanted in all (14.9 GB resident + the swap) on a
#      16 GB runner. Two LLVM threads instead of four is the cut, a candidate until the trace of the first runs shows
#      the new peak in the `top=` and `demand=` fields.
#   5. The sampler starts no process (it reads /proc with the shell's own builtins), so a machine that is paging has
#      less to page in to keep it running, and a gap longer than GAP_SECONDS between two samples on a machine with
#      under GAP_MEM_MB free counts as three strikes at once: the sampler found it was starved, which is the stall.
#      Healthy runs never leave more than 8 seconds between samples. The trace says when it was starved.
#
#   6. The attempt runs in its own cgroup with a memory ceiling (CI_MEM_MAX, 14 GB of the runner's 15.6, and CI_SWAP_MAX,
#      7 GB of swap): a build that wants more pages inside the ceiling, or is killed by the kernel when it passes it, and
#      the rest of the machine (the runner's agent, the sampler, the step's own timeout) keeps its memory and keeps
#      answering. That is the cut that does not depend on guessing a threshold: the freeze needs the whole machine to be
#      short of memory. It needs sudo and systemd (the runner has both); when either is missing the step says so and runs
#      without the ceiling (CI_CEILING=0 turns it off). A process the ceiling kills is reported by the sampler and
#      counts as a stall, so the attempt is retried once. The trace lines gain `scope=` (the attempt's memory) and
#      `oom_kill=` (what the kernel killed in it).
#
#   7. 2026-11-16: the stalls came back, on PRs and on main (PRs 7540 and 7551, main 95dd4691ba and f9df7891e7). The traces
#      of every stalled and healthy run of that day put the stall in the same place: the last build, the one that builds
#      every target of the eight packages. Its two rustc (the core's test harness, 9 to 10 GB, and the server layer's, 4 to
#      5 GB) overlap, and the machine peaks at 14.3 to 14.7 GB demanded against the 14 GB ceiling and 15.6 GB of RAM: the two
#      healthy runs read 14,668 MB and 14,488 MB, the stalled ones 14,305 MB and 14,341 MB, so that build is at the limit on
#      every run and a stall is a coin toss, which a larger server layer (PR 7551 added about 1,000 lines) turns into a
#      certainty. The first and second builds peak at 11.8 and 9.2 GB and never stalled. So the last build of a PR attempt
#      runs with one job (CI_FINAL_JOBS, default 1): one rustc at a time, a peak about 12 GB, and the tests are run by a
#      separate call, which compiles nothing. The retry runs every build with one job. The trace line gains `top2=`, the
#      second biggest process, so the next trace names the pair. ANALYSIS_CI_LINUX_TEST_MEMORY_2026_11_16.
#
#   8. 2026-12-24: on a starved machine the sampler itself can stop for as long as the attempt lasts (33 minutes without
#      a sample on PR 11248, its last one reading 1.6 GB free and memory pressure 85), so it cannot end anything, while
#      `timeout`, which only waits, still fires on time. So a second watcher waits the same way: the sampler writes the
#      time of each sample to a file, and when that is CI_STARVED_SECONDS old (300; healthy runs never leave more than 8
#      seconds between samples) the attempt is ended then, not at its limit, and counts as a stall.
#
# CI_ATTEMPT_CMD replaces the cargo commands, CI_MONITOR=0 turns the trace and watchdog off, CI_CEILING=0 turns the
# ceiling off: all three are for scripts/ci-nextest-run.test.sh.
#
# CI_ATTEMPT_CMD is also how another step puts a command under the same guard (the Linux legs of
# .github/workflows/build-server-package.yml build the server package this way: the same trace, ceiling, time limits
# and one retry of a stalled attempt); CI_STEP_NAME says in the messages which step that is.

set -uo pipefail

SELF="${BASH_SOURCE[0]}"
TRACE="${CI_TRACE_FILE:-${RUNNER_TEMP:-/tmp}/resource-trace.log}"
BUILD_LOG="${CI_BUILD_LOG:-${RUNNER_TEMP:-/tmp}/nextest-build.log}"
FIRED="$TRACE.watchdog"
CARGO_JOBS="${CI_CARGO_JOBS:-2}"
# The jobs of the last build of a PR attempt (the one that builds every target of every package): see 7. in the header.
FINAL_JOBS="${CI_FINAL_JOBS:-1}"
STEP_NAME="${CI_STEP_NAME:-nextest}"
CGROUP_ROOT="${CI_CGROUP_ROOT:-/sys/fs/cgroup}"
CONFINE_BASE=()
CEILING_RAM="${CI_MEM_MAX:-14G}"
CEILING_SWAP="${CI_SWAP_MAX:-7G}"
GAP_SECONDS=20
GAP_MEM_MB=2048
# How old the last sample may be before the attempt is ended as starved, and how often that is looked at: see 8.
STARVED_SECONDS="${CI_STARVED_SECONDS:-300}"
STARVED_CHECK="${CI_STARVED_CHECK_SECONDS:-10}"
CRATES="-p agentmux-common -p agentmux-srv-core -p agentmux-srv -p agentmux-launcher -p agentmux-tray -p agentmux-local-proof -p agentmux-lan-firewall -p agentmux-keysvc -p agentmux-bashwrap -p agentmux-mcp -p agentmux-remote -p agentmux-procstats"
# What the merge queue's run builds and tests (see attempt()).
QUEUE_CRATES="-p agentmux-common -p agentmux-srv-core -p agentmux-srv -p agentmux-mcp -p agentmux-tray -p agentmux-local-proof"

# Whether the machine is out of memory: below 512 MB available and 1 GB of swap free, or below 300 MB available
# whatever the swap. The second rule is for the stall that left no log (2026-11-12 and 11-13, nine times: a job ran to
# its 50-minute limit and the runner never answered the cancel). Healthy runs reach 437 to 483 MB available while
# rustc holds ~14.9 GB of the runner's 16 GB, and use only 3 to 4 GB of the 16 GB of swap, so a few hundred MB more
# does not exhaust the swap: the machine pages the code and cache it runs on, and crawls, with swap to spare and
# the kernel's OOM killer never called. Arguments in MB.
pressure_high() {
    local mem_avail=$1 swap_free=$2
    [ "$mem_avail" -lt 300 ] || { [ "$mem_avail" -lt 512 ] && [ "$swap_free" -lt 1024 ]; }
}

# The sampler below starts no process: every figure comes from /proc through the shell's own builtins (a read loop, printf's
# time format, a read with a timeout for the sleep), because on a machine that is paging each new process has to be paged in
# first, and the old one (ps, awk, free, df, date, tee) went 20 minutes without a sample.

# The kernel's memory pressure: the share of the last 10 s in which every task was stalled on memory ("full avg10").
# Sets PSI ("na" without it).
memory_psi() {
    local kind a rest
    PSI=na
    while read -r kind a rest; do
        [ "$kind" = full ] && PSI=${a#avg10=}
    done 2>/dev/null < /proc/pressure/memory
    return 0
}

# Whether an attempt's exit status means it stalled rather than failed: timed out (124), killed (137), terminated
# (143, the runner's shutdown signal), or the watchdog killed something.
stalled() {
    case "$1" in 124 | 137 | 143) return 0 ;; esac
    [ -e "$FIRED" ]
}

# Memory in MB from /proc/meminfo: MEM_AVAIL_MB, MEM_USED_MB (total less available, which is what free shows as used),
# SWAP_FREE_MB, SWAP_USED_MB.
read_mem() {
    local key val rest total=0 avail=0 swap_total=0 swap_free=0
    while read -r key val rest; do
        case "$key" in
            MemTotal:) total=$val ;;
            MemAvailable:) avail=$val ;;
            SwapTotal:) swap_total=$val ;;
            SwapFree:) swap_free=$val ;;
        esac
    done < /proc/meminfo
    MEM_AVAIL_MB=$((avail / 1024))
    MEM_USED_MB=$(((total - avail) / 1024))
    SWAP_FREE_MB=$((swap_free / 1024))
    SWAP_USED_MB=$(((swap_total - swap_free) / 1024))
}

# The process holding the most memory: TOP_PID, TOP_COMM and TOP_MB; and the one after it: TOP2_COMM and TOP2_MB (the
# stalled runs of 2026-11-16 held two rustc at once, and the trace named only the first). With an argument, the runner's
# own processes and the system's are left out (what the watchdog may kill).
top_process() {
    local d rss comm best=0 second=0
    TOP_PID="" TOP_COMM="-" TOP_MB=0 TOP2_COMM="-" TOP2_MB=0
    for d in /proc/[0-9]*; do
        { read -r _ rss _; } 2>/dev/null < "$d/statm" || continue
        [ "${rss:-0}" -gt "$second" ] || continue
        { read -r comm; } 2>/dev/null < "$d/comm" || continue
        if [ -n "${1:-}" ]; then
            case "$comm" in Runner* | dotnet* | systemd* | sshd* | bash | ps | awk) continue ;; esac
        fi
        if [ "$rss" -gt "$best" ]; then
            TOP2_COMM=$TOP_COMM TOP2_MB=$TOP_MB second=$((best))
            best=$rss TOP_PID=${d#/proc/} TOP_COMM=$comm TOP_MB=$((rss * 4 / 1024))
        else
            second=$rss TOP2_COMM=$comm TOP2_MB=$((rss * 4 / 1024))
        fi
    done
}

# The attempt's cgroup: the attempt writes its own path to $TRACE.cgroup when it starts. Sets SCOPE_FIELDS (" scope=…MB
# oom_kill=N", or nothing before the first attempt or once its cgroup is gone) and SCOPE_OOM, the kernel's count of
# processes it killed there.
read_scope() {
    local path cur key val
    SCOPE_FIELDS="" SCOPE_OOM=0
    [ -r "$TRACE.cgroup" ] || return 0
    read -r path < "$TRACE.cgroup" || return 0
    { read -r cur; } 2>/dev/null < "$CGROUP_ROOT$path/memory.current" || return 0
    while read -r key val; do
        [ "$key" = oom_kill ] && SCOPE_OOM=$val
    done 2>/dev/null < "$CGROUP_ROOT$path/memory.events"
    SCOPE_FIELDS=" scope=$((cur / 1048576))MB oom_kill=$SCOPE_OOM"
}

# Sets SAMPLE: one trace line. `demand` is memory used plus swap used: what the build wants, past what the machine has.
sample() {
    local now
    TZ=UTC printf -v now '%(%H:%M:%S)T' -1
    read_mem
    memory_psi
    top_process
    read_scope
    SAMPLE="[resources] $now mem_avail=${MEM_AVAIL_MB}MB swap_free=${SWAP_FREE_MB}MB mem_used=${MEM_USED_MB}MB swap_used=${SWAP_USED_MB}MB demand=$((MEM_USED_MB + SWAP_USED_MB))MB top=${TOP_COMM}:${TOP_MB}MB top2=${TOP2_COMM}:${TOP2_MB}MB psi_full10=$PSI$SCOPE_FIELDS"
}

# Kill the process that holds the most memory, leaving the runner's own processes alone, and say what it was. The kill comes
# first: the report below starts processes, which a paging machine may take a while to start.
kill_biggest() {
    top_process runner-safe
    [ -n "$TOP_PID" ] || return 0
    : > "$FIRED"
    kill -KILL "$TOP_PID" 2>/dev/null || true
    local line="[watchdog] memory is nearly gone; killed pid $TOP_PID ($TOP_COMM, $TOP_MB MB). Biggest processes:"
    echo "$line"
    echo "$line" >> "$TRACE"
    ps -eo pid=,rss=,etimes=,args= --sort=-rss | head -8 | cut -c1-200 | tee -a "$TRACE"
}

# One reading's verdict: STRIKES, from the strikes so far, the readings (MB) and the seconds since the last sample. Three
# strikes in a row, or one sampler that was starved for GAP_SECONDS on a machine with under GAP_MEM_MB free, fire the watchdog.
judge() {
    local strikes=$1 mem=$2 swap=$3 gap=$4
    if pressure_high "$mem" "$swap"; then strikes=$((strikes + 1)); else strikes=0; fi
    if [ "$gap" -ge "$GAP_SECONDS" ] && [ "$mem" -lt "$GAP_MEM_MB" ]; then strikes=3; fi
    STRIKES=$strikes
}

monitor() {
    local strikes=0 now last=0 gap=0 fd="" tick="$TRACE.tick" oom_seen=0
    mkfifo "$tick" 2>/dev/null && exec {fd}<>"$tick"
    while true; do
        printf -v now '%(%s)T' -1
        [ "$last" -gt 0 ] && gap=$((now - last))
        last=$now
        sample
        echo "$SAMPLE"
        echo "$SAMPLE" >> "$TRACE"
        printf '%(%s)T\n' -1 > "$TRACE.beat"
        if [ "$gap" -ge "$GAP_SECONDS" ]; then
            echo "[watchdog] the sampler was starved for ${gap}s: the machine was paging"
            echo "[watchdog] the sampler was starved for ${gap}s: the machine was paging" >> "$TRACE"
        fi
        if [ "$SCOPE_OOM" -gt "$oom_seen" ]; then
            echo "[watchdog] the memory ceiling killed $((SCOPE_OOM - oom_seen)) process(es) in the build's cgroup"
            echo "[watchdog] the memory ceiling killed $((SCOPE_OOM - oom_seen)) process(es) in the build's cgroup" >> "$TRACE"
            : > "$FIRED"
        fi
        oom_seen=$SCOPE_OOM
        judge "$strikes" "$MEM_AVAIL_MB" "$SWAP_FREE_MB" "$gap"
        strikes=$STRIKES
        if [ "$strikes" -ge 3 ]; then
            kill_biggest 2>&1
            strikes=0
        fi
        gap=0
        if [ -n "$fd" ]; then read -r -t 5 -u "$fd" || true; else sleep 5; fi
    done
}

# Ends the running attempt (its `timeout`, whose process id is in $TRACE.pid) once the sampler's last sample is STARVED_SECONDS old (8. in the header). Like the
# sampler it starts no process while it waits, and it reads one small file and nothing of /proc, which is where a paging
# machine can hold a reader. With no sample yet (or the monitor off) it does nothing.
starve_guard() {
    local pid beat now fd="" tick="$TRACE.guard"
    mkfifo "$tick" 2>/dev/null && exec {fd}<>"$tick"
    while true; do
        if [ -n "$fd" ]; then read -r -t "$STARVED_CHECK" -u "$fd" || true; else sleep "$STARVED_CHECK"; fi
        beat=""
        { read -r beat; } 2>/dev/null < "$TRACE.beat"
        [ -n "$beat" ] || continue
        printf -v now '%(%s)T' -1
        [ $((now - beat)) -ge "$STARVED_SECONDS" ] || continue
        # End it first: saying so may itself have to wait for memory.
        : > "$FIRED"
        pid=""
        { read -r pid; } 2>/dev/null < "$TRACE.pid"
        [ -n "$pid" ] && kill -TERM "$pid" 2>/dev/null
        local line="[watchdog] no sample for $((now - beat))s: the machine has starved; ending the attempt"
        echo "$line"
        echo "$line" >> "$TRACE"
        return 0
    done
}

# One attempt: the build and the tests. A failure of any command is the attempt's status.
attempt() {
    set -o pipefail
    [ "${CI_CALLER_HAD_NO_TERM:-}" = 1 ] && unset TERM
    local line=""
    read -r line < /proc/self/cgroup 2>/dev/null && echo "${line#*::}" > "$TRACE.cgroup"
    if [ -n "${CI_ATTEMPT_CMD:-}" ]; then
        bash -c "$CI_ATTEMPT_CMD"
        return $?
    fi
    # Two LLVM threads in the srv test compile instead of four: see 4. in the header.
    export CARGO_BUILD_JOBS="$CARGO_JOBS"
    # The packages the run at the end names: the queue's four, or all of them on a PR. The builds before it name the
    # same ones, because cargo builds a dependency with the features of every package named in the call: named with
    # the core and the server layer only, agentmux-common is built without `local-http` (agentmux-mcp turns it on), and
    # the run then needs another common and compiles the core and the server layer a second time on top of it, both at
    # once. That is the build the two below exist to prevent (2026-11-15, queue run 43774916459: 22 minutes, 14.3 GB
    # held of the 14 GB ceiling, the first attempt ended by its time limit).
    local pkgs="$CRATES"
    [ "${IN_QUEUE:-}" = true ] && pkgs="$QUEUE_CRATES"
    local phase="${CI_PHASE:-}"
    local half="${CI_QUEUE_HALF:-all}"
    case "$half" in
        all | server | integration | core) ;;
        *) echo "ci-nextest-run: CI_QUEUE_HALF is all, server, integration or core, not '$half'" >&2; return 2 ;;
    esac
    # A retry asks for one job (see main): that holds for the last build too, however many the first attempt had.
    [ "$CARGO_JOBS" = 1 ] && FINAL_JOBS=1
    if [ "${IN_QUEUE:-}" = true ]; then
        # The merge queue skips the first call below. It built the core's test harness on its own (`--lib`), and the run's
        # call built it again: a queue run on 2026-11-24 (job 138636759675) spent 13.2 of its 14.4 minutes compiling, and
        # the core crate was built at +71 s, +288 s and +655 s. The verbose log of a run of the queue's shape (PR 8308)
        # shows the two harnesses are the same unit built against two builds of one third-party dependency (age): the
        # `--lib` call resolves it one way, and the server layer's call and the run's call resolve it the other way, so
        # with the `--lib` call gone the run builds the harness once, after the server layer's. Why a call of `--lib`
        # alone differs is not known. A single call for everything with one job was tried and is slower (14.3 minutes of
        # compiling: with one job each rustc also gets one LLVM thread, and the core's harness took 5.5 minutes, not 3.5).
        # The order keeps what the staged calls were for: the server layer's harness (8 to 9 GB) is built alone, and the
        # run's call then builds the core's harness (about 10 GB) beside only small crates (mcp, common's one test).
        # The queue runs as two legs on two runners (ci-pr.yml, the rust job's matrix): CI_QUEUE_HALF=server builds the
        # server layer's and mcp's tests and checks the other crates, core builds the library tests. With no half named
        # one run does both. Both name the same packages, so each leg builds with the features of the whole.
        local targets
        case "$half" in
            all) targets="--lib --bin agentmux-srv --bin agentmux-mcp --test spawn_no_window_inventory" ;;
            server) targets="--bin agentmux-srv --bin agentmux-mcp --test spawn_no_window_inventory" ;;
            core) targets="--lib" ;;
            integration) echo "ci-nextest-run: the merge queue has no integration leg" >&2; return 2 ;;
        esac
        if [ "$half" != core ] && [ "$phase" != test ]; then
            # shellcheck disable=SC2086 # pkgs is a list of arguments
            cargo nextest run --no-run $pkgs --bin agentmux-srv 2>&1 | tee -a "$BUILD_LOG" || return $?
            # The queue builds only what its tests need: srv's unit tests (where most guards are), mcp's unit tests and
            # common's one integration test. The other crates keep the cheaper check (srv's own is covered by its test
            # build).
            cargo check --tests -p agentmux-common -p agentmux-launcher -p agentmux-tray -p agentmux-local-proof -p agentmux-lan-firewall -p agentmux-keysvc -p agentmux-bashwrap -p agentmux-mcp -p agentmux-remote -p agentmux-procstats 2>&1 | tee -a "$BUILD_LOG" || return $?
        fi
        # One job for this call, as for a PR's last build. 2026-12-23: with two, the step's memory demand peaked at a
        # median 16.7 GB (17.8 at most) and it swapped 5.1 GB (6.9 of the 7 GB allowed), and 7 of about 200 queue runs
        # lost their runner in two days; a PR's one job peaked at 15.4 GB with 2.5 GB swapped, and none of 138 PR runs
        # in the same window did. That memory is the cause is likely, not proven: a dead runner leaves no log. It costs
        # a minute or two (the core's harness then has one LLVM thread).
        if [ "$phase" = build ]; then
            # shellcheck disable=SC2086
            CARGO_BUILD_JOBS="$FINAL_JOBS" cargo nextest run --no-run --profile queue $pkgs $targets 2>&1 | tee -a "$BUILD_LOG" || return $?
            return 0
        fi
        # shellcheck disable=SC2086 # targets is a list of arguments
        CARGO_BUILD_JOBS="$FINAL_JOBS" cargo nextest run --profile queue $pkgs $targets 2>&1 | tee -a "$BUILD_LOG" || return $?
        return 0
    fi
    # One build of everything, with one job, and the run after it. A PR attempt used to build the core's test harness
    # alone (`--lib`), then the server layer's (`--bin agentmux-srv`), and then this build, to keep the two big rustc
    # (the core's harness, 9 to 10 GB, and the server layer's, 4 to 9 GB) from running at once on a 16 GB runner. This
    # build names every target of every package, which changes the features the core and the server layer are built
    # with, so it compiled both of them again and threw the two earlier builds away: three compiles of the core and of the
    # server layer for one (about 20 minutes of a healthy PR run, of which about 10 were the two thrown away; the merge
    # queue, which names fewer targets, builds them once). With one job there is one rustc at a time, the peak the last
    # build already had (about 12 GB), so the staged builds protected nothing the one job does not. The dependencies
    # come from the cache; a PR that changes the lock file compiles them here with one job.
    # A PR and a push to main run this as three legs (CI_QUEUE_HALF, as above). With no half named, cargo's default
    # targets: one run does all of it (release-core.yml). `core` is the libraries' tests, `server` the programs' (and the
    # examples), `integration` the integration tests with the programs they start, so that together nothing is left out.
    # The server crate's two big compiles, its test harness and its program, are in different legs, so they never share
    # a runner (measured 2026-12-29: about 6 minutes against 14 in one leg).
    local targets=()
    case "$half" in
        server) targets=(--bins --examples) ;;
        integration) targets=(--test '*') ;;
        core) targets=(--lib) ;;
    esac
    if [ "$phase" != test ] && [ "$phase" != archive ]; then
        # shellcheck disable=SC2086
        CARGO_BUILD_JOBS="$FINAL_JOBS" cargo nextest run --no-run --profile ci $pkgs "${targets[@]}" 2>&1 | tee -a "$BUILD_LOG" || return $?
        # The libraries' leg builds no program, and one of the server core's tests (mcp_selftest) runs the built wrapper.
        # The same packages are named, so that it is built with the features of the whole.
        if [ "$half" = core ]; then
            # shellcheck disable=SC2086
            CARGO_BUILD_JOBS="$FINAL_JOBS" cargo build $pkgs --bin agentmux-bashwrap 2>&1 | tee -a "$BUILD_LOG" || return $?
        fi
    fi
    [ "$phase" = build ] && return 0
    # Without the wrapper that test skips and passes. On the leg that builds it for the test, it is told to fail instead.
    [ "$half" = core ] && export CI_BUILT_BASHWRAP=1
    # The generated RPC types first. ts-rs writes them from its export_bindings tests, which take seconds once the build
    # is there; a stale one used to be said only by the job's "RPC bindings are current" step, after the whole run, about
    # an hour after the job began (2026-12-25, twice). That step stays and decides the same way.
    # The integration tests hold none of the export tests, and nextest fails a run that finds none.
    if [ "$half" != integration ]; then
        # shellcheck disable=SC2086
        cargo nextest run --profile ci $pkgs "${targets[@]}" -E 'test(export_bindings)' 2>&1 | tee -a "$BUILD_LOG" || return $?
        bash "${CI_BINDINGS_CHECK:-$(dirname "$SELF")/check-rpc-bindings.sh}" --check-only 2>&1 | tee -a "$BUILD_LOG" || return $?
    fi
    if [ "$phase" = archive ]; then
        # shellcheck disable=SC2086
        cargo nextest archive $pkgs "${targets[@]}" --archive-file "${CI_ARCHIVE_FILE:?}" 2>&1 | tee -a "$BUILD_LOG"
        return $?
    fi
    # shellcheck disable=SC2086
    cargo nextest run --profile ci $pkgs "${targets[@]}" 2>&1 | tee -a "$BUILD_LOG"
}

# The command prefix that runs the attempt in its own cgroup with the memory ceiling (sets CONFINE_BASE, an array; empty
# when the ceiling is off or cannot be had) and says which. A trial scope first: no sudo, no systemd, or a scope that
# will not start leaves the step as it was, with the reason in the log.
confine_probe() {
    CONFINE_BASE=()
    if [ "${CI_CEILING:-1}" = 0 ]; then
        echo "memory ceiling: off (CI_CEILING=0)"
        return 0
    fi
    # sudo resets the environment, and `-E` is not honoured by every sudo (sudo-rs ignores it), so the names of the variables
    # to keep are listed one by one; PATH and HOME are set for the build itself (sudo's secure_path replaces PATH).
    export CI_NEXTEST_PROBE=1
    # sudo gives TERM=unknown to a caller that has no TERM, and tmux 3.2a refuses that as a terminal. The attempt takes it
    # away again, so the guarded command sees what it would see without the guard.
    printenv TERM > /dev/null || export CI_CALLER_HAD_NO_TERM=1
    local names
    names=$(compgen -e | grep -E '^[A-Za-z_][A-Za-z0-9_]*$' | grep -vE '^(PATH|HOME|SUDO_.*)$' | paste -sd, -)
    local cmd=(sudo -n "--preserve-env=$names" systemd-run --scope --quiet --collect "--uid=$(id -u)" "--gid=$(id -g)" -p "MemoryMax=$CEILING_RAM" -p "MemorySwapMax=$CEILING_SWAP" "--setenv=PATH=$PATH" "--setenv=HOME=$HOME")
    local why status
    # The trial also checks that the environment arrives, which the build cannot do without.
    if why=$("${cmd[@]}" -- bash -c '[ "${CI_NEXTEST_PROBE:-}" = 1 ] || { echo "the environment did not arrive in the scope"; exit 3; }' 2>&1); then
        CONFINE_BASE=("${cmd[@]}")
        echo "memory ceiling: the build runs in its own cgroup, $CEILING_RAM of memory and $CEILING_SWAP of swap"
    else
        status=$?
        echo "::warning::memory ceiling not available, the build runs without it: ${why:-no output} (exit $status)"
    fi
}

# Whatever an attempt left in its cgroup is killed, so a retry never starts beside the remains of the first attempt (sudo
# runs the build in a session of its own, which the timeout's signal to its process group does not reach).
confine_cleanup() {
    [ "${#CONFINE_BASE[@]}" -gt 0 ] || return 0
    sudo -n systemctl kill --signal=KILL "ci-nextest-$$-$1.scope" > /dev/null 2>&1 || true
}

main() {
    case "${CI_PHASE:-}" in
        "" | build) : > "$TRACE" && : > "$BUILD_LOG" ;;
        # The build phase's trace and log stay: the ts-rs check after the tests reads the build's warnings from the log.
        test | archive) echo "[phase] $CI_PHASE" >> "$TRACE" ;;
        *)
            echo "::error::CI_PHASE is build, test, archive or unset, not '$CI_PHASE'"
            return 2
            ;;
    esac
    rm -f "$FIRED"
    local monitor_pid=""
    if [ "${CI_MONITOR:-1}" != 0 ]; then
        monitor &
        monitor_pid=$!
        # shellcheck disable=SC2064
        trap "kill $monitor_pid \${GUARD_PID:-} 2>/dev/null; rm -f '$TRACE.tick' '$TRACE.cgroup' '$TRACE.beat' '$TRACE.guard' '$TRACE.pid'" EXIT
    fi
    confine_probe
    local limits=("${CI_ATTEMPT1_SECONDS:-1500}" "${CI_ATTEMPT2_SECONDS:-900}") status=0 n
    for n in 1 2; do
        local confine=()
        [ "${#CONFINE_BASE[@]}" -gt 0 ] && confine=("${CONFINE_BASE[@]}" "--unit=ci-nextest-$$-$n" --)
        # The second attempt builds with one job whatever the first had: it runs because the first stalled, and the stall is
        # memory. (An argument, not a variable: the scope the attempt runs in keeps only the variables that existed when it
        # was probed.)
        local attempt_jobs="$CARGO_JOBS"
        [ "$n" -eq 2 ] && attempt_jobs=1
        rm -f "$TRACE.beat" "$TRACE.pid"
        starve_guard &
        GUARD_PID=$!
        # In the foreground, so the build and the tests keep the default signals (a background job ignores SIGINT and
        # SIGQUIT, and what it starts would inherit that). The shell writes its id and becomes `timeout`, for the guard.
        bash -c 'echo "$$" > "$0.pid"; exec "$@"' "$TRACE" timeout --kill-after=30 "${limits[$((n - 1))]}" "${confine[@]}" bash "$SELF" --attempt "$attempt_jobs"
        status=$?
        kill "$GUARD_PID" 2>/dev/null
        wait "$GUARD_PID" 2>/dev/null
        GUARD_PID=""
        rm -f "$TRACE.guard"
        confine_cleanup "$n"
        [ "$status" -eq 0 ] && return 0
        if [ "$n" -eq 1 ] && stalled "$status"; then
            echo "::warning::The $STEP_NAME step stalled (status $status after at most ${limits[0]} s); running it once more, which reuses what was built."
            tail -n 5 "$TRACE" 2>/dev/null
            rm -f "$FIRED"
            continue
        fi
        break
    done
    if stalled "$status"; then
        echo "::error::The $STEP_NAME step stalled twice (status $status). The resource trace is in the job's artifacts; its last lines:"
        tail -n 10 "$TRACE" 2>/dev/null
    fi
    return "$status"
}

if [ "${1:-}" = "--attempt" ]; then
    CARGO_JOBS="${2:-$CARGO_JOBS}"
    attempt
    exit $?
fi
if [ "${BASH_SOURCE[0]}" = "$0" ]; then
    main
    exit $?
fi

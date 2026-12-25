#!/usr/bin/env bash
# Copyright 2026, AgentMux Corp.
# SPDX-License-Identifier: Apache-2.0
#
# build-slot.test.sh — tests for build-slot.sh: one holder at a time, whatever `mkdir` says.
#
# The slot was a directory made with mkdir, taken to be exclusive. uutils coreutils' mkdir (Ubuntu
# 26.04) can report success to a caller that lost the race, so the claim is now the shell's exclusive
# create of a `lock` file. A `mkdir` that always says yes stands in for it, so these fail on GNU hosts too.
#
# Usage: bash scripts/build-slot/build-slot.test.sh   (exit 0 = all pass)
set -uo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
SUT="$HERE/build-slot.sh"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
PASS=0; FAIL=0
ok() { PASS=$((PASS + 1)); }
bad() { FAIL=$((FAIL + 1)); echo "FAIL: $1"; }

export AGENTMUX_AGENT_ID=test BUILD_SLOT_POLL=1 BUILD_SLOT_MAX_WAIT=600
unset BUILD_SLOT_HELD BUILD_SLOT_MAX BUILD_SLOT_LANE BUILD_SLOT_LIGHT_MAX BUILD_SLOT_NO_PRINTF_TIME
# No memory limit unless a test sets one: an agent's own shell and a container both have theirs.
unset BUILD_SLOT_JOB_MEMORY_GB CARGO_BUILD_JOBS
export AGENTMUX_AGENT_MEMORY_LIMIT_MB= BUILD_SLOT_CGROUP_MEMORY_FILE=/dev/null
lines() { wc -l <"$1" | tr -d ' '; }   # macOS wc pads its count with spaces
newroot() { export AGENTMUX_BUILD_SLOT_DIR="$TMP/locks-$1"; rm -rf "$AGENTMUX_BUILD_SLOT_DIR"; mkdir -p "$AGENTMUX_BUILD_SLOT_DIR"; }

# Wait (up to 30 s) for a file a holder writes; process start-up is slow on a loaded host.
wait_owner() { for _ in $(seq 1 300); do [ -f "$1" ] && return 0; sleep 0.1; done; return 1; }

# A mkdir that always succeeds, like a caller that lost the race on uutils.
FAKE="$TMP/fake"; mkdir -p "$FAKE"
printf '#!/bin/sh\nfor last; do :; done\n[ -d "$last" ] || /bin/mkdir -p "$last"\nexit 0\n' >"$FAKE/mkdir"
chmod +x "$FAKE/mkdir"

# The command each run executes: take a marker exclusively, so a second run inside the slot at the
# same time is seen, hold it for a moment, give it back.
cat >"$TMP/job.sh" <<'JOB'
#!/usr/bin/env bash
( set -C; : >"$BUSY" ) 2>/dev/null || echo overlap >>"$OVERLAPS"
# HOLD_UNTIL releases on a marker file, so a holder can be stopped at once: a TERM sent to the
# wrapper is deferred until its synchronous child ends (a long sleep would block the test's wait).
if [ -n "${HOLD_UNTIL:-}" ]; then
  while [ ! -e "$HOLD_UNTIL" ]; do sleep 0.1; done
else
  sleep "${HOLD:-0.4}"
fi
rm -f "$BUSY"
echo done >>"$DONE"
JOB

run_many() { # <n> [PATH prefix]  -> runs n jobs at once; sets OVERLAPS and DONE counts
  local n="$1" pathpre="${2:-}" i
  export BUSY="$TMP/busy" OVERLAPS="$TMP/overlaps" DONE="$TMP/done"
  rm -f "$BUSY" "$OVERLAPS" "$DONE"; : >"$OVERLAPS"; : >"$DONE"
  for i in $(seq 1 "$n"); do
    PATH="${pathpre:+$pathpre:}$PATH" bash "$SUT" --reason "run $i" -- bash "$TMP/job.sh" >/dev/null 2>&1 &
  done
  wait
}

run_lane() { # <lane> <n> [PATH prefix]  -> like run_many, on that lane
  local lane="$1" n="$2" pathpre="${3:-}" i
  export BUSY="$TMP/busy" OVERLAPS="$TMP/overlaps" DONE="$TMP/done"
  rm -f "$BUSY" "$OVERLAPS" "$DONE"; : >"$OVERLAPS"; : >"$DONE"
  for i in $(seq 1 "$n"); do
    PATH="${pathpre:+$pathpre:}$PATH" BUILD_SLOT_LANE="$lane" bash "$SUT" --reason "run $i" -- bash "$TMP/job.sh" >/dev/null 2>&1 &
  done
  wait
}

# 1. Runs started together hold the slot one at a time, with a normal mkdir and with one that always says yes.
#    (The queue lets one waiter at a time try the slot, so with a normal mkdir the old claim passes too. With
#    the mkdir that always says yes the old claim overlaps on the CI runners, and test 2 fails on it everywhere.)
newroot a; run_many 8
[ "$(lines "$OVERLAPS")" = 0 ] && ok || bad "8 simultaneous runs overlapped $(lines "$OVERLAPS") times"
[ "$(lines "$DONE")" = 8 ] && ok || bad "8 simultaneous runs: only $(lines "$DONE") finished"
newroot b; run_many 8 "$FAKE"
[ "$(lines "$OVERLAPS")" = 0 ] && ok || bad "with a mkdir that always succeeds, 8 simultaneous runs overlapped $(lines "$OVERLAPS") times"
[ "$(lines "$DONE")" = 8 ] && ok || bad "with a mkdir that always succeeds, only $(lines "$DONE") of 8 finished"

# 2. A held slot is refused to a second run, which gives up (exit 75) instead of sharing it.
newroot c
MARK2="$TMP/rel2"; rm -f "$MARK2"
BUSY="$TMP/b2" OVERLAPS="$TMP/o2" DONE="$TMP/d2" HOLD_UNTIL="$MARK2" bash "$SUT" -- bash "$TMP/job.sh" >/dev/null 2>&1 &
HOLDER=$!
for _ in $(seq 1 300); do [ -f "$AGENTMUX_BUILD_SLOT_DIR/slot/owner" ] && break; sleep 0.1; done
PATH="$FAKE:$PATH" BUILD_SLOT_MAX_WAIT=3 bash "$SUT" -- true >/dev/null 2>&1; st=$?
[ "$st" = 75 ] && ok || bad "a second run on a held slot exited $st, wanted 75 (gave up)"
: > "$MARK2"; wait "$HOLDER" 2>/dev/null
[ ! -d "$AGENTMUX_BUILD_SLOT_DIR/slot" ] && ok || bad "the slot was not removed when its holder finished"

# 3. A slot an older build-slot made (a folder with an owner and a fresh heartbeat, no lock file) is respected.
newroot d
mkdir -p "$AGENTMUX_BUILD_SLOT_DIR/slot"; echo "agent=old" >"$AGENTMUX_BUILD_SLOT_DIR/slot/owner"; touch "$AGENTMUX_BUILD_SLOT_DIR/slot/heartbeat"
BUILD_SLOT_MAX_WAIT=3 bash "$SUT" -- true >/dev/null 2>&1; st=$?
[ "$st" = 75 ] && ok || bad "a live slot without a lock file was taken (exit $st)"

# 4. A slot whose heartbeat stopped (a dead holder) is taken over, with or without a lock file.
newroot e
D="$AGENTMUX_BUILD_SLOT_DIR/slot"; mkdir -p "$D"; : >"$D/lock"; echo "agent=dead" >"$D/owner"; touch "$D/heartbeat"
touch -d '10 minutes ago' "$D/heartbeat" "$D/owner" "$D/lock" "$D" 2>/dev/null || touch -t "$(date -d '10 minutes ago' +%Y%m%d%H%M 2>/dev/null || date -v-10M +%Y%m%d%H%M)" "$D/heartbeat" "$D/owner" "$D/lock" "$D"
bash "$SUT" -- true >/dev/null 2>&1; st=$?
[ "$st" = 0 ] && ok || bad "a stale slot was not taken over (exit $st)"
[ ! -e "$D.takeover" ] && ok || bad "a takeover left its lock behind"

# 5. A takeover lock a killed taker left (older than a minute) does not wedge the slot.
newroot f
D="$AGENTMUX_BUILD_SLOT_DIR/slot"; mkdir -p "$D"; : >"$D/lock"; echo "agent=dead" >"$D/owner"; touch "$D/heartbeat"
: >"$D.takeover"
for f in "$D/heartbeat" "$D/owner" "$D/lock" "$D" "$D.takeover"; do
  touch -d '10 minutes ago' "$f" 2>/dev/null || touch -t "$(date -d '10 minutes ago' +%Y%m%d%H%M 2>/dev/null || date -v-10M +%Y%m%d%H%M)" "$f"
done
bash "$SUT" -- true >/dev/null 2>&1; st=$?
[ "$st" = 0 ] && ok || bad "an abandoned takeover lock blocked a stale slot (exit $st)"

# 6. With room for two (BUILD_SLOT_MAX=2) two runs hold a slot each, a third waits.
newroot g
export BUSY="$TMP/b6" OVERLAPS="$TMP/o6" DONE="$TMP/d6"; rm -f "$BUSY" "$OVERLAPS" "$DONE"
MARK6="$TMP/rel6"; rm -f "$MARK6"
HOLD_UNTIL="$MARK6" BUILD_SLOT_MAX=2 BUSY="$TMP/b6-1" bash "$SUT" -- bash "$TMP/job.sh" >/dev/null 2>&1 & P6A=$!
HOLD_UNTIL="$MARK6" BUILD_SLOT_MAX=2 BUSY="$TMP/b6-2" bash "$SUT" -- bash "$TMP/job.sh" >/dev/null 2>&1 & P6B=$!
for _ in $(seq 1 300); do [ -f "$AGENTMUX_BUILD_SLOT_DIR/slot/owner" ] && [ -f "$AGENTMUX_BUILD_SLOT_DIR/slot-2/owner" ] && break; sleep 0.1; done
if [ -f "$AGENTMUX_BUILD_SLOT_DIR/slot/owner" ] && [ -f "$AGENTMUX_BUILD_SLOT_DIR/slot-2/owner" ]; then ok; else bad "two runs did not each get a slot with BUILD_SLOT_MAX=2"; fi
BUILD_SLOT_MAX=2 BUILD_SLOT_MAX_WAIT=2 bash "$SUT" -- true >/dev/null 2>&1; st=$?
[ "$st" = 75 ] && ok || bad "a third run with both slots held exited $st, wanted 75"
: > "$MARK6"; wait "$P6A" "$P6B" 2>/dev/null

# 7. The cargo shim: a call that only asks the tool to describe itself (--version, --help, help) runs the
#    real tool at once and never reaches the slot; a build, a test with --help after `--`, and
#    `cargo install <crate> --version <release>` (there --version names what to build) still do.
SHIM_DIR="$TMP/shim/bin"; REAL_DIR="$TMP/shim/real"; mkdir -p "$SHIM_DIR" "$REAL_DIR"
cp "$HERE/shim" "$SHIM_DIR/cargo"; chmod +x "$SHIM_DIR/cargo"
printf '#!/bin/sh\necho "real $*" >>"$SHIMLOG"\n' >"$REAL_DIR/cargo"; chmod +x "$REAL_DIR/cargo"
printf '#!/bin/bash\necho "slot $*" >>"$SHIMLOG"\n' >"$TMP/shim/slot.sh"
shim_goes_to_slot() { # <args...> -> 0 when the shim sent the call to the slot, 1 when it ran the real tool
  export SHIMLOG="$TMP/shim/log"; : >"$SHIMLOG"
  PATH="$SHIM_DIR:$REAL_DIR:$PATH" AGENTMUX_BUILD_SLOT_SCRIPT="$TMP/shim/slot.sh" env -u AGENTMUX_BUILD_SLOT_OFF cargo "$@" >/dev/null 2>&1
  grep -q '^slot ' "$SHIMLOG"
}
for args in "nextest --version" "test --help" "help build" "build -h" "-V" "nextest run --version"; do
  # shellcheck disable=SC2086
  if shim_goes_to_slot $args; then bad "cargo $args waited for the slot"; elif grep -q '^real ' "$SHIMLOG"; then ok; else bad "cargo $args did not run the real tool"; fi
done
# `-V` means "version" for cargo only: npm treats it as an unknown option and still runs the script.
NPM_DIR="$TMP/shim/npmbin"; mkdir -p "$NPM_DIR"; cp "$HERE/shim" "$NPM_DIR/npm"; chmod +x "$NPM_DIR/npm"
printf '#!/bin/sh
echo "real $*" >>"$SHIMLOG"
' >"$REAL_DIR/npm"; chmod +x "$REAL_DIR/npm"
export SHIMLOG="$TMP/shim/log"; : >"$SHIMLOG"
(cd "$TMP" && PATH="$NPM_DIR:$REAL_DIR:$PATH" AGENTMUX_BUILD_SLOT_SCRIPT="$TMP/shim/slot.sh" env -u AGENTMUX_BUILD_SLOT_OFF npm run build -V >/dev/null 2>&1)
grep -q '^slot ' "$SHIMLOG" && ok || bad "npm run build -V skipped the slot"
for args in "test" "nextest run" "build --release" "test -- --help" "install cargo-nextest --version 0.9.1"; do
  # shellcheck disable=SC2086
  shim_goes_to_slot $args && ok || bad "cargo $args skipped the slot"
done

# 7b. The slot's own clock reads must not write into the wrapped command's stdout: a direct clock
#     call sets state without printing, so captured output stays the command's own.
newroot o
out=$(bash "$SUT" -- bash -c 'printf "payload\n"')
[ "$out" = "payload" ] && ok || bad "the build slot wrote extra lines into the command's stdout: [$out]"

# 8. A light run does not wait behind a heavy holder: the two lanes overlap.
newroot h
export BUSY="$TMP/b8" OVERLAPS="$TMP/o8" DONE="$TMP/d8"; rm -f "$BUSY" "$OVERLAPS" "$DONE"
MARK8="$TMP/rel8"; rm -f "$MARK8"
HOLD_UNTIL="$MARK8" bash "$SUT" -- bash "$TMP/job.sh" >/dev/null 2>&1 & HEAVY=$!
if wait_owner "$AGENTMUX_BUILD_SLOT_DIR/slot/owner"; then ok; else bad "the heavy holder never took the slot"; fi
BUILD_SLOT_LANE=light BUILD_SLOT_MAX_WAIT=30 bash "$SUT" -- true >/dev/null 2>"$TMP/light8.err"; st=$?
[ "$st" = 0 ] && ok || bad "a light run beside a heavy holder exited $st"
if grep -q "queued" "$TMP/light8.err"; then bad "a light run queued behind a heavy holder: $(cat "$TMP/light8.err")"; else ok; fi
grep -q "acquired by test" "$TMP/light8.err" && ok || bad "the light run did not say it acquired"
[ -f "$AGENTMUX_BUILD_SLOT_DIR/slot/owner" ] && ok || bad "the heavy slot was not still held when the light run finished"
: > "$MARK8"; wait "$HEAVY" 2>/dev/null

# 9. Two light runs serialize at limit-light 1, and two hold a slot each at limit-light 2.
newroot i
run_lane light 4
[ "$(lines "$OVERLAPS")" = 0 ] && ok || bad "light runs with limit-light 1 overlapped $(lines "$OVERLAPS") times"
[ "$(lines "$DONE")" = 4 ] && ok || bad "light runs with limit-light 1: only $(lines "$DONE") of 4 finished"
newroot i2
printf '2\n' > "$AGENTMUX_BUILD_SLOT_DIR/limit-light"
MARK9="$TMP/rel9"; rm -f "$MARK9"
HOLD_UNTIL="$MARK9" BUSY="$TMP/b9-1" BUILD_SLOT_LANE=light bash "$SUT" -- bash "$TMP/job.sh" >/dev/null 2>&1 & P9A=$!
HOLD_UNTIL="$MARK9" BUSY="$TMP/b9-2" BUILD_SLOT_LANE=light bash "$SUT" -- bash "$TMP/job.sh" >/dev/null 2>&1 & P9B=$!
wait_owner "$AGENTMUX_BUILD_SLOT_DIR/slot-light/owner" && ok || bad "no light holder at limit-light 2"
wait_owner "$AGENTMUX_BUILD_SLOT_DIR/slot-light-2/owner" && ok || bad "two light runs did not each get a slot at limit-light 2"
BUILD_SLOT_LANE=light BUILD_SLOT_MAX_WAIT=2 bash "$SUT" -- true >/dev/null 2>&1; st=$?
[ "$st" = 75 ] && ok || bad "a third light run with both light slots held exited $st, wanted 75"
: > "$MARK9"; wait "$P9A" "$P9B" 2>/dev/null

# 10. limit-light 0 switches the light lane off: a light command waits on the heavy lane again.
newroot j
printf '0\n' > "$AGENTMUX_BUILD_SLOT_DIR/limit-light"
MARK10="$TMP/rel10"; rm -f "$MARK10"
BUSY="$TMP/b10" HOLD_UNTIL="$MARK10" bash "$SUT" -- bash "$TMP/job.sh" >/dev/null 2>&1 & H10=$!
if wait_owner "$AGENTMUX_BUILD_SLOT_DIR/slot/owner"; then ok; else bad "the heavy holder never took the slot"; fi
BUILD_SLOT_LANE=light BUILD_SLOT_MAX_WAIT=2 bash "$SUT" -- true >/dev/null 2>&1; st=$?
[ "$st" = 75 ] && ok || bad "with limit-light 0 a light run exited $st, wanted 75 on the heavy lane"
grep -q "light lane: off" <<< "$(bash "$SUT" status)" && ok || bad "status did not say the light lane is off"
: > "$MARK10"; wait "$H10" 2>/dev/null

# 11. A waiting run says so: the line reaches a redirected stderr file with no terminal, at once and
#     again after BUILD_SLOT_NOTE_EVERY, with its place and the holder; a give-up is exit 75.
newroot k
MARK11="$TMP/rel11"; rm -f "$MARK11"
BUSY="$TMP/b11" HOLD_UNTIL="$MARK11" bash "$SUT" -- bash "$TMP/job.sh" >/dev/null 2>&1 & H11=$!
if wait_owner "$AGENTMUX_BUILD_SLOT_DIR/slot/owner"; then ok; else bad "the holder never took the slot"; fi
: >"$TMP/wait11.err"
BUILD_SLOT_NOTE_EVERY=1 BUILD_SLOT_MAX_WAIT=20 bash "$SUT" -- true >/dev/null 2>"$TMP/wait11.err" & W11=$!
saw_early=0
for _ in $(seq 1 300); do
  if [ -s "$TMP/wait11.err" ] && kill -0 "$W11" 2>/dev/null; then saw_early=1; break; fi
  kill -0 "$W11" 2>/dev/null || break
  sleep 0.1
done
[ "$saw_early" = 1 ] && ok || bad "the waiting line did not arrive at once"
wait "$W11"; st=$?
[ "$st" = 75 ] && ok || bad "the waiter exited $st, wanted 75"
n=$(grep -c "queued (" "$TMP/wait11.err" 2>/dev/null || true)
[ "$n" -ge 2 ] && ok || bad "only ${n:-0} waiting line(s) in 20 s at BUILD_SLOT_NOTE_EVERY=1"
grep -q "gives up after 20s" "$TMP/wait11.err" && ok || bad "the waiting line did not name the give-up"
if grep -q "place " "$TMP/wait11.err" && grep -q " of " "$TMP/wait11.err" && grep -q "held .*m by test" "$TMP/wait11.err"; then ok; else bad "the waiting line lacked place/holder: $(cat "$TMP/wait11.err")"; fi
grep -q "nothing ran, run it again" "$TMP/wait11.err" && ok || bad "the give-up did not say nothing ran"
grep -q . <<< "$(awk -F'\t' '$6==75 && $7=="heavy"' "$AGENTMUX_BUILD_SLOT_DIR/history.log")" && ok || bad "no heavy give-up row in the history"
[ -z "$(ls -A "$AGENTMUX_BUILD_SLOT_DIR/queue" 2>/dev/null)" ] && ok || bad "the gave-up waiter left its ticket behind"
: > "$MARK11"; wait "$H11" 2>/dev/null

# 12. A failing time source cannot put an empty or negative wait or hold in a history row (the
#     2026-11-21 row with a hold of -1,795,270,956 s came from an empty `date` read as 0).
newroot t
FAKEDATE="$TMP/fakedate"; mkdir -p "$FAKEDATE"
cat >"$FAKEDATE/date" <<'EOD'
#!/bin/sh
n=0; [ -f "$DATE_COUNTER" ] && n=$(cat "$DATE_COUNTER")
n=$((n+1)); echo "$n" > "$DATE_COUNTER"
[ "$n" -le "${DATE_OK:-3}" ] || exit 1
echo 1795271003
EOD
chmod +x "$FAKEDATE/date"
export DATE_COUNTER="$TMP/datecount"; : >"$DATE_COUNTER"; export DATE_OK=3
PATH="$FAKEDATE:$PATH" BUILD_SLOT_NO_PRINTF_TIME=1 bash "$SUT" -- true >/dev/null 2>&1; st=$?
[ "$st" = 0 ] && ok || bad "a run with a failing clock exited $st"
row=$(cat "$AGENTMUX_BUILD_SLOT_DIR/history.log" 2>/dev/null)
nf=$(printf '%s\n' "$row" | awk -F'\t' 'END{print NF}')
[ "$nf" = 7 ] && ok || bad "the history row has $nf columns, wanted 7: $row"
if printf '%s\n' "$row" | awk -F'\t' '$1 ~ /^[0-9]+$/ && $4 ~ /^[0-9]+$/ && $5 ~ /^[0-9]+$/ && $4+0 >= 0 && $5+0 >= 0 && $7=="heavy" { found=1 } END { exit(found ? 0 : 1) }'; then ok; else bad "a bad time reached the history row: $row"; fi

# 13. A command inside a held slot runs at once on either lane, even while both lanes are busy.
newroot u
MARK13="$TMP/rel13"; rm -f "$MARK13"
BUSY="$TMP/b13h" HOLD_UNTIL="$MARK13" bash "$SUT" -- bash "$TMP/job.sh" >/dev/null 2>&1 & H13=$!
BUSY="$TMP/b13l" HOLD_UNTIL="$MARK13" BUILD_SLOT_LANE=light bash "$SUT" -- bash "$TMP/job.sh" >/dev/null 2>&1 & L13=$!
wait_owner "$AGENTMUX_BUILD_SLOT_DIR/slot/owner"; wait_owner "$AGENTMUX_BUILD_SLOT_DIR/slot-light/owner"
out=$(BUILD_SLOT_HELD=1 BUILD_SLOT_LANE=light bash "$SUT" -- bash -c 'echo light-ran')
[ "$out" = "light-ran" ] && ok || bad "a nested light-lane call did not run at once (got ${out:-nothing})"
out=$(BUILD_SLOT_HELD=1 BUILD_SLOT_LANE=heavy bash "$SUT" -- bash -c 'echo heavy-ran')
[ "$out" = "heavy-ran" ] && ok || bad "a nested heavy-lane call did not run at once (got ${out:-nothing})"
: > "$MARK13"; wait "$H13" "$L13" 2>/dev/null

# 14. No BUILD_SLOT_LANE (an old shim) runs everything heavy; a stub slot script that ignores the
#     variable still runs the command, so mixed channels are safe.
newroot v
MARK14="$TMP/rel14"; rm -f "$MARK14"
BUSY="$TMP/b14" HOLD_UNTIL="$MARK14" bash "$SUT" -- bash "$TMP/job.sh" >/dev/null 2>&1 & H14=$!
if wait_owner "$AGENTMUX_BUILD_SLOT_DIR/slot/owner"; then ok; else bad "the holder never took the slot"; fi
unset BUILD_SLOT_LANE
BUILD_SLOT_MAX_WAIT=2 bash "$SUT" -- true >/dev/null 2>&1; st=$?
[ "$st" = 75 ] && ok || bad "a run with no BUILD_SLOT_LANE exited $st, wanted 75 (heavy lane)"
: > "$MARK14"; wait "$H14" 2>/dev/null

SHIM14="$TMP/shim14"; mkdir -p "$SHIM14/bin" "$SHIM14/real" "$TMP/proj14"
for t in npx cargo; do cp "$HERE/shim" "$SHIM14/bin/$t"; chmod +x "$SHIM14/bin/$t"; printf '#!/bin/sh\necho "real %s $*" >> "$SHIMLOG"\n' "$t" >"$SHIM14/real/$t"; chmod +x "$SHIM14/real/$t"; done
: >"$TMP/proj14/package.json"; : >"$TMP/proj14/Cargo.toml"
cat >"$SHIM14/slot.sh" <<'EOS'
#!/bin/bash
echo "lane=${BUILD_SLOT_LANE:-unset}" >>"$SHIMLOG"
while [ $# -gt 0 ]; do [ "$1" = "--" ] && { shift; break; }; shift; done
exec "$@"
EOS
chmod +x "$SHIM14/slot.sh"
export SHIMLOG="$TMP/shim14.log"; : >"$SHIMLOG"
(cd "$TMP/proj14" && PATH="$SHIM14/bin:$SHIM14/real:$PATH" AGENTMUX_BUILD_SLOT_SCRIPT="$SHIM14/slot.sh" env -u AGENTMUX_BUILD_SLOT_OFF BUILD_SLOT_ASSUME_TTY=1 npx vitest run) >/dev/null 2>&1
grep -q "^lane=light$" "$SHIMLOG" && ok || bad "npx vitest run did not set the light lane: $(cat "$SHIMLOG")"
grep -q "^real npx vitest run" "$SHIMLOG" && ok || bad "the light-lane stub did not run the command"
(cd "$TMP/proj14" && PATH="$SHIM14/bin:$SHIM14/real:$PATH" AGENTMUX_BUILD_SLOT_SCRIPT="$SHIM14/slot.sh" env -u AGENTMUX_BUILD_SLOT_OFF cargo test) >/dev/null 2>&1
grep -q "^lane=heavy$" "$SHIMLOG" && ok || bad "cargo test did not stay on the heavy lane: $(cat "$SHIMLOG")"
grep -q "^real cargo test" "$SHIMLOG" && ok || bad "the heavy stub did not run the command"
for args in "vite build" "vitest run"; do
  : >"$SHIMLOG"
  # shellcheck disable=SC2086
  (cd "$TMP/proj14" && PATH="$SHIM14/bin:$SHIM14/real:$PATH" AGENTMUX_BUILD_SLOT_SCRIPT="$SHIM14/slot.sh" env -u AGENTMUX_BUILD_SLOT_OFF BUILD_SLOT_ASSUME_TTY=1 npx $args) >/dev/null 2>&1
  grep -q "^lane=light$" "$SHIMLOG" && ok || bad "npx $args did not set the light lane"
done

# 15. status and history show both lanes; a row without the lane column reads as heavy.
newroot w
printf '1\told\told cargo\t0\t0\t0\n' >"$AGENTMUX_BUILD_SLOT_DIR/history.log"
printf '2\tnew\tlight test\t0\t0\t0\tlight\n' >>"$AGENTMUX_BUILD_SLOT_DIR/history.log"
h=$(bash "$SUT" history)
grep -q "^heavy" <<< "$h" && ok || bad "history did not print the heavy lane: $h"
grep -q "^light" <<< "$h" && ok || bad "history did not print the light lane: $h"
grep -q "old cargo" <<< "$h" && ok || bad "a six-column row's reason was not counted: $h"
MARK15="$TMP/rel15"; rm -f "$MARK15"
BUSY="$TMP/b15h" HOLD_UNTIL="$MARK15" bash "$SUT" -- bash "$TMP/job.sh" >/dev/null 2>&1 & H15=$!
BUSY="$TMP/b15l" HOLD_UNTIL="$MARK15" BUILD_SLOT_LANE=light bash "$SUT" -- bash "$TMP/job.sh" >/dev/null 2>&1 & L15=$!
wait_owner "$AGENTMUX_BUILD_SLOT_DIR/slot/owner"; wait_owner "$AGENTMUX_BUILD_SLOT_DIR/slot-light/owner"
s=$(bash "$SUT" status)
grep -q "slot: HELD" <<< "$s" && ok || bad "status did not show the heavy holder: $s"
grep -q "slot-light: HELD" <<< "$s" && ok || bad "status did not show the light holder: $s"
: > "$MARK15"; wait "$H15" "$L15" 2>/dev/null

# 16. A waiter killed with -9 leaves a stale ticket that is dropped, so it never wedges the lane.
newroot x
MARK16="$TMP/rel16"; rm -f "$MARK16"
BUSY="$TMP/b16" HOLD_UNTIL="$MARK16" bash "$SUT" -- bash "$TMP/job.sh" >/dev/null 2>&1 & H16=$!
if wait_owner "$AGENTMUX_BUILD_SLOT_DIR/slot/owner"; then ok; else bad "the holder never took the slot"; fi
# The holder removes its own ticket just after writing the owner file; wait for the queue to be clear.
for _ in $(seq 1 100); do [ -z "$(ls "$AGENTMUX_BUILD_SLOT_DIR/queue" 2>/dev/null)" ] && break; sleep 0.1; done
BUILD_SLOT_MAX_WAIT=60 bash "$SUT" -- true >/dev/null 2>&1 & W16=$!
killed_ticket=""
for _ in $(seq 1 300); do killed_ticket=$(ls "$AGENTMUX_BUILD_SLOT_DIR/queue" 2>/dev/null | head -1); [ -n "$killed_ticket" ] && break; sleep 0.1; done
[ -n "$killed_ticket" ] && ok || bad "the waiter never wrote a ticket"
kill -9 "$W16" 2>/dev/null; wait "$W16" 2>/dev/null
: > "$MARK16"   # let the holder go, so the next run can take the slot
BUILD_SLOT_TICKET_STALE_SECS=1 BUILD_SLOT_MAX_WAIT=60 bash "$SUT" -- bash -c 'echo second-ran' >"$TMP/second16.out" 2>&1; st=$?
[ "$st" = 0 ] && ok || bad "a run behind a killed waiter exited $st"
grep -q "second-ran" "$TMP/second16.out" && ok || bad "the run behind a killed waiter never ran"
[ ! -e "$AGENTMUX_BUILD_SLOT_DIR/queue/$killed_ticket" ] && ok || bad "the killed waiter's ticket stayed in the queue"
wait "$H16" 2>/dev/null

# 17. A call that came through shim.cmd (cmd.exe, PowerShell) reaches the tool with its arguments as
#     typed: Git Bash would rewrite the ones that look like Unix paths when it starts a Windows
#     program, so each one with a "/" goes on its exclusion list. A call made in Git Bash does not.
SHIM17="$TMP/shim17"; mkdir -p "$SHIM17/bin" "$SHIM17/real"
cp "$HERE/shim" "$SHIM17/bin/docker"; chmod +x "$SHIM17/bin/docker"
printf '#!/bin/sh\necho "excl=${MSYS2_ARG_CONV_EXCL:-} from=${AGENTMUX_SHIM_FROM_CMD:-}" >>"$SHIMLOG"\n' >"$SHIM17/real/docker"
chmod +x "$SHIM17/real/docker"
export SHIMLOG="$TMP/shim17.log"
docker17() { # <env assignments...> -- <args...>  -> the line the tool wrote
  local vars=()
  while [ "$1" != "--" ]; do vars+=("$1"); shift; done; shift
  : >"$SHIMLOG"
  env -u AGENTMUX_BUILD_SLOT_OFF -u MSYS2_ARG_CONV_EXCL -u AGENTMUX_SHIM_FROM_CMD ${vars[@]+"${vars[@]}"} \
    PATH="$SHIM17/bin:$SHIM17/real:$PATH" bash "$SHIM17/bin/docker" "$@" >/dev/null 2>&1
  cat "$SHIMLOG"
}
got=$(docker17 AGENTMUX_SHIM_FROM_CMD=1 -- run -w /work alpine '--format={{.A}}|{{.B}}' --volume=/a:/b 'x/y;z')
[ "$got" = "excl=/work;--volume=/a:/b;x/y from=" ] && ok || bad "arguments from shim.cmd were not kept as typed: [$got]"
got=$(docker17 AGENTMUX_SHIM_FROM_CMD=1 MSYS2_ARG_CONV_EXCL=/keep -- run -w /work)
[ "$got" = "excl=/keep;/work from=" ] && ok || bad "a list the person set was not kept: [$got]"
got=$(docker17 -- run -w /work)
[ "$got" = "excl= from=" ] && ok || bad "a call made in Git Bash was changed: [$got]"

got=$(docker17 AGENTMUX_SHIM_FROM_CMD=1 -- run -w / alpine)
[ "$got" = "excl=/ from=" ] && ok || bad "docker's -w / was not kept as typed: [$got]"
cp "$HERE/shim" "$SHIM17/bin/cargo"; cp "$SHIM17/real/docker" "$SHIM17/real/cargo"; chmod +x "$SHIM17/bin/cargo" "$SHIM17/real/cargo"
: >"$SHIMLOG"
env -u AGENTMUX_BUILD_SLOT_OFF -u MSYS2_ARG_CONV_EXCL AGENTMUX_SHIM_FROM_CMD=1 PATH="$SHIM17/bin:$SHIM17/real:$PATH" \
  bash "$SHIM17/bin/cargo" run -- / /work >/dev/null 2>&1
got=$(cat "$SHIMLOG")
[ "$got" = "excl=/work from=" ] && ok || bad "a bare / given to cargo switched rewriting off for every path: [$got]"

# On Windows, the whole way: a batch file calls docker.cmd, and the stand-in prints what it got.
if command -v cygpath >/dev/null 2>&1 && command -v node >/dev/null 2>&1; then
  E2E="$TMP/e2e17"; mkdir -p "$E2E/bin" "$E2E/real"
  cp "$HERE/shim" "$E2E/bin/docker"; chmod +x "$E2E/bin/docker"; cp "$HERE/shim.cmd" "$E2E/bin/docker.cmd"
  echo 'console.log(process.argv.slice(2).join(" "))' >"$E2E/real/argv.js"
  printf '@node "%%~dp0argv.js" %%*\r\n' >"$E2E/real/docker.cmd"
  printf '@call "%%~dp0bin\\docker.cmd" run -w /work --volume=/a:/b alpine\r\n@echo marker=%%AGENTMUX_SHIM_FROM_CMD%%.\r\n' >"$E2E/call.cmd"
  got=$(cd "$E2E" && PATH="$E2E/bin:$E2E/real:$PATH" env -u AGENTMUX_BUILD_SLOT_OFF -u MSYS2_ARG_CONV_EXCL -u AGENTMUX_SHIM_FROM_CMD cmd //c '.\call.cmd' 2>&1 | tr -d '\r')
  [ "$got" = "run -w /work --volume=/a:/b alpine
marker=." ] && ok || bad "through docker.cmd the tool got: [$got]"
fi

# The command carries the run's token, which every process it starts inherits: srv counts their CPU by it, also the
# ones Git Bash breaks off the holder's process tree.
newroot run-token
out=$(bash "$SUT" -- bash -c 'bash -c "echo run=\$BUILD_SLOT_RUN"; sed -n "s/^token=/token=/p" "$AGENTMUX_BUILD_SLOT_DIR/slot/owner"' 2>/dev/null)
run=$(printf '%s\n' "$out" | sed -n 's/^run=//p'); tok=$(printf '%s\n' "$out" | sed -n 's/^token=//p')
[ -n "$run" ] && [ "$run" = "$tok" ] && ok || bad "a grandchild does not see the run's token (got '${run:-nothing}', owner '${tok:-nothing}')"

# A build's job count stays inside its memory limit (a stand-in cargo prints what it was given).
newroot jobs
MEM="$TMP/mem"; mkdir -p "$MEM/bin" "$MEM/plain" "$MEM/big/sub"
printf '#!/bin/sh\necho "jobs=${CARGO_BUILD_JOBS:-unset} args=$*"\n' >"$MEM/bin/cargo"; cp "$MEM/bin/cargo" "$MEM/bin/task"
chmod +x "$MEM/bin/cargo" "$MEM/bin/task"
printf '# per job\njob_memory_gb=16\ncheck_job_memory_gb=12\n' >"$MEM/big/.build-slot"
jobs_run() { # <folder> <limit MB> <env assignments...> -- <tool> <args...>  -> stdout; stderr in $MEM/err
  local dir="$1" mb="$2" vars=(); shift 2
  while [ "$1" != "--" ]; do vars+=("$1"); shift; done; shift
  local tool="$1"; shift
  (cd "$dir" && env AGENTMUX_AGENT_MEMORY_LIMIT_MB="$mb" BUILD_SLOT_CPUS=32 ${vars[@]+"${vars[@]}"} \
    bash "$SUT" -- "$MEM/bin/$tool" "$@" 2>"$MEM/err")
}
expect() { [ "$got" = "$1" ] && ok || bad "$2: got [$got]"; }
got=$(jobs_run "$MEM/plain" '' -- cargo test); expect "jobs=unset args=test" "no known limit changes nothing"
got=$(jobs_run "$MEM/plain" 24576 -- cargo test); expect "jobs=12 args=test" "a project that says nothing gets 2 GB a job"
got=$(jobs_run "$MEM/big/sub" 24576 -- cargo test -p x); expect "jobs=1 args=test -p x" "the project's own figure, from a folder above"
got=$(jobs_run "$MEM/big" 24576 -- cargo check --tests); expect "jobs=2 args=check --tests" "a check has its own figure"
got=$(jobs_run "$MEM/plain" 24576 -- cargo test --manifest-path "$MEM/big/Cargo.toml")
expect "jobs=1 args=test --manifest-path $MEM/big/Cargo.toml" "the manifest's folder is the project"
got=$(jobs_run "$MEM/big" 49152 CARGO_BUILD_JOBS=2 -- cargo build); expect "jobs=2 args=build" "a lower CARGO_BUILD_JOBS stays"
got=$(jobs_run "$MEM/big" 49152 CARGO_BUILD_JOBS=8 -- cargo build); expect "jobs=3 args=build" "a higher CARGO_BUILD_JOBS is lowered"
got=$(jobs_run "$MEM/big" 49152 -- cargo build -j 8 --release); expect "jobs=3 args=build -j 3 --release" "a higher -j is lowered"
got=$(jobs_run "$MEM/big" 49152 -- cargo build -j8); expect "jobs=3 args=build -j3" "a higher -jN is lowered"
got=$(jobs_run "$MEM/big" 49152 -- cargo build --jobs=8); expect "jobs=3 args=build --jobs=3" "a higher --jobs= is lowered"
got=$(jobs_run "$MEM/big" 49152 -- cargo build -j 1); expect "jobs=unset args=build -j 1" "a lower -j stays"
got=$(jobs_run "$MEM/big" 49152 -- cargo test -- -j 8); expect "jobs=3 args=test -- -j 8" "after -- is the tests' own"
got=$(jobs_run "$MEM/big" 49152 -- cargo nextest run -j 8); expect "jobs=3 args=nextest run -j 8" "nextest's -j is its test threads"
got=$(jobs_run "$MEM/big" 49152 -- cargo nextest run --build-jobs 8); expect "jobs=3 args=nextest run --build-jobs 3" "nextest's compile jobs are lowered"
got=$(jobs_run "$MEM/plain" 131072 -- cargo build); expect "jobs=unset args=build" "room for every processor changes nothing"
got=$(jobs_run "$MEM/big" 24576 BUILD_SLOT_HELD=1 -- cargo build -j 4); expect "jobs=1 args=build -j 1" "a call inside a held slot is capped too"
got=$(jobs_run "$MEM/big" 8192 -- cargo test); st=$?
[ "$st" = 78 ] && [ -z "$got" ] && ok || bad "no room for one job: exit $st, ran [$got]"
grep -q "jobmemorylimitgb to at least 16" "$MEM/err" && ok || bad "the refusal does not say what to set: $(cat "$MEM/err")"
[ -z "$(ls "$AGENTMUX_BUILD_SLOT_DIR/queue" 2>/dev/null)" ] && ok || bad "a refused run queued"
got=$(jobs_run "$MEM/big" 8192 -- task package); st=$?
[ "$st" = 78 ] && ok || bad "a task with no room for one job ran (exit $st)"
got=$(jobs_run "$MEM/big" 8192 -- cargo fmt); expect "jobs=unset args=fmt" "a command that compiles nothing is left alone"
echo $((24576 * 1048576)) >"$MEM/cgroup"
got=$(jobs_run "$MEM/big" '' BUILD_SLOT_CGROUP_MEMORY_FILE="$MEM/cgroup" -- cargo build); expect "jobs=1 args=build" "a container's limit counts"
got=$(jobs_run "$MEM/big" 49152 BUILD_SLOT_CGROUP_MEMORY_FILE="$MEM/cgroup" -- cargo build); expect "jobs=1 args=build" "the lower of the two limits counts"
got=$(jobs_run "$MEM/big" 24576 BUILD_SLOT_JOB_MEMORY_GB=4 -- cargo build); expect "jobs=6 args=build" "BUILD_SLOT_JOB_MEMORY_GB says what a job needs"

# Stopped, withdrawn and hung runs. A holder runs until its marker file appears.
hold() { # <name> <env assignments...>  -> starts a holder; sets HPID and HMARK
  local name="$1"; shift
  HMARK="$TMP/hold-$name"; rm -f "$HMARK"
  env BUSY="$TMP/busy-$name" OVERLAPS="$TMP/overlaps-$name" DONE="$TMP/done-$name" HOLD_UNTIL="$HMARK" "$@" \
    bash "$SUT" -- bash "$TMP/job.sh" >/dev/null 2>&1 &
  HPID=$!
}
gone_within() { for _ in $(seq 1 $(($2 * 10))); do [ -e "$1" ] || return 0; sleep 0.1; done; return 1; }
queued() { local out; for _ in $(seq 1 100); do out=$(bash "$SUT" status 2>/dev/null); case "$out" in *"queued #$1:"*) return 0 ;; esac; sleep 0.1; done; return 1; }

# A stat that answers nothing (the ticket just gone, or no memory to start it) must not end a waiter.
newroot nostat; hold nostat; wait_owner "$AGENTMUX_BUILD_SLOT_DIR/slot/owner" || bad "no holder"
NOSTAT="$TMP/nostat"; mkdir -p "$NOSTAT"; printf '#!/bin/sh\nexit 0\n' >"$NOSTAT/stat"; chmod +x "$NOSTAT/stat"
PATH="$NOSTAT:$PATH" bash "$SUT" -- bash -c 'echo waiter-ran' >"$TMP/nostat.out" 2>&1 & W=$!
queued 1 || bad "the waiter did not queue: $(cat "$TMP/nostat.out")"
sleep 2; : >"$HMARK"; wait "$W"; st=$?; wait "$HPID" 2>/dev/null
[ "$st" = 0 ] && grep -q '^waiter-ran' "$TMP/nostat.out" && ok || bad "a waiter with an unreadable ticket time exited $st: $(cat "$TMP/nostat.out")"

# An owner takes its own queued run out of the line; nobody else's.
newroot withdraw; hold withdraw; wait_owner "$AGENTMUX_BUILD_SLOT_DIR/slot/owner" || bad "no holder"
bash "$SUT" -- bash -c 'echo mine-ran' >"$TMP/w1.out" 2>&1 & W1=$!
queued 1 || bad "the run did not queue"
out=$(bash "$SUT" status); [[ "$out" =~ "queued #1: test: "[^$'\n']*" (pid "[0-9]+")" ]] && ok || bad "status does not give the waiter's pid: $out"
got=$(AGENTMUX_AGENT_ID=other bash "$SUT" withdraw); st=$?
[ "$st" = 1 ] && ok || bad "another agent withdrew something (exit $st): $got"
got=$(bash "$SUT" withdraw a newer head is queued); st=$?
[ "$st" = 0 ] && ok || bad "withdraw exited $st: $got"
wait "$W1"; st=$?
[ "$st" = 75 ] && ok || bad "a withdrawn run exited $st"
grep -q 'withdrawn from the queue, nothing ran: a newer head is queued' "$TMP/w1.out" && ! grep -q '^mine-ran' "$TMP/w1.out" && ok || bad "a withdrawn run: $(cat "$TMP/w1.out")"
[ -z "$(ls -A "$AGENTMUX_BUILD_SLOT_DIR/queue")" ] && ok || bad "a withdrawn run left files: $(ls -A "$AGENTMUX_BUILD_SLOT_DIR/queue")"
: >"$HMARK"; wait "$HPID" 2>/dev/null

# A run killed outright releases nothing itself; the slot is freed at once, long before it would look stale.
newroot killed; hold killed BUILD_SLOT_BEAT=1
# Once the command runs, the heartbeat is up.
wait_owner "$TMP/busy-killed" || bad "no holder"
kill -9 "$(sed -n 's/^pid=//p' "$AGENTMUX_BUILD_SLOT_DIR/slot/owner")" 2>/dev/null
gone_within "$AGENTMUX_BUILD_SLOT_DIR/slot" 20 && ok || bad "a killed run still holds the slot after 20 s"
: >"$HMARK"; wait "$HPID" 2>/dev/null

# A light run held past the cap gives the lane up and goes on; a heavy one keeps its slot.
newroot cap
hold cap BUILD_SLOT_LANE=light BUILD_SLOT_LIGHT_MAX_HOLD=2 BUILD_SLOT_BEAT=1
wait_owner "$AGENTMUX_BUILD_SLOT_DIR/slot-light/owner" || bad "no light holder"
got=$(BUILD_SLOT_LANE=light BUILD_SLOT_MAX_WAIT=30 bash "$SUT" -- bash -c 'echo next-ran' 2>/dev/null)
[ "$got" = next-ran ] && ok || bad "the light lane stayed held past the cap: [$got]"
kill -0 "$HPID" 2>/dev/null && ok || bad "the run over the cap was stopped"
: >"$HMARK"; wait "$HPID"; st=$?
[ "$st" = 0 ] && ok || bad "the run over the cap ended with $st"
newroot cap-heavy; hold capheavy BUILD_SLOT_LIGHT_MAX_HOLD=1 BUILD_SLOT_BEAT=1
wait_owner "$AGENTMUX_BUILD_SLOT_DIR/slot/owner" || bad "no holder"
sleep 4; [ -d "$AGENTMUX_BUILD_SLOT_DIR/slot" ] && ok || bad "a heavy run lost its slot to the light cap"
: >"$HMARK"; wait "$HPID" 2>/dev/null

# A withdrawal that lands as the slot is being taken frees the slot it took. This mkdir stands for
# that moment: the withdrawal arrives between the waiter's last look and its claim.
newroot withdraw-late; LATE="$TMP/late"; mkdir -p "$LATE"
cat >"$LATE/mkdir" <<'LATEMKDIR'
#!/bin/sh
for last; do :; done
case "$last" in */slot) for t in "$AGENTMUX_BUILD_SLOT_DIR"/queue/[0-9]*; do [ -e "$t" ] && : >"${t%/*}/.withdrawn-${t##*/}"; done ;; esac
exec /bin/mkdir "$@"
LATEMKDIR
chmod +x "$LATE/mkdir"
got=$(PATH="$LATE:$PATH" bash "$SUT" -- bash -c 'echo late-ran' 2>/dev/null); st=$?
[ "$st" = 75 ] && [ -z "$got" ] && ok || bad "a late withdrawal: exit $st, ran [$got]"
[ ! -e "$AGENTMUX_BUILD_SLOT_DIR/slot" ] && ok || bad "a late withdrawal left the slot: $(ls -A "$AGENTMUX_BUILD_SLOT_DIR/slot")"
[ -z "$(ls -A "$AGENTMUX_BUILD_SLOT_DIR/queue")" ] && ok || bad "a late withdrawal left files: $(ls -A "$AGENTMUX_BUILD_SLOT_DIR/queue")"

# What a withdrawal left for a waiter that was already dead is removed once it is old.
newroot withdraw-old; mkdir -p "$AGENTMUX_BUILD_SLOT_DIR/queue"
OLD="$AGENTMUX_BUILD_SLOT_DIR/queue/.withdrawn-1-999999"; FRESH="$AGENTMUX_BUILD_SLOT_DIR/queue/.withdrawn-2-999999"
: >"$OLD"; : >"$FRESH"; touch -t 202001010000 "$OLD"
bash "$SUT" -- true >/dev/null 2>&1
[ ! -e "$OLD" ] && ok || bad "an old withdrawal file stayed"
[ -e "$FRESH" ] && ok || bad "a fresh withdrawal file, which its waiter may not have read, was removed"

echo "build-slot.test.sh: $PASS passed, $FAIL failed"
[ "$FAIL" = 0 ]

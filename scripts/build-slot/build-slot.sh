#!/usr/bin/env bash
# build-slot-version: 12
# build-slot: run one heavy build or test command while holding the host-wide
# build slot, so only one such command runs on this machine at a time.
# Spec: docs/specs/SPEC_BUILD_SLOT_ENFORCEMENT_2026_10_20.md. AgentMux installs this file to
# ~/.agentmux/shared/locks/build-slot.sh at startup when its version is newer than the installed one.
#
#   build-slot [--reason "text"] -- <command> [args...]   run <command> when the slot is free
#   build-slot status                                     show the holders and the queues of both lanes
#   build-slot withdraw [pid] [reason]                    take your own queued runs out of the line
#   build-slot history                                    waits and holds of past runs, by reason and lane
#
# Two lanes, one script. BUILD_SLOT_LANE=light puts a short frontend run (npx vitest, npm test,
# npx vite build) on the light lane; everything else is heavy (the default). Each lane has its own
# queue and its own slots (queue, slot, slot-2 ... for heavy; queue-light, slot-light,
# slot-light-2 ... for light), so a light run never waits for a heavy one and the other way round.
# BUILD_SLOT_MAX / <locks>/build/limit sets the heavy count (default 1);
# BUILD_SLOT_LIGHT_MAX / <locks>/build/limit-light sets the light count (default 1; 0 switches the
# light lane off, and light commands use the heavy lane). A command started inside a held slot
# (BUILD_SLOT_HELD=1) runs at once on either lane, so the two lanes cannot deadlock.
#
# Works in Git Bash (Windows), Linux and macOS: it needs only bash, mkdir, date, sleep.
# A slot is a directory holding a `lock` file that its holder created with the
# shell's exclusive create (`set -C`, open with O_EXCL), which the kernel arbitrates; mkdir is not
# the arbiter, because uutils coreutils' mkdir (Ubuntu 26.04) can report success to several callers
# racing on one path (https://github.com/uutils/coreutils/issues/16344). The holder refreshes a heartbeat
# file every 20 s; a slot whose heartbeat is older than STALE_SECS belongs to a dead
# process and is taken over. Waiters line up by ticket, oldest first; a waiter keeps its
# place for as long as its process is alive, however slow the host makes its loop (see ticket_live).
# The whole script is one function, called on the last line. Bash reads a script a piece
# at a time, so a copy of this file replaced while a wait is still running it would break
# that wait mid-line; a function is parsed in full before anything in it runs.
main() {
set -u

ROOT="${AGENTMUX_BUILD_SLOT_DIR:-$HOME/.agentmux/shared/locks/build}"
HISTORY="$ROOT/history.log"   # one line per run: epoch, agent, reason, waited, held, exit, lane (tab-separated)
STALE_SECS="${BUILD_SLOT_STALE_SECS:-90}"
TICKET_STALE_SECS="${BUILD_SLOT_TICKET_STALE_SECS:-30}"   # a waiter touches its ticket every poll; older than this it may be gone
TICKET_MAX_SECS="${BUILD_SLOT_TICKET_MAX_SECS:-300}"      # but a ticket untouched this long is dropped even if its pid answers
MAX_WAIT="${BUILD_SLOT_MAX_WAIT:-1500}"
POLL="${BUILD_SLOT_POLL:-3}"
NOTE_EVERY="${BUILD_SLOT_NOTE_EVERY:-60}"   # seconds between waiting lines, by the clock (tests set it lower)
ME="${AGENTMUX_AGENT_ID:-${USER:-unknown}}"
PARENT="$PPID"

case "$MAX_WAIT" in ''|*[!0-9]*) MAX_WAIT=1500 ;; esac
case "$NOTE_EVERY" in ''|*[!0-9]*|0) NOTE_EVERY=60 ;; esac

# How many runs may hold a light-lane slot at once: BUILD_SLOT_LIGHT_MAX, else the first number in
# <locks>/build/limit-light, else 1. 0 .. 16; 0 means the light lane is off.
light_limit() {
  local n="${BUILD_SLOT_LIGHT_MAX:-}"
  [ -n "$n" ] || n=$(head -1 "$ROOT/limit-light" 2>/dev/null | tr -dc '0-9')
  case "$n" in ''|*[!0-9]*) n=1 ;; esac
  n=$((10#$n))
  [ "$n" -ge 0 ] 2>/dev/null || n=0
  [ "$n" -le 16 ] || n=16
  echo "$n"
}

# The lane of this run. heavy is the default and what an older shim gets (it sets no lane at all).
LANE="${BUILD_SLOT_LANE:-heavy}"
case "$LANE" in light|heavy) ;; *) LANE=heavy ;; esac
# 0 switches the light lane off: a light command then uses the heavy lane exactly as before.
if [ "$LANE" = light ] && [ "$(light_limit)" -eq 0 ]; then LANE=heavy; fi

if [ "$LANE" = light ]; then
  QUEUE="$ROOT/queue-light"
  LIMIT_FILE="$ROOT/limit-light"
  SLOT="$ROOT/slot-light"   # the slot this run holds (slot-light, slot-light-2, ...) once it has one
else
  QUEUE="$ROOT/queue"
  LIMIT_FILE="$ROOT/limit"
  SLOT="$ROOT/slot"
fi

# Whether we can watch our parent at all. Git Bash reports pid 1 (and cannot signal it) when
# its parent is a native Windows program (cmd.exe, PowerShell, task.exe), which is how the
# `cargo` shim usually reaches us; a wait must not take that for "the parent is gone".
PARENT_VISIBLE=0
if [ "$PARENT" -gt 1 ] 2>/dev/null && kill -0 "$PARENT" 2>/dev/null; then PARENT_VISIBLE=1; fi

# Time, without a fork where bash can do it (4.2 and later). A failed source (a fork the host could
# not give, an empty `date`) must never become a negative wait or hold: it falls back to the last
# good value this shell saw, else 0. `now` sets NOW as well as printing it, so the main shell keeps
# the last good value (a `$(now)` in a subshell cannot carry it back; the functions that compute an
# age from it only need a number). BUILD_SLOT_NO_PRINTF_TIME=1 forces the `date` path, for the test
# that checks a failing source cannot write a negative number.
HAVE_PRINTF_TIME=0
if [ -z "${BUILD_SLOT_NO_PRINTF_TIME:-}" ] && printf -v _amt '%(%s)T' -1 2>/dev/null && [ -n "${_amt:-}" ]; then
  HAVE_PRINTF_TIME=1
fi
unset _amt
NOW=0
NOW_LAST=0
# The clock as a statement: sets NOW (and keeps the last good value) and prints nothing, so a direct
# call never writes an epoch into the wrapped command's output. `now` prints it, for $(now).
now_set() {
  local t=""
  if [ "$HAVE_PRINTF_TIME" = 1 ]; then printf -v t '%(%s)T' -1 2>/dev/null; fi
  case "$t" in ''|*[!0-9]*) t=$(date +%s 2>/dev/null) ;; esac
  case "$t" in ''|*[!0-9]*) t="$NOW_LAST" ;; esac
  [ -n "$t" ] || t=0
  if [ "$t" -lt 0 ] 2>/dev/null; then t="$NOW_LAST"; [ -n "$t" ] || t=0; fi
  NOW_LAST="$t"
  NOW="$t"
}
now() {
  now_set
  printf '%s\n' "$NOW"
}

# Seconds between two readings, each a wall-clock epoch and the shell's own SECONDS counter beside
# it. The wall clock is used when both readings are usable and did not go backwards; otherwise the
# monotonic SECONDS counter keeps the wait and its give-up progressing when the clock fails after
# the queue started (the wall-clock-only version stopped both for the rest of the wait).
elapsed() { # from-epoch from-seconds to-epoch to-seconds
  local d
  if [ "$1" -gt 0 ] && [ "$3" -gt 0 ] && [ "$3" -ge "$1" ]; then
    d=$(( $3 - $1 ))
  else
    d=$(( $4 - $2 ))
  fi
  [ "$d" -ge 0 ] 2>/dev/null || d=0
  echo "$d"
}

# The "waiting" line always goes to stderr, so a caller that captures its output into a file, a pipe
# or a background job still sees it. When stderr is not a terminal and one exists, it also goes to
# /dev/tty: an agent's Bash wrapper stops a command that prints nothing for 10 minutes, and a wait
# behind a long build prints nothing else. With no terminal (cron, CI) stderr alone is all there is.
# `[ -t 2 ]` must be read outside any redirection of fd 2, or it always tests /dev/null.
wait_note() {
  local line="$*"
  echo "$line" >&2
  [ -t 2 ] || echo "$line" > /dev/tty 2>/dev/null
}

mtime() { # file -> epoch seconds of last change, 0 if missing
  local f="$1" t
  [ -e "$f" ] || { echo 0; return; }
  t=$(stat -c %Y "$f" 2>/dev/null) || t=$(stat -f %m "$f" 2>/dev/null) || t=""
  case "$t" in *[!0-9]*) t="" ;; esac
  echo "$t"   # empty: the file is there and its time could not be read
}
# How many runs may hold a slot at once on this lane: the lane's environment variable, else the first
# number in its limit file, else 1. At most 16 (light allows 0 only through light_limit, which is off).
slot_limit() {
  local n
  if [ "$LANE" = light ]; then
    n=$(light_limit)
    [ "$n" -ge 1 ] || n=1
    echo "$n"
    return
  fi
  n="${BUILD_SLOT_MAX:-}"
  [ -n "$n" ] || n=$(head -1 "$LIMIT_FILE" 2>/dev/null | tr -dc '0-9')
  case "$n" in ''|*[!0-9]*) n=1 ;; esac
  n=$((10#$n))
  [ "$n" -ge 1 ] || n=1
  [ "$n" -le 16 ] || n=16
  echo "$n"
}
slot_dir() { # index -> the lane's slot directory
  if [ "$LANE" = light ]; then
    if [ "$1" -le 1 ]; then echo "$ROOT/slot-light"; else echo "$ROOT/slot-light-$1"; fi
  else
    if [ "$1" -le 1 ]; then echo "$ROOT/slot"; else echo "$ROOT/slot-$1"; fi
  fi
}
dfield() { sed -n "s/^$2=//p" "$1/owner" 2>/dev/null | head -1; } # slot dir, key
field() { dfield "$SLOT" "$1"; }
# A field as a number: an owner file still being written, or a slot released a
# moment ago, reads as empty, which must not break the arithmetic around it.
num_field() { local v; v=$(dfield "$SLOT" "$1"); case "$v" in ''|*[!0-9]*) now_set; v="$NOW";; esac; echo "$v"; }

slot_is_stale() { # the slot (the dir in $SLOT) exists but nobody is keeping it alive
  local hb age
  hb=$(mtime "$SLOT/heartbeat")
  [ "$hb" = 0 ] && hb=$(mtime "$SLOT")   # owner not written yet: use the dir's age
  [ -n "$hb" ] || return 1   # its age can't be read: never take a slot over on that
  now_set
  age=$(( NOW - hb ))
  [ "$age" -gt "$STALE_SECS" ]
}

# Whether the waiter that wrote the ticket $1 is still in the line. A waiter touches its ticket on
# every poll, so a fresh one is live. An older one is live while its process is: on a host short of
# memory one pass of the wait loop can take a minute, and a waiter that merely looks late must keep
# its place (its ticket name, arrival second and pid, is its place). The age alone decides when the
# process is not there (killed), when its pid can't be seen (a waiter in another pid space), and
# past TICKET_MAX_SECS, in case the pid went to some other program.
ticket_live() {
  local t="$1" at age pid
  at=$(mtime "$t")
  if [ -n "$at" ]; then
    now_set
    age=$(( NOW - at ))
    [ "$age" -le "$TICKET_STALE_SECS" ] && return 0
    [ "$age" -gt "$TICKET_MAX_SECS" ] && return 1
  fi
  pid="${t##*-}"
  case "$pid" in ''|*[!0-9]*) return 1 ;; esac
  kill -0 "$pid" 2>/dev/null
}

# AgentMux's srv watches the CPU of the holder's processes (Git Bash cannot see native
# processes' CPU or children) and writes <slot>/idle (token=, idle_since=, measured=) once they
# have used none for a while. It only says so; nothing here or there stops the run.
idle_note() {
  local itok since measured
  itok=$(sed -n 's/^token=//p' "$SLOT/idle" 2>/dev/null | head -1)
  since=$(sed -n 's/^idle_since=//p' "$SLOT/idle" 2>/dev/null | head -1)
  case "$since" in ''|*[!0-9]*) return 0 ;; esac
  [ -n "$itok" ] && [ "$itok" = "$(field token)" ] || return 0   # left by an earlier holder
  now_set
  echo "      idle for $(( (NOW - since) / 60 )) min, no CPU: its processes have used none since then (may be stuck; it was not stopped)"
  measured=$(sed -n 's/^measured=//p' "$SLOT/idle" 2>/dev/null | head -1)
  [ -z "$measured" ] || echo "      counted: $measured (a build process not listed here was not counted)"
}

# One lane's slots and queue. The glob for a lane's extra slots matches only its own names, so a
# held `slot-light` is never counted as heavy's `slot-2` or the other way round.
status_lane() {
  local saved_lane="$LANE" saved_slot="$SLOT" saved_queue="$QUEUE" saved_limit="$LIMIT_FILE"
  local lim i d free=0 label n=0 t who ll
  LANE="$1"
  if [ "$LANE" = light ]; then
    QUEUE="$ROOT/queue-light"; LIMIT_FILE="$ROOT/limit-light"; SLOT="$ROOT/slot-light"
    ll=$(light_limit)
    if [ "$ll" -eq 0 ]; then
      echo "light lane: off (limit-light 0), light commands use the heavy lane"
      LANE="$saved_lane"; SLOT="$saved_slot"; QUEUE="$saved_queue"; LIMIT_FILE="$saved_limit"
      return 0
    fi
  else
    QUEUE="$ROOT/queue"; LIMIT_FILE="$ROOT/limit"; SLOT="$ROOT/slot"
  fi
  lim=$(slot_limit)
  # A slot left from a higher limit that is still held shows too.
  if [ "$LANE" = light ]; then
    for d in "$ROOT"/slot-light-[0-9]*; do
      [ -d "$d" ] || continue
      i="${d##*/slot-light-}"; case "$i" in ''|*[!0-9]*) continue ;; esac
      [ "$i" -gt "$lim" ] && lim="$i"
    done
  else
    for d in "$ROOT"/slot-[0-9]*; do
      [ -d "$d" ] || continue
      i="${d##*/slot-}"; case "$i" in ''|*[!0-9]*) continue ;; esac
      [ "$i" -gt "$lim" ] && lim="$i"
    done
  fi
  for i in $(seq 1 "$lim"); do
    d=$(slot_dir "$i"); SLOT="$d"
    label="${d##*/}"
    if [ -d "$d" ]; then
      if slot_is_stale; then free=$((free+1)); [ "$lim" -eq 1 ] && echo "$label: STALE (previous holder died), free to take over"
      else
        now_set
        echo "$label: HELD by $(field agent) since $(( (NOW - $(num_field start)) / 60 )) min: $(field cmd)"
        echo "      in $(field cwd)${BUILD_SLOT_VERBOSE:+ (pid $(field pid))}"
        idle_note
      fi
    else free=$((free+1)); [ "$lim" -eq 1 ] && echo "$label: free"; fi
  done
  if [ "$lim" -gt 1 ]; then
    if [ "$LANE" = light ]; then echo "light slots: $((lim - free)) of $lim in use"; else echo "slots: $((lim - free)) of $lim in use"; fi
  fi
  for t in "$QUEUE"/*; do
    [ -e "$t" ] || continue
    case "${t##*/}" in .*) continue ;; esac
    ticket_live "$t" || continue
    who=$(cat "$t" 2>/dev/null)
    if [ -n "$who" ]; then who="$who (pid ${t##*-})"; else who="(waiter pid ${t##*-})"; fi   # empty: being written
    n=$((n+1)); echo "  queued #$n: $who"
  done
  [ "$n" -eq 0 ] && echo "  queue: empty"
  LANE="$saved_lane"; SLOT="$saved_slot"; QUEUE="$saved_queue"; LIMIT_FILE="$saved_limit"
  return 0
}
status() { status_lane heavy; status_lane light; }

# A seconds value written to the history: a number, never empty and never negative.
safe_secs() {
  local v="${1:-}"
  case "$v" in ''|*[!0-9]*) echo 0; return ;; esac
  v=$((10#$v))
  [ "$v" -ge 0 ] 2>/dev/null || v=0
  echo "$v"
}

# One line per finished or given-up run, to tune the list of heavy commands and to see whether
# another slot (or the light lane) would help. Short lines appended with >> do not interleave.
# The seventh column is the lane; a reader treats a row without it as heavy.
log_history() { # waited-secs held-secs exit-code
  local reason="${REASON:-${CMDLINE:-}}" w h e t
  w=$(safe_secs "${1:-}")
  h=$(safe_secs "${2:-}")
  e="${3:-}"
  case "$e" in ''|*[!0-9]*) e=0 ;; esac
  t=$(safe_secs "$NOW")
  reason=$(printf '%s' "$reason" | tr '\t\n' '  ' | cut -c1-120)
  printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$t" "$ME" "$reason" "$w" "$h" "$e" "$LANE" >> "$HISTORY" 2>/dev/null || true
}
# Two generations: past 2000 lines the log is renamed to history.log.1 (replacing the older one)
# and the next append starts a new file. A rename rewrites nothing, so a line a waiter appends
# at that moment lands in one file or the other and is never dropped. Only the holder calls
# it, so two rotations never run together.
rotate_history() {
  [ "$(wc -l < "$HISTORY" 2>/dev/null || echo 0)" -gt 2000 ] || return 0
  mv -f "$HISTORY" "$HISTORY.1" 2>/dev/null
  return 0
}

history() {
  [ -s "$HISTORY" ] || [ -s "$HISTORY.1" ] || { echo "history: no runs recorded yet ($HISTORY)"; return 0; }
  local files=() f
  for f in "$HISTORY.1" "$HISTORY"; do [ -s "$f" ] && files+=("$f"); done
  awk -F'\t' '
    { l = ($7 == "light") ? "light" : "heavy"
      n++; w[l]+=$4; h[l]+=$5; c[l]++
      tw+=$4; th+=$5; qa += ($4 > 0 ? 1 : 0)
      if ($4 > 0) q[l]++
      if ($6==75) g[l]++
      k = l SUBSEP $3; rc[k]++; rw[k]+=$4; rh[k]+=$5
      if ($4 > rwm[k]) rwm[k]=$4
    }
    END {
      printf "runs: %d, waited at all: %d, gave up: %d, total wait %d min, total held %d min\n", n, qa, g["heavy"]+g["light"], tw/60, th/60
      printf "%-6s %5s %8s %8s %11s %11s\n", "lane", "runs", "waited", "gave up", "wait (min)", "held (min)"
      split("heavy light", lanes, " ")
      for (i = 1; i <= 2; i++) { l = lanes[i]; printf "%-6s %5d %8d %8d %11d %11d\n", l, c[l]+0, q[l]+0, g[l]+0, (w[l]+0)/60, (h[l]+0)/60 }
      printf "%-6s %-40s %5s %9s %9s %10s\n", "lane", "reason", "runs", "avg wait", "max wait", "held (min)"
      for (k in rc) { split(k, p, SUBSEP); printf "%-6s %-40s %5d %8ds %8ds %10d\n", p[1], substr(p[2],1,40), rc[k], rw[k]/rc[k], rwm[k], rh[k]/60 }
    }' "${files[@]}"
}

# The memory this build may use, as "<MB> agent" (AgentMux sets AGENTMUX_AGENT_MEMORY_LIMIT_MB for
# an agent's processes) or "<MB> container" (the cgroup this runs in), whichever is lower. Nothing when
# neither is known.
memory_limit() {
  local a="${AGENTMUX_AGENT_MEMORY_LIMIT_MB:-}" c
  c=$(cat "${BUILD_SLOT_CGROUP_MEMORY_FILE:-/sys/fs/cgroup/memory.max}" 2>/dev/null)
  case "$a" in ''|*[!0-9]*) a=0 ;; esac
  case "$c" in ''|*[!0-9]*) c=0 ;; esac   # "max": no limit
  a=$((10#$a)); c=$(( 10#$c / 1048576 ))
  if [ "$a" -gt 0 ] && { [ "$c" -eq 0 ] || [ "$a" -le "$c" ]; }; then echo "$a agent"
  elif [ "$c" -gt 0 ]; then echo "$c container"; fi
}

# The memory in GB one compile job of the project in folder $1 needs, for a command of kind $2 (build
# or check): BUILD_SLOT_JOB_MEMORY_GB, else what the nearest .build-slot file at or above the folder
# says (job_memory_gb=N, check_job_memory_gb=N), else 2.
job_memory_gb() {
  local d key=job_memory_gb v="${BUILD_SLOT_JOB_MEMORY_GB:-}"
  [ "$2" = check ] && key=check_job_memory_gb
  if [ -z "$v" ]; then
    d=$(cd "$1" 2>/dev/null && pwd) || d=""
    while [ -n "$d" ]; do
      if [ -f "$d/.build-slot" ]; then v=$(sed -n "s/^$key=\([0-9][0-9]*\).*/\1/p" "$d/.build-slot" | head -1); break; fi
      [ "$d" = "$(dirname "$d")" ] && break
      d=$(dirname "$d")
    done
  fi
  case "$v" in ''|*[!0-9]*) v=2 ;; esac
  v=$((10#$v)); [ "$v" -ge 1 ] || v=2
  echo "$v"
}

cpu_count() {
  local n="${BUILD_SLOT_CPUS:-}"
  [ -n "$n" ] || n=$(nproc 2>/dev/null || sysctl -n hw.ncpu 2>/dev/null)
  case "$n" in ''|*[!0-9]*) n="${NUMBER_OF_PROCESSORS:-999}" ;; esac
  echo "$n"
}

# The number of jobs cargo would run for the value $1 of -j or CARGO_BUILD_JOBS on $2 processors.
job_count() {
  local n="${1#-}"
  case "$n" in ''|*[!0-9]*) echo "$2"; return ;; esac   # unset, or "default"
  n=$((10#$n))
  if [ "$n" != 0 ] && [ "${1#-}" != "$1" ]; then n=$(( $2 - n )); [ "$n" -ge 1 ] || n=1; fi
  echo "$n"
}

# Keep a build's job count inside its memory limit: two large compiles at once can pass it, and the
# build then fails however long it waited for the slot. Takes the command and leaves it in CMD, with
# a job count on the command line that is too high lowered; exports CARGO_BUILD_JOBS when the count
# cargo would use is more than the limit has room for. A count that is already low enough stays. A
# cargo or task command with no room for one job is refused (exit 78), before it queues.
limit_jobs() {
  CMD=("$@")
  local tool="${1##*[/\\]}" lim mb whose
  tool="${tool%.exe}"; tool="${tool%.cmd}"
  case "$tool" in cargo|task|npm|npx) ;; *) return 0 ;; esac
  [ "$LANE" = light ] && return 0
  lim=$(memory_limit); [ -n "$lim" ] || return 0
  mb="${lim%% *}"; whose="${lim##* }"

  local i arg prev="" sub="" word2="" dir="$PWD" kind=build what="$tool"
  local long=--jobs short=-j asked="" at=-1 form=""
  if [ "$tool" = cargo ]; then
    for ((i = 1; i < ${#CMD[@]}; i++)); do
      arg="${CMD[i]}"
      [ "$arg" = -- ] && break
      case "$prev" in
        -C) dir="$arg"; prev=""; continue ;;
        --manifest-path) dir=$(dirname "$arg"); prev=""; continue ;;
        -Z|--config|--color|-j|--jobs|-p|--package|--features|--target|--target-dir|--profile) prev=""; continue ;;
      esac
      case "$arg" in
        -C|-Z|--config|--color|--manifest-path|-j|--jobs|-p|--package|--features|--target|--target-dir|--profile) prev="$arg" ;;
        --manifest-path=*) dir=$(dirname "${arg#*=}") ;;
        +*|-*) ;;
        *) if [ -z "$sub" ]; then sub="$arg"; elif [ -z "$word2" ]; then word2="$arg"; fi ;;
      esac
    done
    case "$sub" in
      check|c|clippy|doc|d|fix) kind=check ;;
      build|b|test|t|bench|rustc|rustdoc|install|package|nextest|llvm-cov|tarpaulin|udeps|miri) ;;
      *) return 0 ;;
    esac
    what="cargo $sub"
    # To nextest, -j is the number of tests run at once: its compile jobs are --build-jobs.
    if [ "$sub" = nextest ] || { [ "$sub" = llvm-cov ] && [ "$word2" = nextest ]; }; then long=--build-jobs; short=""; fi
    prev=""
    for ((i = 1; i < ${#CMD[@]}; i++)); do
      arg="${CMD[i]}"
      [ "$arg" = -- ] && break
      if [ -n "$prev" ]; then asked="$arg"; at=$i; form=""; prev=""; continue; fi
      if [ "$arg" = "$long" ] || { [ -n "$short" ] && [ "$arg" = "$short" ]; }; then prev="$arg"
      elif [[ "$arg" == "$long="* ]]; then asked="${arg#*=}"; at=$i; form="$long="
      elif [ -n "$short" ] && [[ "$arg" == -j?* ]]; then asked="${arg#-j}"; at=$i; form=-j
      fi
    done
  fi

  local gb room cpus want
  gb=$(job_memory_gb "$dir" "$kind")
  room=$(( mb / (gb * 1024) ))
  if [ "$room" -lt 1 ]; then
    case "$tool" in cargo|task) ;; *) return 0 ;; esac
    echo "build-slot: not started: the $whose memory limit is $((mb / 1024)) GB, and one compile job of this $what needs about $gb GB." >&2
    if [ "$whose" = agent ]; then
      echo "build-slot: set agent:jobmemorylimitgb to at least $gb in AgentMux's settings, then restart this agent." >&2
    else
      echo "build-slot: give the container at least $gb GB of memory." >&2
    fi
    exit 78
  fi
  cpus=$(cpu_count)
  if [ "$at" -ge 0 ]; then want=$(job_count "$asked" "$cpus"); else want=$(job_count "${CARGO_BUILD_JOBS:-}" "$cpus"); fi
  [ "$want" -gt "$room" ] || return 0
  export CARGO_BUILD_JOBS="$room"
  [ "$at" -lt 0 ] || CMD[at]="$form$room"
  echo "build-slot: cargo jobs set to $room (the $whose memory limit is $((mb / 1024)) GB, about $gb GB a job)" >&2
}

# Take this agent's queued runs out of the line (all of them, or the one whose waiter has pid $1). A
# waiter writes its ticket again when it is only removed, so it is told by a file beside the ticket.
withdraw() {
  local only="" reason q t who n=0
  case "${1:-}" in ''|*[!0-9]*) ;; *) only="$1"; shift ;; esac
  reason="${*:-withdrawn by $ME}"
  for q in "$ROOT/queue" "$ROOT/queue-light"; do
    for t in "$q"/*; do
      [ -e "$t" ] || continue
      who=$(cat "$t" 2>/dev/null)
      case "$who" in "$ME: "*) ;; *) continue ;; esac
      [ -z "$only" ] || [ "${t##*-}" = "$only" ] || continue
      printf '%s\n' "$reason" >"$q/.withdrawn-${t##*/}" 2>/dev/null || continue
      # One rename takes the ticket: it fails when the waiter has already taken its slot.
      if ! mv "$t" "$q/.taking-${t##*/}" 2>/dev/null; then rm -f "$q/.withdrawn-${t##*/}"; continue; fi
      rm -f "$q/.taking-${t##*/}"
      n=$((n + 1)); echo "withdrawn (pid ${t##*-}): ${who#"$ME: "}"
    done
  done
  [ "$n" -gt 0 ] || { echo "no queued run of $ME${only:+ with pid $only} to withdraw"; return 1; }
}

if [ "${1:-}" = "status" ]; then status; exit 0; fi
if [ "${1:-}" = "history" ]; then history; exit 0; fi
if [ "${1:-}" = "withdraw" ]; then shift; withdraw "$@"; exit $?; fi

REASON=""
if [ "${1:-}" = "--reason" ]; then REASON="${2:-}"; shift 2; fi
[ "${1:-}" = "--" ] && shift
[ $# -ge 1 ] || { echo "usage: build-slot [--reason text] -- <command> [args...]" >&2; exit 64; }

# Before anything waits or runs, also inside a held slot.
limit_jobs "$@"
set -- "${CMD[@]}"

# A command started inside a held slot (task -> cargo) must not wait for itself, on either lane.
if [ "${BUILD_SLOT_HELD:-}" = "1" ]; then exec "$@"; fi

# A lock folder that can't be made or written must never stop the build: say so and run the
# command without the slot.
if ! { mkdir -p "$QUEUE" 2>/dev/null && [ -w "$ROOT" ] && [ -w "$QUEUE" ]; }; then
  echo "build-slot: can't use the lock folder $ROOT; running without the build slot" >&2
  exec "$@"
fi
START_SECONDS=$SECONDS
now_set; QUEUED_AT=$NOW
TICKET="$QUEUE/$QUEUED_AT-$$"
WITHDRAWN="$QUEUE/.withdrawn-$QUEUED_AT-$$"
CMDLINE="$*"
now_set; TOKEN="$$-$NOW-${RANDOM:-0}"   # tells our slot from one a later holder created
# The ticket is written whole and moved into place, so nobody reads it half written (the glob
# skips the dot-file). Written again, under the same name and so in the same place in the line,
# if another waiter's cleanup ever removed it.
write_ticket() {
  local tmp="$QUEUE/.$QUEUED_AT-$$.tmp"
  { printf '%s: %s\n' "$ME" "$CMDLINE" > "$tmp"; } 2>/dev/null && mv -f "$tmp" "$TICKET" 2>/dev/null
}
refresh_ticket() { if [ -s "$TICKET" ]; then touch "$TICKET" 2>/dev/null; else write_ticket; fi; }
write_ticket
HOLDING=0
LOGGED=0
ACQUIRED_AT=0
ACQUIRED_SECONDS=0
ACQ_WAIT=0
HB_PID=""
release() {
  rm -f "$TICKET" "$QUEUE/.$QUEUED_AT-$$.tmp" "$WITHDRAWN"
  [ -n "$HB_PID" ] && kill "$HB_PID" 2>/dev/null
  # Remove the slot only if it is still ours: if our heartbeat died and a waiter
  # took the slot over, deleting it now would free it under the new holder.
  if [ "$HOLDING" -eq 1 ]; then
    # A run cut short by a signal never reaches the logging after its command; record it here
    # (130 is the exit code the signal trap gives).
    if [ "$LOGGED" -eq 0 ]; then
      LOGGED=1
      local w h
      now_set
      w=$(elapsed "$QUEUED_AT" "$START_SECONDS" "$ACQUIRED_AT" "$ACQUIRED_SECONDS")
      h=$(elapsed "$ACQUIRED_AT" "$ACQUIRED_SECONDS" "$NOW" "$SECONDS")
      log_history "$w" "$h" "${rc:-130}"
    fi
    [ "$(field token)" = "$TOKEN" ] && rm -rf "$SLOT"
    HOLDING=0
  fi
}
trap release EXIT
trap 'exit 130' INT TERM HUP

first_in_line() {
  local t oldest="" at
  # A waiter removes what a withdrawal left for it within a poll; an old one was for a dead waiter.
  for t in "$QUEUE"/.withdrawn-* "$QUEUE"/.taking-*; do
    [ -e "$t" ] || continue
    at=$(mtime "$t"); [ -n "$at" ] || continue
    now_set
    [ $((NOW - at)) -le "$TICKET_MAX_SECS" ] || rm -f "$t"
  done
  for t in "$QUEUE"/*; do
    [ -e "$t" ] || continue
    case "${t##*/}" in .*) continue ;; esac
    if [ "$t" != "$TICKET" ] && ! ticket_live "$t"; then rm -f "$t"; continue; fi
    oldest="$t"; break   # glob order is ticket order: epoch seconds, then pid
  done
  [ "$oldest" = "$TICKET" ]
}

# Take the slot folder $1 if nobody holds it: make the folder (several callers may all succeed at
# that, which is harmless), then create its `lock` file exclusively. Exactly one creator wins.
# A folder with an owner or heartbeat file is held by a run of an older build-slot (it made the
# folder with mkdir and has no lock file), so it is left alone.
claim_slot() {
  local d="$1"
  mkdir -p "$d" 2>/dev/null
  if [ -e "$d/owner" ] || [ -e "$d/heartbeat" ]; then return 1; fi
  ( set -C; : >"$d/lock" ) 2>/dev/null
}

# A slot whose heartbeat stopped belongs to a dead process: remove it, so it can be taken. Two
# waiters can judge it stale together (one that has been in line the whole time, one that just
# reached the head), and the one that removes it second would remove the slot the first took, so
# the removal happens under a lock of its own and the staleness is checked again inside it.
take_over_stale() {
  local d="$1" m="$1.takeover"
  [ -n "$(find "$m" -maxdepth 0 -mmin +1 2>/dev/null)" ] && rm -rf "$m" 2>/dev/null   # left by a killed taker
  ( set -C; : >"$m" ) 2>/dev/null || return 0
  SLOT="$d"
  if [ -d "$d" ] && slot_is_stale; then rm -rf "$d"; fi
  rm -rf "$m" 2>/dev/null
  return 0
}

# Take the first free slot, up to the limit. Only the run at the head of the queue tries.
# Returns 0 with SLOT set when it got one, 1 when all are held, 3 when a slot could not be made and
# none is there (a holder that released in that instant, or a folder that can't be used: the
# caller tells the two apart by whether it keeps happening).
try_slots() {
  local lim i d
  lim=$(slot_limit)
  for i in $(seq 1 "$lim"); do
    d=$(slot_dir "$i")
    SLOT="$d"
    if [ -d "$d" ] && slot_is_stale; then take_over_stale "$d"; SLOT="$d"; fi
    if claim_slot "$d"; then return 0; fi
    # Neither claimed nor there any more: a holder released between the two steps, or the folder
    # can't be written. Try once more before calling it unusable.
    if [ ! -d "$d" ]; then
      claim_slot "$d" && return 0
      [ -d "$d" ] || return 3
    fi
  done
  if [ "$LANE" = light ]; then SLOT="$ROOT/slot-light"; else SLOT="$ROOT/slot"; fi
  return 1
}

# This waiter's place in its lane's line: "<place> <live tickets>". Glob order is ticket order.
queue_place() {
  local t live=0 ahead=0
  for t in "$QUEUE"/*; do
    [ -e "$t" ] || continue
    case "${t##*/}" in .*) continue ;; esac
    ticket_live "$t" || continue
    live=$((live + 1))
    [ "$t" = "$TICKET" ] && ahead=$((live - 1))
  done
  [ "$live" -ge 1 ] || live=1
  echo "$((ahead + 1)) $live"
}

# The one waiting line: the lane, this waiter's place, how long it has waited and when it gives up,
# and the lane's longest-held slot. Written to stderr (and to the terminal when one exists).
waiting_line() { # waited-seconds
  local waited="$1" pt place total lim i d start best_start="" best_dir="" age who cmd holder=""
  pt=$(queue_place); place="${pt%% *}"; total="${pt##* }"
  lim=$(slot_limit)
  for i in $(seq 1 "$lim"); do
    d=$(slot_dir "$i")
    [ -d "$d" ] || continue
    SLOT="$d"
    slot_is_stale && continue
    start=$(dfield "$d" start)
    case "$start" in ''|*[!0-9]*) start=0 ;; esac
    if [ -z "$best_dir" ] || [ "$start" -lt "$best_start" ]; then best_dir="$d"; best_start="$start"; fi
  done
  if [ -n "$best_dir" ]; then
    now_set
    age=$(( (NOW - best_start) / 60 )); [ "$age" -ge 0 ] 2>/dev/null || age=0
    who=$(dfield "$best_dir" agent); [ -n "$who" ] || who="unknown"
    cmd=$(dfield "$best_dir" cmd)
    holder="; ${best_dir##*/} held ${age}m by ${who} (${cmd})"
  fi
  echo "build-slot: queued (${LANE} lane), place ${place} of ${total}, waited ${waited}s, gives up after ${MAX_WAIT}s${holder}"
}

leave_if_withdrawn() {
  [ -e "$WITHDRAWN" ] || return 0
  echo "build-slot: withdrawn from the queue, nothing ran: $(cat "$WITHDRAWN" 2>/dev/null)" >&2
  LOGGED=1   # nothing ran: no line in the history
  exit 75   # the EXIT trap removes the ticket, and the slot if it was just taken
}

waited=0; next_note=0; unusable=0
while :; do
  leave_if_withdrawn
  refresh_ticket
  now_set
  waited=$(elapsed "$QUEUED_AT" "$START_SECONDS" "$NOW" "$SECONDS")
  if first_in_line; then
    try_slots; got=$?
    if [ "$got" -eq 0 ]; then HOLDING=1; ACQUIRED_AT=$NOW; ACQUIRED_SECONDS=$SECONDS; ACQ_WAIT=$waited; break; fi
    # A slot that can't be created three polls running means the folder is unusable (a single
    # failure is a holder releasing at that instant): run without the slot instead of waiting.
    if [ "$got" -eq 3 ]; then unusable=$((unusable + 1)); else unusable=0; fi
    if [ "$unusable" -ge 3 ] || [ ! -w "$ROOT" ]; then
      rm -f "$TICKET"
      echo "build-slot: can't create a slot under $ROOT; running without the build slot" >&2
      exec "$@"
    fi
  fi
  if [ "$waited" -ge "$MAX_WAIT" ]; then
    log_history "$waited" 0 75
    echo "build-slot: gave up after ${MAX_WAIT}s waiting (nothing ran, run it again)" >&2
    exit 75
  fi
  # At once, then every NOTE_EVERY seconds by the clock (not once per pass: a slow host must not
  # stretch the interval, and a clock that jumps must not flood the output).
  if [ "$waited" -ge "$next_note" ]; then
    wait_note "$(waiting_line "$waited")"
    next_note=$(( waited + NOTE_EVERY ))
  fi
  # A wait whose parent is gone (the tool or shell that started it was stopped) must not
  # keep a ticket in the queue: leave. BUILD_SLOT_DETACHED=1 turns this off for a wait
  # started on purpose with nohup or setsid.
  if [ "$PARENT_VISIBLE" = 1 ] && [ -z "${BUILD_SLOT_DETACHED:-}" ] && ! kill -0 "$PARENT" 2>/dev/null; then
    echo "build-slot: the process that started this wait ($PARENT) is gone; leaving the queue" >&2; exit 129
  fi
  # Sleep in the background and wait for it, so a signal is handled at once, not after the sleep.
  sleep "$POLL" & wait $! 2>/dev/null
done

# winpid: this process's Windows pid, which Git Bash does not report as $$. srv needs it to find
# the holder's process tree (empty on Linux and macOS, where pid is the real one).
WINPID=$(cat "/proc/$$/winpid" 2>/dev/null | tr -dc '0-9')
now_set
{ echo "agent=$ME"; echo "pid=$$"; [ -n "$WINPID" ] && echo "winpid=$WINPID"; echo "token=$TOKEN"; echo "start=$NOW"; echo "cwd=$PWD"; echo "cmd=$CMDLINE";
  [ -n "$REASON" ] && echo "reason=$REASON"; } > "$SLOT/owner"
touch "$SLOT/heartbeat"
rm -f "$TICKET"
# Asked once more: the slot now has our name on it, so leaving frees it, and with the ticket gone no
# later withdrawal can find this run.
leave_if_withdrawn
# A light run is short. One that holds the slot longer than this gives it up and goes on running, so
# a hung one can't keep the lane's line waiting. 0: never.
LIGHT_MAX_HOLD="${BUILD_SLOT_LIGHT_MAX_HOLD:-900}"
case "$LIGHT_MAX_HOLD" in ''|*[!0-9]*) LIGHT_MAX_HOLD=900 ;; esac
BEAT="${BUILD_SLOT_BEAT:-5}"   # seconds between the heartbeat's looks at us (tests set it lower)
# The heartbeat keeps no descriptor of ours open (a caller that captures our
# output, `$(build-slot ...)` or `| tee`, would otherwise wait for its last sleep).
# It touches the slot every 20 s. Once we are gone without releasing it (stopped or
# killed), it frees it at once instead of leaving it to look stale.
( touched=-20
  while kill -0 $$ 2>/dev/null; do
    if [ $((SECONDS - touched)) -ge 20 ]; then
      [ "$(field token)" = "$TOKEN" ] || exit 0
      touch "$SLOT/heartbeat" 2>/dev/null; touched=$SECONDS
    fi
    if [ "$LANE" = light ] && [ "$LIGHT_MAX_HOLD" -gt 0 ] && [ $((SECONDS - ACQUIRED_SECONDS)) -ge "$LIGHT_MAX_HOLD" ]; then
      break
    fi
    sleep "$BEAT"
  done
  [ "$(field token)" = "$TOKEN" ] && rm -rf "$SLOT" ) >/dev/null 2>&1 </dev/null &
HB_PID=$!
echo "build-slot: acquired by $ME after ${ACQ_WAIT}s (${LANE} lane): $CMDLINE" >&2

# BUILD_SLOT_RUN reaches everything the command starts, also what Git Bash breaks off our process tree.
BUILD_SLOT_HELD=1 BUILD_SLOT_RUN="$TOKEN" "$@"
rc=$?
# Still holding the slot here, so a rotation cannot overlap another holder's.
LOGGED=1
now_set
WAITED_FOR=$(elapsed "$QUEUED_AT" "$START_SECONDS" "$ACQUIRED_AT" "$ACQUIRED_SECONDS")
HELD_FOR=$(elapsed "$ACQUIRED_AT" "$ACQUIRED_SECONDS" "$NOW" "$SECONDS")
log_history "$WAITED_FOR" "$HELD_FOR" "$rc"
rotate_history
echo "build-slot: lane=${LANE} waited=${WAITED_FOR}s held=${HELD_FOR}s exit=${rc}" >&2
exit "$rc"
}
main "$@"; exit $?

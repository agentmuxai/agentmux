#!/usr/bin/env bash
# Copyright 2026, AgentMux Corp.
# SPDX-License-Identifier: Apache-2.0
#
# linux-branch-check.sh — run a pull request's own branch (its srv, host and frontend, built from source)
# on Linux, on a private X display, so a tester checks the branch and not the last release.
#
# WHY: a Linux look check that runs the packaged build cannot show a change to srv, and "Linux unchecked"
# was the reason three pull requests merged without it. `task dev` builds the branch's srv, CEF host and
# frontend together; this script puts that build on its own Xvfb display with no Wayland, a debug port of
# its own, and a process marker, so it never opens on a person's desktop and stops by a recorded marker,
# not by process name. The steps are in .claude/skills/run/SKILL.md ("Linux: check a pull request branch").
#
# Usage:
#   linux-branch-check.sh start <PR number | branch> [--clone DIR] [--scale 1.5] [--dry-run]
#   linux-branch-check.sh wait  [--minutes 60]     wait for the debug port (the build waits for the shared build slot)
#   linux-branch-check.sh status                   what is running, the display, the debug port, the commit
#   linux-branch-check.sh shot FILE                a PNG of the app page, through the debug port
#   linux-branch-check.sh eval 'JS'                run JavaScript in the app page, print the result
#   linux-branch-check.sh stop                     stop what `start` began, by its marker, and remove the display
#
# The clone (default $AGENTMUX_AGENT_WORKDIR/agentmux-branchcheck, made on first use with --reference to the
# repository this script is in) must have no tracked changes: the branch is checked out detached. One build at
# a time: `task dev` waits for the build slot itself. Tell the host's steward before a first, cold build.
# State: $AGENTMUX_BRANCHCHECK_DIR (default /tmp/agentmux-branchcheck-$USER).

set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(cd "$HERE/.." && pwd)"
STATE="${AGENTMUX_BRANCHCHECK_DIR:-/tmp/agentmux-branchcheck-${USER:-me}}"
CDP_BASE=9331

die() { echo "linux-branch-check: $*" >&2; exit 1; }
field() { sed -n "s/^$1=//p" "$STATE/run.env" 2>/dev/null | head -1; }

# Every process that carries this run's marker in its environment (ours only: nothing is matched by name).
marked_pids() {
  local id pid
  id="$(field id)"
  [ -n "$id" ] || return 0
  for pid in $(ls /proc | grep -E '^[0-9]+$'); do
    [ "$pid" = "$$" ] && continue
    [ -r "/proc/$pid/environ" ] || continue
    { tr '\0' '\n' <"/proc/$pid/environ" | grep -qx "AGENTMUX_BRANCHCHECK_ID=$id"; } 2>/dev/null && echo "$pid"
  done
  return 0
}

free_display() { local n; for n in $(seq 90 120); do [ -e "/tmp/.X11-unix/X$n" ] || [ -e "/tmp/.X$n-lock" ] || { echo "$n"; return; }; done; die "no free display"; }
free_port() { local p; for p in $(seq "$CDP_BASE" $((CDP_BASE + 40))); do (exec 3<>"/dev/tcp/127.0.0.1/$p") 2>/dev/null || { echo "$p"; return; }; done; die "no free debug port"; }

cmd_start() {
  local target="" clone="${AGENTMUX_AGENT_WORKDIR:-$HOME}/agentmux-branchcheck" scale="" dry=0
  while [ $# -gt 0 ]; do
    case "$1" in
      --clone) clone="$2"; shift 2 ;;
      --scale) scale="$2"; shift 2 ;;
      --dry-run) dry=1; shift ;;
      -*) die "unknown option $1" ;;
      *) target="$1"; shift ;;
    esac
  done
  [ -n "$target" ] || die "start needs a pull request number or a branch"
  [ -z "$(marked_pids)" ] || die "a run is already up (linux-branch-check.sh status; stop it first)"
  local ref
  case "$target" in
    *[!0-9]*) ref="refs/heads/$target" ;;
    *) ref="refs/pull/$target/head" ;;
  esac
  local display port
  display="$(free_display)"; port="$(free_port)"
  if [ "$dry" = 1 ]; then
    echo "would use clone=$clone ref=$ref display=:$display debug_port=$port scale=${scale:-1}"
    return 0
  fi
  if [ ! -d "$clone/.git" ]; then
    git clone --quiet --reference "$REPO" "$(git -C "$REPO" remote get-url origin)" "$clone"
  fi
  git -C "$clone" diff --quiet HEAD -- || die "$clone has tracked changes; use a clone of its own"
  git -C "$clone" fetch --quiet origin "$ref"
  git -C "$clone" checkout --quiet --detach FETCH_HEAD
  local sha; sha="$(git -C "$clone" rev-parse --short=10 HEAD)"

  mkdir -p "$STATE"; chmod 700 "$STATE"
  local id="bc-$$-$(date +%s)" run="$STATE/run-$display"
  mkdir -p "$run"; chmod 700 "$run"
  cat >"$STATE/run.env" <<EOF
id=$id
clone=$clone
target=$target
sha=$sha
display=:$display
cdp=$port
log=$STATE/dev.log
EOF
  # The sandbox is blocked by AppArmor's user-namespace restriction on some hosts: say so in the report if used.
  local nosandbox=""
  if [ "$(cat /proc/sys/kernel/apparmor_restrict_unprivileged_userns 2>/dev/null || echo 0)" = 1 ]; then nosandbox=1; fi
  echo "nosandbox=${nosandbox:-0}" >>"$STATE/run.env"

  env -u WAYLAND_DISPLAY -u DISPLAY AGENTMUX_BRANCHCHECK_ID="$id" setsid nohup Xvfb ":$display" -screen 0 1920x1080x24 -nolisten tcp \
    >"$STATE/xvfb.log" 2>&1 </dev/null &
  sleep 2
  local vite; vite="$(cd "$clone" && bash scripts/vite-port.sh pick)"
  (
    cd "$clone"
    env -u WAYLAND_DISPLAY AGENTMUX_BRANCHCHECK_ID="$id" XDG_SESSION_TYPE=x11 XDG_RUNTIME_DIR="$run" \
      DISPLAY=":$display" GDK_BACKEND=x11 AGENTMUX_TEST_OFFSCREEN=1 AGENTMUX_CDP_PORT="$port" \
      AGENTMUX_VITE_PORT="$vite" ${nosandbox:+AGENTMUX_UNSAFE_NOSANDBOX=1} \
      ${scale:+AGENTMUX_CEF_EXTRA_FLAGS="force-device-scale-factor=$scale"} \
      setsid nohup task dev TITLE="branchcheck-$target" >"$STATE/dev.log" 2>&1 </dev/null &
  )
  echo "started: $target at $sha, display :$display, debug port $port, log $STATE/dev.log"
  echo "next: linux-branch-check.sh wait"
}

cmd_wait() {
  local minutes=60
  [ "${1:-}" = "--minutes" ] && minutes="$2"
  local port deadline; port="$(field cdp)"; [ -n "$port" ] || die "nothing started"
  deadline=$(( $(date +%s) + minutes * 60 ))
  while [ "$(date +%s)" -lt "$deadline" ]; do
    if curl -fs "http://127.0.0.1:$port/json/version" >/dev/null 2>&1; then
      echo "up: debug port $port answers"
      # A window on the person's desktop is the failure to rule out: the launcher must have no Wayland and our display.
      local p; for p in $(marked_pids); do
        if { tr '\0' '\n' <"/proc/$p/environ" | grep -q -e '^WAYLAND_DISPLAY=' -e '^DISPLAY=:0$'; } 2>/dev/null; then echo "WARNING: pid $p can reach the desktop (WAYLAND_DISPLAY or DISPLAY=:0)"; fi
      done
      grep -h 'test window mode' "$STATE/dev.log" 2>/dev/null | head -2 || true
      return 0
    fi
    if grep -q 'code 78\|exit code 78' "$STATE/dev.log" 2>/dev/null; then die "the sandbox is blocked by AppArmor (code 78): see the run skill; set nothing, stop and tell the requester"; fi
    sleep 15
  done
  die "the debug port did not answer in $minutes minutes (build output: $STATE/dev.log)"
}

cmd_status() {
  [ -f "$STATE/run.env" ] || { echo "no run recorded"; return 0; }
  cat "$STATE/run.env"
  echo "processes: $(marked_pids | tr '\n' ' ')"
  curl -fs "http://127.0.0.1:$(field cdp)/json/version" >/dev/null 2>&1 && echo "debug port: answering" || echo "debug port: not answering"
}

cdp() { # <method> <params-json>: one call on the app page, prints the result JSON
  local port; port="$(field cdp)"; [ -n "$port" ] || die "nothing started"
  CDP_PORT="$port" CDP_METHOD="$1" CDP_PARAMS="$2" node --input-type=module -e '
    const list = await (await fetch(`http://127.0.0.1:${process.env.CDP_PORT}/json/list`)).json();
    const tab = list.find(t => t.type === "page" && !/floating-pool|window-pool/.test(t.url));
    const ws = new WebSocket(tab.webSocketDebuggerUrl);
    await new Promise(r => ws.addEventListener("open", r));
    ws.addEventListener("message", e => { const m = JSON.parse(e.data); if (m.id === 1) { console.log(JSON.stringify(m.result ?? m.error)); ws.close(); } });
    ws.send(JSON.stringify({ id: 1, method: process.env.CDP_METHOD, params: JSON.parse(process.env.CDP_PARAMS) }));'
}

cmd_shot() {
  [ -n "${1:-}" ] || die "shot needs a file name"
  cdp Page.captureScreenshot '{"format":"png"}' | node -e '
    let s = ""; process.stdin.on("data", d => s += d).on("end", () => {
      require("fs").writeFileSync(process.argv[1], Buffer.from(JSON.parse(s).data, "base64")); console.log("wrote", process.argv[1]); });' "$1"
}

cmd_eval() { cdp Runtime.evaluate "$(node -e 'console.log(JSON.stringify({expression: process.argv[1], awaitPromise: true, returnByValue: true}))' "$1")"; }

cmd_stop() {
  local pids pid
  pids="$(marked_pids | tr '\n' ' ')"
  [ -n "$pids" ] || { echo "nothing running"; rm -f "$STATE/run.env"; return 0; }
  for pid in $pids; do kill -TERM "$pid" 2>/dev/null || true; done
  sleep 5
  for pid in $(marked_pids); do kill -KILL "$pid" 2>/dev/null || true; done
  rm -f "$STATE/run.env"
  echo "stopped: $pids"
}

case "${1:-}" in
  start) shift; cmd_start "$@" ;;
  wait) shift; cmd_wait "$@" ;;
  status) cmd_status ;;
  shot) shift; cmd_shot "$@" ;;
  eval) shift; cmd_eval "$@" ;;
  stop) cmd_stop ;;
  *) sed -n '/^# Usage:/,/^$/p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; exit 2 ;;
esac

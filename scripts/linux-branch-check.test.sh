#!/usr/bin/env bash
# Copyright 2026, AgentMux Corp.
# SPDX-License-Identifier: Apache-2.0
#
# linux-branch-check.test.sh — tests for scripts/linux-branch-check.sh that need no build, no display and no clone.
#
# Usage: bash scripts/linux-branch-check.test.sh    (exit 0 = all pass)

set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
SUT="$HERE/linux-branch-check.sh"
export AGENTMUX_BRANCHCHECK_DIR="$(mktemp -d)"
PASS=0
FAIL=0
ok() { PASS=$((PASS + 1)); }
bad() { FAIL=$((FAIL + 1)); echo "FAIL: $1"; }

out="$(bash "$SUT" start 9108 --dry-run --clone /nonexistent 2>&1)"
case "$out" in *"ref=refs/pull/9108/head"*) ok ;; *) bad "a number is a pull request ref: $out" ;; esac
out="$(bash "$SUT" start opaz/my-branch --dry-run --clone /nonexistent 2>&1)"
case "$out" in *"ref=refs/heads/opaz/my-branch"*) ok ;; *) bad "a name is a branch ref: $out" ;; esac
out="$(bash "$SUT" start 9108 --dry-run --scale 1.5 2>&1)"
case "$out" in *"scale=1.5"*) ok ;; *) bad "scale is carried: $out" ;; esac
if bash "$SUT" start >/dev/null 2>&1; then bad "start without a target must fail"; else ok; fi
if bash "$SUT" start 9108 --nope >/dev/null 2>&1; then bad "an unknown option must fail"; else ok; fi
out="$(bash "$SUT" status 2>&1)"
case "$out" in *"no run recorded"*) ok ;; *) bad "status with nothing started: $out" ;; esac
out="$(bash "$SUT" stop 2>&1)"
case "$out" in *"nothing running"*) ok ;; *) bad "stop with nothing started: $out" ;; esac
if bash "$SUT" >/dev/null 2>&1; then bad "no command must exit non-zero"; else ok; fi
# The dry run must not have made a run record or a clone.
[ -e "$AGENTMUX_BRANCHCHECK_DIR/run.env" ] && bad "a dry run left a run record" || ok

rm -rf "$AGENTMUX_BRANCHCHECK_DIR"
echo "linux-branch-check tests: $PASS passed, $FAIL failed"
[ "$FAIL" -eq 0 ]

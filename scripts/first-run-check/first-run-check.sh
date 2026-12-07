#!/bin/sh
# The first-run check for macOS and Linux (docs/specs/SPEC_FIRST_RUN_GUIDED_SETUP_2026_12_03.md, section 7): run it on a machine
# with nothing on it but AgentMux (a fresh VM, restored from a clean snapshot) and it records, step by step, what that machine
# has and what each goal still needs, by asking AgentMux itself (`agentmux setup --check --json`). It changes nothing on the
# machine except, with --install, installing AgentMux Headless with the one-command installer.
#
# Usage: first-run-check.sh [--goal agent,container] [--out DIR] [--agentmux PATH] [--install] [--expect report|ready]
#   --goal       what the person wants to do first: agent, container, or both separated by a comma (default: agent)
#   --out        where result.json and check.json go (default: ./first-run-check-out)
#   --agentmux   the agentmux program (default: agentmux on the PATH, then ~/.local/bin/agentmux; after --install, agentmux-headless first)
#   --install    first install AgentMux Headless with scripts/install/install.sh beside this folder
#   --expect     report (default): record the baseline and exit 0 whatever the machine lacks
#                ready: the machine is meant to be set up: exit 1 when any step is not done (a release check)
# Exit: 0 done, 1 a step is open under --expect ready, 2 the check itself could not run.
set -u

GOALS=agent
OUT=./first-run-check-out
AGENTMUX=""
INSTALL=0
EXPECT=report
HERE="$(cd "$(dirname "$0")" && pwd)"

while [ $# -gt 0 ]; do
    case "$1" in
        --goal) GOALS="${2:?--goal needs a value}"; shift 2 ;;
        --out) OUT="${2:?--out needs a folder}"; shift 2 ;;
        --agentmux) AGENTMUX="${2:?--agentmux needs a path}"; shift 2 ;;
        --install) INSTALL=1; shift ;;
        --expect) EXPECT="${2:?--expect needs report or ready}"; shift 2 ;;
        --help | -h) sed -n '2,15p' "$0"; exit 0 ;;
        *) echo "first-run-check: unknown option: $1" >&2; exit 2 ;;
    esac
done
case "$EXPECT" in report | ready) ;; *) echo "first-run-check: --expect is report or ready" >&2; exit 2 ;; esac
case "$GOALS" in *[!a-z,]*) echo "first-run-check: --goal is agent, container, or both with a comma" >&2; exit 2 ;; esac

mkdir -p "$OUT" || { echo "first-run-check: cannot make $OUT" >&2; exit 2; }
now_ms() { # milliseconds since the epoch, where date can say it; else seconds
    t="$(date +%s%3N 2> /dev/null)"
    case "$t" in *[!0-9]* | "") echo "$(date +%s)000" ;; *) echo "$t" ;;
    esac
}
START="$(now_ms)"

if [ "$INSTALL" = 1 ]; then
    echo "first-run-check: installing AgentMux Headless"
    sh "$HERE/../install/install.sh" --headless --no-launch > "$OUT/install.log" 2>&1 || { echo "first-run-check: the install failed, see $OUT/install.log" >&2; exit 2; }
fi

if [ -z "$AGENTMUX" ]; then
    # The headless installer names its program agentmux-headless and leaves a desktop launcher called agentmux alone, so after
    # --install the program just installed is that one, even when an agentmux is also on the PATH.
    if [ "$INSTALL" = 1 ] && command -v agentmux-headless > /dev/null 2>&1; then AGENTMUX=agentmux-headless
    elif [ "$INSTALL" = 1 ] && [ -x "$HOME/.local/bin/agentmux-headless" ]; then AGENTMUX="$HOME/.local/bin/agentmux-headless"
    elif command -v agentmux > /dev/null 2>&1; then AGENTMUX=agentmux
    elif [ -x "$HOME/.local/bin/agentmux" ]; then AGENTMUX="$HOME/.local/bin/agentmux"
    else echo "first-run-check: no agentmux program found (give --agentmux, or --install)" >&2; exit 2
    fi
fi

GOAL_ARGS=""
OLD_IFS="$IFS"; IFS=","
for g in $GOALS; do GOAL_ARGS="$GOAL_ARGS --goal $g"; done
IFS="$OLD_IFS"

# The check exits 1 when a step is open, which is an answer here, not a failure of the check.
# shellcheck disable=SC2086
"$AGENTMUX" setup --check --json $GOAL_ARGS > "$OUT/check.json" 2> "$OUT/check.err"
code=$?
if [ "$code" -gt 1 ] || ! grep -q '"statuses"' "$OUT/check.json"; then
    echo "first-run-check: the check could not run (exit $code): $(head -c 300 "$OUT/check.err")" >&2
    exit 2
fi

# `"statuses":{"disk":"ok","git":"missing",...}`: one id=status pair per line.
PAIRS="$(sed -n 's/.*"statuses":{\([^}]*\)}.*/\1/p' "$OUT/check.json" | tr ',' '\n' | sed 's/"//g; s/:/=/')"
OPEN=0
STEPS_JSON=""
echo "first-run-check: goals: $GOALS"
for pair in $PAIRS; do
    id="${pair%%=*}"; status="${pair#*=}"
    if [ "$status" = ok ]; then pass=true; mark="pass"; else pass=false; mark="TODO"; OPEN=$((OPEN + 1)); fi
    printf '  %-5s %-17s %s\n' "$mark" "$id" "$status"
    STEPS_JSON="$STEPS_JSON${STEPS_JSON:+,}{\"id\":\"$id\",\"status\":\"$status\",\"pass\":$pass}"
done
END="$(now_ms)"
printf '{"goals":"%s","expect":"%s","open":%s,"duration_ms":%s,"steps":[%s]}\n' "$GOALS" "$EXPECT" "$OPEN" "$((END - START))" "$STEPS_JSON" > "$OUT/result.json"
echo "first-run-check: $OPEN step(s) open; written to $OUT/result.json"

if [ "$EXPECT" = ready ] && [ "$OPEN" -gt 0 ]; then exit 1; fi
exit 0

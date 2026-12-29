#!/usr/bin/env bash
# release-nightly-check.sh: is the nightly package build of main green? Run by scripts/release.sh before it changes anything.
#
# Usage: scripts/release-nightly-check.sh [--reason "<why the release goes on although it is not green>"]
#
# ci-nightly-artifacts.yml builds, signs and packages main with the same workflows a release uses. When its newest
# finished run is not green, a release cut from main is likely to fail in the same place hours later, with its tag
# already made. So the release stops here and names the runs and their failed jobs. It goes on only with a stated
# reason ("fixed by #123, merged since"), which is printed for the release pull request. The answer is the same when
# GitHub can't be read: unknown is not green.
#
# A run ended by its time limit is reported by GitHub as cancelled, so any result but success counts as not green.
#
# Exit: 0 green, or not green with a reason; 1 not green, or not readable, without one; 2 wrong arguments.

set -euo pipefail

REPO="agentmuxai/agentmux"
WORKFLOW="ci-nightly-artifacts.yml"
REASON=""
while [[ $# -gt 0 ]]; do
    case "$1" in
        --reason) REASON="${2:-}"; shift 2 2>/dev/null || shift ;;
        *) echo "ERROR: unknown argument '$1' (expected --reason \"<why>\")." >&2; exit 2 ;;
    esac
done
# Spaces alone are no reason.
REASON="$(printf '%s' "$REASON" | tr '\r\n\t' '   ' | sed -e 's/^ *//' -e 's/ *$//')"

# api <path> <jq filter>: read from GitHub with the command-line tool this machine is signed in with.
api() {
    local tool
    for tool in gh-agent gh; do
        if command -v "$tool" >/dev/null 2>&1; then
            "$tool" api "repos/$REPO/actions/$1" --jq "$2" 2>/dev/null
            return
        fi
    done
    return 1
}

# Newest first. The runs before the last green one are the streak to name.
problem=""
if ! rows="$(api "workflows/$WORKFLOW/runs?branch=main&status=completed&per_page=20" \
    '.workflow_runs[] | [.id, .conclusion, .head_sha[0:10], .created_at, .html_url] | @tsv')"; then
    problem="could not be read from GitHub (gh-agent or gh, signed in, is needed)"
elif [[ -z "$rows" ]]; then
    problem="has no finished run on main"
else
    red=0
    green=""
    lines=""
    while IFS=$'\t' read -r id conclusion sha at url; do
        url="${url%$'\r'}"
        if [[ "$conclusion" == "success" ]]; then
            green="$at on $sha"
            break
        fi
        red=$((red + 1))
        # Three runs are enough to see that it is one fault; the count says how many there are.
        if (( red <= 3 )); then
            jobs="$(api "runs/$id/jobs?per_page=100" \
                '[.jobs[] | select(.conclusion != "success" and .conclusion != "skipped") | .name] | join("; ")' || true)"
            lines+="  - $conclusion, $at, commit $sha: ${jobs:-its jobs could not be read}"$'\n'"    $url"$'\n'
        fi
    done <<< "$rows"
    if (( red == 0 )); then
        echo "Nightly package build: green ($green)." >&2
        [[ -z "$REASON" ]] || echo "NOTE: --nightly-red-reason is not needed: the nightly is green." >&2
        exit 0
    fi
    problem="is not green: $red run(s) since the last green one (${green:-none in the last 20})"
fi

echo "The nightly package build of main $problem." >&2
[[ -z "${lines:-}" ]] || printf '%s' "$lines" >&2
if [[ -n "$REASON" ]]; then
    echo "Going on, for this reason (copy both lines into the release pull request):" >&2
    echo "  Nightly package build $problem." >&2
    echo "  Released although: $REASON" >&2
    exit 0
fi
cat >&2 <<EOF

ERROR: not releasing. Nothing was changed.
A release builds with the same workflows, so what failed there is likely to fail in the release, after its tag is made.
Fix it, run the nightly again (Actions, "CI — nightly artifacts (all platforms)", on main) and release when it is green.
To release anyway, say why:
  scripts/release.sh --nightly-red-reason "<why this failure can't affect the release>"
EOF
exit 1

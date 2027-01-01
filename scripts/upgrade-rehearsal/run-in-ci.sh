#!/usr/bin/env bash
# What the CI jobs run for the pre-publish upgrade rehearsal (docs/specs/SPEC_PRE_PUBLISH_UPGRADE_REHEARSAL_2026_12_19.md): pick the previous
# release, run scripts/upgrade-rehearsal/rehearse.sh against the candidate's files, and write the job summary and the log. The release's
# `upgrade-rehearsal` job (release-core.yml) and the pull-request run (headless-upgrade-check.yml) both run this, so a change to it is
# exercised before a release needs it.
#
# Usage:  run-in-ci.sh <candidate tag, like v0.60.90> <release folder (dist-flat/)>
# Env:    GH_TOKEN, GITHUB_REPOSITORY, GITHUB_STEP_SUMMARY, RUNNER_TEMP (GitHub sets the last three);
#         UPGRADE_REHEARSAL_SKIP  the repository variable of that name, as the core workflow read it ('true' publishes without the rehearsal;
#                                 its value is recorded in the summary whenever it is set).
#
# Nothing to rehearse (the previous release is older than 0.60.58, the first whose `agentmux update` follows the new server after an upgrade,
# or there is no previous release) ends 0 with a line in the summary: the spec's section 4.6. Anything else that is not a pass ends 1.
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$HERE/../.." && pwd)"
TAG="${1:-}"
REL="${2:-}"
[[ "$TAG" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]] && [ -d "$REL" ] || { echo "usage: run-in-ci.sh <candidate tag> <release folder>" >&2; exit 2; }
TO="${TAG#v}"
SUMMARY="${GITHUB_STEP_SUMMARY:-/dev/null}"
LOG="${RUNNER_TEMP:-/tmp}/upgrade-rehearsal.log"
: > "$LOG"

say() { echo "$*"; echo "$*" >> "$SUMMARY"; }

if [ -n "${UPGRADE_REHEARSAL_SKIP:-}" ]; then
    say "UPGRADE_REHEARSAL_SKIP is set to '${UPGRADE_REHEARSAL_SKIP}' on this repository."
fi
if [ "${UPGRADE_REHEARSAL_SKIP:-}" = "true" ]; then
    echo "::warning::the upgrade rehearsal of $TAG was skipped: the repository variable UPGRADE_REHEARSAL_SKIP is 'true'"
    say "**The upgrade rehearsal of $TAG did not run** (UPGRADE_REHEARSAL_SKIP is 'true'). The release is published without it."
    exit 0
fi

# The release the candidate upgrades from: the newest published one strictly below it (`agentmux update` goes only to the latest release).
# A failed request is a failure of this job, never "nothing to rehearse": the list is read first, and only an empty answer that came back
# whole means there is no previous release.
LIST="$(gh api "repos/$GITHUB_REPOSITORY/releases?per_page=100" --paginate \
    --jq '.[] | select((.draft | not) and (.prerelease | not)) | .tag_name | ltrimstr("v")')" \
    || { echo "::error::could not read the list of published releases, so the upgrade rehearsal cannot pick the release to upgrade from"; exit 1; }
FROM=""
while IFS= read -r v; do
    [[ "$v" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || continue
    [ "$v" != "$TO" ] && [ "$(printf '%s\n%s\n' "$v" "$TO" | sort -V | tail -n 1)" = "$TO" ] || continue
    if [ -z "$FROM" ] || [ "$(printf '%s\n%s\n' "$FROM" "$v" | sort -V | tail -n 1)" = "$v" ]; then FROM="$v"; fi
done <<< "$LIST"
if [ -z "$FROM" ] || [ "$(printf '%s\n%s\n' 0.60.58 "$FROM" | sort -V | head -n 1)" != 0.60.58 ]; then
    say "Nothing to rehearse: the previous release is '${FROM:-none}', older than 0.60.58, the first release to upgrade from."
    exit 0
fi
say "Rehearsing the upgrade from v$FROM to $TAG (the previous release's own Headless program against the candidate's signed files)."

# Linux runs the shell script; a Windows runner (Git Bash) runs the PowerShell one, with Windows paths.
case "$(uname -s)" in
    MINGW*|MSYS*|CYGWIN*) REHEARSE=(pwsh -NoProfile -File "$(cygpath -w "$HERE/rehearse.ps1")" "$FROM" "$TAG" "$(cygpath -w "$REL")" "$(cygpath -w "$ROOT/UPGRADE_FLOOR")") ;;
    *) REHEARSE=("$HERE/rehearse.sh" "$FROM" "$TAG" "$REL" "$ROOT/UPGRADE_FLOOR") ;;
esac
set +e
"${REHEARSE[@]}" 2>&1 | tee -a "$LOG"
status=${PIPESTATUS[0]}
set -e

{
    echo
    echo "| Case | Result |"
    echo "| --- | --- |"
    grep -E '^(== |-- |  PASS|  FAIL)' "$LOG" | cut -c1-300 | sed -E 's/^-- (.*)$/| **\1** | |/; s/^== (.*)$/| _\1_ | |/; s/^  PASS (.*)$/| \1 | pass |/; s/^  FAIL (.*)$/| \1 | **fail** |/'
    echo
    echo "The previous release is v$FROM; the candidate is $TAG."
} >> "$SUMMARY"
if [ "$status" -ne 0 ]; then
    echo "::error::the upgrade rehearsal from v$FROM to $TAG failed (case table in the job summary, full log in the upgrade-rehearsal-log artifact)"
fi
exit "$status"

#!/usr/bin/env bash
# release.sh — consume pending .changesets/*.md, bump, update history, delete.
#
# Reads every `.changesets/*.md`, picks the highest bump type from their
# frontmatter (major > minor > patch), runs scripts/bump-wrapper.sh to bump
# the version (which handles both Cargo workspace + package.json + lockfiles
# via .bump.json), appends entries to VERSION_HISTORY.md, deletes the consumed
# changesets, and stages everything. The caller (a developer or a bot)
# commits the staged changes and opens a release PR.
#
# Usage:
#   scripts/release.sh [--dry-run] [--as <patch|minor|major>] [--nightly-red-reason "<why>"]
#
# By default the bump type is the HIGHEST among the pending changesets
# (major > minor > patch). `--as <type>` forces a specific bump regardless —
# e.g. `--as patch` ships a patch release even while `minor` changesets are
# queued. This intentionally under-claims: the higher-typed changesets are
# still consumed and listed in VERSION_HISTORY, just under the forced version.
# The script warns loudly when the override is lower than the computed type.
#
# Before it changes anything it asks whether the nightly package build of main is green
# (scripts/release-nightly-check.sh, which can also be run by itself). If not, it names the
# failed runs and stops; `--nightly-red-reason "<why>"` goes on, and prints the reason for the
# release PR. A dry run does not ask.
#
# After the release PR merges the release workflow builds every package and publishes only when ALL of them succeeded
# (the desktop installers and the Headless server package for every platform). If a package job fails, for example on a
# registry or network error, nothing is published: open the run and use "Re-run failed jobs", and the release publishes
# when every job passes. The tag stays; no new version is needed for it. If a newer version was published in the
# meantime, the older one is published without becoming "latest".
#
# RFC #857 Phase 2 / spec docs/specs/SPEC_MULTI_AGENT_VERSION_COORDINATION_2026_05_15.md.

set -euo pipefail

DRY_RUN=0
FORCE_TYPE=""
FORCE_SET=0   # whether --as/--bump was passed (so an empty value still errors)
NIGHTLY_RED_REASON=""
# Each branch consumes its own args — no loop-bottom `shift`, which under
# `set -euo pipefail` would abort cryptically when `--as` is the final token
# (the in-branch shift empties $@, then a second shift fails).
while [[ $# -gt 0 ]]; do
    case "$1" in
        -h|--help)
            sed -n '2,/^set -euo pipefail/p' "${BASH_SOURCE[0]}" | sed '$d' | sed -e 's/^# //' -e 's/^#$//'
            exit 0
            ;;
        --dry-run)
            DRY_RUN=1
            shift
            ;;
        --as|--bump)
            FORCE_SET=1
            FORCE_TYPE="${2:-}"          # empty if no value follows → caught below
            shift 2 2>/dev/null || shift  # consume flag (+value); tolerate missing value
            ;;
        --as=*|--bump=*)
            FORCE_SET=1
            FORCE_TYPE="${1#*=}"          # empty for `--as=` → caught below
            shift
            ;;
        --nightly-red-reason)
            # Without a value the next option would become the reason: `--nightly-red-reason --dry-run` would
            # then do the real bump. A reason that starts with a dash can be given with `=`.
            if [[ $# -lt 2 || "$2" == -* ]]; then
                echo "ERROR: --nightly-red-reason needs the reason after it, in quotes${2:+ (got the option '$2')}." >&2
                exit 1
            fi
            NIGHTLY_RED_REASON="$2"   # empty counts as no reason: the check stops
            shift 2
            ;;
        --nightly-red-reason=*)
            NIGHTLY_RED_REASON="${1#*=}"
            shift
            ;;
        *)
            echo "ERROR: unknown argument '$1' (expected --dry-run, --as <patch|minor|major> and/or --nightly-red-reason \"<why>\")." >&2
            exit 1
            ;;
    esac
done
if (( FORCE_SET )); then
    case "$FORCE_TYPE" in
        patch|minor|major) ;;
        *)
            echo "ERROR: --as must be one of patch|minor|major (got '$FORCE_TYPE')." >&2
            exit 1
            ;;
    esac
fi

REPO_ROOT="$(git rev-parse --show-toplevel 2>/dev/null || true)"
if [[ -z "$REPO_ROOT" ]]; then
    echo "ERROR: not inside a git repository." >&2
    exit 1
fi
cd "$REPO_ROOT"

shopt -s nullglob
CHANGESETS=(.changesets/[0-9]*.md)

if (( ${#CHANGESETS[@]} == 0 )); then
    echo "No pending changesets. Nothing to release." >&2
    exit 0
fi

echo "Found ${#CHANGESETS[@]} pending changeset(s):" >&2
for f in "${CHANGESETS[@]}"; do
    echo "  - ${f#.changesets/}" >&2
done
echo >&2

# Read every changeset in ONE awk process, not one (or two) per file: a process
# start costs far more than the parse, most of all on Windows. It emits three
# lines per file, in file order: the name, its frontmatter type (first `type:`
# between the first pair of `---` lines, whitespace stripped, empty if none)
# and its title (first non-empty line after the second `---`, empty if none).
# getline (not the main loop) so an empty file still gets its record.
TYPES=()
TITLES=()
while IFS= read -r _name && IFS= read -r _type && IFS= read -r _title; do
    TYPES+=("$_type")
    TITLES+=("$_title")
done < <(awk '
    BEGIN {
        for (i = 1; i < ARGC; i++) {
            f = ARGV[i]; n = 0; type = ""; got_type = 0; title = ""; got_title = 0
            while ((getline line < f) > 0) {
                $0 = line
                if (line ~ /^---$/) { n++; continue }
                if (n == 1 && !got_type && line ~ /^type:/) {
                    type = $2; gsub(/[[:space:]]/, "", type); got_type = 1
                } else if (n == 2 && !got_title && NF) {
                    title = line; got_title = 1
                }
            }
            close(f)
            print f; print type; print title
        }
    }' "${CHANGESETS[@]}")

# Determine highest bump type. Order: major > minor > patch.
RELEASE_TYPE="patch"
for i in "${!CHANGESETS[@]}"; do
    f="${CHANGESETS[$i]}"
    TYPE="${TYPES[$i]:-}"
    case "$TYPE" in
        major) RELEASE_TYPE="major"; break ;;
        minor) [[ "$RELEASE_TYPE" != "major" ]] && RELEASE_TYPE="minor" ;;
        patch) ;;
        *)
            echo "WARNING: $f has unknown type '$TYPE', treating as patch." >&2
            ;;
    esac
done

# Apply an explicit override (`--as <type>`), if given. The computed type is
# kept so we can warn when the override under-claims (e.g. forcing patch while
# minor changesets are pending). The higher-typed changesets are still consumed
# and changelogged — only the version number is forced lower.
if [[ -n "$FORCE_TYPE" ]]; then
    rank() { case "$1" in patch) echo 0 ;; minor) echo 1 ;; major) echo 2 ;; *) echo 0 ;; esac; }
    if [[ "$FORCE_TYPE" != "$RELEASE_TYPE" ]]; then
        echo "NOTE: --as overrides the computed bump '$RELEASE_TYPE' with '$FORCE_TYPE'." >&2
        if (( $(rank "$FORCE_TYPE") < $(rank "$RELEASE_TYPE") )); then
            echo "WARNING: forcing a LOWER bump than the changesets request — some" >&2
            echo "         ${RELEASE_TYPE}-level change(s) will ship under a $FORCE_TYPE version." >&2
        fi
    fi
    RELEASE_TYPE="$FORCE_TYPE"
fi

echo "Release type: $RELEASE_TYPE" >&2

# Capture one description per changeset: the first non-empty body line (the
# changeset title). A changeset body may carry extra prose lines for reviewer
# context; those must NOT each become their own changelog bullet (issue #1200).
DESCRIPTIONS=()
for i in "${!CHANGESETS[@]}"; do
    TITLE="${TITLES[$i]:-}"
    [[ -n "$TITLE" ]] && DESCRIPTIONS+=("$TITLE")
done

if (( DRY_RUN )); then
    echo >&2
    echo "DRY RUN — would bump $RELEASE_TYPE with these entries:" >&2
    for d in ${DESCRIPTIONS[@]+"${DESCRIPTIONS[@]}"}; do
        echo "  - $d" >&2
    done
    exit 0
fi

# A red nightly package build means this release would most likely fail in the same place, with its tag already made.
# Asked before anything is changed; the script names the runs and says how to go on.
bash scripts/release-nightly-check.sh --reason "$NIGHTLY_RED_REASON" || exit 1

# Bump version + sync lockfiles. The wrapper handles --commit; we run WITHOUT
# --commit so we can fold the version-history update + changeset deletes into
# the same final commit.
if [[ ! -x scripts/bump-wrapper.sh ]]; then
    echo "ERROR: scripts/bump-wrapper.sh not found or not executable." >&2
    exit 1
fi

# bump-cli reads "current" from package.json and computes "next"; we capture
# both for the history entry.
CURRENT_VERSION="$(node -p "require('./package.json').version")"
scripts/bump-wrapper.sh "$RELEASE_TYPE"
NEW_VERSION="$(node -p "require('./package.json').version")"

echo "Bumped $CURRENT_VERSION -> $NEW_VERSION" >&2

# Append to VERSION_HISTORY.md (create if missing).
HISTORY="VERSION_HISTORY.md"
if [[ ! -f "$HISTORY" ]]; then
    echo "# Version History" >"$HISTORY"
    echo >>"$HISTORY"
fi

# Insert the new entry at the top (after the # heading).
TMP="$(mktemp)"
TODAY="$(date +%Y-%m-%d)"
{
    head -n1 "$HISTORY"
    echo
    echo "## $NEW_VERSION — $TODAY"
    echo
    for d in ${DESCRIPTIONS[@]+"${DESCRIPTIONS[@]}"}; do
        echo "- $d"
    done
    # No extra `echo` here: `tail -n +2` below already reproduces the blank
    # line that separated the old heading from its first entry — an extra
    # one here doubles it before every subsequent "## " heading (reagent
    # P2 on PR #2982).
    tail -n +2 "$HISTORY"
} >"$TMP"
mv "$TMP" "$HISTORY"

# Delete consumed changesets.
git rm -q -- "${CHANGESETS[@]}"

# Stage all version-bearing files. bump-wrapper.sh in no-commit mode
# updates files on-disk but does NOT stage them; we stage explicitly so
# the release commit ships consistent versions across all 5 locations.
# muxreview P1 on #865 (package-lock.json); P0 on #1548 (Cargo + package.json).
git add -- "$HISTORY" package.json Cargo.toml Cargo.lock package-lock.json

# ── Verify the release files agree (retro 2026-05-22 action item) ─────────
#
# bump-cli has been known to silently skip a target file (e.g. when the
# description is too long). When that happens, only some of
# {package.json, Cargo.toml, lockfiles} get bumped — VERSION_HISTORY still
# advances — and the release commit ships an inconsistent set. The next
# `task release` then proposes a regressed version, and reviewers have no
# automatic signal to refuse it. This guard re-reads every version
# location on disk and fails loudly if they don't all agree.
#
# See docs/retro/retro-release-version-desync-2026-05-22.md.
INCONSISTENCIES=()

PKG_V="$(node -p "require('./package.json').version" 2>/dev/null || echo '<unreadable>')"
[[ "$PKG_V" == "$NEW_VERSION" ]] || \
    INCONSISTENCIES+=("package.json version=$PKG_V")

CARGO_V="$(sed -n '/^\[workspace\.package\]/,/^\[/{s/^version *= *"\(.*\)"$/\1/p;}' Cargo.toml | head -1)"
[[ "$CARGO_V" == "$NEW_VERSION" ]] || \
    INCONSISTENCIES+=("Cargo.toml [workspace.package].version=$CARGO_V")

PL_V="$(node -p "require('./package-lock.json').version" 2>/dev/null || echo '<unreadable>')"
[[ "$PL_V" == "$NEW_VERSION" ]] || \
    INCONSISTENCIES+=("package-lock.json version=$PL_V")

CL_V="$(sed -n '/^name = "agentmux-cef"$/{
n
s/^version = "\(.*\)"$/\1/p
q
}' Cargo.lock)"
[[ "$CL_V" == "$NEW_VERSION" ]] || \
    INCONSISTENCIES+=("Cargo.lock agentmux-cef version=$CL_V")

VH_V="$(awk '/^## /{print $2; exit}' "$HISTORY")"
[[ "$VH_V" == "$NEW_VERSION" ]] || \
    INCONSISTENCIES+=("VERSION_HISTORY.md top=$VH_V")

if (( ${#INCONSISTENCIES[@]} > 0 )); then
    echo "" >&2
    echo "ERROR: release-consistency check failed." >&2
    echo "Expected every version location to equal '$NEW_VERSION', but found:" >&2
    for e in "${INCONSISTENCIES[@]}"; do
        echo "  - $e" >&2
    done
    echo "" >&2
    echo "This usually means bump-cli silently skipped a file. Inspect:" >&2
    echo "  git diff --staged" >&2
    echo "Then fix the mismatched files before committing." >&2
    echo "" >&2
    echo "See docs/retro/retro-release-version-desync-2026-05-22.md." >&2
    exit 1
fi

echo >&2
echo "Release prepared (NOT committed) — all 5 version locations agree at $NEW_VERSION. Review with: git diff --staged" >&2
echo "Then commit and push:" >&2
echo "  git commit -m 'chore: release v$NEW_VERSION'" >&2
echo "  git push -u origin <branch>" >&2

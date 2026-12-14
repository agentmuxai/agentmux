#!/usr/bin/env bash
# Orchestrate a LOCAL portable AppImage build with an ephemeral, traceable
# label and a per-build data-dir channel — mirrors scripts/package.sh (Windows).
#
# This does NOT bump the version and does NOT touch git. The committed
# release version moves ONLY through `task release` (changesets). A local
# build is *labeled*, not *versioned* — see
# docs/specs/SPEC_LOCAL_BUILD_VERSIONING_2026_05_28.md.
#
# Usage:
#   bash scripts/package-linux.sh [--fresh] [--format=appimage|deb|rpm|tarball] [output-dir]
#
#   --fresh      No-op (accepted for back-compat). Every local build is now
#                already its own isolated data dir — see CHANNEL below — so
#                there is nothing left for --fresh to do.
#   --format=X   Which package format(s) to build (default: appimage).
#                Comma-separated for more than one (e.g. --format=appimage,deb,tarball)
#                — the compile (frontend/backend/host/schema/bundle) runs
#                EXACTLY ONCE regardless of how many formats are listed, then
#                each format's build-<format>-linux.sh packages the same
#                build output. Added for
#                docs/specs/SPEC_LINUX_DISTRO_TARGETS_AND_DOWNLOADS_PAGE_2026_09_15.md
#                Phase 1 specifically so CI can produce every release format
#                without recompiling per format (build-linux.yml uses this).
#   output-dir   Where the package lands (default ~/Desktop).
#
# What gets stamped:
#   - VERSION  : the semver core from package.json, UNCHANGED.
#   - LABEL    : <version>+g<sha>[.dirty].<stamp>.<pid> — semver build metadata.
#                Names the output file so builds are unique on disk.
#   - CHANNEL  : local-<slug>-<branch-hash>-<build-id> — the data-dir key.
#                PER-BUILD: each build is its own AgentMux instance (unique
#                data dir + cef-cache + single-instance pipe). Baked at compile
#                time via AGENTMUX_BUILD_CHANNEL_DEFAULT. Safe because agents
#                and auth are global (#1387-#1393); only pane layout + memories
#                start fresh. Releases use RELEASE_CHANNEL=stable.
#
# Release / CI path:
#   RELEASE_CHANNEL=stable bash scripts/package-linux.sh [output-dir]
#   (task package:release:linux sets this automatically)

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
cd "$REPO_ROOT"

FRESH=0
FORMAT="appimage"
OUTDIR=""
for arg in "$@"; do
    case "$arg" in
        --fresh) FRESH=1 ;;
        --format=*) FORMAT="${arg#--format=}" ;;
        --*) echo "ERROR: unknown flag $arg (supported: --fresh, --format=appimage|deb|rpm|tarball)" >&2; exit 1 ;;
        *) OUTDIR="$arg" ;;
    esac
done

IFS=',' read -r -a FORMATS <<< "$FORMAT"
for f in "${FORMATS[@]}"; do
    case "$f" in
        appimage|deb|rpm|tarball) ;;
        *) echo "ERROR: unknown format '$f' in --format=$FORMAT (supported: appimage, deb, rpm, tarball)" >&2; exit 1 ;;
    esac
done

# The tools each format needs, checked now and not after the build (an hour of compiling) when its script reaches for them: the
# format scripts need these and say so themselves, late. tar and xz come with the runner image; fpm, rpmbuild and appimagetool are
# installed by the workflow (build-linux.yml), so they are checked only where a format asks for them. `--format=tarball` with
# PACKAGING_PREFLIGHT=1 is the check of the image's own tools (.github/workflows/packaging-preflight.yml).
. "$REPO_ROOT/scripts/need-tools.sh"
for f in "${FORMATS[@]}"; do
    case "$f" in
        tarball) need_tools tar xz ;;
        deb) need_tools fpm ;;
        rpm) need_tools fpm rpmbuild ;;
        appimage) [ -x "$HOME/.local/bin/appimagetool" ] || need_tools appimagetool ;;
    esac
done
preflight_done

VERSION=$(node -p "require('./package.json').version")
BRANCH=$(git rev-parse --abbrev-ref HEAD 2>/dev/null || echo "nogit")
SHA=$(git rev-parse --short HEAD 2>/dev/null || echo "nosha")

DIRTY=""
if ! git diff --quiet 2>/dev/null || ! git diff --cached --quiet 2>/dev/null; then
    DIRTY=".dirty"
fi

STAMP=$(date -u +%Y%m%dT%H%M%S)
LABEL="${VERSION}+g${SHA}${DIRTY}.${STAMP}.$$"

# Channel = data-dir key. Same scheme as scripts/package.sh (Windows):
#   "local-" (6) + slug (≤27) + "-" + hash (6) + "-" + build-id (8) = ≤55 chars
# well under the 64-char cap in data_paths.rs::sanitize_channel_name.
BRANCH_HASH=$(printf '%s' "$BRANCH" | sha1sum | cut -c1-6)
BRANCH_SLUG=$(printf '%s' "$BRANCH" | tr -c 'A-Za-z0-9._-' '-' | cut -c1-27)
BUILD_ID=$(printf '%s' "$LABEL" | sha1sum | cut -c1-8)
CHANNEL="local-${BRANCH_SLUG}-${BRANCH_HASH}-${BUILD_ID}"

if [ -n "${RELEASE_CHANNEL:-}" ]; then
    if [ "$FRESH" -eq 1 ]; then
        echo "ERROR: --fresh and RELEASE_CHANNEL are mutually exclusive." \
             "A release AppImage always uses a fixed channel ('$RELEASE_CHANNEL');" \
             "a fresh throwaway dir doesn't make sense for a distributed artifact." >&2
        exit 1
    fi
    CHANNEL="$RELEASE_CHANNEL"
fi

echo "────────────────── linux ${FORMATS[*]} build ──────────────────"
echo "  version : $VERSION   (unchanged — no bump, no git mutation)"
echo "  label   : $LABEL"
echo "  channel : $CHANNEL"
if [ -n "${RELEASE_CHANNEL:-}" ]; then
    echo "  data    : RELEASE — channel override: $RELEASE_CHANNEL"
else
    echo "  data    : per-build — isolated dir (agents + auth carry over globally; pane layout + memories start fresh)"
fi
echo "──────────────────────────────────────────────────────────"

# NOTE: per-build channels accumulate on disk. Cleanup belongs in launcher
# startup (it can check pipe liveness); `rm -rf` here risks corrupting a live
# instance. Until then, prune ~/.agentmux/channels/local-* manually.

# Export BEFORE cargo builds — crates/common/build.rs reads this via
# option_env! and bakes it in; it declares rerun-if-env-changed so a changed
# channel forces a recompile rather than serving a stale cache.
export AGENTMUX_BUILD_CHANNEL_DEFAULT="$CHANNEL"
# Only export the label for local builds. Release builds use CARGO_PKG_VERSION
# as the pipe key so same-version stable instances continue to share the
# single-instance guard and data dir as designed.
if [ -z "${RELEASE_CHANNEL:-}" ]; then
    export AGENTMUX_BUILD_LABEL="$LABEL"
fi

# Time each phase and print the table on exit (and into the job summary in CI).
. "$REPO_ROOT/scripts/phase-times.sh"

task build:frontend
phase_done "frontend"
task build:backend
phase_done "srv (cargo build --release)"
task build:host
phase_done "host"
task copy:schema
task bundle
phase_done "schema and bundle"

for f in "${FORMATS[@]}"; do
    BUILD_SCRIPT="scripts/build-${f}-linux.sh"
    if [ -n "$OUTDIR" ]; then
        bash "$BUILD_SCRIPT" "$OUTDIR"
    else
        bash "$BUILD_SCRIPT"
    fi
    phase_done "package: $f"
done

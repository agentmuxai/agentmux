#!/usr/bin/env bash
# Orchestrate a LOCAL portable build with an ephemeral, traceable label.
#
# This does NOT bump the version and does NOT touch git. The committed
# release version moves ONLY through `task release` (changesets). A local
# build is *labeled*, not *versioned* — see
# docs/specs/SPEC_LOCAL_BUILD_VERSIONING_2026_05_28.md.
#
# Usage:
#   bash scripts/package.sh [--fresh] [output-dir]
#
#   --fresh      No-op (accepted for back-compat). Every local build is now
#                already its own isolated data dir — see CHANNEL below — so
#                there is nothing left for --fresh to do.
#   output-dir   Where the portable lands (default ~/Desktop).
#
# What gets stamped:
#   - VERSION  : the semver core from package.json, UNCHANGED. Drives the
#                binary filenames + the in-binary version + the
#                package-portable.sh version verification.
#   - LABEL    : <version>+g<sha>[.dirty].<stamp> — semver build metadata
#                (everything after '+' is ignored for precedence, so it can
#                never collide with or reorder a release). Names the
#                portable folder + .7z so builds are unique on disk and
#                you can tell them apart at a glance.
#   - CHANNEL  : local-<slug>-<branch-hash>-<build-id> — the data-dir key.
#                PER-BUILD: the build-id (hash of the full label) makes each
#                build its own data dir + cef-cache + single-instance pipe, so a
#                freshly-built binary launches as its own instance instead of
#                joining a still-running sibling build. Baked at compile time via
#                AGENTMUX_BUILD_CHANNEL_DEFAULT (see crates/common/build.rs).
#                Safe now that agents + auth are global (#1387-#1393); only pane
#                layout + memories start fresh. Releases override to "stable".
#   - AGENTMUX_BUILD_LABEL: the full label (including stamp) baked into the
#                launcher's single-instance pipe key. With per-build channels the
#                data dir already forces a unique pipe; the label is still the
#                pipe key for RELEASE builds (which share the "stable" channel).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
cd "$REPO_ROOT"

FRESH=0
OUTDIR=""
for arg in "$@"; do
    case "$arg" in
        --fresh) FRESH=1 ;;
        --*) echo "ERROR: unknown flag $arg (supported: --fresh)" >&2; exit 1 ;;
        *) OUTDIR="$arg" ;;
    esac
done

VERSION=$(node -p "require('./package.json').version")
BRANCH=$(git rev-parse --abbrev-ref HEAD 2>/dev/null || echo "nogit")
SHA=$(git rev-parse --short HEAD 2>/dev/null || echo "nosha")

# Dirty = any unstaged OR staged change in the working tree. Mirrors
# `git describe --dirty`'s notion; flags a build made from uncommitted
# changes so an archive labeled `.dirty` is never mistaken for a clean artifact.
DIRTY=""
if ! git diff --quiet 2>/dev/null || ! git diff --cached --quiet 2>/dev/null; then
    DIRTY=".dirty"
fi

# Compact UTC stamp, no dots so it's safe inside a channel name (the
# data-path sanitizer is strict). Always advances → unique folder per
# build, even on a dirty rebuild where the sha doesn't change.
STAMP=$(date -u +%Y%m%dT%H%M%S)

# Append the PID so two package jobs for the same commit started within
# the SAME wall-clock second still produce distinct labels — and thus
# distinct folders/archives — instead of overwriting each other. Concurrent
# builds are the normal multi-agent state this script supports. The PID
# only goes in the LABEL (folder name, unbounded), not the channel, so it
# can't push the channel past its length cap. Codex P2 on #1141.
LABEL="${VERSION}+g${SHA}${DIRTY}.${STAMP}.$$"

# Channel = data-dir key. Coerce anything outside [A-Za-z0-9._-] to '-'
# (git allows '/' in branch names; the data-path sanitizer rejects it).
# A 6-char hash of the FULL branch name keeps distinct long branches that
# share a prefix from aliasing to the same data dir once the human-readable
# slug is truncated. Budget for the 64-char channel cap enforced in
# data_paths.rs::sanitize_channel_name:
#   "local-" (6) + slug (≤27) + "-" + hash (6) + "-" + build-id (8)
#   = ≤55  → comfortably under 64.
BRANCH_HASH=$(printf '%s' "$BRANCH" | sha1sum | cut -c1-6)
BRANCH_SLUG=$(printf '%s' "$BRANCH" | tr -c 'A-Za-z0-9._-' '-' | cut -c1-27)
# Per-BUILD isolation (one AgentMux instance per build). The channel is the
# data-dir + cef-cache + single-instance-pipe key, so making it unique per build
# means a freshly-built binary launches as its OWN instance instead of joining a
# still-running sibling build of the same branch. (#1315 fixed only the pipe; the
# cef-cache stayed per-branch — data_paths.rs:209 derives it from the channel — so
# a second build's host hit Chromium's user-data-dir singleton and exited with
# "Opening in existing browser session". Stamping the channel fixes all three keys
# at once.) Safe to isolate per build now that agents + auth are GLOBAL
# (cross-channel work #1387-#1393): a fresh per-build data dir still sees every
# agent and stays logged in; only pane layout + memories start fresh. BUILD_ID
# hashes the full LABEL (sha+dirty+stamp+pid) so even concurrent same-second builds
# of one branch get distinct channels, well within the 64-char cap.
BUILD_ID=$(printf '%s' "$LABEL" | sha1sum | cut -c1-8)
CHANNEL="local-${BRANCH_SLUG}-${BRANCH_HASH}-${BUILD_ID}"
# --fresh is redundant now (every local build is already its own data dir); kept
# as an accepted no-op so existing invocations / muscle memory don't break.

# Release portables must bake the "stable" channel so users open their
# real data dir, not a branch-scoped local dir. Set RELEASE_CHANNEL
# (task package:release does this automatically) to override.
if [ -n "${RELEASE_CHANNEL:-}" ]; then
    if [ "$FRESH" -eq 1 ]; then
        echo "ERROR: --fresh and RELEASE_CHANNEL are mutually exclusive." \
             "A release portable always uses a fixed channel ('$RELEASE_CHANNEL');" \
             "a fresh throwaway dir doesn't make sense for a distributed artifact." >&2
        exit 1
    fi
    CHANNEL="$RELEASE_CHANNEL"
fi

echo "────────────────────── local build ──────────────────────"
echo "  version : $VERSION   (unchanged — no bump, no git mutation)"
echo "  label   : $LABEL"
echo "  channel : $CHANNEL"
if [ -n "${RELEASE_CHANNEL:-}" ]; then
    echo "  data    : RELEASE — channel override: $RELEASE_CHANNEL"
else
    echo "  data    : per-build — isolated dir (agents + auth carry over globally; pane layout + memories start fresh)"
fi
echo "──────────────────────────────────────────────────────────"

# NOTE: per-build channels accumulate on disk (each build leaves a data dir +
# cef-cache, tens–hundreds of MB). Cleanup is a deliberate FOLLOW-UP, NOT done
# here: a safe prune needs a REAL liveness signal (is an instance still using this
# channel?), which only the launcher has — it owns the single-instance pipe, so it
# can prune a sibling channel iff that channel's pipe is unheld. A time-window
# mtime heuristic in this build script can't close the race (an idle-but-running
# instance has no recent writes) and on Unix `rm -rf` would unlink a live
# instance's open DB → corruption. So pruning belongs in launcher startup, not
# here. Until then, clean up manually: remove `~/.agentmux/channels/local-*` dirs
# with no running instance.

# Exported for:
#   - the cargo builds: AGENTMUX_BUILD_CHANNEL_DEFAULT is read via
#     option_env! in data_paths.rs and baked in. crates/common/build.rs
#     declares rerun-if-env-changed for it so a changed channel actually
#     recompiles instead of serving a stale cache.
#   - package-portable.sh: AGENTMUX_BUILD_LABEL names the artifacts.
# Locally-built portables default to the local channel family; release
# portables use RELEASE_CHANNEL (set by task package:release) to bake
# "stable"; release CI never calls this script.
export AGENTMUX_BUILD_CHANNEL_DEFAULT="$CHANNEL"
# Only export AGENTMUX_BUILD_LABEL for local builds. Release builds (RELEASE_CHANNEL
# set) must use CARGO_PKG_VERSION as their pipe key so same-version stable instances
# continue to share the single-instance guard and data dir as designed.
if [ -z "${RELEASE_CHANNEL:-}" ]; then
    export AGENTMUX_BUILD_LABEL="$LABEL"
fi

# Time each phase and print the table on exit (and into the job summary in CI).
. "$REPO_ROOT/scripts/phase-times.sh"

task build:frontend

# Release portables strip source maps (~28 MB). Local builds keep them so
# the runtime source-map resolver works during local testing.
# Set STRIP_MAPS=1 explicitly (task package:release does this automatically).
if [ "${STRIP_MAPS:-0}" = "1" ]; then
    # The maps leave the portable but not the release: they are packed into one archive beside the installers
    # (AgentMux_<version>_windows-frontend-maps.tar.xz), which decodes a stack from an installed build
    # (`node scripts/source-maps.mjs resolve`). The pack checks every map first, and fails the build if one is missing.
    if [ -n "$OUTDIR" ]; then
        bash scripts/pack-frontend-maps.sh windows "$VERSION" "$OUTDIR"
    fi
    echo "  maps    : stripping .map files (release portable)"
    find dist/frontend -name "*.map" -delete
fi
phase_done "frontend"

# A release keeps line tables in its PDBs, so a minidump of a wedged srv names every function and not only
# offsets (pack-windows-symbols.sh, below, keeps the PDBs; the shipped exes are the same size, because on
# Windows the symbols live in the PDB). Asked for here, for the two Windows builds whose PDBs are packed, and
# not in [profile.release]: there it reached every platform, and macOS and Linux paid for debug info in a full
# LTO link only to strip it. A value the caller set wins.
RELEASE_DEBUG_SET_HERE=0
if [ "${STRIP_MAPS:-0}" = "1" ] && [ -z "${CARGO_PROFILE_RELEASE_DEBUG:-}" ]; then
    export CARGO_PROFILE_RELEASE_DEBUG=line-tables-only
    RELEASE_DEBUG_SET_HERE=1
fi
# Thin LTO for these two, and the server in 16 units (scripts/release-lto.sh says why).
. "$REPO_ROOT/scripts/release-lto.sh"
release_lto_begin
build_srv
phase_done "srv (cargo build --release)"
task build:host
phase_done "host"
release_lto_end
# Only those two: what is built after this (the remote helpers, for other platforms) keeps the profile as it is.
if [ "$RELEASE_DEBUG_SET_HERE" = "1" ]; then
    unset CARGO_PROFILE_RELEASE_DEBUG
fi
# The release's PDBs, kept for reading a wedged srv's dump. Packed beside the output, not in it (the
# release workflow decides where they are stored; they are private and never a release asset).
if [ "${STRIP_MAPS:-0}" = "1" ] && [ -n "$OUTDIR" ]; then
    bash scripts/pack-windows-symbols.sh "$VERSION" "$OUTDIR"
fi
task bundle
phase_done "bundle"

if [ -n "$OUTDIR" ]; then
    bash scripts/package-portable.sh "$OUTDIR"
else
    bash scripts/package-portable.sh
fi
phase_done "portable (package-portable.sh, its own table above)"

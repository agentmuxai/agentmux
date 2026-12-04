#!/usr/bin/env bash
# Build AgentMux as a portable .tar.xz for Linux x86_64 — extract and run,
# no install step, no fpm/appimagetool dependency. Portable-archive
# counterpart to Windows' portable ZIP (`task package`) and waveterm's `.zip`.
#
# Part of Phase 1, docs/specs/SPEC_LINUX_DISTRO_TARGETS_AND_DOWNLOADS_PAGE_2026_09_15.md.
#
# Usage:
#   bash scripts/build-tarball-linux.sh [output-dir]
#
#   output-dir defaults to ~/Desktop. The archive is named
#   AgentMux_{version}_amd64-portable.tar.xz in that directory and extracts
#   to a single top-level AgentMux/ directory (`tar xf` needs xz-utils).
#   xz -9e: 129.7 MiB against gzip's 183.0 MiB on the 0.59.22 payload
#   (docs/specs/SPEC_LINUX_PACKAGES_XZ_2026_10_14.md).
#
# Prerequisites (one-time):
#   - Same build artifacts stage-linux-runtime.sh requires (dist/, target/release/).
#   - xz on PATH (xz-utils). No fpm, no appimagetool.

set -euo pipefail

REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$REPO_ROOT"

if ! command -v xz >/dev/null 2>&1; then
    echo "ERROR: xz not found on PATH — install xz-utils (apt install xz-utils)" >&2
    exit 1
fi

VERSION="$(node -p "require('./package.json').version")"
OUTDIR="${1:-$HOME/Desktop}"
STAGEDIR="$REPO_ROOT/build/AgentMux-portable"
# Same local-build-label convention as build-appimage-linux.sh — see that
# script's comment for the full rationale.
if [ -n "${AGENTMUX_BUILD_LABEL:-}" ]; then
    OUTPUT="$OUTDIR/AgentMux_${AGENTMUX_BUILD_LABEL}_amd64-portable.tar.xz"
else
    OUTPUT="$OUTDIR/AgentMux_${VERSION}_amd64-portable.tar.xz"
fi

echo "Building AgentMux v$VERSION portable tarball → $OUTPUT"

# --- 1. Stage the shared runtime under AgentMux/ (the archive's single
#        top-level directory, so extracting never scatters files into the
#        user's current directory). ---
rm -rf "$STAGEDIR"
mkdir -p "$STAGEDIR/AgentMux"
bash "$REPO_ROOT/scripts/stage-linux-runtime.sh" "$STAGEDIR/AgentMux"

# --- 2. Top-level launch script — no AppImage runtime, no install step,
#        no wrapper indirection through /usr/bin like the .deb's. Just exec
#        the launcher relative to wherever this got extracted.
#        LD_LIBRARY_PATH: agentmux-cef is built without RPATH (same as the
#        AppImage's — see scripts/linux-apprun.sh's identical comment), so
#        without this the launcher's exec fails to find libcef.so.
#        Codex P1, PR #3236. ---
cp "$REPO_ROOT/scripts/linux-tarball-launcher.sh" "$STAGEDIR/AgentMux/agentmux.sh"
chmod +x "$STAGEDIR/AgentMux/agentmux.sh"

# --- 2b. The app-menu entry's writer and what it reads (the AppImage has the same pair at its root): agentmux.sh calls it
#         on a start with no entry for this version, and install.sh right after unpacking. Without them the desktop's
#         launcher cannot list AgentMux and only the `agentmux` command works. ---
cp "$REPO_ROOT/scripts/install-linux-desktop.sh" "$STAGEDIR/AgentMux/install-linux-desktop.sh"
chmod +x "$STAGEDIR/AgentMux/install-linux-desktop.sh"
mkdir -p "$STAGEDIR/AgentMux/assets"
cp -R "$REPO_ROOT/assets/linux" "$STAGEDIR/AgentMux/assets/linux"

# --- 3. Archive ---
mkdir -p "$OUTDIR"
rm -f "$OUTPUT"
tar -cf - -C "$STAGEDIR" AgentMux | xz -9e -T0 -c > "$OUTPUT"

echo ""
echo "✓ Built portable tarball: $OUTPUT"
ls -lh "$OUTPUT"

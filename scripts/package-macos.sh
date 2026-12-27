#!/usr/bin/env bash
# Build AgentMux as a signed macOS .app + .dmg (Developer ID, hardened runtime).
#
# Usage:  bash scripts/package-macos.sh [--fresh] [--unsigned-app] [output-dir]   (output-dir defaults to ~/Desktop)
#
#   --fresh      No-op (accepted for back-compat). Every local build is now
#                already its own isolated data dir — see CHANNEL below — so
#                there is nothing left for --fresh to do.
#   --unsigned-app
#                Stop after the .app is assembled and stripped: build/AgentMux.app,
#                unsigned, no certificate, no keychain, no DMG. The release workflow
#                (build-macos.yml) builds this way in a job that holds no signing
#                credential; a later job that holds them signs it with
#                scripts/sign-macos-app.sh, notarizes and staples it
#                (scripts/notarize-macos.sh) and makes the DMG
#                (scripts/make-macos-dmg.sh), all taken from the workflow's own revision.
#   --only srv|host|helpers
#                Build one piece and stop, packed as <output-dir>/macos-<piece>.tar (paths relative to the repo root).
#                The release workflow builds the pieces on their own runners, side by side, and the assembling run
#                takes them back through PREBUILT_SRV, PREBUILT_HOST and PREBUILT_HELPERS (the tar's path each), which
#                skip that piece's build. Why: one runner has 7 GB and the srv link alone uses most of it, so the pieces
#                cannot share one (a run that built them side by side took twice as long). srv = the server;
#                host = the frontend, the CEF host, the launcher, agentmux-mcp and agentmux-bashwrap; helpers = the
#                remote helpers for the four SSH host platforms. Without these, the script builds everything itself.
#   output-dir   Where the DMG lands (default ~/Desktop).
#
# Self-contained orchestrator — runs the FULL build pipeline itself
# (build:frontend, build:backend, build:host, copy:schema, bundle) rather
# than relying on Taskfile `deps:`, so it can compute and export
# AGENTMUX_BUILD_CHANNEL_DEFAULT BEFORE any cargo invocation. Mirrors
# scripts/package.sh (Windows) and scripts/package-linux.sh — see
# docs/specs/SPEC_MACOS_DMG_PER_BUILD_CHANNEL_2026_08_24.md.
#
# What gets stamped:
#   - VERSION  : semver core from package.json, UNCHANGED. No bump, no git
#                mutation — the release version moves only via `task release`.
#   - LABEL    : <version>+g<sha>[.dirty].<stamp>.<pid> — semver build
#                metadata. Exported as AGENTMUX_BUILD_LABEL for local builds
#                only (the single-instance pipe key). Does NOT affect the DMG
#                filename (see below) — informational / pipe-key only.
#   - CHANNEL  : local-<slug>-<branch-hash>-<build-id> — the data-dir key.
#                PER-BUILD isolation, same scheme as Windows/Linux. Baked at
#                compile time via AGENTMUX_BUILD_CHANNEL_DEFAULT (see
#                crates/common/build.rs). Release DMGs use
#                RELEASE_CHANNEL=stable (task package:release:macos, and CI's
#                build-macos.yml).
#
# DMG filename stays version-only (AgentMux_<version>_arm64.dmg) for BOTH
# local and release builds — deliberately NOT label-suffixed like the
# Windows ZIP / Linux AppImage. It's the CHANNEL baked into the binary that
# makes each build its own running instance; the filename is just what a
# human drags into /Applications, and keeping it version-only preserves the
# existing Desktop keep-latest-by-version cleanup workflow. Two local builds
# of the same version now simply overwrite each other's DMG on disk, same as
# before this change.
#
# Release / CI path:
#   RELEASE_CHANNEL=stable AGENTMUX_STABLE_BUNDLE_ID=1 bash scripts/package-macos.sh [output-dir]
#   (task package:release:macos sets this automatically)
#
# Bundle layout. The host resolves everything RELATIVE TO ITS OWN BINARY
# (current_exe().parent()), so this needs ZERO Rust changes — it mirrors the
# Linux AppImage's "next to the binary" convention, mapped onto .app dirs:
#
#   AgentMux.app/Contents/
#     Info.plist
#     MacOS/
#       agentmux-launcher                     ← CFBundleExecutable: tiny binary
#                                                that paints the splash instantly,
#                                                then spawns + supervises srv + host
#       agentmux-cef                          ← host (spawned by the launcher;
#                                                re-execs for renderer/gpu helpers)
#       agentmux-srv-<VERSION>-darwin.arm64   ← backend (sidecar::resolve_backend_binary),
#                                                a symlink into Helpers/AgentMux Server.app
#       tools/bin/agentmux-{mcp,bashwrap}     ← agents' PATH; symlinks into Helpers/
#       frontend/                             ← bundled UI (resolve_frontend_base_url)
#     Helpers/
#       AgentMux Server.app, AgentMux MCP.app, AgentMux Shell Wrapper.app
#                                             ← srv, mcp, bashwrap: real files, so
#                                                Activity Monitor shows their icon
#     Frameworks/
#       Chromium Embedded Framework.framework ← cef-rs ../Frameworks/... lookup +
#                                                CefSettings framework_dir_path
#     Resources/
#       AgentMux.icns
#
# Signing/notarization: each Mach-O is signed inside-out with --options runtime
# (scripts/sign-macos-app.sh). Notarization (scripts/notarize-macos.sh) is
# ATTEMPTED via the `notarytool` keychain profile; if it fails (e.g. an expired
# Apple Developer agreement → HTTP 403) a local build still emits a SIGNED — but
# un-notarized — DMG and warns. Gatekeeper will then require a right-click→Open
# on first launch on other Macs until the build is notarized. The release workflow
# sets REQUIRE_NOTARIZATION=1 (in its own signing job), where that is a failure.
#   NOTARIZE=0            skip notarization entirely (signed-only)
#   NOTARIZE_APP=1        also notarize and staple the .app before the DMG is made,
#                         so the app inside the DMG carries its own ticket (the release
#                         does; a local build skips this extra submission by default)
#   REQUIRE_NOTARIZATION=1  a notarization Apple does not accept fails the build
#   NOTARY_PROFILE=name   keychain profile name (default: notarytool)
#   MACOS_SIGN_CERT="..." override the Developer ID cert name
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$REPO_ROOT"

# The tools the runner image has to provide (node and task come from the workflow's own setup steps).
. "$REPO_ROOT/scripts/need-tools.sh"
need_tools shasum tar ditto sips iconutil otool
preflight_done

FRESH=0
UNSIGNED_APP=0
ONLY=""
OUTDIR=""
while [ $# -gt 0 ]; do
    arg="$1"; shift
    case "$arg" in
        --fresh) FRESH=1 ;;
        --unsigned-app) UNSIGNED_APP=1 ;;
        --only)
            ONLY="${1:-}"; shift || true
            case "$ONLY" in srv|host|helpers) ;; *) echo "ERROR: --only takes srv, host or helpers" >&2; exit 1 ;; esac ;;
        --*) echo "ERROR: unknown flag $arg (supported: --fresh, --unsigned-app, --only srv|host|helpers)" >&2; exit 1 ;;
        *) OUTDIR="$arg" ;;
    esac
done
OUTDIR="${OUTDIR:-$HOME/Desktop}"

VERSION="$(node -p "require('./package.json').version")"
ARCH="arm64"   # Apple Silicon; cef-dll-sys resolves the aarch64 framework
BRANCH=$(git rev-parse --abbrev-ref HEAD 2>/dev/null || echo "nogit")
SHA=$(git rev-parse --short HEAD 2>/dev/null || echo "nosha")

DIRTY=""
if ! git diff --quiet 2>/dev/null || ! git diff --cached --quiet 2>/dev/null; then
    DIRTY=".dirty"
fi

STAMP=$(date -u +%Y%m%dT%H%M%S)
LABEL="${VERSION}+g${SHA}${DIRTY}.${STAMP}.$$"

# Channel = data-dir key. Same scheme as scripts/package.sh (Windows) and
# scripts/package-linux.sh — see those files' comments for the full
# rationale. macOS ships `shasum` (not GNU coreutils' `sha1sum`), so use
# `shasum -a 1` for the same SHA1 hashes with no Homebrew dependency.
BRANCH_HASH=$(printf '%s' "$BRANCH" | shasum -a 1 | cut -c1-6)
BRANCH_SLUG=$(printf '%s' "$BRANCH" | tr -c 'A-Za-z0-9._-' '-' | cut -c1-27)
BUILD_ID=$(printf '%s' "$LABEL" | shasum -a 1 | cut -c1-8)
CHANNEL="local-${BRANCH_SLUG}-${BRANCH_HASH}-${BUILD_ID}"

if [ -n "${RELEASE_CHANNEL:-}" ]; then
    if [ "$FRESH" -eq 1 ]; then
        echo "ERROR: --fresh and RELEASE_CHANNEL are mutually exclusive." \
             "A release DMG always uses a fixed channel ('$RELEASE_CHANNEL');" \
             "a fresh throwaway dir doesn't make sense for a distributed artifact." >&2
        exit 1
    fi
    CHANNEL="$RELEASE_CHANNEL"
fi

echo "─────────────────────── macos dmg build ───────────────────────"
echo "  version : $VERSION   (unchanged — no bump, no git mutation)"
echo "  label   : $LABEL"
echo "  channel : $CHANNEL"
if [ -n "${RELEASE_CHANNEL:-}" ]; then
    echo "  data    : RELEASE — channel override: $RELEASE_CHANNEL"
else
    echo "  data    : per-build — isolated dir (agents + auth carry over globally; pane layout + memories start fresh)"
fi
echo "──────────────────────────────────────────────────────────────"

# NOTE: per-build channels accumulate on disk (each build leaves a data dir +
# cef-cache). Cleanup needs the launcher's pipe-liveness signal to be safe —
# same reasoning as scripts/package.sh's identical note. Until then, prune
# ~/.agentmux/channels/local-* manually.

# Export BEFORE cargo builds — crates/common/build.rs reads this via
# option_env! and bakes it in; it declares rerun-if-env-changed so a changed
# channel actually forces a recompile instead of serving a stale cache.
export AGENTMUX_BUILD_CHANNEL_DEFAULT="$CHANNEL"
# Only export the label for local builds — release builds use CARGO_PKG_VERSION
# as the pipe key so same-version stable instances keep sharing it, as designed.
if [ -z "${RELEASE_CHANNEL:-}" ]; then
    export AGENTMUX_BUILD_LABEL="$LABEL"
fi

# One piece built by itself (--only), or taken back from the run that built it (PREBUILT_*): see the usage above.
pack() {  # <tar name> <repo-relative path>...
    local out="$OUTDIR/$1"; shift
    mkdir -p "$OUTDIR"
    tar -cf "$out" "$@"
    echo "==> packed $out ($(du -h "$out" | cut -f1))"
}
unpack() {  # <tar path>: restores the piece's files where the packaging below looks for them
    [ -f "$1" ] || { echo "❌ a prebuilt piece is missing: $1" >&2; exit 1; }
    tar -xf "$1"
    echo "==> unpacked $1"
}
# Thin LTO for the server and the host, in one piece or apart (scripts/release-lto.sh says why).
. "$REPO_ROOT/scripts/release-lto.sh"
# The server alone is compiled in 16 units, not the profile's one: with one, most of its build waits on a single core.
# It stays optimised for size. A value the caller sets wins. The release builds the server on a runner of its own; built
# in one piece with the host, the libraries they share are compiled a second time for it.
build_srv() {
    CARGO_PROFILE_RELEASE_CODEGEN_UNITS="${CARGO_PROFILE_RELEASE_CODEGEN_UNITS:-16}" \
        task build:backend
}
case "$ONLY" in
    srv)
        # A memory line about every 30 seconds while srv builds, so a slow link can be read against memory pressure.
        . "$REPO_ROOT/scripts/mem-sampler.sh"
        release_lto_begin
        mem_sampler_start
        build_srv
        mem_sampler_stop
        pack macos-srv.tar "dist/bin/agentmux-srv-${VERSION}-darwin.${ARCH}"
        exit 0 ;;
    host)
        task build:frontend
        release_lto_begin
        task build:host
        pack macos-host.tar dist/frontend dist/cef/agentmux-cef dist/cef/agentmux-launcher target/release/agentmux-mcp target/release/agentmux-bashwrap
        exit 0 ;;
    helpers)
        bash scripts/build-remote-helpers.sh dist/remote
        pack macos-helpers.tar dist/remote
        exit 0 ;;
esac

# Time each phase and print the table on exit (and into the job summary in CI).
. "$REPO_ROOT/scripts/phase-times.sh"
# A memory line about every 30 seconds while srv builds; stopped right after it, before anything is signed.
. "$REPO_ROOT/scripts/mem-sampler.sh"

if [ -n "${PREBUILT_HOST:-}" ]; then
    unpack "$PREBUILT_HOST"
    phase_done "frontend and host (prebuilt)"
else
    task build:frontend
    phase_done "frontend"
fi
release_lto_begin
if [ -n "${PREBUILT_SRV:-}" ]; then
    unpack "$PREBUILT_SRV"
    phase_done "srv (prebuilt)"
else
    mem_sampler_start
    build_srv
    mem_sampler_stop
    phase_done "srv (cargo build --release)"
fi
if [ -z "${PREBUILT_HOST:-}" ]; then
    task build:host
    phase_done "host"
fi
release_lto_end
task copy:schema
task bundle
phase_done "schema and CEF bundle"

APP="$REPO_ROOT/build/AgentMux.app"
DMG="$OUTDIR/AgentMux_${VERSION}_${ARCH}.dmg"
# Resolve the Developer ID cert from the keychain — never hardcode the signing
# identity (name + team id) in the public repo. Override with MACOS_SIGN_CERT.
# Credential/identity details live in the private agentmux-builder repo.
CERT=""
if [ "$UNSIGNED_APP" != "1" ]; then
    CERT="${MACOS_SIGN_CERT:-$(security find-identity -v -p codesigning 2>/dev/null \
            | awk -F'"' '/Developer ID Application/ {print $2; exit}')}"
    [ -n "$CERT" ] || { echo "❌ No 'Developer ID Application' identity in the keychain (and MACOS_SIGN_CERT unset)." >&2; exit 1; }
fi
ENTITLEMENTS="$REPO_ROOT/build/entitlements.mac.plist"
# Bundle id: ai.agentmux.<channel>.<version>
# Channel matches AGENTMUX_BUILD_CHANNEL_DEFAULT compiled into the binaries
# (crates/common/src/data_paths.rs), keeping OS identity and runtime channel
# in sync. Version suffix makes every release a distinct macOS app, so
# double-clicking any build works without needing `open -n`.
# Sanitize channel to the bundle-id charset [A-Za-z0-9.-]; VERSION (semver) is
# already clean.
# See docs/specs/SPEC_MACOS_LAUNCH_COHERENCE_2026_06_18.md.
CHANNEL_ID="$(printf '%s' "$CHANNEL" | tr -C 'A-Za-z0-9.-' '-' | tr '[:upper:]' '[:lower:]')"
BUNDLE_ID="ai.agentmux.${CHANNEL_ID}.${VERSION}"
# A fixed bundle id (no version) is what keeps macOS's privacy grants (Screen Recording, Accessibility, folders,
# notifications) and the Login Items registration across upgrades: they are keyed to the signed requirement, which
# names the id, so with a versioned id every release is a new app and asks again. Decided for the release channel
# (docs/specs/SPEC_START_WITH_OS_2026_09_25.md section 3.7): the release's build job sets AGENTMUX_STABLE_BUNDLE_ID=1
# and the app is `ai.agentmux.stable`, for every release. scripts/verify-app-identity-darwin.sh fails the build when a
# stable app comes out with a version in its id. Every other build keeps the per-version id above (a local build
# next to the installed app is a different app, so double-clicking it does not hand over to the installed one).
AGENTMUX_STABLE_BUNDLE_ID="${AGENTMUX_STABLE_BUNDLE_ID:-0}"
if [ "$AGENTMUX_STABLE_BUNDLE_ID" = "1" ]; then
    BUNDLE_ID="ai.agentmux.${CHANNEL_ID}"
fi
NOTARIZE="${NOTARIZE:-1}"
NOTARY_PROFILE="${NOTARY_PROFILE:-notarytool}"
SRV="dist/bin/agentmux-srv-${VERSION}-darwin.${ARCH}"

require() { [ -e "$1" ] || { echo "❌ missing required artifact: $1 — run the build steps first" >&2; exit 1; }; }
require dist/cef/agentmux-cef
require dist/cef/agentmux-launcher
require target/release/agentmux-mcp
require target/release/agentmux-bashwrap
require "$SRV"
require dist/frontend/index.html
# Licence texts the build writes (scripts/third-party-notices.mjs); every package
# must carry them.
require dist/frontend/licenses/THIRD_PARTY_NOTICES.txt
require dist/schema/settings.json
require "dist/Frameworks/Chromium Embedded Framework.framework"
[ -f "$ENTITLEMENTS" ] || { echo "❌ missing entitlements: $ENTITLEMENTS" >&2; exit 1; }

# ── Hard BeginWindowDrag-patch gate ───────────────────────────────────────────
# Release builds MUST ship the patched CEF framework (agentmuxai/cef fork) — the
# upstream cef-dll-sys framework lacks CefWindow::BeginWindowDrag(), so native
# window drag / floating-pane resize silently no-ops. This is the macOS analogue
# of the Linux gate in build-appimage-linux.sh. It runs on dist/Frameworks/ —
# UNSTRIPPED at this point; the strip (which removes the local patch symbol) runs
# later, inside the assembled .app. Escape hatch: AGENTMUX_SKIP_CEF_PATCH_CHECK=1
# for a deliberate upstream-CEF package (e.g. local smoke test without the patch).
if [ "${AGENTMUX_SKIP_CEF_PATCH_CHECK:-0}" = "1" ]; then
    echo "⚠️  AGENTMUX_SKIP_CEF_PATCH_CHECK=1 — skipping the BeginWindowDrag patch gate" >&2
else
    if ! bash scripts/verify-cef-framework-darwin.sh "dist/Frameworks/Chromium Embedded Framework.framework"; then
        echo "❌ CEF framework patch gate failed — refusing to package an unpatched/unverifiable" >&2
        echo "   framework. Point AGENTMUX_CEF_RUNTIME_DIR_DARWIN at the patched framework and" >&2
        echo "   re-run task bundle:darwin, or set AGENTMUX_SKIP_CEF_PATCH_CHECK=1 to override." >&2
        echo "   See docs/specs/SPEC_PATCHED_MACOS_CEF_FRAMEWORK_RELEASE_2026_06_29.md." >&2
        exit 1
    fi
fi

# The plists name the oldest macOS the bundled Chromium runs on, read from its binary.
FW_BINARY="Chromium Embedded Framework.framework/Chromium Embedded Framework"
MIN_SYSTEM="$(bash scripts/macos-min-system.sh "dist/Frameworks/$FW_BINARY")"

echo "==> Assembling AgentMux.app v$VERSION ($ARCH), macOS $MIN_SYSTEM or newer"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Frameworks" "$APP/Contents/Resources"

cp dist/cef/agentmux-cef "$APP/Contents/MacOS/agentmux-cef"

# srv, agentmux-mcp and agentmux-bashwrap each run from a nested helper app in
# Contents/Helpers/, so Activity Monitor shows them with the AgentMux icon
# instead of a bare file name and a generic one. Each keeps its file name
# inside the app (Tower matches "agentmux-srv"; agents' hooks run
# "agentmux-bashwrap" by name). The old locations become relative symlinks:
# srv and the agents still start them there, so each one's current_exe() —
# and everything it resolves next to itself (tools/bin, remote helpers,
# frontend) — is unchanged, while the kernel, and with it Activity Monitor,
# sees the real file inside the app. See
# docs/reports/REPORT_PROCESS_ICONS_NAMES_AND_LABELS_2026_10_10.md §8.1.
# srv's app keeps the fixed identifier ai.agentmux.srv (see its codesign step).
tool_app() {  # <app name> <bundle id> <executable> → prints the app's MacOS dir
    local ta="$APP/Contents/Helpers/$1.app"
    mkdir -p "$ta/Contents/MacOS" "$ta/Contents/Resources"
    cat > "$ta/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key><string>$1</string>
    <key>CFBundleDisplayName</key><string>$1</string>
    <key>CFBundleExecutable</key><string>$3</string>
    <key>CFBundleIconFile</key><string>AgentMux</string>
    <key>CFBundleIdentifier</key><string>$2</string>
    <key>CFBundleVersion</key><string>${VERSION}</string>
    <key>CFBundleShortVersionString</key><string>${VERSION}</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
    <key>LSMinimumSystemVersion</key><string>${MIN_SYSTEM}</string>
    <key>LSUIElement</key><true/>
</dict>
</plist>
PLIST
    echo "$ta/Contents/MacOS"
}
SRV_APP_BIN="$(tool_app "AgentMux Server" ai.agentmux.srv agentmux-srv)"
MCP_APP_BIN="$(tool_app "AgentMux MCP" ai.agentmux.mcp agentmux-mcp)"
BASHWRAP_APP_BIN="$(tool_app "AgentMux Shell Wrapper" ai.agentmux.bashwrap agentmux-bashwrap)"
TOOL_APPS=("$APP/Contents/Helpers/AgentMux Server.app" "$APP/Contents/Helpers/AgentMux MCP.app" \
           "$APP/Contents/Helpers/AgentMux Shell Wrapper.app")
cp "$SRV" "$SRV_APP_BIN/agentmux-srv"
ln -s "../Helpers/AgentMux Server.app/Contents/MacOS/agentmux-srv" "$APP/Contents/MacOS/$(basename "$SRV")"

# The LAUNCHER is the bundle entry point (CFBundleExecutable below): a tiny,
# fast binary that paints the native splash INSTANTLY — before the multi-second
# CEF host load — then spawns + supervises srv and the host (run_unix). The host
# stays a sibling under MacOS/, so its current_exe()-relative resolution of
# frontend/srv/../Frameworks and its Dock tile are byte-identical to the
# host-as-entry-point build. The launcher runs as an accessory (no Dock tile of
# its own); the host sets the regular policy and owns the one tile.
cp dist/cef/agentmux-launcher "$APP/Contents/MacOS/agentmux-launcher"

# Bundled tools — agentmux-srv adds <exe_dir>/tools/bin to Claude's PATH.
# On macOS, exe_dir = Contents/MacOS, so tools land at Contents/MacOS/tools/bin/.
# Each is a symlink into its helper app (above).
mkdir -p "$APP/Contents/MacOS/tools/bin"
cp target/release/agentmux-mcp "$MCP_APP_BIN/agentmux-mcp"
ln -s "../../../Helpers/AgentMux MCP.app/Contents/MacOS/agentmux-mcp" "$APP/Contents/MacOS/tools/bin/agentmux-mcp"
# Streaming bash wrapper — every agent's PreToolUse/PreCompact hooks run
# "agentmux-bashwrap ..." by bare name (agent_config.rs). Without it here the
# hook fails with command-not-found, Claude treats that as a non-blocking hook
# error, and every Bash call silently runs unwrapped: no streamed output, no
# idle-timeout guard, no background-task pid or exit reporting. Windows has
# always shipped it (package-portable.sh); scripts/check-bundled-tools.sh fails
# CI if a packager drops either tool again.
cp target/release/agentmux-bashwrap "$BASHWRAP_APP_BIN/agentmux-bashwrap"
ln -s "../../../Helpers/AgentMux Shell Wrapper.app/Contents/MacOS/agentmux-bashwrap" "$APP/Contents/MacOS/tools/bin/agentmux-bashwrap"

# Remote helpers — agentmux-remote for every SSH host platform, since any
# AgentMux may connect to any host; srv uploads the matching one to a host for
# file browsing and durable sessions (spec
# SPEC_REMOTE_TERMINALS_AND_DURABLE_SESSIONS_2026_10_02.md §9.1). The two macOS
# builds are Mach-O code, so they go under Contents/MacOS (signed below, like the
# other tools). The two Linux builds are not code to macOS, and a non-code file
# under Contents/MacOS breaks the seal (see the frontend note below), so they go
# under Contents/Resources/remote, where they are sealed as resources. srv looks
# in both (helper_install::packaged_paths).
if [ -n "${PREBUILT_HELPERS:-}" ]; then
    unpack "$PREBUILT_HELPERS"
    # What the building script checks at its end, here again on this machine: all four present, the right format, this
    # commit's version and protocol, and the Intel one run under Rosetta (the job that built them has no Rosetta).
    bash scripts/check-remote-helpers.sh dist/remote
else
    bash scripts/build-remote-helpers.sh dist/remote
fi
if [ -d dist/remote ]; then
    for d in dist/remote/*/; do
        t="$(basename "$d")"
        case "$t" in
            *-apple-darwin) dest="$APP/Contents/MacOS/tools/remote/$t" ;;
            *) dest="$APP/Contents/Resources/remote/$t" ;;
        esac
        mkdir -p "$dest"
        cp "$d/agentmux-remote" "$dest/agentmux-remote"
    done
fi

# Frontend is a tree of resource files (HTML/CSS/fonts), NOT code. codesign
# only allows executables under Contents/MacOS/ — a resource dir there breaks
# the bundle seal ("In subcomponent: …/frontend/…css"). So the real files live
# in Contents/Resources/frontend (sealed automatically as bundle resources),
# and a relative symlink at Contents/MacOS/frontend keeps the host's
# `current_exe().parent()/frontend` lookup working with no Rust change.
cp -R dist/frontend "$APP/Contents/Resources/frontend"
ln -s "../Resources/frontend" "$APP/Contents/MacOS/frontend"

# Strip .js.map source maps for release DMGs (~28 MB saved). Matches the
# STRIP_MAPS logic in scripts/package.sh (#1226) and, since #3355, Linux's
# scripts/stage-linux-runtime.sh: default KEEP, release opts in explicitly
# via `task package:release:macos` (Taskfile.yml). This used to default to
# 1 here — the opposite of every other platform, and of
# docs/specs/SPEC_PORTABLE_SOURCE_MAPS_2026_06_01.md's "`task package` (local
# portable) — maps included" — so a local `task package:macos` build always
# shipped without maps, silencing frontend/log/source-map-resolver.ts (a
# packaged crash reports as `index-<hash>.js (190)` plus a 404 for the map).
if [ "${STRIP_MAPS:-0}" = "1" ]; then
    # The maps leave the app but not the release: they are packed into one archive beside the DMG
    # (AgentMux_<version>_macos-frontend-maps.tar.xz, as Windows does), which decodes a stack from an installed
    # build (`node scripts/source-maps.mjs resolve`). The pack checks every map first and fails the build if one
    # is missing, so the app never loses maps that the release does not hold.
    mkdir -p "$OUTDIR"
    bash scripts/pack-frontend-maps.sh macos "$VERSION" "$OUTDIR" "$APP/Contents/Resources/frontend"
    find "$APP/Contents/Resources/frontend" -name "*.map" -delete
    echo "  stripped .map files from frontend"
fi

# Schema files (JSON) — srv resolves these from AGENTMUX_APP_PATH/schema
# which is Contents/MacOS/ (the host exe's parent directory). Resource files
# cannot live under Contents/MacOS/ without breaking the bundle seal, so
# place them in Resources/schema and symlink like frontend.
cp -R dist/schema "$APP/Contents/Resources/schema"
ln -s "../Resources/schema" "$APP/Contents/MacOS/schema"

# GL libs (libvk_swiftshader, libvulkan, libcef_sandbox): the CEF framework carries its own copies in
# Libraries (Versions/A/Libraries in a versioned framework; a flat cef-dll-sys one has no Versions/), and that is where Chromium loads them from, with hardware GL and with the software fallback
# alike (measured on a packaged build: lsof on the GPU process names only the framework's copy, and the same run with
# the copies next to the host exe and in the two GL helpers removed starts the GPU process, the renderers and a second
# pane, with Metal and with --disable-gpu). Copies in Contents/MacOS and in the helper apps were never loaded and cost
# about 48 MB. Every lib dist/cef holds must be in the framework, or this build fails: a lib that is only in dist/cef
# would otherwise be dropped without a word.
shopt -s nullglob
for f in dist/cef/*.dylib; do
    [ -f "dist/Frameworks/Chromium Embedded Framework.framework/Libraries/$(basename "$f")" ] \
        || { echo "ERROR: $(basename "$f") is in dist/cef but not in the CEF framework's Libraries; the app would lose it" >&2; exit 1; }
done
shopt -u nullglob

# CEF framework — ditto preserves the Versions/Current symlink chain the loader follows.
ditto "dist/Frameworks/Chromium Embedded Framework.framework" \
      "$APP/Contents/Frameworks/Chromium Embedded Framework.framework"

# CEF Helper app — on macOS, Chromium launches renderer/GPU/utility subprocesses from a helper app, a copy of the host
# binary (which handles --type subprocess mode) with its own bundle id + LSUIElement, so the macOS process model
# accepts it instead of re-execing the main bundle. The host points CEF at "AgentMux Helper" with
# browser_subprocess_path (resolve_browser_subprocess_path in crates/cef/src/lib.rs), and that is the only helper that
# runs: on a packaged build (CEF 148, this framework) every renderer, the GPU process and the network, storage and audio
# processes all ran from "AgentMux Helper.app", on a clone with only that helper, with hardware GL and with --disable-gpu
# (software GL), and in a second pane. The four per-type apps this script used to add (GPU, Plugin, Renderer, Alloy) were
# never started, and each was a 9.5 MB copy of the host binary. If a framework update ever starts spawning them again,
# add the names back here (the signing script signs whatever Contents/Frameworks/*Helper*.app holds).
# Alerts (Chromium's native notification service) is intentionally excluded.
# AgentMux never uses OS notifications; including the helper triggers macOS to
# show a "Notifications may include alerts…" permission prompt on first launch
# of every new version (dual-bundle registration — main app + Alerts helper each
# prompt independently). With --disable-notifications in on_before_command_line_
# processing (crates/cef/src/app.rs) CEF never spawns the Alerts helper, so
# omitting it from the bundle is safe and eliminates both prompts permanently.
# See docs/retro/retro-macos-notification-double-prompt-regression-2026-06-22.md
HELPER_NAMES=("AgentMux Helper")
HELPER_IDS=("helper")
HELPER_APPS=()
shopt -s nullglob
for i in "${!HELPER_NAMES[@]}"; do
    hn="${HELPER_NAMES[$i]}"
    ha="$APP/Contents/Frameworks/${hn}.app"
    mkdir -p "$ha/Contents/MacOS"
    cp dist/cef/agentmux-cef "$ha/Contents/MacOS/${hn}"
    cat > "$ha/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key><string>${hn}</string>
    <key>CFBundleDisplayName</key><string>${hn}</string>
    <key>CFBundleExecutable</key><string>${hn}</string>
    <key>CFBundleIconFile</key><string>AgentMux</string>
    <key>CFBundleIdentifier</key><string>${BUNDLE_ID}.${HELPER_IDS[$i]}</string>
    <key>CFBundleVersion</key><string>${VERSION}</string>
    <key>CFBundleShortVersionString</key><string>${VERSION}</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
    <key>LSMinimumSystemVersion</key><string>${MIN_SYSTEM}</string>
    <key>LSUIElement</key><true/>
    <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST
    HELPER_APPS+=("$ha")
done
shopt -u nullglob

# Icon: build AgentMux.icns from the 1024px macOS icon: the flat AgentMux blocks on Apple's rounded template
# tile (drawn by scripts/gen-app-icons.mjs from assets/icon/agentmux-tile.svg; a bare icon is plated by macOS 26).
echo "==> Generating AgentMux.icns"
SRC_PNG="assets/macos/agentmux-1024.png"
require "$SRC_PNG"
ICONSET="$(mktemp -d)/AgentMux.iconset"; mkdir -p "$ICONSET"
for s in 16 32 64 128 256 512; do
  sips -z "$s" "$s" "$SRC_PNG" --out "$ICONSET/icon_${s}x${s}.png" >/dev/null
  d=$((s * 2)); sips -z "$d" "$d" "$SRC_PNG" --out "$ICONSET/icon_${s}x${s}@2x.png" >/dev/null
done
iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/AgentMux.icns"
# The CEF helper apps get the same icon (their Info.plist names it above), so
# Activity Monitor shows "AgentMux Helper (GPU)" etc. with the AgentMux icon
# instead of a generic app icon. Copied before signing, so it is sealed with
# the bundle (docs/reports/REPORT_PROCESS_ICONS_NAMES_AND_LABELS_2026_10_10.md).
for ha in "${HELPER_APPS[@]}" "${TOOL_APPS[@]}"; do
    mkdir -p "$ha/Contents/Resources"
    cp "$APP/Contents/Resources/AgentMux.icns" "$ha/Contents/Resources/AgentMux.icns"
done
# Info.plist
cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key><string>AgentMux</string>
    <key>CFBundleDisplayName</key><string>AgentMux</string>
    <key>CFBundleExecutable</key><string>agentmux-launcher</string>
    <key>CFBundleIdentifier</key><string>${BUNDLE_ID}</string>
    <key>CFBundleVersion</key><string>${VERSION}</string>
    <key>CFBundleShortVersionString</key><string>${VERSION}</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleIconFile</key><string>AgentMux</string>
    <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
    <key>LSMinimumSystemVersion</key><string>${MIN_SYSTEM}</string>
    <key>NSHighResolutionCapable</key><true/>
    <key>NSPrincipalClass</key><string>NSApplication</string>
    <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
    <!-- Launcher is a UIElement: it shows the splash, then CEF takes over as the
         sole Foreground app (Dock tile, menu bar). Without this, macOS 26 Tahoe
         ignores the runtime setActivationPolicy(.accessory) call in splash_mac.rs
         and the launcher retains its own Dock slot alongside CEF's, producing two
         icons. LSUIElement=true prevents the OS from ever registering the launcher
         as Foreground, eliminating the duplicate. See BUG_MACOS26_DUAL_DOCK_ICON. -->
    <key>LSUIElement</key><true/>
    <!-- agentmux:// links open in AgentMux (docs/specs/SPEC_DEEP_LINKS_ONE_FRAMEWORK_2026_11_20.md R18). macOS hands
         a link to the launcher (CFBundleExecutable) by an Apple Event, which its delegate takes
         (crates/launcher/src/splash_mac.rs, application:openURLs). -->
    <key>CFBundleURLTypes</key>
    <array>
        <dict>
            <key>CFBundleURLName</key><string>${BUNDLE_ID}.link</string>
            <key>CFBundleURLSchemes</key><array><string>agentmux</string></array>
        </dict>
    </array>
    <!-- Opt-in capability prompts. These usage strings are shown ONLY if/when
         the user turns the feature on — neither resource is touched at launch:
         the microphone (a pane-header mic button, Web Speech API) and local
         network / mDNS (the "LAN discovery" switch in the status bar, default
         off). So neither prompts until the user enables it. -->
    <key>NSMicrophoneUsageDescription</key><string>AgentMux uses the microphone only when you turn on voice input from a pane's microphone button, to transcribe what you say into that pane.</string>
    <key>NSLocalNetworkUsageDescription</key><string>AgentMux uses your local network only when you turn on "LAN discovery" in the status bar, to find other AgentMux instances on your network.</string>
    <key>NSBonjourServices</key>
    <array>
        <string>_agentmux._tcp</string>
    </array>
    <!-- Files & Folders (TCC). macOS asks the first time AgentMux reads one of
         these places: when the user opens it in a Files pane or Editor pane, or an
         agent they started works there. Nothing reads them at launch
         (SPEC_FILE_BROWSER_PANE_2026_10_01.md §9.1.4 item 6, §9.1.5). -->
    <key>NSDesktopFolderUsageDescription</key><string>AgentMux reads your Desktop folder only when you open it in a Files pane or Editor pane, or an agent you started works there.</string>
    <key>NSDocumentsFolderUsageDescription</key><string>AgentMux reads your Documents folder only when you open it in a Files pane or Editor pane, or an agent you started works there.</string>
    <key>NSDownloadsFolderUsageDescription</key><string>AgentMux reads your Downloads folder only when you open it in a Files pane or Editor pane, or an agent you started works there.</string>
    <key>NSRemovableVolumesUsageDescription</key><string>AgentMux reads a removable drive only when you open it in a Files pane or Editor pane, or an agent you started works there.</string>
    <key>NSNetworkVolumesUsageDescription</key><string>AgentMux reads a network drive only when you open it in a Files pane or Editor pane, or an agent you started works there.</string>
</dict>
</plist>
PLIST

# Start at login, as a Login Items entry: a login agent the launcher registers with SMAppService
# (crates/launcher/src/autostart/login_item.rs). Only a bundle with a stable id ships it: the launcher
# registers it when the file is there and otherwise keeps writing the LaunchAgent plist of earlier builds.
# The job is the launcher's --login-start shim (BundleProgram must be a signed Mach-O in the bundle): it opens
# the app through LaunchServices in background mode unless it already runs, then exits.
# Only a Developer-ID-signed bundle ships it: the system ties the registration to the app's code requirement, which for
# an ad-hoc signature is the build's own hash, so after an in-place upgrade launchd refuses to start the job (a
# "launch constraint violation" with no message to the person). A build that no job will sign with a Developer ID keeps
# the LaunchAgent plist. With --unsigned-app the release job signs the bundle afterwards, so that counts as signed.
if [ "$AGENTMUX_STABLE_BUNDLE_ID" = "1" ] && { [ -n "$CERT" ] || [ "$UNSIGNED_APP" = "1" ]; }; then
    LOGIN_AGENT_DIR="$APP/Contents/Library/LaunchAgents"
    mkdir -p "$LOGIN_AGENT_DIR"
    cat > "$LOGIN_AGENT_DIR/${BUNDLE_ID}.login.plist" <<LOGINPLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key><string>${BUNDLE_ID}.login</string>
    <key>BundleProgram</key><string>Contents/MacOS/agentmux-launcher</string>
    <key>ProgramArguments</key>
    <array>
        <string>agentmux-launcher</string>
        <string>--login-start</string>
    </array>
    <key>RunAtLoad</key><true/>
    <key>KeepAlive</key><false/>
    <key>ProcessType</key><string>Interactive</string>
</dict>
</plist>
LOGINPLIST
fi

# Every app inside says at least the framework's minimum, or the build fails.
bash scripts/macos-min-system.sh --check "$APP/Contents/Frameworks/$FW_BINARY" "$APP"

FW="$APP/Contents/Frameworks/Chromium Embedded Framework.framework"

# Strip debug/local symbols from every Mach-O BEFORE signing (a from-source
# CEF build with symbol_level=1 leaves ~240MB of symbols in libcef alone).
# `strip -S -x` removes debug info + local symbols while keeping the exported
# (global) symbols that cef-rs's loader needs. Halves the framework; the GL
# dylibs and the host/helper copies shrink too. Must run before codesign (it
# would otherwise invalidate the signature).
echo "==> Stripping symbols (lean build)"
strip -S -x "$FW/Versions/A/Chromium Embedded Framework" 2>/dev/null || true
shopt -s nullglob
for dy in "$FW/Versions/A/Libraries/"*.dylib \
          "$APP/Contents/MacOS/agentmux-cef" \
          "$APP/Contents/MacOS/agentmux-launcher" \
          "$APP/Contents/Frameworks/"*Helper*.app/Contents/MacOS/"AgentMux Helper"*; do
    strip -S -x "$dy" 2>/dev/null || true
done
shopt -u nullglob
# Trim non-English locales (~52MB of locale.pak across ~200 languages). These
# are only Chromium's built-in UI strings (context menus, etc.) — AgentMux's UI
# is its own bundled frontend. Chromium falls back to en for any locale whose
# .pak is absent, so keeping en* is safe and standard for size-conscious builds.
LOCDIR="$FW/Versions/A/Resources"
for lp in "$LOCDIR"/*.lproj; do
    case "$(basename "$lp")" in
        en.lproj|en_*.lproj|en-*.lproj) ;;
        *) rm -rf "$lp" ;;
    esac
done
echo "  framework now: $(du -sh "$FW" 2>/dev/null | awk '{print $1}')  (locales trimmed to en*)"

# The stable channel's id carries no version, and its Login Items agent is in the bundle: a stable app that comes out
# otherwise would send every person back to granting again at the next upgrade. The signing step checks the signed
# requirement as well (scripts/sign-macos-app.sh).
echo "==> Checking the app's bundle id"
bash "$REPO_ROOT/scripts/verify-app-identity-darwin.sh" "$APP" \
    || { echo "❌ the stable app's bundle id is not the fixed one; not packaging. Set AGENTMUX_STABLE_BUNDLE_ID=1." >&2; exit 1; }

if [ "$UNSIGNED_APP" = "1" ]; then
    # The release workflow stops here: the assembled, stripped, UNSIGNED app is handed to the job that holds the
    # signing credentials. Nothing below runs, and nothing above needed a certificate or a keychain.
    phase_done "assemble (unsigned)"
    echo "✓ Built UNSIGNED app: $APP"
    exit 0
fi

# Signing: inside-out, then verified (including srv's identity) — scripts/sign-macos-app.sh, the same script the
# release workflow runs in its signing job.
bash "$REPO_ROOT/scripts/sign-macos-app.sh" "$APP" "$ENTITLEMENTS" "$CERT"
phase_done "assemble and sign"

mkdir -p "$OUTDIR"
NOTARY_STATUS=0
if [ "$NOTARIZE" = "1" ] && [ "${NOTARIZE_APP:-0}" = "1" ]; then
    # The app first, so the DMG is made from an app that carries its own ticket.
    NOTARY_PROFILE="$NOTARY_PROFILE" bash "$REPO_ROOT/scripts/notarize-macos.sh" app "$APP" || NOTARY_STATUS=$?
    if [ "$NOTARY_STATUS" -ne 0 ] && [ "${REQUIRE_NOTARIZATION:-0}" = "1" ]; then
        echo "❌ the app was not notarized and stapled (status $NOTARY_STATUS): not making the DMG" >&2
        exit 1
    fi
    NOTARY_STATUS=0
fi

bash "$REPO_ROOT/scripts/make-macos-dmg.sh" "$APP" "$DMG"
codesign --force --timestamp --sign "$CERT" "$DMG"
phase_done "DMG"

NOTARIZED=0
if [ "$NOTARIZE" = "1" ]; then
    NOTARY_PROFILE="$NOTARY_PROFILE" bash "$REPO_ROOT/scripts/notarize-macos.sh" dmg "$DMG" || NOTARY_STATUS=$?
    if [ "$NOTARY_STATUS" -eq 0 ]; then
        NOTARIZED=1
    elif [ "${REQUIRE_NOTARIZATION:-0}" = "1" ]; then
        echo "❌ the DMG was not notarized and stapled (status $NOTARY_STATUS): not emitting a signed-only DMG" >&2
        exit 1
    else
        echo "⚠ Notarization not completed — emitting a SIGNED-ONLY DMG."
    fi
else
    echo "==> Skipping notarization (NOTARIZE=0)"
fi
phase_done "notarize"

echo ""
if [ "$NOTARIZED" = "1" ]; then
    echo "✓ Built SIGNED + NOTARIZED DMG: $DMG"
else
    echo "✓ Built SIGNED (not notarized) DMG: $DMG"
fi
codesign -dv --verbose=2 "$DMG" 2>&1 | grep -E "Authority=|TeamIdentifier=" | head -3 || true
ls -lh "$DMG"

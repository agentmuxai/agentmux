#!/usr/bin/env bash
# Browser watch and eval against the browser engine AgentMux ships: that a reading script can't change or send anything, that
# cookies, stored values and secret fields stay out of its answer, and that a watch names the line and leaves nothing behind
# (docs/specs/SPEC_BROWSER_PANE_SCRIPTS_TO_DEBUG_A_PAGE_2026_12_26.md §10, crates/cef/src/look_check). ci-pr.yml's `browser-look`
# job runs it on every change of the CEF runtime or of that code, and blocks the merge when a line fails.
#
#   scripts/browser-look-check.sh                build the check and run it (Linux: the pinned runtime; macOS: AGENTMUX_CEF_RUNTIME_DIR_DARWIN)
#   scripts/browser-look-check.sh --build-only   build it and put it in its place, and don't run it
#
# It opens no window. A run takes a minute or two after the build.
set -euo pipefail
cd "$(dirname "$0")/.."

cargo build -p agentmux-cef --features look-check --example look_check
exe="${CARGO_TARGET_DIR:-target}/debug/examples/look_check"

case "$(uname -s)" in
Linux)
    AGENTMUX_LOOK_CHECK_CEF="$(bash scripts/resolve-cef-runtime.sh)"
    export AGENTMUX_LOOK_CHECK_CEF
    export LD_LIBRARY_PATH="$AGENTMUX_LOOK_CHECK_CEF${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
    ;;
Darwin)
    AGENTMUX_LOOK_CHECK_CEF="$(bash scripts/resolve-cef-runtime-darwin.sh)"
    export AGENTMUX_LOOK_CHECK_CEF
    # An app bundle's layout: the program, which is its own helper too, looks for the framework in ../Frameworks.
    app="${CARGO_TARGET_DIR:-target}/look-check"
    mkdir -p "$app/MacOS"
    # A new file each time: macOS ends a program whose file was written over since it last ran.
    rm -f "$app/MacOS/look_check"
    cp "$exe" "$app/MacOS/look_check"
    ln -sfn "$AGENTMUX_LOOK_CHECK_CEF" "$app/Frameworks"
    exe="$app/MacOS/look_check"
    ;;
*)
    echo "browser-look-check: runs on Linux and macOS" >&2
    exit 1
    ;;
esac
echo "browser-look-check: with the CEF runtime in $AGENTMUX_LOOK_CHECK_CEF"
if [ "${1:-}" = "--build-only" ]; then
    echo "browser-look-check: built, not run: $exe"
    exit 0
fi
exec "$exe"

#!/usr/bin/env bash
# Preflight for a packaging script, sourced by it (scripts/package-portable.sh and the others):
#
#   . "$REPO_ROOT/scripts/need-tools.sh"
#   need_tools node curl sha256sum          # each one must be on PATH
#   need_one_of unzip 7z powershell         # at least one
#   preflight_done                          # with PACKAGING_PREFLIGHT=1: stop here, success
#
# A hosted runner image changes under the release: 0.60.67 died 90 minutes into the Windows build on
# "unzip: command not found" because the image had dropped unzip. The check names every missing tool at the
# top of the script, with the runner image it ran on, instead of the first one the build happens to reach.
# `preflight_done` lets the scheduled preflight (.github/workflows/packaging-preflight.yml) run the check of
# every packaging script on every OS without building anything.

# The runner image, as the hosted runners say it (ImageOS / ImageVersion), else the OS name.
need_tools_where() {
    if [ -n "${ImageVersion:-}" ]; then
        echo "runner image ${ImageOS:-unknown} ${ImageVersion}"
    else
        echo "this machine (${RUNNER_OS:-$(uname -s 2>/dev/null || echo unknown)}, not a hosted runner image)"
    fi
}

need_tools_fail() {
    local script="${PHASE_NAME:-${0##*/}}"
    if [ -n "${GITHUB_ACTIONS:-}" ]; then
        echo "::error title=${script} cannot run here::$1"
    else
        echo "ERROR: ${script}: $1" >&2
    fi
    exit 1
}

# need_tools tool...: every tool must be on PATH. All the missing ones are named in one message.
need_tools() {
    local missing=() tool
    for tool in "$@"; do
        command -v "$tool" > /dev/null 2>&1 || missing+=("$tool")
    done
    if [ "${#missing[@]}" -gt 0 ]; then
        need_tools_fail "missing on PATH: ${missing[*]} ($(need_tools_where)). A hosted runner image can drop a tool between releases: install it in the workflow, or use another tool the script can fall back to."
    fi
}

# need_one_of tool...: at least one must be on PATH (the script has a fallback for each).
need_one_of() {
    local tool
    for tool in "$@"; do
        command -v "$tool" > /dev/null 2>&1 && return 0
    done
    need_tools_fail "none of these is on PATH: $* ($(need_tools_where)). The script needs one of them."
}

# preflight_done: with PACKAGING_PREFLIGHT=1 the script has only been asked whether it could run here.
preflight_done() {
    if [ "${PACKAGING_PREFLIGHT:-}" = 1 ]; then
        echo "preflight ok: ${PHASE_NAME:-${0##*/}} has its tools ($(need_tools_where))"
        exit 0
    fi
}

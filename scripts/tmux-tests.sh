#!/usr/bin/env bash
# Copyright 2026, AgentMux Corp.
# SPDX-License-Identifier: Apache-2.0
#
# Run the tmux test harness: the scripted sessions and control-mode clients of
# crates/tmux-testkit, against the tmux on this machine.
#
#   scripts/tmux-tests.sh
#
# The harness needs tmux 3.2 or newer for control mode (SPEC_TMUX_SUPPORT_2026_12_05.md §3.3,
# §12.1). A missing tmux FAILS here under CI and skips visibly on a developer machine; the tests
# themselves decide that (`require_tmux!`), and this script says it first so the reason is not
# buried in a captured test log.
#
# The harness's own tests run by default. A part whose tests live in another package adds it here:
#   AGENTMUX_TMUX_TEST_PACKAGES="agentmux-srv-core" \
#   AGENTMUX_TMUX_TEST_FILTER='test(/^backend::tmux/)' scripts/tmux-tests.sh
# (the filter is a cargo-nextest filter expression and is not applied by the `cargo test` fallback).
#
# On Windows the crate's own tests run, but the real-tmux ones are Unix-only: run this in WSL, or
# on Linux or macOS, to exercise tmux. AGENTMUX_TMUX_BIN names an unusual binary.
set -euo pipefail
cd "$(dirname "$0")/.."

bin="${AGENTMUX_TMUX_BIN:-tmux}"
if [ -x "$bin" ] || command -v "$bin" >/dev/null 2>&1; then
    have_tmux=1
else
    have_tmux=0
fi

version=""
if [ "$have_tmux" = 1 ]; then
    raw="$("$bin" -V 2>/dev/null || true)"
    version="${raw#tmux }"
fi

if [ "$have_tmux" = 1 ]; then
    printf 'tmux: %s (%s), harness floor 3.2\n' "$version" "$bin"
elif [ -n "${CI:-}" ]; then
    echo "::error::tmux is not installed; the harness needs tmux 3.2 or newer (SPEC_TMUX_SUPPORT_2026_12_05.md §12.1)"
    exit 1
else
    printf 'tmux: not found; the real-tmux tests will skip. Install tmux 3.2+ or run this on Linux/macOS.\n'
fi

# A runner with an older tmux than control mode needs cannot test the harness, so say so rather
# than let every control-mode test skip.
if [ "$have_tmux" = 1 ] && [ -n "${CI:-}" ]; then
    major="${version%%.*}"
    rest="${version#*.}"
    minor="${rest%%[!0-9]*}"
    read_number=1
    case "$major" in '' | *[!0-9]*) read_number=0 ;; esac
    case "$minor" in '' | *[!0-9]*) read_number=0 ;; esac
    if [ "$read_number" = 0 ]; then
        echo "::error::cannot read a tmux version from '${version}'; the harness needs 3.2 or newer"
        exit 1
    fi
    if [ "$major" -lt 3 ] || { [ "$major" -eq 3 ] && [ "$minor" -lt 2 ]; }; then
        echo "::error::tmux ${version} is older than 3.2, which control mode needs"
        exit 1
    fi
fi

# The package the harness's own tests live in, plus any a part adds (space-separated names; the
# expansion is deliberately unquoted below, and the names are cargo package ids).
packages="agentmux-tmux-testkit ${AGENTMUX_TMUX_TEST_PACKAGES:-}"
package_args=""
for package in $packages; do
    package_args="$package_args -p $package"
done
profile_flag=""
if [ -n "${CI:-}" ]; then
    # (`--profile ci` only where CI sets it: an empty array expansion is a `set -u` error on the
    # bash 3.2 macOS still ships.)
    profile_flag="--profile ci"
fi

if command -v cargo-nextest >/dev/null 2>&1; then
    # --success-output final prints each passing test's output, which is where a version skip says
    # why it skipped. The filter expression is passed as its own quoted argument: a nextest
    # expression may contain spaces (`test(a) | test(b)`), and word splitting would corrupt it.
    if [ -n "${AGENTMUX_TMUX_TEST_FILTER:-}" ]; then
        # shellcheck disable=SC2086 # package_args is a list of argument pairs built above
        cargo nextest run $package_args -E "$AGENTMUX_TMUX_TEST_FILTER" --success-output final $profile_flag
    else
        # shellcheck disable=SC2086 # package_args is a list of argument pairs built above
        cargo nextest run $package_args --success-output final $profile_flag
    fi
else
    # `cargo test` has no filter expression; it runs the named packages' tests whole.
    # shellcheck disable=SC2086
    cargo test $package_args -- --nocapture
fi

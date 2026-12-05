#!/usr/bin/env bash
# Copyright 2026, AgentMux Corp.
# SPDX-License-Identifier: Apache-2.0
#
# Build a pinned tmux from source, for the nightly version matrix
# (.github/workflows/tmux-tests.yml). Prints the built binary's path on stdout; build output goes to
# stderr.
#
#   scripts/install-tmux.sh 3.2a          # tmux 3.2a, the control-mode floor
#   scripts/install-tmux.sh 3.4
#   scripts/install-tmux.sh latest        # the newest release
#   scripts/install-tmux.sh 3.4 /opt/tmux-3.4
#
# The prefix defaults to $HOME/.local/tmux/<version> so a CI cache can hold it; a build that is
# already there is reused. Needs a C toolchain, bison (the parser is generated) and libevent +
# ncurses development files:
#   Debian/Ubuntu: sudo apt-get install -y build-essential bison libevent-dev libncurses-dev pkg-config
#   macOS (Homebrew): brew install libevent bison   (ncurses is in the SDK)
# SPEC_TMUX_SUPPORT_2026_12_05.md §12.1 asks the matrix to build and cache these versions.
set -euo pipefail

version="${1:?usage: scripts/install-tmux.sh <version|latest> [prefix]}"
prefix="${2:-${TMUX_PREFIX_DIR:-$HOME/.local/tmux}/$version}"

if [ -x "$prefix/bin/tmux" ]; then
    echo "$prefix/bin/tmux"
    exit 0
fi

if [ "$version" = "latest" ]; then
    resolved="$(curl -fsSL -o /dev/null -w '%{url_effective}' https://github.com/tmux/tmux/releases/latest)"
    version="${resolved##*/}"
    if [ -z "$version" ] || [ "$version" = "latest" ]; then
        echo "could not resolve the newest tmux release (from ${resolved})" >&2
        exit 1
    fi
    # Store a resolved release under its own version, so the next run reuses it.
    prefix="${2:-${TMUX_PREFIX_DIR:-$HOME/.local/tmux}/$version}"
    if [ -x "$prefix/bin/tmux" ]; then
        echo "$prefix/bin/tmux"
        exit 0
    fi
fi

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
url="https://github.com/tmux/tmux/releases/download/${version}/tmux-${version}.tar.gz"
echo "building tmux $version from $url into $prefix" >&2
curl -fsSL "$url" | tar -xz -C "$work"
cd "$work/tmux-$version"
./configure --quiet --prefix="$prefix" >&2
make -s -j"${TMUX_BUILD_JOBS:-2}" >&2
make -s install >&2

if [ ! -x "$prefix/bin/tmux" ]; then
    echo "tmux $version did not install a binary at $prefix/bin/tmux" >&2
    exit 1
fi
echo "$prefix/bin/tmux"

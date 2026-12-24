#!/usr/bin/env bash
# Copyright 2026, AgentMux Corp.
# SPDX-License-Identifier: Apache-2.0
#
# Twelve more GB of swap on a GitHub Linux runner, for a job that compiles srv-core's or srv's test binary. The runner
# has 16 GB and rustc alone peaks at about 14 GB there: without the margin the machine stalls and the runner is shut down
# (exit 143). The workflows that build those on Linux run this (there is no second copy), except tmux-tests.yml (#52051).
#
# The runners are not all alike: most have 70+ GB free on / and 14 GB on /mnt, but some have about 14 GB free on /. So:
# free the preinstalled toolchains we never use when / is short, put the swapfile on /mnt when it has room, and on /
# size it to what is left, keeping 25 GB for the build.

set -euo pipefail

avail() { df -m --output=avail "$1" | tail -1 | tr -d ' '; }
echo "free before: / $(avail /) MB, /mnt $(avail /mnt 2>/dev/null || echo none) MB"
if [ "$(avail /)" -lt 40000 ]; then
    sudo rm -rf /usr/share/dotnet /usr/local/lib/android /opt/ghc /opt/hostedtoolcache/CodeQL
    echo "free after removing dotnet, android, ghc, CodeQL: / $(avail /) MB"
fi
swapfile=/extra.swap
gb=12
if mountpoint -q /mnt && [ "$(avail /mnt)" -ge 13000 ]; then
    swapfile=/mnt/extra.swap
else
    gb=$(( ($(avail /) - 25000) / 1024 ))
    [ "$gb" -gt 12 ] && gb=12
fi
if [ "$gb" -ge 2 ]; then
    sudo fallocate -l "${gb}G" "$swapfile"
    sudo chmod 600 "$swapfile"
    sudo mkswap "$swapfile"
    sudo swapon "$swapfile"
else
    echo "::warning::not enough free disk for extra swap ($gb GB); continuing without it"
fi
free -m
echo "free now: / $(avail /) MB"

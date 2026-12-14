#!/usr/bin/env bash
# Copyright 2026, AgentMux Corp.
# SPDX-License-Identifier: Apache-2.0
#
# Build the package database of AgentMux's pacman repository (Arch-2 of docs/specs/SPEC_PACMAN_REPOSITORY_FOR_ARCH_AND_OMARCHY_2026_12_08.md §4).
#
#   scripts/build-arch-repo-db.sh <arch-dir>
#
# <arch-dir> is `arch/x86_64` of the repository, holding the packages (`agentmux-<version>-1-x86_64.pkg.tar.zst`). This writes, next to them:
#   agentmux.db.tar.zst   agentmux.db      the package database (pacman fetches `agentmux.db`)
#   agentmux.files.tar.zst agentmux.files  the file lists
# `repo-add` makes the `.db` and `.files` names as links; the origin is object storage, which has no links, so each is a real copy here.
#
# It runs in an archlinux container (that is where `repo-add` is) and holds no key: build-linux-repo.sh signs what this builds, outside the
# container. The database is made from scratch and lists the newest version there is (the older package files stay for `pacman -U`).
#
# Environment: HOST_UID and HOST_GID (optional), the owner the files are given at the end, so the runner can read and sign them.
set -euo pipefail

DIR="${1:?usage: build-arch-repo-db.sh <arch-dir>}"
command -v repo-add >/dev/null 2>&1 && command -v vercmp >/dev/null 2>&1 || { echo "ERROR: repo-add not found (run this in an archlinux container)" >&2; exit 1; }
[ -d "$DIR" ] || { echo "ERROR: $DIR is not a directory" >&2; exit 1; }
cd "$DIR"

shopt -s nullglob
pkgs=(agentmux-*-1-x86_64.pkg.tar.zst)
[ "${#pkgs[@]}" -gt 0 ] || { echo "ERROR: no agentmux package under $DIR" >&2; exit 1; }

# From scratch: the old database, its signature and the copies go first.
rm -f agentmux.db agentmux.db.sig agentmux.db.tar.zst agentmux.db.tar.zst.sig agentmux.db.tar.zst.old \
    agentmux.files agentmux.files.sig agentmux.files.tar.zst agentmux.files.tar.zst.sig agentmux.files.tar.zst.old

# A database lists one version of a package, and which one repo-add keeps when it is given several depends on the order it is given
# them (the last named can win whatever its version), so it is given only the newest, by pacman's own comparison.
newest="${pkgs[0]}"
for p in "${pkgs[@]}"; do
    v="${p#agentmux-}"; v="${v%-1-x86_64.pkg.tar.zst}"
    n="${newest#agentmux-}"; n="${n%-1-x86_64.pkg.tar.zst}"
    if [ "$(vercmp "$v" "$n")" = 1 ]; then newest="$p"; fi
done
repo-add --quiet agentmux.db.tar.zst "$newest"

# Links to files.
for name in db files; do
    rm -f "agentmux.$name"
    cp "agentmux.$name.tar.zst" "agentmux.$name"
done
rm -f agentmux.db.tar.zst.old agentmux.files.tar.zst.old

if [ -n "${HOST_UID:-}" ]; then chown -R "$HOST_UID:${HOST_GID:-$HOST_UID}" .; fi
echo "database built in $DIR: lists ${newest} (${#pkgs[@]} package file(s) there)"

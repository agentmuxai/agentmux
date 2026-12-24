#!/usr/bin/env bash
# release-lto.sh: thin link-time optimisation for the server and the host of the macOS and Windows desktop packages.
#
# Sourced by a packaging script (scripts/package-macos.sh, scripts/package.sh):
#
#   . "$REPO_ROOT/scripts/release-lto.sh"
#   release_lto_begin      # CARGO_PROFILE_RELEASE_LTO=thin, unless the caller set a value, which wins
#   task build:backend
#   task build:host
#   release_lto_end        # what is built after this keeps Cargo.toml's profile
#
# Why: [profile.release] asks for full LTO, and that link of the server is one long process that wants more memory than
# the hosted macOS (7 GB) and Windows (16 GB) runners have, so it pages, for a time that differs widely between runs.
# Thin LTO took 48 minutes for the server against 76 on macOS and 25 against 39 on Windows (one run each), and the
# server packages already ship a thin-LTO server (the fast-release profile). codegen-units, opt-level and strip stay as
# Cargo.toml has them, except for the macOS server (build_srv in scripts/package-macos.sh).
#
# The server and the host together, not the server alone: they share cargo's output folder, and a dependency built for
# one LTO setting is built again for the other. Linux keeps full LTO, and so do the remote helpers, which are the same
# programs in every package.

_RELEASE_LTO_SET_HERE=0

release_lto_begin() {
    if [ -z "${CARGO_PROFILE_RELEASE_LTO:-}" ]; then
        export CARGO_PROFILE_RELEASE_LTO=thin
        _RELEASE_LTO_SET_HERE=1
    fi
    echo "  lto     : $CARGO_PROFILE_RELEASE_LTO (server and host)"
}

release_lto_end() {
    if [ "$_RELEASE_LTO_SET_HERE" = "1" ]; then
        unset CARGO_PROFILE_RELEASE_LTO
        _RELEASE_LTO_SET_HERE=0
    fi
}

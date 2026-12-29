#!/usr/bin/env bash
# release-lto.sh: how the macOS and Windows desktop packages build the server and the host: with thin link-time
# optimisation, and the server in 16 units.
#
# Sourced by a packaging script (scripts/package-macos.sh, scripts/package.sh):
#
#   . "$REPO_ROOT/scripts/release-lto.sh"
#   release_lto_begin      # CARGO_PROFILE_RELEASE_LTO=thin, unless the caller set a value, which wins
#   build_srv              # task build:backend, in 16 units
#   task build:host
#   release_lto_end        # what is built after this keeps Cargo.toml's profile
#
# Why: [profile.release] asks for full LTO, and that link of the server is one long process that wants more memory than
# the hosted macOS (7 GB) and Windows (16 GB) runners have, so it pages, for a time that differs widely between runs.
# Thin LTO took 48 minutes for the server against 76 on macOS and 25 against 39 on Windows (one run each), and the
# server packages already ship a thin-LTO server (the fast-release profile). opt-level and strip stay as
# Cargo.toml has them, and so does codegen-units for the host.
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

# The server alone is compiled in 16 units, not the profile's one: with one, most of its build waits on a single core.
# It stays optimised for size. A value the caller sets wins. The libraries it shares with the host are compiled a second
# time when both are built in one piece, as on Windows; the macOS release builds them apart.
build_srv() {
    CARGO_PROFILE_RELEASE_CODEGEN_UNITS="${CARGO_PROFILE_RELEASE_CODEGEN_UNITS:-16}" \
        task build:backend
}

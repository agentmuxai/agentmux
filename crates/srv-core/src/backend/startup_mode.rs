// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Whether this srv was started without a launcher or window host, for the core code that decides what the process may do
//! (the build cache cleaner, the install detector). The answer is the server kind `main` set once from the command line
//! (`agentmux_common::server_kind`); this is the one-line wrapper those callers use until each asks the capability table. Not
//! hostless in the tests, where the kind is unset.

use agentmux_common::server_kind::server_kind;

/// Was this process started headless (`--headless`, `AGENTMUX_HEADLESS=1`, or the `web` server kind)?
pub fn headless() -> bool {
    server_kind().is_hostless()
}

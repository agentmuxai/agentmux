// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Browser watch and eval against the real browser engine: see `agentmux_cef::look_check`. Run by scripts/browser-look-check.sh.

fn main() {
    std::process::exit(agentmux_cef::look_check::run());
}

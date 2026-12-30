// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `agentmux-keysvc`: the Windows Vault key service. It is started by the service manager, not by a person.

#[cfg(windows)]
fn main() {
    if agentmux_keysvc::service::run().is_err() {
        eprintln!("agentmux-keysvc is a Windows service: the service manager starts it.");
        std::process::exit(1);
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("agentmux-keysvc runs on Windows only.");
    std::process::exit(1);
}

// This test binary must hold this checkout's code, not another clone's from
// a shared target directory (`agentmux_common::checkout`).
#[cfg(test)]
agentmux_common::checkout_guard!();

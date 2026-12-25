// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `agentmux.exe --configure-lan-firewall` and `--remove-lan-firewall`: the one elevated step that lets other computers
//! reach AgentMux on Windows (`docs/specs/SPEC_LAN_FIREWALL_SETUP_2026_10_01.md` 4.1). Both programs that answer the
//! flags use this crate: the desktop launcher and the headless `agentmux` command.
//!
//! Started by a person's first LAN enable, the installer's "Allow LAN access" task, the headless install and the
//! uninstaller. The rules are about AgentMux's ports, not about a program's path, so a new version in a new folder is
//! covered with no question asked again. It reads the
//! firewall without elevation, and asks Windows for administrator permission only when something has to change, so a
//! machine that is already set up sees no prompt. What the rules are, and what to change to reach them, is
//! `agentmux_common::lan_firewall_rules`; this module reads the machine, applies the plan and says how it went in its
//! exit code.

use agentmux_common::lan_firewall_rules::Mode;

#[cfg(windows)]
mod win;

/// The flag, and the exit codes the helper says how it went with, are shared with the server, which runs the helper when
/// the person asks for the setup.
pub use agentmux_common::lan_firewall_rules::{CONFIGURE_FLAG, EXIT_CANCELLED, EXIT_FAILED, EXIT_MANAGED, EXIT_OK, EXIT_UNVERIFIED, TCP_PORTS_FLAG};
/// Remove the two port rules (the uninstaller).
pub const REMOVE_FLAG: &str = "--remove-lan-firewall";
/// Given to the copy this one starts with administrator permission, so that copy never asks again.
#[cfg_attr(not(windows), allow(dead_code))]
pub const ELEVATED_FLAG: &str = "--lan-firewall-elevated";

/// Where the rules stand, read without administrator permission and without changing anything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    /// Both port rules are there as asked and no block of ours is left.
    Open,
    /// A rule is missing or differs, or a block rule of a program of ours is left: other computers cannot reach AgentMux
    /// until the helper has run.
    NeedsSetup,
    /// A policy decides the firewall's rules, so nothing local can change them.
    Managed,
    /// The firewall could not be read.
    Unknown(String),
    /// Not Windows: there is no Windows Defender Firewall to set up.
    NotWindows,
}

/// Where the rules stand now. Reads only: no prompt, no change.
pub fn status() -> Status {
    status_for(&[])
}

/// [`status`] for a server that also listens on `server_ports`.
pub fn status_for(server_ports: &[u16]) -> Status {
    status_here(server_ports)
}

#[cfg(windows)]
fn status_here(server_ports: &[u16]) -> Status {
    win::status(server_ports)
}

#[cfg(not(windows))]
fn status_here(_server_ports: &[u16]) -> Status {
    Status::NotWindows
}

/// Make the two port rules, as `agentmux.exe --configure-lan-firewall` does, and give the exit code. Asks Windows for
/// administrator permission only when something has to change and this process does not have it already.
pub fn configure() -> i32 {
    configure_for(&[])
}

/// [`configure`] for a server that also listens on `server_ports`.
pub fn configure_for(server_ports: &[u16]) -> i32 {
    let ports = server_ports.iter().map(u16::to_string).collect::<Vec<_>>().join(",");
    let args = if ports.is_empty() { Vec::new() } else { vec![TCP_PORTS_FLAG.to_string(), ports] };
    run(Mode::Configure, &args)
}

/// The ports after [`TCP_PORTS_FLAG`], if it is there: unprivileged ports only, and only a few of them.
#[cfg(any(windows, test))]
fn requested_ports(args: &[String]) -> Vec<u16> {
    let value = args.iter().position(|a| a == TCP_PORTS_FLAG).and_then(|i| args.get(i + 1));
    value.map_or_else(Vec::new, |v| v.split(',').filter_map(|p| p.trim().parse::<u16>().ok()).filter(|p| *p >= 1024).take(agentmux_common::lan_firewall_rules::MAX_EXTRA_PORTS).collect())
}

/// The mode the arguments ask for, if either flag is there. Configure wins when both are.
fn requested_mode(args: &[String]) -> Option<Mode> {
    let has = |f: &str| args.iter().any(|a| a == f);
    if has(CONFIGURE_FLAG) {
        Some(Mode::Configure)
    } else if has(REMOVE_FLAG) {
        Some(Mode::Remove)
    } else {
        None
    }
}

/// Run the helper when `args` ask for it, and give its exit code. `None` when they do not.
pub fn run_if_requested(args: &[String]) -> Option<i32> {
    let mode = requested_mode(args)?;
    Some(run(mode, args))
}

#[cfg(windows)]
fn run(mode: Mode, args: &[String]) -> i32 {
    win::run(mode, &requested_ports(args), args.iter().any(|a| a == ELEVATED_FLAG))
}

#[cfg(not(windows))]
fn run(_mode: Mode, _args: &[String]) -> i32 {
    eprintln!("the LAN firewall helper is only for Windows Defender Firewall");
    EXIT_FAILED
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn only_the_two_flags_start_the_helper() {
        assert_eq!(requested_mode(&args(&["agentmux.exe"])), None);
        assert_eq!(requested_mode(&args(&["agentmux.exe", "--version"])), None);
        assert_eq!(requested_mode(&args(&["agentmux.exe", CONFIGURE_FLAG])), Some(Mode::Configure));
        assert_eq!(requested_mode(&args(&["agentmux.exe", REMOVE_FLAG])), Some(Mode::Remove));
        // The copy started with permission carries the flag and the mode, and is still that mode.
        assert_eq!(requested_mode(&args(&["agentmux.exe", REMOVE_FLAG, ELEVATED_FLAG])), Some(Mode::Remove));
        // A link that merely contains the text is not a flag.
        assert_eq!(requested_mode(&args(&["agentmux.exe", "--", "agentmux://--configure-lan-firewall"])), None);
        assert_eq!(run_if_requested(&args(&["agentmux.exe"])), None);
    }

    #[test]
    fn the_exit_codes_are_distinct_and_the_cancel_is_windows_own() {
        let codes = [EXIT_OK, EXIT_CANCELLED, EXIT_MANAGED, EXIT_FAILED, EXIT_UNVERIFIED];
        for (i, a) in codes.iter().enumerate() {
            assert!(codes[i + 1..].iter().all(|b| a != b));
        }
        assert_eq!(EXIT_CANCELLED, 1223, "ERROR_CANCELLED");
    }

    #[test]
    fn the_ports_named_on_the_command_line_are_unprivileged_and_few() {
        assert_eq!(requested_ports(&args(&["agentmux.exe", CONFIGURE_FLAG, TCP_PORTS_FLAG, "7380,7381"])), vec![7380, 7381]);
        assert_eq!(requested_ports(&args(&[CONFIGURE_FLAG])), Vec::<u16>::new());
        assert_eq!(requested_ports(&args(&[TCP_PORTS_FLAG, "22,80,x,*,7380-7381,8000,8001,8002,8003,8004"])), vec![8000, 8001, 8002, 8003]);
    }
}

// This test binary must hold this checkout's code, not another clone's from
// a shared target directory (`agentmux_common::checkout`).
#[cfg(test)]
agentmux_common::checkout_guard!();

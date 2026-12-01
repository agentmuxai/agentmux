// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `agentmux.exe --configure-lan-firewall` and `--remove-lan-firewall`: the one elevated step that lets other computers
//! reach AgentMux on Windows (`docs/specs/SPEC_LAN_FIREWALL_SETUP_2026_10_01.md` 4.1).
//!
//! Started by a person's first LAN enable, the installer's "Allow LAN access" task and the uninstaller. It reads the
//! firewall without elevation, and asks Windows for administrator permission only when something has to change, so a
//! machine that is already set up sees no prompt. What the rules are, and what to change to reach them, is
//! `agentmux_common::lan_firewall_rules`; this module reads the machine, applies the plan and says how it went in its
//! exit code.

use agentmux_common::lan_firewall_rules::Mode;

#[cfg(windows)]
mod win;

/// Make the machine's firewall let LAN peers in: the two port rules, no blocking rule of ours, no rule of a program
/// that is gone.
pub const CONFIGURE_FLAG: &str = "--configure-lan-firewall";
/// Remove the two port rules (the uninstaller).
pub const REMOVE_FLAG: &str = "--remove-lan-firewall";
/// Given to the copy this one starts with administrator permission, so that copy never asks again.
#[cfg_attr(not(windows), allow(dead_code))]
pub const ELEVATED_FLAG: &str = "--lan-firewall-elevated";

/// The rules are as asked, or were already.
pub const EXIT_OK: i32 = 0;
/// The administrator answered no to Windows' prompt (`ERROR_CANCELLED`).
#[cfg_attr(not(windows), allow(dead_code))]
pub const EXIT_CANCELLED: i32 = 1223;
/// A policy decides the firewall's rules: local rules are ignored, so nothing here can help.
#[cfg_attr(not(windows), allow(dead_code))]
pub const EXIT_MANAGED: i32 = 2;
/// Anything else; the reason is on stderr.
pub const EXIT_FAILED: i32 = 3;
/// The rules are as asked, but some of the firewall's rules could not be read, so it cannot be said that none of them
/// blocks AgentMux (or, when removing, is one of ours). Not a success: the count is on stderr.
#[cfg_attr(not(windows), allow(dead_code))]
pub const EXIT_UNVERIFIED: i32 = 4;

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
    win::run(mode, args.iter().any(|a| a == ELEVATED_FLAG))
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
}

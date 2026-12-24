// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Run the elevated firewall helper when the person asks for the setup (`docs/specs/SPEC_LAN_FIREWALL_SETUP_2026_10_01.md`
//! 4.2, step 3). The helper is `agentmux.exe --configure-lan-firewall`, in the install folder above this program's own
//! (`{app}\runtime\agentmux-srv-<version>.exe`, and the same in a portable folder). It reads the firewall without
//! elevation and asks Windows for administrator permission itself, only when a change is needed, so this module never
//! elevates anything. It is started by the person's click and never by itself: a cancel is final until the next click.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use agentmux_common::lan_firewall_rules::{CONFIGURE_FLAG, EXIT_CANCELLED, EXIT_MANAGED, EXIT_OK, EXIT_UNVERIFIED, TCP_PORTS_FLAG};

use super::firewall::FirewallStatus;
use super::firewall_gate::Reading;
use crate::backend::rpc_types::{LanFirewallSetupResult, SetupOutcome};

/// How long the helper may take: Windows' own prompt waits for the person, and a prompt left alone is not waited on forever.
/// The call's timeout in the window's stub (`lan:firewall:setup` in `generated-manifest.json`, 330 seconds) is longer than
/// this, so the answer is never cut off by the default five seconds.
const HELPER_WAIT: Duration = Duration::from_secs(300);

/// The ports the setup must name besides the range, set once by a server that listens outside it (AgentMux Headless).
static SERVER_PORTS: std::sync::OnceLock<Vec<u16>> = std::sync::OnceLock::new();

/// Say which ports this server serves on, so that the setup it runs, and the step it names, open them.
pub fn set_server_ports(ports: &[u16]) {
    let _ = SERVER_PORTS.set(outside_the_range(ports));
}

fn outside_the_range(ports: &[u16]) -> Vec<u16> {
    ports.iter().copied().filter(|p| !super::ports::LAN_PORT_RANGE.contains(p)).collect()
}

/// The setup's arguments for this server's ports; none when the range already holds them.
pub(crate) fn port_args(ports: &[u16]) -> Vec<String> {
    let list = ports.iter().map(u16::to_string).collect::<Vec<_>>().join(",");
    if list.is_empty() { Vec::new() } else { vec![TCP_PORTS_FLAG.to_string(), list] }
}

pub(crate) fn server_ports() -> &'static [u16] {
    SERVER_PORTS.get().map_or(&[], Vec::as_slice)
}

/// The helper that goes with the program at `srv_exe`, if its folder has one: the launcher above the desktop install's
/// `runtime` folder (or, in a `setup.exe` install with one folder per version, above `runtime\<version>`), else the
/// `agentmux` command beside the server in AgentMux Headless' `bin` folder.
pub fn helper_exe(srv_exe: &Path) -> Option<PathBuf> {
    let dir = srv_exe.parent()?;
    let parent = dir.parent()?;
    let mut places = vec![parent.join("agentmux.exe")];
    // Only through a folder named `runtime`, so no other layout reaches two levels up.
    if parent.file_name().is_some_and(|n| n == "runtime") {
        if let Some(grand) = parent.parent() {
            places.push(grand.join("agentmux.exe"));
        }
    }
    places.push(dir.join("agentmux.exe"));
    places.into_iter().find(|exe| exe.is_file())
}

/// What the person is told for how the helper ended. `code` is its exit code (`None`: it was ended by something else),
/// `reason` the last line it wrote to stderr.
pub fn result_for(code: Option<i32>, reason: &str) -> LanFirewallSetupResult {
    let (outcome, message) = match code {
        Some(EXIT_OK) => (SetupOutcome::Done, "Windows now lets other computers on your private networks reach AgentMux.".to_string()),
        Some(EXIT_CANCELLED) => (SetupOutcome::Cancelled, "Windows asked for permission and it was not given, so nothing was changed.".to_string()),
        Some(EXIT_MANAGED) => (
            SetupOutcome::Managed,
            "Your administrator manages this computer's firewall, so AgentMux cannot change it.".to_string(),
        ),
        Some(EXIT_UNVERIFIED) => (
            SetupOutcome::Unverified,
            "The rules were added, but some of Windows' other rules could not be read, so it cannot be said that none of them blocks AgentMux."
                .to_string(),
        ),
        Some(_) | None => {
            let reason = reason.trim();
            let message = if reason.is_empty() {
                "The setup did not finish.".to_string()
            } else {
                format!("The setup did not finish: {}", reason.chars().take(300).collect::<String>())
            };
            (SetupOutcome::Failed, message)
        }
    };
    LanFirewallSetupResult { outcome, message }
}

/// The helper's success, told as the firewall stands after it (`None`: it could not be read). The helper only makes rules,
/// so it can succeed while other computers still cannot connect; then nothing says they can.
fn judged(result: LanFirewallSetupResult, after: Option<Reading>) -> LanFirewallSetupResult {
    if result.outcome != SetupOutcome::Done {
        return result;
    }
    let message = match after {
        Some(Reading { status: FirewallStatus::Ok, .. }) => return result,
        Some(Reading { status: FirewallStatus::Blocked, block_all: true }) => {
            "The rules are in place, but Windows is set to block all incoming connections, so other computers still cannot reach AgentMux. To let them in, turn off \"Block all incoming connections\" for this network's profile in Windows Security."
        }
        Some(Reading { status: FirewallStatus::PublicNetwork, .. }) => {
            "The rules are in place. This network is marked Public, so other computers still cannot reach AgentMux on it."
        }
        Some(_) => "The rules are in place, but Windows Firewall does not show that other computers can reach AgentMux yet.",
        None => "The rules are in place, but the firewall could not be read again, so it cannot be said that other computers can reach AgentMux.",
    };
    LanFirewallSetupResult { outcome: SetupOutcome::Unverified, message: message.to_string() }
}

/// Said when this copy has no helper to run.
fn unavailable(why: &str) -> LanFirewallSetupResult {
    LanFirewallSetupResult { outcome: SetupOutcome::Unavailable, message: why.to_string() }
}

/// Run the helper and say how it went. Blocks while Windows' prompt is open: call it from a blocking task.
pub fn run_blocking() -> LanFirewallSetupResult {
    if !cfg!(windows) {
        return unavailable("Windows Defender Firewall setup is only for Windows.");
    }
    let Some(helper) = std::env::current_exe().ok().and_then(|exe| helper_exe(&exe)) else {
        return unavailable(
            "This copy of AgentMux has no setup program next to it. Run \"Allow LAN access\" from the installer, or `agentmux.exe --configure-lan-firewall` from an installed copy, once.",
        );
    };
    let result = run_helper(&helper);
    if result.outcome != SetupOutcome::Done {
        return result;
    }
    judged(result, super::firewall_gate::read_now())
}

fn run_helper(helper: &Path) -> LanFirewallSetupResult {
    use agentmux_common::win32::NoWindow;
    use std::io::Read;
    let spawned = std::process::Command::new(helper)
        .no_window()
        .arg(CONFIGURE_FLAG)
        .args(port_args(server_ports()))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn();
    let mut child = match spawned {
        Ok(c) => c,
        Err(e) => return result_for(None, &format!("could not start the setup program: {e}")),
    };
    // Read what it says in its own thread, so a full pipe never holds it up.
    let stderr = child.stderr.take();
    let reader = std::thread::spawn(move || {
        let mut text = String::new();
        if let Some(mut s) = stderr {
            let _ = s.read_to_string(&mut text);
        }
        text
    });
    let until = Instant::now() + HELPER_WAIT;
    let code = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.code(),
            Ok(None) if Instant::now() < until => std::thread::sleep(Duration::from_millis(200)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = reader.join();
                return result_for(None, "no answer was given to Windows' prompt in time");
            }
        }
    };
    let text = reader.join().unwrap_or_default();
    result_for(code, text.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or(""))
}

#[cfg(test)]
mod tests {
    use super::*;
    use agentmux_common::lan_firewall_rules::EXIT_FAILED;

    #[test]
    fn every_exit_code_of_the_helper_has_words_of_its_own() {
        let words = |code| result_for(Some(code), "boom");
        assert_eq!(words(EXIT_OK).outcome, SetupOutcome::Done);
        assert_eq!(words(EXIT_CANCELLED).outcome, SetupOutcome::Cancelled);
        assert_eq!(words(EXIT_MANAGED).outcome, SetupOutcome::Managed);
        assert_eq!(words(EXIT_UNVERIFIED).outcome, SetupOutcome::Unverified);
        assert_eq!(words(EXIT_FAILED).outcome, SetupOutcome::Failed);
        assert_eq!(words(77).outcome, SetupOutcome::Failed, "an exit code nobody knows is a failure, never a success");
        assert_eq!(result_for(None, "").outcome, SetupOutcome::Failed, "ended by something else");
        let all: std::collections::HashSet<String> = [EXIT_OK, EXIT_CANCELLED, EXIT_MANAGED, EXIT_UNVERIFIED].iter().map(|c| words(*c).message).collect();
        assert_eq!(all.len(), 4, "each outcome says its own thing");
    }

    #[test]
    fn success_is_not_told_as_connected_unless_the_firewall_says_so_afterwards() {
        let after = |status, block_all| judged(result_for(Some(EXIT_OK), ""), Some(Reading { status, block_all }));
        let ok = after(FirewallStatus::Ok, false);
        assert_eq!((ok.outcome, ok.message), (SetupOutcome::Done, result_for(Some(EXIT_OK), "").message));
        let shut = after(FirewallStatus::Blocked, true);
        assert_eq!(shut.outcome, SetupOutcome::Unverified);
        assert!(shut.message.contains("Block all incoming connections") && shut.message.contains("still cannot reach"), "{}", shut.message);
        let other = after(FirewallStatus::Blocked, false);
        assert!(!other.message.contains("Block all incoming") && other.message.starts_with("The rules are in place"), "{}", other.message);
        assert!(after(FirewallStatus::PublicNetwork, false).message.contains("marked Public"));
        let unread = judged(result_for(Some(EXIT_OK), ""), None);
        assert_eq!(unread.outcome, SetupOutcome::Unverified);
        let cancelled = judged(result_for(Some(EXIT_CANCELLED), ""), None);
        assert_eq!(cancelled.outcome, SetupOutcome::Cancelled, "only a success is judged");
    }

    #[test]
    fn a_failure_carries_the_helpers_own_reason_but_only_so_much_of_it() {
        let r = result_for(Some(EXIT_FAILED), "  asking Windows for permission: access denied  ");
        assert_eq!(r.message, "The setup did not finish: asking Windows for permission: access denied");
        assert_eq!(result_for(Some(EXIT_FAILED), "").message, "The setup did not finish.");
        let long = result_for(Some(EXIT_FAILED), &"x".repeat(5000));
        assert!(long.message.chars().count() < 400, "{}", long.message.chars().count());
    }

    #[test]
    fn the_helper_is_the_launcher_above_the_runtime_folder() {
        let dir = tempfile::tempdir().unwrap();
        let runtime = dir.path().join("runtime");
        std::fs::create_dir_all(&runtime).unwrap();
        let srv = runtime.join("agentmux-srv-1.0.0-windows.x64.exe");
        assert_eq!(helper_exe(&srv), None, "no launcher beside it: nothing to run");
        std::fs::write(dir.path().join("agentmux.exe"), b"").unwrap();
        assert_eq!(helper_exe(&srv), Some(dir.path().join("agentmux.exe")));
        // AgentMux Headless keeps the command beside the server, in `bin`.
        let bin = dir.path().join("headless").join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let headless_srv = bin.join("agentmux-srv.exe");
        assert_eq!(helper_exe(&headless_srv), None);
        std::fs::write(bin.join("agentmux.exe"), b"").unwrap();
        assert_eq!(helper_exe(&headless_srv), Some(bin.join("agentmux.exe")));
        // A `setup.exe` install with one folder per version: the launcher is above `runtime\<version>`.
        let versioned = dir.path().join("runtime").join("0.60.88");
        std::fs::create_dir_all(&versioned).unwrap();
        assert_eq!(helper_exe(&versioned.join("agentmux-srv-0.60.88-windows.x64.exe")), Some(dir.path().join("agentmux.exe")));
        // Two levels up only through a folder named `runtime`.
        let elsewhere = dir.path().join("elsewhere").join("0.60.88");
        std::fs::create_dir_all(&elsewhere).unwrap();
        assert_eq!(helper_exe(&elsewhere.join("srv.exe")), None);
        // A folder named like the launcher is not it.
        let other = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(other.path().join("agentmux.exe")).unwrap();
        assert_eq!(helper_exe(&other.path().join("runtime").join("srv.exe")), None);
    }

    #[cfg(not(windows))]
    #[test]
    fn off_windows_there_is_nothing_to_run() {
        let r = run_blocking();
        assert_eq!(r.outcome, SetupOutcome::Unavailable);
    }
}

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Whether systemd started this process as a service of its own: such a start of an AgentMux that is already running
//! opens no window.

pub(super) fn by_systemd() -> bool {
    #[cfg(target_os = "linux")]
    {
        let exec_pid = std::env::var("SYSTEMD_EXEC_PID").ok();
        let cgroup = std::fs::read_to_string("/proc/self/cgroup").unwrap_or_default();
        started_by_service(exec_pid.as_deref(), std::process::id(), &cgroup)
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

/// `INVOCATION_ID` alone can't say this: everything a service starts inherits it, the shell of a terminal that runs
/// as a service included. systemd puts the pid it started in `SYSTEMD_EXEC_PID` (v248 on; with none, this says no).
/// A desktop environment may start an application the person clicked as a service too; systemd's naming for those
/// units is `app-…`.
#[cfg(any(target_os = "linux", test))]
fn started_by_service(exec_pid: Option<&str>, pid: u32, cgroup: &str) -> bool {
    let unit = cgroup
        .lines()
        .find(|l| l.starts_with("0::") || l.contains(":name=systemd:"))
        .and_then(|l| l.rsplit('/').next())
        .unwrap_or_default();
    exec_pid.and_then(|v| v.parse::<u32>().ok()) == Some(pid) && !unit.starts_with("app-")
}

#[cfg(test)]
mod tests {
    use super::started_by_service;

    #[test]
    fn only_a_process_systemd_started_as_its_own_service_counts_as_a_service_start() {
        let unit = |name: &str| format!("0::/user.slice/user-1000.slice/user@1000.service/app.slice/{name}\n");
        assert!(started_by_service(Some("41"), 41, &unit("agentmux.service")));
        assert!(started_by_service(Some("41"), 41, "1:name=systemd:/system.slice/agentmux.service\n"));
        // A shell inside a terminal's service inherits its variables, not its pid.
        assert!(!started_by_service(Some("7"), 41, &unit("app-org.example.terminal.service")));
        // Clicked in a desktop that launches applications as services.
        assert!(!started_by_service(Some("41"), 41, &unit("app-agentmux@0f3a.service")));
        assert!(!started_by_service(None, 41, &unit("agentmux.service")));
    }
}

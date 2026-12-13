// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A sign-in run by a Windows server with no screen of its own for a CLI that opens its page through the system's default
//! browser, not through `BROWSER` (Grok): the CLI is started in a job object that allows one process, so its open call cannot
//! start a browser on the server's desktop. It reports that it could not open one and still prints the link and the code, which
//! the person signs in from in their own browser.

/// The sign-in programs that open their page through the system's default browser, whatever `BROWSER` says.
const OPENS_THROUGH_THE_SYSTEM: [&str; 1] = ["grok"];

/// Whether a sign-in (`provider` is the harness's name, `args` its arguments) runs confined: a server with no screen of its own,
/// on Windows, and a program in [`OPENS_THROUGH_THE_SYSTEM`] run as `login`.
pub fn confines(hostless: bool, windows: bool, provider: &str, args: &[String]) -> bool {
    hostless && windows && args.first().is_some_and(|a| a == "login") && OPENS_THROUGH_THE_SYSTEM.contains(&provider)
}

/// Confine the sign-in process `pid` when [`confines`] says so. Called right after the spawn; the browser is opened some
/// moments after the CLI starts, never in the first instant.
pub fn confine_login(provider: &str, args: &[String], pid: u32) {
    let hostless = agentmux_common::server_kind::server_kind().is_hostless();
    if confines(hostless, cfg!(windows), provider, args) {
        if let Err(e) = limit_to_one_process(pid) {
            tracing::warn!(pid, provider, error = %e, "sign-in could not be confined; it may open a browser on this computer");
        }
    }
}

#[cfg(windows)]
fn limit_to_one_process(pid: u32) -> Result<(), String> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_ACTIVE_PROCESS,
    };
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_SET_QUOTA, PROCESS_TERMINATE};
    // SAFETY: plain Win32 calls on handles made here and closed here. The job stays alive while the process is in it, and the
    // limit is the only thing it carries: no kill-on-close, so closing our handle ends nothing.
    unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job.is_null() {
            return Err(format!("CreateJobObjectW: {}", std::io::Error::last_os_error()));
        }
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
        info.BasicLimitInformation.ActiveProcessLimit = 1;
        let set = SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            &info as *const _ as *const std::ffi::c_void,
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        );
        if set == 0 {
            let e = std::io::Error::last_os_error();
            CloseHandle(job);
            return Err(format!("SetInformationJobObject: {e}"));
        }
        let process = OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, 0, pid);
        if process.is_null() {
            let e = std::io::Error::last_os_error();
            CloseHandle(job);
            return Err(format!("OpenProcess({pid}): {e}"));
        }
        let assigned = AssignProcessToJobObject(job, process);
        let e = std::io::Error::last_os_error();
        CloseHandle(process);
        CloseHandle(job);
        if assigned == 0 {
            return Err(format!("AssignProcessToJobObject({pid}): {e}"));
        }
        Ok(())
    }
}

#[cfg(not(windows))]
fn limit_to_one_process(_pid: u32) -> Result<(), String> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn login() -> Vec<String> {
        vec!["login".to_string(), "--device-auth".to_string()]
    }

    #[test]
    fn grok_login_on_a_windows_server_with_no_screen_is_confined() {
        assert!(confines(true, true, "grok", &login()));
    }

    #[test]
    fn nothing_else_is_confined() {
        // A desktop AgentMux, where the person sees the browser.
        assert!(!confines(false, true, "grok", &login()));
        // Linux and macOS: `BROWSER` and the display variables already stop it.
        assert!(!confines(true, false, "grok", &login()));
        // Another harness, which `BROWSER` or its own flag already handles, and which may start helper processes.
        for provider in ["codex", "claude", "copilot", "hermes"] {
            assert!(!confines(true, true, provider, &login()), "{provider}");
        }
        // Grok run as anything but a login (it may start processes).
        assert!(!confines(true, true, "grok", &["run".to_string()]));
        assert!(!confines(true, true, "grok", &[]));
    }
}

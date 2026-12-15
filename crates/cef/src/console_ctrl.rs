// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A console Ctrl+C that was not meant for the app must not end it.
//!
//! On Windows the host owns a console, and its renderer, GPU and utility processes are attached to it. A Ctrl+C
//! sent to that console by anything that shares it ends every one of them with `STATUS_CONTROL_C_EXIT`
//! (0xC000013A), and Chromium reads it as a request to quit: five renderers ended 5 to 10 seconds apart, then the
//! host exited with code 0 and the launcher had to bring the windows back. A person quits through the launcher
//! (its quit pipe), never with a Ctrl+C. So a host started by the launcher asks Windows to ignore Ctrl+C for
//! itself, and a process created after that inherits the same setting, which is how the renderers are covered.
//! A host started by hand (`task dev`, a terminal) is left alone, so Ctrl+C still stops it there.

/// The variable the launcher sets for the host it starts (`launcher/host_spawn.rs`).
const LAUNCHER_PIPE_ENV: &str = "AGENTMUX_LAUNCHER_PIPE";

/// Whether a host with this environment is one the launcher started.
fn started_by_launcher(pipe: Option<std::ffi::OsString>) -> bool {
    pipe.is_some_and(|p| !p.is_empty())
}

/// Ignore console Ctrl+C in this process and in the processes it creates from here on, when the launcher started it.
/// Call before the first CEF process is created.
pub fn ignore_ctrl_c_when_launched() {
    if !started_by_launcher(std::env::var_os(LAUNCHER_PIPE_ENV)) {
        return;
    }
    #[cfg(windows)]
    {
        // SAFETY: a documented call: a null handler with `add` true makes the process ignore CTRL+C, and the setting is
        // inherited by child processes.
        let ok = unsafe { windows_sys::Win32::System::Console::SetConsoleCtrlHandler(None, 1) } != 0;
        tracing::info!(ok, "console Ctrl+C is ignored by this host and the processes it starts");
    }
}

#[cfg(test)]
mod tests {
    use super::started_by_launcher;
    use std::ffi::OsString;

    #[test]
    fn only_a_host_the_launcher_started_ignores_ctrl_c() {
        assert!(started_by_launcher(Some(OsString::from(r"\.\pipe\agentmux-x\command"))));
        assert!(!started_by_launcher(None), "a host started by hand keeps Ctrl+C");
        assert!(!started_by_launcher(Some(OsString::new())));
    }
}

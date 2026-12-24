// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Open the Headless page in the person's browser for the tray helper's **Open in browser**.
//!
//! The same launch shape `agentmux-srv open` uses: `rundll32` on Windows, `open` on macOS and a
//! launcher on Linux, started with AgentMux's own environment removed so the browser does not inherit
//! the server's identity or key.

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// How long a launcher is given to fail before it counts as having opened the page.
const WAIT: Duration = Duration::from_secs(2);

fn is_agentmux_var(key: &std::ffi::OsStr) -> bool {
    key.to_str().is_some_and(|k| k.starts_with("AGENTMUX"))
}

fn clean_env(cmd: &mut Command) {
    for (key, _) in std::env::vars_os() {
        if is_agentmux_var(&key) {
            cmd.env_remove(key);
        }
    }
}

/// Open `url` in the person's default browser. `Err` carries a short reason for the menu's notice.
pub fn open_browser(url: &str) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        return try_launcher("rundll32", &["url.dll,FileProtocolHandler"], url);
    }
    #[cfg(target_os = "macos")]
    {
        return try_launcher("open", &[], url);
    }
    #[cfg(target_os = "linux")]
    {
        let mut last = String::from("no program to open a browser was found");
        for (program, args) in [("omarchy-launch-browser", &[][..]), ("xdg-open", &[][..]), ("gio", &["open"][..])] {
            match try_launcher(program, args, url) {
                Ok(()) => return Ok(()),
                Err(e) => last = e,
            }
        }
        return Err(last);
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        let _ = url;
        Err("no desktop browser launcher on this platform".to_string())
    }
}

fn try_launcher(program: &str, args: &[&str], url: &str) -> Result<(), String> {
    let mut cmd = Command::new(program);
    cmd.args(args).arg(url).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    clean_env(&mut cmd);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW: no console flashes for the launcher
    }
    let mut child = cmd.spawn().map_err(|e| format!("{program}: {e}"))?;
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return if status.success() { Ok(()) } else { Err(format!("{program} exited with {status}")) },
            Ok(None) if started.elapsed() >= WAIT => return Ok(()),
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(e) => return Err(format!("{program}: {e}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_agentmux_variables_are_removed_from_the_browser() {
        assert!(is_agentmux_var(std::ffi::OsStr::new("AGENTMUX_AUTH_KEY")));
        assert!(is_agentmux_var(std::ffi::OsStr::new("AGENTMUX_CHANNEL")));
        assert!(!is_agentmux_var(std::ffi::OsStr::new("PATH")));
        assert!(!is_agentmux_var(std::ffi::OsStr::new("NOT_AGENTMUX")));
    }
}

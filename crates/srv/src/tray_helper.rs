// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Spawning and stopping the Headless tray helper (`SPEC_HEADLESS_TRAY_2026_12_19.md` §4.2).
//!
//! Only a `ServerKind::Headless` that serves its own UI, is not in a container, and has a key file
//! gets the helper. The helper is a sibling program (`agentmux-tray` next to `agentmux-srv`), the
//! server does not fail when it is absent or fails to start (one log line, Headless keeps serving),
//! and its lifetime follows the server: its stdin is a pipe this process holds open, so EOF asks it
//! to quit when the server stops or crashes. Nothing here uses the helper for server work.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;

use agentmux_common::server_kind::ServerKind;

use crate::config::Config;

static HELPER: Mutex<Option<Child>> = Mutex::new(None);

/// Whether a server of `kind` should start the tray helper.
pub fn should_spawn(kind: ServerKind, container: bool, key_file: Option<&Path>, serves_ui: bool) -> bool {
    kind == ServerKind::Headless && !container && serves_ui && key_file.is_some()
}

/// The helper program beside `srv_exe`.
pub fn helper_path(srv_exe: &Path) -> PathBuf {
    let name = if cfg!(windows) { "agentmux-tray.exe" } else { "agentmux-tray" };
    srv_exe.with_file_name(name)
}

/// Whether this process is in a container (`AGENTMUX_IN_CONTAINER=1`, or a Linux container runtime's
/// root marker). A container Headless runs no tray helper, even with a host display passed in.
pub fn in_container() -> bool {
    let hint = std::env::var("AGENTMUX_IN_CONTAINER").is_ok_and(|v| v == "1");
    hint || (cfg!(target_os = "linux")
        && (Path::new("/.dockerenv").exists() || Path::new("/run/.containerenv").exists()))
}

fn channel() -> String {
    std::env::var("AGENTMUX_CHANNEL").ok().filter(|c| !c.is_empty()).unwrap_or_else(|| "headless".to_string())
}

/// Whether this server was started by the Linux login service: the systemd user unit from
/// `agentmux setup --service` sets `INVOCATION_ID` on the process it starts
/// (`SPEC_HEADLESS_TRAY_2026_12_19.md` §1, §5). The tray helper then retries while the desktop's
/// StatusNotifier host comes up; a server started any other way does not wait.
pub fn login_start_from(invocation_id: Option<&std::ffi::OsStr>, linux: bool) -> bool {
    linux && invocation_id.is_some_and(|v| !v.is_empty())
}

fn login_start() -> bool {
    #[cfg(target_os = "linux")]
    {
        login_start_from(std::env::var_os("INVOCATION_ID").as_deref(), true)
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

fn helper_args(port: u16, key_file: &Path, channel: &str, home: &Path, version: &str, login_start: bool) -> Vec<String> {
    let mut args = vec![
        "--port".to_string(),
        port.to_string(),
        "--key-file".to_string(),
        key_file.display().to_string(),
        "--channel".to_string(),
        channel.to_string(),
        "--home".to_string(),
        home.display().to_string(),
        "--version".to_string(),
        version.to_string(),
    ];
    if login_start {
        args.push("--login-start".to_string());
    }
    args
}

fn spawn_helper(srv_exe: &Path, args: &[String]) -> Result<Child, String> {
    let helper = helper_path(srv_exe);
    if !helper.is_file() {
        return Err(format!("{} is not beside this server", helper.display()));
    }
    let mut cmd = Command::new(&helper);
    // stderr is inherited so the helper's one-line notices (no session, no tray host, a failed
    // icon) land in the Headless log instead of vanishing.
    cmd.args(args).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::inherit());
    crate::backend::pane_env::sanitize_external_std_command(&mut cmd);
    #[cfg(target_os = "windows")]
    {
        use agentmux_common::win32::NoWindow;
        cmd.no_window();
    }
    cmd.spawn().map_err(|e| format!("{}: {e}", helper.display()))
}

/// Start the tray helper for this Headless server, after the web listener is ready. Best effort:
/// returns quietly when not applicable; logs one line when the helper is missing or will not start.
pub fn start_headless(port: u16, config: &Config, version: &str) {
    let srv_exe = std::env::current_exe().ok();
    let key_file = crate::headless::key_file();
    let kind = agentmux_common::server_kind::server_kind();
    if !should_spawn(kind, in_container(), key_file.as_deref(), crate::headless::local_sign_in()) {
        return;
    }
    let (Some(srv_exe), Some(key_file)) = (srv_exe, key_file) else { return };
    let args = helper_args(port, &key_file, &channel(), &config.data_home, version, login_start());
    match spawn_helper(&srv_exe, &args) {
        Ok(child) => {
            *HELPER.lock().unwrap_or_else(|e| e.into_inner()) = Some(child);
            tracing::info!(port, "Headless tray helper started");
        }
        Err(e) => tracing::warn!(error = %e, "Headless tray helper did not start; Headless keeps serving"),
    }
}

/// Whether `pid` is the helper this server started, still running.
pub fn is_helper(pid: u32) -> bool {
    let mut helper = HELPER.lock().unwrap_or_else(|e| e.into_inner());
    helper.as_mut().is_some_and(|child| child.id() == pid && matches!(child.try_wait(), Ok(None)))
}

/// Ask the helper to quit by closing its stdin pipe, when the server is stopping.
pub fn stop() {
    let _child = HELPER.lock().unwrap_or_else(|e| e.into_inner()).take();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_headless_with_ui_key_and_no_container_spawns_the_helper() {
        let key = Path::new("/data/srv-auth-key");
        assert!(should_spawn(ServerKind::Headless, false, Some(key), true));
        assert!(!should_spawn(ServerKind::Desktop, false, Some(key), true));
        assert!(!should_spawn(ServerKind::Web, false, Some(key), true));
        assert!(!should_spawn(ServerKind::Headless, true, Some(key), true), "a container");
        assert!(!should_spawn(ServerKind::Headless, false, None, true), "no key file to prove a channel with");
        assert!(!should_spawn(ServerKind::Headless, false, Some(key), false), "no UI to open");
    }

    #[test]
    fn the_helper_is_the_sibling_program_named_agentmux_tray() {
        let p = helper_path(Path::new("/opt/agentmux/bin/agentmux-srv"));
        assert_eq!(p.parent(), Some(Path::new("/opt/agentmux/bin")));
        assert_eq!(p.file_name().unwrap().to_string_lossy(), if cfg!(windows) { "agentmux-tray.exe" } else { "agentmux-tray" });
    }

    #[test]
    fn the_arguments_carry_the_port_key_channel_home_and_version() {
        let args = helper_args(7380, Path::new("/d/key"), "dev", Path::new("/d"), "0.60.88", true);
        assert_eq!(
            args,
            vec!["--port", "7380", "--key-file", "/d/key", "--channel", "dev", "--home", "/d", "--version", "0.60.88", "--login-start"]
        );
    }

    #[test]
    fn only_a_linux_service_start_passes_login_start() {
        assert!(login_start_from(Some(std::ffi::OsStr::new("7c1f")), true));
        assert!(!login_start_from(None, true), "no systemd invocation id");
        assert!(!login_start_from(Some(std::ffi::OsStr::new("")), true), "an empty id");
        assert!(!login_start_from(Some(std::ffi::OsStr::new("7c1f")), false), "only Linux retries a login host");
    }
}

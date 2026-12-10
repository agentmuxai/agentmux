// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The server's own browser client, run for this channel's server: `open`, `logout` and `sessions`. The flags `agentmux`
//! passes them, and running one with the person's terminal, or with its output taken back for a line of `status`. The server
//! does the work and proves its key: this program only hands the request on, and nothing here prints a key, a code or a token.

use std::process::{Command, Stdio};

use agentmux_common::win32::NoWindow;
use agentmux_common::DataPaths;

use crate::cli_output::fail;
use crate::{exe_dir, find_srv_in, running, state, winsvc_cli};

/// The flags the server's client takes from `open`'s.
pub fn client_args(print: bool, origin: Option<String>) -> Vec<String> {
    let mut args = Vec::new();
    if print {
        args.push("--print".to_string());
    }
    if let Some(origin) = origin {
        args.extend(["--origin".to_string(), origin]);
    }
    args
}

/// `agentmux-srv open` or `logout`, run for the server of this channel with the same terminal.
pub fn cmd_client(paths: &DataPaths, name: &str, extra: &[String]) -> i32 {
    run_client(paths, name, extra, false).0
}

/// Runs a client command of `agentmux-srv`. With `capture` its output comes back to the caller and nothing is shown;
/// without, it keeps the person's terminal. The code is the command's exit code.
pub fn run_client(paths: &DataPaths, name: &str, extra: &[String], capture: bool) -> (i32, String) {
    let live = running(paths);
    let target = match &live {
        Some(record) => {
            let srv = if record.srv.is_file() { record.srv.clone() } else { exe_dir().and_then(|d| find_srv_in(&d, None)).unwrap_or(record.srv.clone()) };
            Some((srv, record.web_port, record.key_file.clone()))
        }
        // A Windows service keeps its record where this account cannot read it, and the key where it can: its own client target.
        None => winsvc_cli::service_target(&paths.channel),
    };
    let Some((srv, port, key_file)) = target else {
        if !capture {
            warn!("AgentMux Headless is not running. Start it with `agentmux start`.");
        }
        return (1, String::new());
    };
    let mut command = Command::new(&srv);
    command.arg(name).args(["--port", &port.to_string(), "--key-file"]).arg(&key_file).args(extra);
    if let Some(state_file) = state::client_state_file(live.is_some(), &paths.instance_dir) {
        command.env("AGENTMUX_SERVER_STATE_FILE", state_file);
    }
    // Without `capture` the person's own console is kept: `open` asks them to confirm the page there, and `logout` and
    // `sessions` print their lines. With it the output is taken back instead, so no console is wanted, and a capture made
    // from a program with no console of its own would otherwise open one on the person's desktop.
    if capture {
        command.no_window();
        return match command.stdin(Stdio::null()).stderr(Stdio::null()).output() {
            Ok(out) => (out.status.code().unwrap_or(3), String::from_utf8_lossy(&out.stdout).into_owned()),
            Err(_) => (3, String::new()),
        };
    }
    match command.status() {
        Ok(s) => (s.code().unwrap_or(3), String::new()),
        Err(e) => (fail(&format!("cannot run {}: {e}", srv.display())), String::new()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sign_in_client_gets_only_what_it_was_asked_to_carry() {
        assert!(client_args(false, None).is_empty());
        assert_eq!(client_args(true, Some("http://127.0.0.1:8080".into())), vec!["--print", "--origin", "http://127.0.0.1:8080"]);
    }
}

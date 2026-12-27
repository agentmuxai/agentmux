// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What `agentmux status` says of the server of a channel (whether it runs, on which port, for how long, with which login
//! service and browsers, and why it is not running), and the wait `start` does for the server it started to answer, with the
//! end of its log when it does not. A line holds no key, code or token.

use std::time::{Duration, Instant};

use agentmux_common::DataPaths;

use crate::state::ServerState;
use crate::{account, browsers, logout_note, process, reach, running, service_here, state, winsvc_cli, START_WAIT, VERSION};

pub fn cmd_status(paths: &DataPaths, json: bool) -> i32 {
    let record = running(paths);
    let healthy = record.as_ref().is_some_and(|s| process::health_ok(s.web_port));
    let uptime = record.as_ref().map(|s| agentmux_common::time::now_secs_u64().saturating_sub(s.started_unix));
    let blocked = state::read_blocked(&paths.instance_dir).filter(|_| record.is_none());
    let service = service_here(paths).is_some();
    let browsers = if healthy { browsers::asked(paths) } else { None };
    let account = if healthy { account::asked(paths) } else { None };
    let reach = reach::read(&paths.channel, &paths.settings_file(), |k| std::env::var(k).ok());
    if json {
        println!(
            "{}",
            serde_json::json!({
                "running": record.is_some(),
                "answering": healthy,
                "channel": paths.channel,
                "pid": record.as_ref().map(|s| s.pid),
                "version": record.as_ref().map(|s| s.version.clone()),
                "installed_version": VERSION,
                "url": record.as_ref().map(ServerState::url),
                "uptime_secs": uptime,
                "data_dir": record.as_ref().map(|s| s.data_dir.clone()),
                "service": service,
                "reach": reach::json(&reach),
                "account": account,
                "browser_sessions": browsers.as_ref().map(|b| b.count),
                "browser_sessions_next_end_unix": browsers.as_ref().and_then(|b| b.next_end_unix()),
                "browser_confirms": browsers.as_ref().map(|b| b.confirms.clone()),
                "blocked": blocked.as_ref().map(|b| serde_json::json!({ "owner": b.owner, "reason": b.reason, "since_unix": b.since_unix, "what_to_do": b.sentence() })),
            })
        );
    } else if let Some(s) = &record {
        println!("AgentMux {} is {} (pid {}, channel {}, up {})", s.version, if healthy { "running" } else { "running but not answering yet" }, s.pid, s.channel, human_duration(uptime.unwrap_or(0)));
        println!("  open:  {}", s.url());
        println!("  data:  {}", s.data_dir.display());
        println!("  service: {}", service_line(service));
        for line in reach::lines(&reach, &paths.settings_file()) {
            println!("  {line}");
        }
        if let Some(b) = &browsers {
            browsers::print(b);
        }
        if let Some(a) = &account {
            println!("  account: {}", account::line(a));
        }
        if let Some(line) = logout_note::if_it_stops(paths, s.pid) {
            tell!("  {line}");
        }
        if s.version != VERSION {
            tell!("  installed version is {VERSION}: `agentmux restart` runs it");
        }
    } else if let Some(b) = &blocked {
        tell!("AgentMux is not running (channel {}). {}", paths.channel, b.sentence());
    } else if let Some(line) = winsvc_cli::installed_note(&paths.channel) {
        tell!("{line}");
    } else {
        tell!("AgentMux is not running (channel {}). Start it with `agentmux start`.", paths.channel);
    }
    if healthy { 0 } else { 1 }
}

/// What `status` says of the service: whether the server starts by itself at every login.
pub fn service_line(installed: bool) -> &'static str {
    if installed { "installed (starts at every login)" } else { "none (runs only when started)" }
}

pub fn human_duration(secs: u64) -> String {
    match secs {
        s if s < 90 => format!("{s}s"),
        s if s < 90 * 60 => format!("{}m", s / 60),
        s if s < 48 * 3600 => format!("{}h", s / 3600),
        s => format!("{}d", s / 86400),
    }
}

/// Wait until the server this start made answers. With a child of ours, only the record of that
/// child counts (a record left by an earlier server names another process); a service's start has
/// no child, and any record of a live server that answers is its.
pub fn wait_for_server(paths: &DataPaths, mut child: Option<std::process::Child>) -> i32 {
    let begun = Instant::now();
    loop {
        let mine = state::read(&paths.instance_dir).filter(|s| match &child {
            Some(c) => s.pid == c.id() || s.supervisor == Some(c.id()),
            None => process::is_server(s.pid),
        });
        // Asked before the port: once the server started here has ended, whatever answers there is another server.
        let ended = child.as_mut().and_then(|c| c.try_wait().ok().flatten());
        if let Some(s) = mine.filter(|_| ended.is_none()) {
            if process::health_ok(s.web_port) {
                println!("AgentMux is running: {}", s.url());
                tell!("Open it in your browser with: `agentmux open`");
                logout_note::say(paths, s.pid);
                return 0;
            }
        }
        if let Some(blocked) = state::read_blocked(&paths.instance_dir) {
            warn!("{}", blocked.sentence());
            return 3;
        }
        if let Some(status) = ended {
            warn!("AgentMux Headless stopped while starting ({status}). The end of its log:");
            show_log_tail(paths, 15);
            if log_mentions(paths, "Address already in use") {
                warn!("that port is in use by another program: choose another with `agentmux setup --port <port>`.");
            }
            return 3;
        }
        if begun.elapsed() > START_WAIT {
            warn!("AgentMux Headless has not answered after {} seconds; it is still starting. See `agentmux logs`.", START_WAIT.as_secs());
            return 3;
        }
        std::thread::sleep(Duration::from_millis(300));
    }
}

fn log_mentions(paths: &DataPaths, text: &str) -> bool {
    std::fs::read_to_string(state::log_path(&paths.instance_dir)).is_ok_and(|log| state::last_lines(&log, 15).iter().any(|l| l.contains(text)))
}

fn show_log_tail(paths: &DataPaths, lines: usize) {
    if let Ok(text) = std::fs::read_to_string(state::log_path(&paths.instance_dir)) {
        for line in state::last_lines(&text, lines) {
            eprintln!("  {line}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_says_whether_the_server_starts_at_every_login() {
        assert!(service_line(true).starts_with("installed") && service_line(true).contains("every login"));
        assert!(service_line(false).starts_with("none") && service_line(false).contains("only when started"));
    }

    #[test]
    fn durations_are_short() {
        assert_eq!(human_duration(5), "5s");
        assert_eq!(human_duration(600), "10m");
        assert_eq!(human_duration(3 * 3600), "3h");
        assert_eq!(human_duration(5 * 86400), "5d");
    }
}

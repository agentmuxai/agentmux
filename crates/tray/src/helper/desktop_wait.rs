// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A helper started with the service can come up before the desktop has handed its display to the
//! service manager, and a running process never sees it arrive. So it waits, then starts itself again
//! with the desktop's variables.

use std::io::Read as _;
use std::os::unix::process::CommandExt as _;
use std::process::Command;
use std::time::{Duration, Instant};

use crate::session::desktop_environment;

/// How often the service manager is asked: often while the login is likely under way, then rarely, as a
/// server that boots before anyone logs in waits as long as that takes.
const EARLY: Duration = Duration::from_secs(2);
const LATER: Duration = Duration::from_secs(30);
const EARLY_FOR: Duration = Duration::from_secs(120);

/// Returns only to quit: the helper could not be started again.
pub(super) fn wait() -> i32 {
    // The server ends the helper by closing its input, which is just as true while it waits.
    std::thread::spawn(|| {
        let _ = std::io::stdin().read(&mut [0u8; 32]);
        std::process::exit(0);
    });
    let started = Instant::now();
    loop {
        if let Some(variables) = shown().and_then(|s| desktop_environment(&s, |name| std::env::var(name).ok())) {
            let Ok(exe) = std::env::current_exe() else { return 0 };
            let failed = Command::new(exe).args(std::env::args_os().skip(1)).envs(variables).exec();
            eprintln!("agentmux-tray: could not start again in the desktop session: {failed}");
            return 0;
        }
        std::thread::sleep(if started.elapsed() < EARLY_FOR { EARLY } else { LATER });
    }
}

/// What the person's service manager hands to the programs it starts.
fn shown() -> Option<String> {
    let out = Command::new("systemctl").args(["--user", "show-environment"]).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

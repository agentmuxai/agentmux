// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A tmux server of a test's own, on a socket of its own, and a client attached to it on a terminal or from a pane of another. They end with
//! the test.

use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

pub(super) struct Tmux(PathBuf);

/// A client attached to a [`Tmux`].
pub(super) struct Attached {
    terminal: Child,
    pub(super) client: u32,
}

impl Tmux {
    /// One session that sleeps, with `env` in its environment. `None` where tmux is not installed.
    pub(super) fn start(socket: PathBuf, env: &[(&str, &str)]) -> Option<Tmux> {
        let tmux = Tmux(socket);
        tmux.run(&["-f", "/dev/null", "new-session", "-d", "sleep 60"], env).map(|_| tmux)
    }

    fn run(&self, args: &[&str], env: &[(&str, &str)]) -> Option<String> {
        let out = Command::new("tmux").arg("-S").arg(&self.0).args(args).envs(env.iter().copied()).env("TERM", "xterm-256color").env_remove("TMUX").output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
    }

    fn number(&self, args: &[&str]) -> Option<u32> {
        self.run(args, &[])?.parse().ok()
    }

    /// The process its session runs.
    pub(super) fn pane(&self) -> u32 {
        self.number(&["display-message", "-p", "#{pane_pid}"]).expect("the pane's process")
    }

    pub(super) fn attach(&self) -> Attached {
        self.on_a_terminal("attach")
    }

    /// A server started by the client that is attached to it, as `tmux` typed in a terminal does. `None` where tmux is not installed.
    pub(super) fn start_attached(socket: PathBuf) -> Option<(Tmux, Attached)> {
        Command::new("tmux").arg("-V").output().ok()?;
        let tmux = Tmux(socket);
        let client = tmux.on_a_terminal("-f /dev/null new-session 'sleep 60'");
        Some((tmux, client))
    }

    fn on_a_terminal(&self, command: &str) -> Attached {
        let command = format!("tmux -S {} {command}", self.0.display());
        let terminal = Command::new("script").args(["-qc", &command, "/dev/null"]).env("TERM", "xterm-256color").env_remove("TMUX").stdin(Stdio::piped()).stdout(Stdio::null()).spawn();
        let mut attached = Attached { terminal: terminal.expect("start script"), client: 0 };
        attached.client = self.first_client();
        attached
    }

    /// Attaches a client that runs in a pane of `outer`, and answers its process.
    pub(super) fn attach_from(&self, outer: &Tmux) -> u32 {
        let attach = format!("exec env -u TMUX tmux -S {} attach", self.0.display());
        outer.run(&["new-window", "-d", &attach], &[]).expect("open a window");
        self.first_client()
    }

    fn first_client(&self) -> u32 {
        let until = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(client) = self.number(&["list-clients", "-F", "#{client_pid}"]) {
                return client;
            }
            assert!(Instant::now() < until, "the client did not attach");
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

impl Drop for Tmux {
    fn drop(&mut self) {
        self.run(&["kill-server"], &[]);
    }
}

impl Attached {
    /// The process the terminal was started as.
    pub(super) fn terminal(&self) -> u32 {
        self.terminal.id()
    }
}

impl Drop for Attached {
    fn drop(&mut self) {
        let _ = self.terminal.kill();
        let _ = self.terminal.wait();
    }
}

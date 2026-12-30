// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What this launcher started on macOS and Linux, ended before it says it stopped because of a fault
//! (`last_words::run_or_say`): a box must not be up over windows and a server that nothing looks after.
//!
//! Windows keeps no such record: the processes are in the launcher's job object, whose one handle `run_windows`
//! holds, so a fault closes it as it unwinds (`job_object::JobHandle`), and that ends them all.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How long the window process has to leave after SIGTERM, as at an ordinary end.
const WINDOW_GRACE: Duration = Duration::from_millis(1500);

/// The record the supervisor keeps.
pub(crate) static STARTED: Started = Started(Mutex::new(Record { window: None, server: None, socket: None }));

pub(crate) struct Started(Mutex<Record>);

struct Record {
    /// The window process: it leads its own group, with its render processes in it.
    window: Option<u32>,
    /// The server, and the data folder that says which agents it left running.
    server: Option<(u32, PathBuf)>,
    socket: Option<PathBuf>,
}

impl Started {
    fn record(&self) -> std::sync::MutexGuard<'_, Record> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn window(&self, pid: u32) {
        self.record().window = Some(pid).filter(|&p| p != 0);
    }

    pub(crate) fn server(&self, pid: u32, data_dir: &Path) {
        self.record().server = Some((pid, data_dir.to_path_buf()));
    }

    pub(crate) fn socket(&self, path: &Path) {
        self.record().socket = Some(path.to_path_buf());
    }

    /// Ends the window process, then the server by its ordinary stop, and lets the single-instance socket go.
    pub(crate) fn end(&self) {
        let (window, server, socket) = {
            let mut record = self.record();
            (record.window.take(), record.server.take(), record.socket.take())
        };
        if let Some(pid) = window {
            stop(pid, true, WINDOW_GRACE);
        }
        if let Some((pid, data_dir)) = server {
            // Its stdin closed as the fault unwound, which stops it; SIGTERM does the same.
            stop(pid, false, agentmux_common::process::SRV_EXIT_WAIT);
            let _ = agentmux_common::agent_roots::kill_orphans(&data_dir, pid);
        }
        if let Some(path) = socket {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// SIGTERM, up to `grace` to leave, then SIGKILL. `group`: to its whole process group, and what is left of the group
/// is killed even when the leader has gone; otherwise the group is killed only when the leader would not leave.
/// Nothing is signalled for a child already reaped: its number may be another's by now.
fn stop(pid: u32, group: bool, grace: Duration) {
    let id = pid as libc::pid_t;
    // SAFETY: waitpid with a null status pointer touches no memory; it answers only about this process's children.
    let waited = |flags| unsafe { libc::waitpid(id, std::ptr::null_mut(), flags) };
    let mut state = waited(libc::WNOHANG);
    if state < 0 {
        return;
    }
    if state == 0 {
        if group {
            let _ = agentmux_common::process::signal_process_group(pid, libc::SIGTERM);
        } else {
            // SAFETY: kill(2) on our own unreaped child.
            unsafe { libc::kill(id, libc::SIGTERM) };
        }
        let deadline = Instant::now() + grace;
        while state == 0 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
            state = waited(libc::WNOHANG);
        }
    }
    if group || state == 0 {
        let _ = agentmux_common::process::signal_process_group(pid, libc::SIGKILL);
    }
    if state == 0 {
        waited(0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A program that leaves on SIGTERM, leading a group of its own (`group` 0) or in another's.
    fn sleeper(group: u32) -> u32 {
        let child = tokio::process::Command::new("sleep").arg("30").process_group(group as i32).spawn();
        child.expect("spawn sleep").id().expect("a pid")
    }

    fn running(pid: u32) -> bool {
        // SAFETY: as in `stop`.
        unsafe { libc::waitpid(pid as libc::pid_t, std::ptr::null_mut(), libc::WNOHANG) == 0 }
    }

    #[test]
    fn what_was_started_is_gone_when_the_box_is_up() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("launcher.sock");
        std::fs::write(&socket, "").unwrap();
        let started = Started(Mutex::new(Record { window: None, server: None, socket: None }));
        let pids = std::cell::Cell::new([0; 3]);
        let mut at_the_box = None;
        let faulted = crate::last_words::faulted(
            || {
                tokio::runtime::Runtime::new().unwrap().block_on(async {
                    let window = sleeper(0);
                    let renderer = sleeper(window);
                    let server = sleeper(0);
                    started.window(window);
                    started.server(server, dir.path());
                    started.socket(&socket);
                    pids.set([window, renderer, server]);
                    tokio::task::yield_now().await;
                    panic!("test fault");
                })
            },
            || started.end(),
            |_, _| {
                // The group's other member is killed, not waited for: a moment to die.
                let deadline = Instant::now() + Duration::from_secs(1);
                while pids.get().into_iter().any(running) && Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(20));
                }
                at_the_box = Some((pids.get().map(running), socket.exists()));
            },
        );
        assert!(faulted);
        assert!(pids.get().iter().all(|&p| p != 0));
        assert_eq!(at_the_box, Some(([false; 3], false)), "(window, its renderer, server), socket");
    }
}

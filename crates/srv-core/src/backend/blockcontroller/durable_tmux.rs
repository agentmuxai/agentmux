// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The tmux transport of a durable SSH pane (tmux support spec
//! `docs/specs/SPEC_TMUX_SUPPORT_2026_12_05.md` §4.4): a tmux client on the pane's own pty,
//! reconnected with the durable controller's backoff, ending its session when the pane closes.
//!
//! It is the second transport beside `durable_ssh`'s framed helper channel, and the pane uses it
//! when AgentMux's helper cannot be used on the host but the host has tmux 2.1 or newer (§4.5).
//! What it shares with the helper path is not a protocol but the behaviour: the reconnect
//! backoff, the "Disconnected by the user" hold, the login-refused stop, the output appended to
//! the pane's `term` file, and `remote:backend` in the block's meta.
//!
//! The session is AgentMux's own (§4.2, §4.3): `-L agentmux`, `-f /dev/null`, `-u`, and the
//! options `attach_argv` builds, so the person never sees their own tmux configuration here.

use std::io::{Read as _, Write as _};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use agentmux_remote::frame::Frame;
use portable_pty::{native_pty_system, CommandBuilder, PtySize};
use tokio::sync::{mpsc, watch};

use super::durable_mode::Backend;
use super::durable_ssh::{
    append_checked, backoff, login_refused, note_backend, Done, Leave, EXIT_SSH_FAILED,
};
use crate::backend::eventbus::EventBus;
use crate::backend::mps;
use crate::backend::remote::host::HostSsh;
use crate::backend::storage::filestore::FileStore;
use crate::backend::storage::store::Store;
use crate::backend::tmux::{self, SessionName, Version};

/// One pane's tmux run: what the durable controller has and the tmux path needs.
pub(super) struct TmuxClient {
    pub block_id: String,
    pub conn: String,
    pub host: HostSsh,
    pub session: String,
    pub size: (u16, u16),
    pub broker: Option<Arc<mps::Broker>>,
    pub filestore: Option<Arc<FileStore>>,
    /// Set when the pane has to become a plain SSH terminal instead.
    pub plain: Arc<AtomicBool>,
    /// `term:tmuxfallback` for this connection (§4.5).
    pub allowed: bool,
    /// The `tmux:path` override (§3.1), if the person set one.
    pub path_override: Option<String>,
    pub mstore: Option<Arc<Store>>,
    pub event_bus: Option<Arc<EventBus>>,
    /// The tmux this run found on the host, once the probe has answered.
    pub tmux: Option<(String, Version)>,
}

impl TmuxClient {
    /// Connect, and reconnect for as long as the pane wants the session (§4.4). `Some` when the
    /// session's shell ended and the pane should show it done; `None` when the pane left, or when
    /// tmux cannot be used here and the pane becomes a plain SSH terminal (`plain` is set).
    pub(super) async fn run(
        mut self,
        mut input_rx: mpsc::UnboundedReceiver<Frame>,
        mut leave_rx: watch::Receiver<Leave>,
        stopped: Box<dyn FnOnce(Done) + Send>,
    ) -> Option<Done> {
        let Some((path, version)) = self.probe().await else {
            // Asked and it cannot be used: remembered, so the pane's restart becomes a plain
            // terminal rather than coming back to this controller and the same failed probe
            // (resync_steps' start condition and the fallback's guard must agree).
            if self.allowed {
                tmux::note_missing(&self.conn);
            }
            self.note(&format!(
                "AgentMux's helper isn't used on {} and it has no tmux 2.1 or newer, so this is a plain SSH terminal: it ends if the connection drops.",
                self.conn
            ))
            .await;
            self.record(Backend::Plain);
            self.plain.store(true, Ordering::SeqCst);
            return None;
        };
        let Ok(name) = SessionName::from_id(&self.session) else {
            self.note(
                "This pane's session id cannot name a tmux session, so this is a plain SSH terminal.",
            )
            .await;
            self.record(Backend::Plain);
            self.plain.store(true, Ordering::SeqCst);
            return None;
        };
        self.record(Backend::Tmux);
        self.note(&format!(
            "Keeping this session in tmux on {} because AgentMux's helper isn't available.",
            self.conn
        ))
        .await;
        let mut attempt = 0u32;
        let mut noted_drop = false;
        let mut reconnecting = false;
        loop {
            let how = *leave_rx.borrow();
            if how != Leave::Stay {
                if how == Leave::End {
                    self.kill_session(&path, &name).await;
                }
                return None;
            }
            // Keystrokes typed while disconnected are not replayed; the last
            // size is kept.
            while let Ok(f) = input_rx.try_recv() {
                if let Frame::Resize { cols, rows } = f {
                    self.size = (cols, rows);
                }
            }
            match self
                .once(
                    &path,
                    version,
                    &name,
                    &mut input_rx,
                    &mut leave_rx,
                    reconnecting,
                )
                .await
            {
                // The tmux client ended by itself: the session's shell exited
                // (tmux destroys the session with it).
                Ended::Exited(code) => {
                    return Some(Done {
                        code,
                        session_over: true,
                    })
                }
                Ended::EndedHere => {
                    // The pane ended the session (closed, or a signal): end it on the host too,
                    // or it runs there with nothing able to reach it.
                    self.kill_session(&path, &name).await;
                    return Some(Done {
                        code: -1,
                        session_over: true,
                    });
                }
                Ended::Left => return None,
                Ended::Dropped {
                    code,
                    attached,
                    stderr,
                } => {
                    if code == Some(EXIT_SSH_FAILED) && login_refused(&stderr) {
                        let why = stderr
                            .lines()
                            .rev()
                            .find(|l| login_refused(l))
                            .unwrap_or("")
                            .trim();
                        let line =
                            format!("Could not log in to {} ({why}). Press to try again.", self.conn);
                        return self
                            .wait_for_user(&line, &mut leave_rx, stopped, &path, &name)
                            .await;
                    }
                    if crate::backend::remote::link::held(&self.conn) {
                        let line = crate::backend::remote::link::disconnected_note(&self.conn);
                        return self
                            .wait_for_user(&line, &mut leave_rx, stopped, &path, &name)
                            .await;
                    }
                    // A client that drew something attached: the next drop is a new failure,
                    // with a fresh backoff and a fresh note (as the helper loop does).
                    if attached {
                        attempt = 0;
                        noted_drop = false;
                    }
                    if !noted_drop {
                        let why = stderr.lines().last().unwrap_or("").trim().to_string();
                        let why = if why.is_empty() {
                            String::new()
                        } else {
                            format!(" ({why})")
                        };
                        self.note(&format!(
                            "Disconnected from {}{why}; reconnecting…",
                            self.conn
                        ))
                        .await;
                        noted_drop = true;
                    }
                    reconnecting = true;
                    let wait = backoff(attempt);
                    attempt = attempt.saturating_add(1);
                    tokio::select! {
                        _ = tokio::time::sleep(wait) => {}
                        _ = leave_rx.changed() => {}
                    }
                }
            }
        }
    }

    /// The tmux on this host when `term:tmuxfallback` allows it and the probe finds 2.1 or newer
    /// (§4.5): `(program, version)`, asked once per run.
    async fn probe(&mut self) -> Option<(String, Version)> {
        if !self.allowed || tmux::known_missing(&self.conn) {
            return None;
        }
        if let Some(found) = &self.tmux {
            return Some(found.clone());
        }
        match tmux::probe_cached(&self.conn, self.path_override.as_deref()).await {
            Ok(probe) if probe.version().supports_fallback() => {
                let found = (probe.path().to_string(), probe.version());
                self.tmux = Some(found.clone());
                Some(found)
            }
            _ => None,
        }
    }

    /// Stay (a refused login, a link the person disconnected) until the pane leaves: closing it
    /// still ends the session, and a restart replaces this run.
    async fn wait_for_user(
        &mut self,
        line: &str,
        leave_rx: &mut watch::Receiver<Leave>,
        stopped: Box<dyn FnOnce(Done) + Send>,
        path: &str,
        name: &SessionName,
    ) -> Option<Done> {
        self.note(line).await;
        stopped(Done {
            code: EXIT_SSH_FAILED,
            session_over: false,
        });
        loop {
            if leave_rx.changed().await.is_err() {
                return None;
            }
            // Copied out of the watch before any await: a `Ref` held across
            // one makes the pane's run future non-Send.
            let how = *leave_rx.borrow();
            match how {
                Leave::Stay => {}
                Leave::Detach => return None,
                Leave::End => {
                    self.kill_session(path, name).await;
                    return None;
                }
            }
        }
    }

    /// One tmux client on the pane's pty, until it ends or the pane leaves. The client's screen
    /// is what the pane shows, exactly as a person attaching by hand would see (§4.4).
    async fn once(
        &mut self,
        program: &str,
        version: Version,
        name: &SessionName,
        input_rx: &mut mpsc::UnboundedReceiver<Frame>,
        leave_rx: &mut watch::Receiver<Leave>,
        reconnecting: bool,
    ) -> Ended {
        let words = tmux::attach_words(name, tmux::PANE_TERM, version);
        let mut args = crate::backend::remote::ssh::launch(
            &self.host.dest,
            program,
            &words,
            "",
            self.host.control_dir.as_deref(),
        );
        if self.host.env.is_empty() {
            // Nowhere to ask: never prompt (as `HostSsh::command`).
            args.insert(1, "-oBatchMode=yes".to_string());
        }
        let mut command = CommandBuilder::new(self.host.ssh_path.as_os_str());
        command.args(&args);
        for (key, value) in &self.host.env {
            command.env(key, value);
        }
        command.env("TERM", tmux::PANE_TERM);
        crate::backend::pane_env::sanitize_pty_command(&mut command);
        let pty_size = PtySize {
            rows: self.size.1.max(1),
            cols: self.size.0.max(1),
            pixel_width: 0,
            pixel_height: 0,
        };
        let pair = match native_pty_system().openpty(pty_size) {
            Ok(pair) => pair,
            Err(e) => {
                return Ended::Dropped {
                    code: None,
                    attached: false,
                    stderr: format!("could not open a terminal for tmux: {e}"),
                }
            }
        };
        let mut child = match pair.slave.spawn_command(command) {
            Ok(child) => child,
            Err(e) => {
                return Ended::Dropped {
                    code: None,
                    attached: false,
                    stderr: format!("could not start ssh for tmux: {e}"),
                }
            }
        };
        drop(pair.slave);
        if let Some(pid) = child.process_id() {
            crate::backend::process_tracker::registry::track_spawned(&self.block_id, pid);
        }
        let master = pair.master;
        let Ok(reader) = master.try_clone_reader() else {
            let _ = child.kill();
            return Ended::Dropped {
                code: None,
                attached: false,
                stderr: "could not read the tmux client's terminal".to_string(),
            };
        };
        let Ok(mut writer) = master.take_writer() else {
            let _ = child.kill();
            return Ended::Dropped {
                code: None,
                attached: false,
                stderr: "could not write to the tmux client's terminal".to_string(),
            };
        };
        // The pty is read on a blocking thread, as every pane pty is; its end
        // (the child closed it) is the channel closing.
        let (tx, mut rx) = mpsc::channel::<Vec<u8>>(64);
        let read_task = tokio::task::spawn_blocking(move || {
            let mut reader = reader;
            let mut buf = vec![0u8; 64 * 1024];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if tx.blocking_send(buf[..n].to_vec()).is_err() {
                            break;
                        }
                    }
                }
            }
        });
        let mut saw_output = false;
        let mut note_reconnected = reconnecting;
        // The last bytes the client wrote, which is where ssh's own reason (a
        // refused login) appears: on a pty, ssh's stderr is part of the stream.
        let mut tail: Vec<u8> = Vec::new();
        let mut left: Option<Leave> = None;
        loop {
            tokio::select! {
                chunk = rx.recv() => match chunk {
                    Some(bytes) => {
                        saw_output = true;
                        if note_reconnected {
                            self.note(&format!("Reconnected to {}.", self.conn)).await;
                            note_reconnected = false;
                        }
                        tail.extend_from_slice(&bytes);
                        if tail.len() > 4096 {
                            let cut = tail.len() - 4096;
                            tail.drain(..cut);
                        }
                        if !self.append(bytes).await {
                            break;
                        }
                    }
                    None => break,
                },
                frame = input_rx.recv() => {
                    match frame {
                        None => {
                            let how = *leave_rx.borrow();
                            left = Some(if how == Leave::Stay { Leave::Detach } else { how });
                            break;
                        }
                        Some(Frame::Input(data)) => {
                            if writer.write_all(&data).is_err() {
                                break;
                            }
                        }
                        Some(Frame::Resize { cols, rows }) => {
                            self.size = (cols, rows);
                            let _ = master.resize(PtySize {
                                rows: rows.max(1),
                                cols: cols.max(1),
                                pixel_width: 0,
                                pixel_height: 0,
                            });
                        }
                        Some(Frame::End) => {
                            left = Some(Leave::End);
                            break;
                        }
                        Some(_) => {}
                    }
                }
                changed = leave_rx.changed() => {
                    let how = if changed.is_ok() { *leave_rx.borrow() } else { Leave::Detach };
                    if how != Leave::Stay {
                        left = Some(how);
                        break;
                    }
                }
            }
        }
        let _ = writer.flush();
        drop(writer);
        if let Some(how) = left {
            let _ = child.kill();
            let _ = tokio::task::spawn_blocking(move || {
                let mut child = child;
                child.wait()
            })
            .await;
            let _ = read_task.await;
            return if how == Leave::End {
                Ended::EndedHere
            } else {
                Ended::Left
            };
        }
        // The client's output ended: its exit says why. tmux exits 0 when the
        // session's shell ended, ssh exits 255 when the link failed.
        let status = tokio::task::spawn_blocking(move || {
            let mut child = child;
            child.wait()
        })
        .await
        .ok()
        .and_then(Result::ok);
        let _ = read_task.await;
        let code = status.map(|s| {
            if s.success() {
                0
            } else {
                s.exit_code() as i32
            }
        });
        let stderr = String::from_utf8_lossy(&tail).into_owned();
        if code == Some(0) {
            Ended::Exited(0)
        } else {
            Ended::Dropped {
                code,
                attached: saw_output,
                stderr,
            }
        }
    }

    /// End the pane's tmux session on the host (§4.4): `kill-session` over one short ssh. Best
    /// effort and bounded; a session already gone is not an error.
    async fn kill_session(&self, program: &str, name: &SessionName) {
        let mut words = tmux::Socket::agentmux().options();
        words.extend(tmux::kill_session_argv(name));
        let Some(remote) = crate::backend::remote::ssh::remote_command(program, &words, "") else {
            return;
        };
        let mut cmd = self.host.command(&remote);
        cmd.stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        if let Ok(mut child) = cmd.spawn() {
            let _ = tokio::time::timeout(Duration::from_secs(10), child.wait()).await;
        }
    }

    /// Record which backend holds this pane's session (`remote:backend`, §4.5).
    fn record(&self, backend: Backend) {
        note_backend(&self.mstore, &self.event_bus, &self.block_id, backend);
    }

    /// Append to the pane's terminal, exactly as a PTY's output is appended.
    async fn append(&self, data: Vec<u8>) -> bool {
        let (Some(broker), Some(fs)) = (self.broker.clone(), self.filestore.clone()) else {
            return false;
        };
        let block_id = self.block_id.clone();
        tokio::task::spawn_blocking(move || append_checked(&broker, &fs, &block_id, &data))
            .await
            .unwrap_or(false)
    }

    /// A line from AgentMux in the pane (`pane_note`).
    async fn note(&self, text: &str) {
        let _ = self.append(super::pane_note(text)).await;
    }
}

/// How one tmux client ended: the same shape the helper path uses.
enum Ended {
    /// The session's shell exited with this code.
    Exited(i32),
    /// The pane left (detach or end) because it was stopped or closed.
    Left,
    /// The pane's own input ended the session (a signal).
    EndedHere,
    /// The link dropped or stalled: its exit code, whether anything was drawn,
    /// and the last bytes it wrote (where ssh's own reason appears).
    Dropped {
        code: Option<i32>,
        attached: bool,
        stderr: String,
    },
}

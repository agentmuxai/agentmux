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
    append_checked, backoff, login_refused, note_backend, note_let_go, Done, Leave, EXIT_SSH_FAILED, OWN_CLIENT_GONE,
};
use crate::backend::eventbus::EventBus;
use crate::backend::mps;
use crate::backend::remote::host::HostSsh;
use crate::backend::storage::filestore::FileStore;
use crate::backend::storage::store::Store;
use crate::backend::tmux::{self, SessionName, Version};

/// What a tmux client draws first: the switch to the terminal's alternate screen (`smcup` of `PANE_TERM`).
const TMUX_SCREEN: &[u8] = b"\x1b[?1049h";
/// A client still running this long after its first words has attached, whatever it drew: an `ssh` that says why it failed
/// ends right after. Terminal codes alone are no words: Windows' ConPTY sends some before `ssh` has said anything.
const ATTACHED_AFTER: Duration = Duration::from_secs(3);
/// How often a running client is asked whether it has ended.
const EXIT_POLL: Duration = Duration::from_millis(100);
/// An ended client's output is read until none has come for this long,
const DRAIN_QUIET: Duration = Duration::from_millis(250);
/// and for no longer than this, whatever still writes to its pty.
const DRAIN_MAX: Duration = Duration::from_secs(2);
/// How long the reader of a closed pty is waited for.
const READER_WAIT: Duration = Duration::from_secs(1);

/// Shows the pane done. `begin` takes it when a refused login stops the probe.
type Stopped = Box<dyn FnOnce(Done) + Send>;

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
        stopped: Stopped,
    ) -> Option<Done> {
        let Some((path, name, version, stopped)) = self.begin(&mut leave_rx, stopped).await else {
            return None;
        };
        let mut attempt = 0u32;
        let mut noted_drop = false;
        let mut reconnecting = false;
        loop {
            let how = *leave_rx.borrow();
            if how != Leave::Stay {
                if how == Leave::End {
                    self.end_detached(&path, &name).await;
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
                Ended::EndedHere => return Some(self.end_session(&path, &name, false).await),
                Ended::ClosedAfterDrop => {
                    return Some(self.end_session(&path, &name, true).await)
                }
                Ended::Left => return None,
                Ended::Detached => return self.let_go(&mut leave_rx, stopped).await,
                Ended::Dropped {
                    code,
                    attached,
                    stderr,
                } => {
                    // A refused login, or a link the person disconnected: stop asking on our
                    // own and say why, as the helper path does.
                    if let Some(line) = self.stop_after_drop(code, &stderr) {
                        return self
                            .wait_for_user(&line, &mut leave_rx, stopped, Some((&path, &name)))
                            .await;
                    }
                    // The client had attached: the next drop is a new failure,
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

    /// What the run needs before a client can start: the tmux on the host and the pane's session
    /// (§4.2, §4.5), said in the pane and recorded in its meta. `None` when tmux cannot be used
    /// here (`plain` is set for the caller's fallback) or the pane left while the host was
    /// unreachable.
    async fn begin(
        &mut self,
        leave_rx: &mut watch::Receiver<Leave>,
        stopped: Stopped,
    ) -> Option<(String, SessionName, Version, Stopped)> {
        let mut attempt = 0u32;
        let mut noted = false;
        let found = loop {
            if !self.allowed || tmux::known_missing(&self.conn) {
                break None;
            }
            if let Some(found) = &self.tmux {
                break Some(found.clone());
            }
            match tmux::probe_cached_with(
                &self.conn,
                self.path_override.as_deref(),
                &self.host.env,
            )
            .await
            {
                Ok(probe) if probe.version().supports_fallback() => {
                    let found = (probe.path().to_string(), probe.version());
                    self.tmux = Some(found.clone());
                    break Some(found);
                }
                // A definite answer (not found, too old) is remembered, so the pane's restart
                // becomes a plain terminal rather than coming back to the same failed probe
                // (resync_steps' start condition and the fallback's guard must agree).
                Ok(_) => {
                    tmux::note_missing(&self.conn);
                    break None;
                }
                Err(error) if error.is_definite_missing() => {
                    tmux::note_missing(&self.conn);
                    break None;
                }
                // A refused or cancelled login would only open the password dialog again.
                // Say why once and wait, as a dropped client already does.
                Err(error) if probe_refused(&error) => {
                    self.hold_for_login(&error, leave_rx, stopped).await;
                    return None;
                }
                // The host could not be asked (a timeout, a dropped link, no ssh here). The
                // session may well be there, so say so once and wait, as the helper path
                // reconnects, instead of turning the pane plain and abandoning it; a pane
                // that closes meanwhile leaves this.
                Err(_) => {
                    if !noted {
                        self.note(&format!(
                            "Waiting for {} to answer before reattaching the tmux session…",
                            self.conn
                        ))
                        .await;
                        noted = true;
                    }
                    let wait = backoff(attempt);
                    attempt = attempt.saturating_add(1);
                    tokio::select! {
                        _ = tokio::time::sleep(wait) => {}
                        _ = leave_rx.changed() => {}
                    }
                    let how = *leave_rx.borrow();
                    if how != Leave::Stay {
                        return None;
                    }
                }
            }
        };
        let Some((path, version)) = found else {
            self.note(&format!(
                "AgentMux's helper isn't used on {}, so this is a plain SSH terminal: it ends if the connection drops.",
                self.conn
            ))
            .await;
            self.record(Backend::Plain);
            super::durable_mode::note_plain_next(&self.block_id);
            self.plain.store(true, Ordering::SeqCst);
            return None;
        };
        let Ok(name) = SessionName::from_id(&self.session) else {
            self.note(
                "This pane's session id cannot name a tmux session, so this is a plain SSH terminal.",
            )
            .await;
            self.record(Backend::Plain);
            super::durable_mode::note_plain_next(&self.block_id);
            self.plain.store(true, Ordering::SeqCst);
            return None;
        };
        self.record(Backend::Tmux);
        self.note(&format!(
            "Keeping this session in tmux on {} because AgentMux's helper isn't available.",
            self.conn
        ))
        .await;
        Some((path, name, version, stopped))
    }

    /// A probe that cannot log in. One line, the pane shown done with the session kept, and no
    /// further probe until the pane leaves. Closing it leaves at once, without another ssh.
    async fn hold_for_login(
        &mut self,
        error: &tmux::ProbeError,
        leave_rx: &mut watch::Receiver<Leave>,
        stopped: Stopped,
    ) {
        let why = match error {
            tmux::ProbeError::Connection { detail, .. } => detail.as_str(),
            _ => "",
        };
        self.note(&format!(
            "Could not log in to {} ({why}). Press Enter to try again.",
            self.conn
        ))
        .await;
        stopped(Done {
            code: EXIT_SSH_FAILED,
            session_over: false,
        });
        loop {
            if *leave_rx.borrow() != Leave::Stay {
                return;
            }
            if leave_rx.changed().await.is_err() {
                return;
            }
        }
    }

    /// Why the pane should stop trying on its own after a dropped client (`Some(line)` to show
    /// and stay), or `None` to back off and reconnect: a refused login would only fail again (or
    /// ask again), and a link the person disconnected must not be re-made behind their back.
    fn stop_after_drop(&self, code: Option<i32>, stderr: &str) -> Option<String> {
        if code == Some(EXIT_SSH_FAILED) && login_refused(stderr) {
            let why = stderr
                .lines()
                .rev()
                .find(|l| login_refused(l))
                .unwrap_or("")
                .trim();
            return Some(format!(
                "Could not log in to {} ({why}). Press Enter to try again.",
                self.conn
            ));
        }
        if crate::backend::remote::link::held(&self.conn) {
            return Some(crate::backend::remote::link::disconnected_note(&self.conn));
        }
        None
    }

    /// Opened somewhere else (another attach detaches this one), or detached by hand. Taking it back would throw the other
    /// one out, and it is not this pane's to end any more.
    async fn let_go(&mut self, leave_rx: &mut watch::Receiver<Leave>, stopped: Stopped) -> Option<Done> {
        let line = super::durable_ssh::let_go_note(&self.conn);
        note_let_go(&self.mstore, &self.event_bus, &self.block_id, Some(&self.conn));
        self.wait_for_user(&line, leave_rx, stopped, None).await
    }

    /// Stay (a refused login, a link the person disconnected) until the pane leaves: closing it
    /// still ends the session (`ends`: the tmux and the session; `None` when it isn't the pane's any
    /// more), and a restart replaces this run.
    async fn wait_for_user(
        &mut self,
        line: &str,
        leave_rx: &mut watch::Receiver<Leave>,
        stopped: Box<dyn FnOnce(Done) + Send>,
        ends: Option<(&str, &SessionName)>,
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
                    if let Some((path, name)) = ends {
                        self.end_detached(path, name).await;
                    }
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
        let mut client = match self.start_client(program, version, name) {
            Ok(client) => client,
            Err(ended) => return ended,
        };
        let (left, tail, attached, store_failed) = self
            .pump(&mut client, input_rx, leave_rx, reconnecting)
            .await;
        self.finish(client, left, tail, attached, store_failed)
            .await
    }

    /// Start the tmux client on a pty, with the pane's terminal, and its reader task.
    fn start_client(
        &mut self,
        program: &str,
        version: Version,
        name: &SessionName,
    ) -> Result<Client, Ended> {
        let words = tmux::attach_words(name, tmux::PANE_TERM, version);
        let (shell, words) = tmux::with_utf8_ctype(program, words);
        let mut args = crate::backend::remote::ssh::launch(
            &self.host.dest,
            shell,
            &words,
            "",
            self.host.control_dir.as_deref(),
        );
        if self.host.env.is_empty() {
            // Nowhere to ask: never prompt (as `HostSsh::command`).
            args.insert(1, "-oBatchMode=yes".to_string());
        }
        let ssh = &self.host.ssh_path;
        let mut command = CommandBuilder::new(ssh);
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
        let pair = native_pty_system().openpty(pty_size).map_err(|e| Ended::Dropped {
            code: None,
            attached: false,
            stderr: format!("could not open a terminal for tmux: {e}"),
        })?;
        let mut child = pair
            .slave
            .spawn_command(command)
            .map_err(|e| Ended::Dropped {
                code: None,
                attached: false,
                stderr: format!("could not start ssh for tmux: {e}"),
            })?;
        drop(pair.slave);
        if let Some(pid) = child.process_id() {
            crate::backend::process_tracker::registry::track_spawned(&self.block_id, pid);
        }
        let master = pair.master;
        let reader = master.try_clone_reader().map_err(|_| {
            let _ = child.kill();
            Ended::Dropped {
                code: None,
                attached: false,
                stderr: "could not read the tmux client's terminal".to_string(),
            }
        })?;
        let writer = master.take_writer().map_err(|_| {
            let _ = child.kill();
            Ended::Dropped {
                code: None,
                attached: false,
                stderr: "could not write to the tmux client's terminal".to_string(),
            }
        })?;
        // The pty is read on a blocking thread, as every pane pty is; its end
        // (the child closed it) is the channel closing.
        let (tx, rx) = mpsc::channel::<Vec<u8>>(64);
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
        Ok(Client {
            child,
            master,
            writer,
            rx,
            read_task,
            drew_screen: false,
        })
    }

    /// Move the pane's input to the client and its output to the pane until one side stops: the
    /// pane left (`Some`), or the client or its terminal ended (`None`). Returns what was drawn last,
    /// where ssh's own reason appears, and whether the client attached: ssh runs in the same
    /// terminal, so its error is output too and is no sign of that.
    async fn pump(
        &mut self,
        client: &mut Client,
        input_rx: &mut mpsc::UnboundedReceiver<Frame>,
        leave_rx: &mut watch::Receiver<Leave>,
        reconnecting: bool,
    ) -> (Option<Leave>, Vec<u8>, bool, bool) {
        let mut attached = false;
        let mut first_words: Option<tokio::time::Instant> = None;
        let mut tail: Vec<u8> = Vec::new();
        let mut left: Option<Leave> = None;
        // Set when the pane's terminal could not be written: the client is dropped and replaced
        // (as the helper path drops its ssh on a failed append), rather than left running with
        // nobody reading it.
        let mut store_failed = false;
        let mut end = ClientEnd::new();
        loop {
            tokio::select! {
                _ = end.read_out(client.child.as_mut()) => break,
                chunk = client.rx.recv() => match chunk {
                    Some(bytes) => {
                        end.last_output = tokio::time::Instant::now();
                        tail.extend_from_slice(&bytes);
                        if first_words.is_none() && has_words(&tail) {
                            first_words = Some(end.last_output);
                        }
                        if !client.drew_screen && tail.windows(TMUX_SCREEN.len()).any(|w| w == TMUX_SCREEN) {
                            client.drew_screen = true;
                            if !attached {
                                attached = true;
                                self.note_attached(reconnecting).await;
                            }
                        }
                        if tail.len() > 4096 {
                            let cut = tail.len() - 4096;
                            tail.drain(..cut);
                        }
                        if !self.append(bytes).await {
                            store_failed = true;
                            break;
                        }
                    }
                    None => break,
                },
                _ = tokio::time::sleep_until(first_words.unwrap_or_else(tokio::time::Instant::now) + ATTACHED_AFTER), if !attached && first_words.is_some() && !end.seen() => {
                    attached = true;
                    self.note_attached(reconnecting).await;
                }
                frame = input_rx.recv() => {
                    match frame {
                        None => {
                            let how = *leave_rx.borrow();
                            left = Some(if how == Leave::Stay { Leave::Detach } else { how });
                            break;
                        }
                        Some(Frame::Input(data)) => {
                            if client.writer.write_all(&data).is_err() {
                                break;
                            }
                        }
                        Some(Frame::Resize { cols, rows }) => {
                            self.size = (cols, rows);
                            let _ = client.master.resize(PtySize {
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
        (left, tail, attached, store_failed)
    }

    /// The client reached the session: it is live on the host, as the helper path records on its Hello (§4.5, Connectors >
    /// Remotes), and a pane that said it lost it says it has it again.
    async fn note_attached(&self, reconnecting: bool) {
        crate::backend::remote::link::pane_started(&self.conn, true);
        note_let_go(&self.mstore, &self.event_bus, &self.block_id, None);
        if reconnecting {
            self.note(&format!("Reconnected to {}.", self.conn)).await;
        }
    }

    /// End the client and say how: killed because the pane left, or its own exit (tmux exits 0
    /// when the session's shell ended, ssh exits 255 when the link failed).
    async fn finish(
        &self,
        client: Client,
        left: Option<Leave>,
        tail: Vec<u8>,
        attached: bool,
        store_failed: bool,
    ) -> Ended {
        let Client {
            mut child,
            master,
            mut writer,
            read_task,
            rx,
            drew_screen,
        } = client;
        // Drop the receiver before waiting on the reader: with the pane's output backlogged the
        // reader is blocked in `blocking_send`, which killing ssh cannot undo, and the wait would
        // hang the pane's close before it ever reaches `kill_session`.
        drop(rx);
        if attached {
            // The session's client is gone: this pane no longer holds a live login here, as the
            // helper path records when its ssh ends (§4.5).
            crate::backend::remote::link::pane_ended(&self.conn, None);
        }
        let _ = writer.flush();
        // The writer is dropped only once the client is dead (or has ended by itself), never before: dropping a
        // pty writer types a newline and the terminal's end-of-file character (Ctrl-D) into the pty, and a tmux
        // client that is still alive passes them on to the session's shell, which logs out and takes the session
        // with it. That is how a detach ended the session it was meant to leave.
        if store_failed {
            // The pane's terminal could not be written: drop this client and reconnect, which
            // asks tmux for the screen again (the helper path drops its ssh on the same failure).
            let _ = child.kill();
            drop(writer);
            // The pty goes before the wait, as below.
            drop(master);
            let _ = tokio::task::spawn_blocking(move || child.wait()).await;
            reader_done(read_task).await;
            return Ended::Dropped {
                code: None,
                attached,
                stderr: "the pane's terminal could not be written".to_string(),
            };
        }
        if let Some(how) = left {
            // The client may have ended by itself before the pane's close was seen. Then its own end
            // says what became of the session: after an exit 0 it is over, or open somewhere else.
            let itself = child.try_wait().ok().flatten();
            if itself.is_none() {
                let _ = child.kill();
            }
            drop(writer);
            // The pty goes before the wait: with output still unread on it, a client that is closing its
            // end of the pty waits for that output to be taken (macOS does), and nothing reads it now.
            drop(master);
            let _ = tokio::task::spawn_blocking(move || child.wait()).await;
            reader_done(read_task).await;
            return match (how, itself) {
                // Without tmux's screen this `ssh` may still be connecting, or waiting for a password under the
                // host's greeting, and the session may be open somewhere else.
                (Leave::End, None) if drew_screen => Ended::EndedHere,
                (Leave::End, None) => Ended::ClosedAfterDrop,
                (Leave::End, Some(status)) if status.success() => Ended::Exited(0),
                (Leave::End, Some(_)) => Ended::ClosedAfterDrop,
                _ => Ended::Left,
            };
        }
        drop(writer);
        let status = tokio::task::spawn_blocking(move || child.wait())
            .await
            .ok()
            .and_then(Result::ok);
        // ConPTY ends the client's output only once the pty is closed, so close it before waiting for
        // the reader.
        drop(master);
        reader_done(read_task).await;
        let code = status.map(|s| {
            if s.success() {
                0
            } else {
                s.exit_code() as i32
            }
        });
        let stderr = String::from_utf8_lossy(&tail).into_owned();
        if code == Some(0) && client_was_detached(&stderr, &self.session) {
            Ended::Detached
        } else if code == Some(0) {
            Ended::Exited(0)
        } else {
            Ended::Dropped {
                code,
                attached,
                stderr,
            }
        }
    }

    /// The pane ended the session (closed, or a signal): end it on the host too, or it runs there with nothing able to reach
    /// it. When its link had already dropped, or was not surely up yet (`dropped`), somebody may have opened it somewhere else,
    /// and then it stays.
    async fn end_session(&self, program: &str, name: &SessionName, dropped: bool) -> Done {
        if dropped {
            // The client the host still sees may be this pane's own, closed a moment ago: ask once more.
            if self.end_detached(program, name).await == Some(false) {
                tokio::time::sleep(OWN_CLIENT_GONE).await;
                self.end_detached(program, name).await;
            }
        } else {
            self.kill_session(program, name).await;
        }
        Done {
            code: -1,
            session_over: true,
        }
    }

    /// End the pane's tmux session on the host (§4.4): `kill-session` over one short ssh. Best
    /// effort and bounded; a session already gone is not an error.
    async fn kill_session(&self, program: &str, name: &SessionName) {
        self.tell_tmux(program, tmux::kill_session_argv(name)).await;
    }

    /// End the session a pane that is not attached leaves on the host, unless somebody opened it somewhere else meanwhile:
    /// `Some(false)` when the host left it because a client is attached, `None` when the host did not answer.
    async fn end_detached(&self, program: &str, name: &SessionName) -> Option<bool> {
        let said = self.tell_tmux(program, tmux::end_detached_argv(name)).await?;
        Some(said.trim() != tmux::STILL_ATTACHED)
    }

    /// Run one tmux command on the host over a short ssh, and give back what it printed.
    async fn tell_tmux(&self, program: &str, argv: Vec<String>) -> Option<String> {
        let mut words = tmux::Socket::agentmux().options();
        words.extend(argv);
        let remote = crate::backend::remote::ssh::remote_command(program, &words, "")?;
        let mut cmd = self.host.command(&remote);
        cmd.stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null());
        let child = cmd.spawn().ok()?;
        let out = tokio::time::timeout(Duration::from_secs(10), child.wait_with_output()).await.ok()?.ok()?;
        Some(String::from_utf8_lossy(&out.stdout).into_owned())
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

/// Watches for a client that has ended although its pty's output has not: Windows' ConPTY gives no
/// end of output when the client exits, and elsewhere a program left holding the pty keeps it open.
struct ClientEnd {
    poll: tokio::time::Interval,
    ended: Option<tokio::time::Instant>,
    last_output: tokio::time::Instant,
}

impl ClientEnd {
    fn new() -> Self {
        Self {
            poll: tokio::time::interval(EXIT_POLL),
            ended: None,
            last_output: tokio::time::Instant::now(),
        }
    }

    /// The client has ended, and what it wrote last is still being read.
    fn seen(&self) -> bool {
        self.ended.is_some()
    }

    /// Returns once the client has ended and what it wrote last (that it was detached, why ssh
    /// failed) has been read. May be dropped and called again.
    async fn read_out(&mut self, child: &mut (dyn portable_pty::Child + Send + Sync)) {
        loop {
            self.poll.tick().await;
            let Some(at) = self.ended else {
                if matches!(child.try_wait(), Ok(Some(_))) {
                    self.ended = Some(tokio::time::Instant::now());
                }
                continue;
            };
            let quiet = at.elapsed() >= DRAIN_QUIET && self.last_output.elapsed() >= DRAIN_QUIET;
            if quiet || at.elapsed() >= DRAIN_MAX {
                return;
            }
        }
    }
}

/// The reader ends once nothing holds the pty open. Something still may (a program the client left
/// behind), so it is not waited for long.
async fn reader_done(read_task: tokio::task::JoinHandle<()>) {
    let _ = tokio::time::timeout(READER_WAIT, read_task).await;
}

/// The probe's ssh refused the login or the person cancelled it, so another probe would ask again.
fn probe_refused(error: &tmux::ProbeError) -> bool {
    match error {
        tmux::ProbeError::Connection { detail, .. } => login_refused(detail),
        _ => false,
    }
}

/// Whether a tmux client that exited 0 was detached from `session` rather than ended with it. It says which as its last words:
/// `[detached (from session NAME)]` or `[exited]`, before a line `ssh` may add. Blanks and line ends don't count, as Windows'
/// ConPTY ends a line wherever a narrow pane wraps one.
fn client_was_detached(tail: &str, session: &str) -> bool {
    let text: String = without_escapes(tail).split_whitespace().collect();
    let after = text.rsplit_once(&format!("[detached(fromsession{session})]"));
    after.is_some_and(|(_, after)| !after.contains("exited]"))
}

/// Whether terminal output shows any text, and not only codes for the terminal.
fn has_words(output: &[u8]) -> bool {
    !without_escapes(&String::from_utf8_lossy(output)).trim().is_empty()
}

/// Terminal output as lines of text. Windows' ConPTY redraws what a program wrote: it may move the cursor to a line instead of
/// ending the one before (a line break here), and step over blanks instead of writing them (a space). Where a row is full to its
/// last column it may step back once (a backspace) before the line end: that, like any other control character, is no text.
fn without_escapes(output: &str) -> String {
    let mut text = String::with_capacity(output.len());
    let mut chars = output.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\x1b' {
            if c.is_whitespace() || !c.is_control() {
                text.push(c);
            }
            continue;
        }
        match chars.next() {
            Some('[') => match chars.find(|c| ('\x40'..='\x7e').contains(c)) {
                Some('A' | 'B' | 'E' | 'F' | 'H' | 'd' | 'f') => text.push('\n'),
                Some('C') => text.push(' '),
                _ => {}
            },
            // A window title or another command to the terminal, up to BEL or ESC \.
            Some(']' | 'P' | '_' | '^' | 'X') => {
                while let Some(c) = chars.next() {
                    if c == '\x07' || (c == '\x1b' && chars.next_if_eq(&'\\').is_some()) {
                        break;
                    }
                }
            }
            // A character set: one more character names it.
            Some('(' | ')' | '*' | '+') => {
                chars.next();
            }
            _ => {}
        }
    }
    text
}

/// A running tmux client and the pane pty it draws on.
struct Client {
    child: Box<dyn portable_pty::Child + Send + Sync>,
    master: Box<dyn portable_pty::MasterPty + Send>,
    writer: Box<dyn std::io::Write + Send>,
    rx: mpsc::Receiver<Vec<u8>>,
    read_task: tokio::task::JoinHandle<()>,
    /// tmux drew its screen, so the client is surely attached. Windows 10's ConPTY does not pass that code on.
    drew_screen: bool,
}
/// How one tmux client ended: the same shape the helper path uses.
enum Ended {
    /// The session's shell exited with this code.
    Exited(i32),
    /// The pane left (detach or end) because it was stopped or closed.
    Left,
    /// Another client took the session, or the person detached it: it runs on without this pane.
    Detached,
    /// The pane's own input ended the session (a signal).
    EndedHere,
    /// The pane closed after the client had already failed, or before it was surely attached: the session may still be on the
    /// host, and open somewhere else.
    ClosedAfterDrop,
    /// The link dropped or stalled: its exit code, whether anything was drawn,
    /// and the last bytes it wrote (where ssh's own reason appears).
    Dropped {
        code: Option<i32>,
        attached: bool,
        stderr: String,
    },
}

#[cfg(all(test, unix))]
#[path = "durable_tmux_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "durable_tmux_exit_tests.rs"]
mod exit_tests;

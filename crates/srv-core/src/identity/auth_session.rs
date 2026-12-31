// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! In-memory manager for pre-launch OAuth sessions.
//!
//! See `docs/specs/SPEC_PRE_LAUNCH_OAUTH_FLOW_2026_05_14.md` §7.
//!
//! Each session represents one user-initiated "Connect with OAuth"
//! attempt. The frontend creates a session via `start_session`,
//! polls via `poll_session`, optionally pastes a callback URL (the
//! `auth.submitcallback` handler forwards it via `send_to_stdin`),
//! and cancels via `cancel_session`.
//!
//! PR A scope: the session-state machine + per-line stdout
//! interpretation + lifecycle (timeout, cancel, cleanup). The
//! actual CLI spawn lives in the handler (`server/identity_auth_spawn.rs`,
//! so it can use AppState's CLI resolver) but emits frames into this
//! module via `record_line` / `finish_success` / `finish_failure`.
//! That keeps this module pure and testable.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use super::auth_patterns::{grok_device_code, grok_device_prompt, match_line, url_with_user_code, AuthPatternMatch};

/// The path of Codex's device-code page (`codex login --device-auth`).
const CODEX_DEVICE_PAGE: &str = "/codex/device";

/// Wall-clock cap on a single auth session. Past this, the session
/// transitions to `Failed` and its CLI is killed, whether or not anyone is
/// polling it (`sweep`).
const SESSION_TIMEOUT_SECS: u64 = 600;

/// How long a finished session stays pollable before `sweep` drops it. The
/// UI stops polling once it sees the terminal state, so this only has to
/// outlast one poll interval; it's generous.
const FINISHED_RETENTION_SECS: u64 = 300;

/// How often the sweeper runs (`spawn_sweeper`).
const SWEEP_INTERVAL_SECS: u64 = 30;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(
    tag = "status",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum AuthSessionStatus {
    /// CLI is spawned, we're waiting for it to emit either a URL,
    /// a device code, or a success line.
    Pending,
    /// CLI emitted an OAuth URL. Frontend surfaces this to the user
    /// for paste-into-browser if auto-open failed.
    UrlAvailable { auth_url: String },
    /// CLI emitted a device code. Frontend renders it prominently.
    CodeEmitted {
        device_code: String,
        verification_url: String,
    },
    /// CLI authenticated successfully. The handler captured the
    /// credentials and created the bundle.
    Success {
        bundle_id: String,
        /// Best-effort — extracted from the CLI's "logged in as..."
        /// line. Used by the frontend to name the bundle.
        email: Option<String>,
        /// Set only for a direct-account session (issue #1624 PR-C
        /// Part B) — the newly-minted or reused `IdentityAccount` id,
        /// with no bundle involved. `bundle_id` is an empty string in
        /// that mode; existing bundle-mode callers never populate
        /// this field, so it's skipped on the wire when absent.
        #[serde(skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        account_id: Option<String>,
    },
    /// Auth attempt failed. `error` is a short human-readable phrase
    /// suitable to render inline.
    Failed { error: String },
}

impl AuthSessionStatus {
    pub fn is_terminal(&self) -> bool {
        matches!(self, Self::Success { .. } | Self::Failed { .. })
    }
}

#[derive(Debug)]
struct Session {
    provider_id: String,
    status: AuthSessionStatus,
    /// Last URL or code we surfaced — kept across polls so the
    /// frontend can repaint without re-receiving on every tick.
    captured_url: Option<String>,
    captured_device_code: Option<(String, String)>,
    /// Grok prints the device code on the line after a prompt. Set when that prompt is seen.
    awaiting_device_code: bool,
    /// The code arrived before its URL. Attached when the URL line comes.
    held_device_code: Option<String>,
    captured_email: Option<String>,
    started_at: Instant,
    /// When the session reached a terminal state; `sweep` drops it
    /// `FINISHED_RETENTION_SECS` later.
    finished_at: Option<Instant>,
    /// The account directory this login writes to. Only one live login per
    /// directory: starting another cancels this one (`start_session`).
    exclusive_key: Option<String>,
    /// How many more than its starter wait on this sign-in (`join_or_start_session`).
    joined: u32,
    /// All stdout/stderr lines we've seen, in order. Used for the
    /// diagnostic "show me what the CLI said" panel and the
    /// integration tests.
    transcript: Vec<String>,
}

impl Session {
    fn new(provider_id: String, exclusive_key: Option<String>) -> Self {
        Self {
            provider_id,
            joined: 0,
            status: AuthSessionStatus::Pending,
            captured_url: None,
            captured_device_code: None,
            awaiting_device_code: false,
            held_device_code: None,
            captured_email: None,
            started_at: Instant::now(),
            finished_at: None,
            exclusive_key,
            transcript: Vec::new(),
        }
    }

    /// Move to a terminal state, unless already in one. True if it moved.
    fn finish(&mut self, status: AuthSessionStatus) -> bool {
        if self.status.is_terminal() {
            return false;
        }
        self.status = status;
        self.finished_at = Some(Instant::now());
        true
    }

    fn timed_out(&self) -> bool {
        self.started_at.elapsed() > Duration::from_secs(SESSION_TIMEOUT_SECS)
    }

    /// The device code, once a prompt has been seen. `Some` means this line is that code
    /// (the inner match is absent until the URL is known). `None` means keep matching the line.
    fn take_grok_device_code(&mut self, line: &str) -> Option<Option<AuthPatternMatch>> {
        if grok_device_prompt(line) {
            self.awaiting_device_code = true;
        }
        if !self.awaiting_device_code {
            return None;
        }
        let code = grok_device_code(line)?;
        self.awaiting_device_code = false;
        if self.captured_url.is_none() {
            if self.held_device_code.is_none() {
                self.held_device_code = Some(code);
            }
            return Some(None);
        }
        Some(self.attach_grok_code(&code))
    }

    /// Remember a Grok URL that has no code yet. If the code already arrived, attach it now.
    /// A bare URL does not become `UrlAvailable`: the poll opens the first URL it sees, and
    /// Grok's page needs `user_code` in the query.
    fn hold_bare_grok_url(&mut self, url: &str) {
        if self.captured_url.is_none() {
            self.captured_url = Some(url.to_string());
        }
        let Some(code) = self.held_device_code.clone() else {
            return;
        };
        let _ = self.attach_grok_code(&code);
    }

    fn attach_grok_code(&mut self, code: &str) -> Option<AuthPatternMatch> {
        if self.captured_device_code.is_some() {
            return None;
        }
        let url = self.captured_url.clone()?;
        let verification_url = url_with_user_code(&url, code);
        self.captured_url = Some(verification_url.clone());
        self.captured_device_code = Some((code.to_string(), verification_url.clone()));
        self.held_device_code = None;
        if matches!(self.status, AuthSessionStatus::Pending | AuthSessionStatus::UrlAvailable { .. }) {
            self.status = AuthSessionStatus::CodeEmitted {
                device_code: code.to_string(),
                verification_url: verification_url.clone(),
            };
        }
        Some(AuthPatternMatch::DeviceCode { code: code.to_string(), verification_url })
    }
}

/// Public-facing handle returned by `start_session`. The handler
/// owns the spawned CLI's child handle (so it can stdin-inject the
/// pasted callback URL and kill on cancel); this manager owns the
/// session state.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "camelCase")]
pub struct StartSessionResult {
    pub session_id: String,
    /// If the CLI emitted the URL synchronously (before this call
    /// returns) — rare but happens for fast providers. Usually
    /// `None`; the frontend polls and picks it up on the first tick.
    pub auth_url: Option<String>,
}

/// Snapshot returned by `poll_session`. Mirrors `AuthSessionStatus`
/// plus the provider id for renderer dispatch.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "camelCase")]
pub struct PollSessionResult {
    pub provider_id: String,
    #[serde(flatten)]
    pub status: AuthSessionStatus,
}

/// Per-session "process refs" — the join handle for the drain task
/// and the stdin sender for the callback-paste-back path. Held
/// outside the `sessions` Mutex so cancellation can `.abort()` /
/// drop without holding the state lock across an await.
#[derive(Default)]
struct ProcessRefs {
    drain_tasks: HashMap<String, tokio::task::JoinHandle<()>>,
    stdin_senders: HashMap<String, tokio::sync::mpsc::Sender<String>>,
    /// PID of a PTY-backed auth subprocess. Aborting `drain_tasks`
    /// can't reach into a `spawn_blocking` wait task, so cancel_session
    /// kills the child by PID for PTY transports.
    pty_pids: HashMap<String, u32>,
}

#[derive(Default)]
pub struct AuthSessionManager {
    sessions: Arc<Mutex<HashMap<String, Session>>>,
    process_refs: Arc<Mutex<ProcessRefs>>,
}

impl AuthSessionManager {
    pub fn new() -> Self {
        Self::default()
    }

    /// Allocate a new session id and store the initial Pending state.
    /// The caller (handler) is responsible for spawning the CLI and
    /// feeding stdout lines into `record_line`.
    ///
    /// `exclusive_key` is the account directory the login writes to. A live
    /// session for the same directory is cancelled first: two CLIs logging
    /// in to one directory at once race on its credential files (the
    /// desktop host's single login slot has the same rule).
    pub fn start_session(&self, provider_id: String, exclusive_key: Option<String>) -> StartSessionResult {
        let session_id = format!("auth-{}", uuid::Uuid::new_v4());
        // Replacing the live session and inserting this one happen under one
        // lock, so two concurrent starts for the same directory can't both
        // find nothing to replace. The replaced CLIs are stopped after it.
        let superseded: Vec<String> = {
            let mut sessions = self.sessions.lock().unwrap();
            // Every session for the directory: one already finished (say a
            // success line was seen) can still have its CLI running.
            let superseded: Vec<String> = match exclusive_key.as_deref() {
                Some(key) => sessions
                    .iter_mut()
                    .filter(|(_, s)| s.exclusive_key.as_deref() == Some(key))
                    .map(|(id, s)| {
                        s.finish(AuthSessionStatus::Failed {
                            error: "replaced by a newer sign-in for the same account".to_string(),
                        });
                        id.clone()
                    })
                    .collect(),
                None => Vec::new(),
            };
            sessions.insert(session_id.clone(), Session::new(provider_id, exclusive_key));
            superseded
        };
        for id in &superseded {
            self.stop_process(id);
        }
        StartSessionResult {
            session_id,
            auth_url: None,
        }
    }

    /// The live session for `exclusive_key` when there is one (`true`), else a new one: for a sign-in that serves
    /// everyone who asks while it runs, where [`Self::start_session`] would replace it.
    pub fn join_or_start_session(&self, provider_id: String, exclusive_key: Option<String>) -> (StartSessionResult, bool) {
        let session_id = format!("auth-{}", uuid::Uuid::new_v4());
        // Looked for and inserted under one lock, so two starts at once can't both find none.
        let finished: Vec<String> = {
            let mut sessions = self.sessions.lock().unwrap();
            let same = |s: &Session| exclusive_key.is_some() && s.exclusive_key == exclusive_key;
            let live = sessions.iter_mut().find(|(_, s)| {
                same(s) && !matches!(s.status, AuthSessionStatus::Success { .. } | AuthSessionStatus::Failed { .. })
            });
            if let Some((id, session)) = live {
                session.joined += 1;
                return (StartSessionResult { session_id: id.clone(), auth_url: None }, true);
            }
            // A finished one can still have its CLI running.
            let finished = sessions.iter().filter(|(_, s)| same(s)).map(|(id, _)| id.clone()).collect();
            sessions.insert(session_id.clone(), Session::new(provider_id, exclusive_key));
            finished
        };
        for id in &finished {
            self.stop_process(id);
        }
        (StartSessionResult { session_id, auth_url: None }, false)
    }

    /// Who a sign-in turned out to be, for one that learns it other than from a line of the CLI's output.
    pub fn note_email(&self, session_id: &str, email: String) {
        if let Some(session) = self.sessions.lock().unwrap().get_mut(session_id) {
            session.captured_email = Some(email);
        }
    }

    /// Starts the session's time limit again: for a sign-in whose CLI could only start after slower work (readying a
    /// container), so the person has the whole of it.
    pub fn restart_clock(&self, session_id: &str) {
        if let Some(session) = self.sessions.lock().unwrap().get_mut(session_id) {
            session.started_at = Instant::now();
        }
    }

    /// Feed a single line of CLI stdout/stderr into the session.
    /// Returns the pattern match (if any) so the handler can decide
    /// to forward the URL elsewhere (e.g. broker event).
    pub fn record_line(&self, session_id: &str, line: &str) -> Option<AuthPatternMatch> {
        let mut sessions = self.sessions.lock().unwrap();
        let session = sessions.get_mut(session_id)?;
        session.transcript.push(line.to_string());
        if session.provider_id == "grok" {
            if let Some(done) = session.take_grok_device_code(line) {
                return done;
            }
        }
        let m = match_line(&session.provider_id, line)?;
        match &m {
            AuthPatternMatch::OAuthUrl(url) => {
                if session.provider_id == "grok" && !url.contains("user_code=") {
                    session.hold_bare_grok_url(url);
                } else if session.provider_id == "codex" && url.contains(CODEX_DEVICE_PAGE) {
                    // Codex's device page asks for the one-time code printed on the line after it: the link is held until the code
                    // arrives, so the sign-in panel is given both and never the link alone.
                    if session.captured_url.is_none() {
                        session.captured_url = Some(url.clone());
                    }
                } else if session.captured_url.is_none() {
                    session.captured_url = Some(url.clone());
                    if matches!(session.status, AuthSessionStatus::Pending) {
                        session.status = AuthSessionStatus::UrlAvailable { auth_url: url.clone() };
                    }
                }
            }
            AuthPatternMatch::DeviceCode {
                code,
                verification_url,
            } => {
                // A CLI that prints the code on its own line (codex) leaves the link to the line before.
                let verification_url = if verification_url.is_empty() { session.captured_url.clone().unwrap_or_default() } else { verification_url.clone() };
                if session.captured_device_code.is_none() && !verification_url.is_empty() {
                    session.captured_device_code =
                        Some((code.clone(), verification_url.clone()));
                    if matches!(
                        session.status,
                        AuthSessionStatus::Pending | AuthSessionStatus::UrlAvailable { .. }
                    ) {
                        session.status = AuthSessionStatus::CodeEmitted {
                            device_code: code.clone(),
                            verification_url: verification_url.clone(),
                        };
                    }
                }
            }
            AuthPatternMatch::LoginSuccess { email } => {
                // Don't transition to Success here — the handler is
                // responsible for confirming with authCheckCommand
                // AND persisting the bundle row before declaring
                // success. We just record the email for later.
                if session.captured_email.is_none() {
                    session.captured_email = email.clone();
                }
            }
        }
        Some(m)
    }

    /// Handler-side completion hook. Called when the CLI exits or
    /// auth check confirms success. Transitions the session to a
    /// terminal state. `account_id` is `None` for the legacy
    /// bundle-mode path; `Some(id)` for a direct-account session
    /// (issue #1624 PR-C Part B) — see `AuthSessionStatus::Success`.
    pub fn finish_success(
        &self,
        session_id: &str,
        bundle_id: String,
        account_id: Option<String>,
    ) -> bool {
        let mut sessions = self.sessions.lock().unwrap();
        let Some(session) = sessions.get_mut(session_id) else {
            return false;
        };
        let email = session.captured_email.clone();
        session.finish(AuthSessionStatus::Success {
            bundle_id,
            email,
            account_id,
        })
    }

    pub fn finish_failure(&self, session_id: &str, error: String) -> bool {
        let mut sessions = self.sessions.lock().unwrap();
        let Some(session) = sessions.get_mut(session_id) else {
            return false;
        };
        session.finish(AuthSessionStatus::Failed { error })
    }

    /// Poll a session's current status. A session past
    /// SESSION_TIMEOUT_SECS is ended first (Failed, CLI killed).
    pub fn poll_session(&self, session_id: &str) -> Option<PollSessionResult> {
        let timed_out = {
            let sessions = self.sessions.lock().unwrap();
            let session = sessions.get(session_id)?;
            !session.status.is_terminal() && session.timed_out()
        };
        if timed_out {
            self.end_session(session_id, timeout_error());
        }
        let sessions = self.sessions.lock().unwrap();
        let session = sessions.get(session_id)?;
        Some(PollSessionResult {
            provider_id: session.provider_id.clone(),
            status: session.status.clone(),
        })
    }

    /// End sessions past their timeout (Failed, CLI killed) and drop
    /// finished ones nobody has polled for FINISHED_RETENTION_SECS. Runs
    /// every SWEEP_INTERVAL_SECS (`spawn_sweeper`), so a login whose UI went
    /// away doesn't leave its CLI running or its session behind.
    pub fn sweep(&self) {
        let (expired, stale): (Vec<String>, Vec<String>) = {
            let sessions = self.sessions.lock().unwrap();
            let expired = sessions
                .iter()
                .filter(|(_, s)| !s.status.is_terminal() && s.timed_out())
                .map(|(id, _)| id.clone())
                .collect();
            let stale = sessions
                .iter()
                .filter(|(_, s)| {
                    s.finished_at
                        .is_some_and(|t| t.elapsed() > Duration::from_secs(FINISHED_RETENTION_SECS))
                })
                .map(|(id, _)| id.clone())
                .collect();
            (expired, stale)
        };
        for id in &expired {
            tracing::info!(session_id = %id, "auth session timed out: ending it");
            self.end_session(id, timeout_error());
        }
        if !stale.is_empty() {
            // A finished session's CLI can still be running (a success line
            // seen, no exit yet): stop it before its session, and with it the
            // directory key a later sign-in would find it by, goes.
            for id in &stale {
                self.stop_process(id);
            }
            let mut sessions = self.sessions.lock().unwrap();
            for id in &stale {
                sessions.remove(id);
            }
        }
    }

    /// Run `sweep` every SWEEP_INTERVAL_SECS for as long as srv runs.
    pub fn spawn_sweeper(self: &Arc<Self>) {
        let mgr = Arc::clone(self);
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(SWEEP_INTERVAL_SECS));
            loop {
                tick.tick().await;
                mgr.sweep();
            }
        });
    }

    /// Cancel a session: transition state to Failed + abort the
    /// spawned drain task (which kills the child via kill_on_drop).
    /// Returns true if the state transition happened (false on
    /// unknown / already-terminal session — the process refs are
    /// torn down either way so a re-fired cancel is a no-op).
    pub fn cancel_session(&self, session_id: &str) -> bool {
        // One of several who joined leaves; the sign-in goes on for the others. A pane cancels once for each start it
        // made (`container-sign-in.ts` has the one call, after its wait), so the count is of panes.
        if let Some(session) = self.sessions.lock().unwrap().get_mut(session_id) {
            if session.joined > 0 {
                session.joined -= 1;
                return true;
            }
        }
        self.end_session(session_id, "cancelled by user".to_string())
    }

    /// Fail a session with `error` and stop its CLI: abort the drain task
    /// (the pipe path's child goes with it, `kill_on_drop`), drop its stdin,
    /// and kill a PTY child by PID. True if the state changed; the process
    /// refs go either way, so ending a session twice is harmless.
    fn end_session(&self, session_id: &str, error: String) -> bool {
        let transitioned = self.finish_failure(session_id, error);
        self.stop_process(session_id);
        transitioned
    }

    /// Stop a session's CLI and drop its process refs: abort the drain task
    /// (the pipe path's child goes with it, `kill_on_drop`), drop its stdin,
    /// and kill a PTY child by PID.
    fn stop_process(&self, session_id: &str) {
        let mut refs = self.process_refs.lock().unwrap();
        if let Some(handle) = refs.drain_tasks.remove(session_id) {
            handle.abort();
        }
        refs.stdin_senders.remove(session_id);
        // abort() doesn't reach a PTY's spawn_blocking wait task, so the child is killed by PID; the pipe path's
        // `kill_on_drop` reaches only the process it started. A harness that starts its sign-in through a wrapper (a
        // node shim that runs the native binary) leaves that binary alive, holding its callback port: so the child's
        // whole group goes too (it leads one: a PTY child is a session leader, a piped one is spawned with its own
        // group). #49968.
        if let Some(pid) = refs.pty_pids.remove(session_id) {
            if let Err(e) = kill_pid(pid) {
                tracing::warn!(pid, session_id, error = %e, "end_session: kill_pid failed");
            } else {
                tracing::info!(pid, session_id, "end_session: login child killed");
            }
            // The group's TERM, a short grace, then KILL: on a thread of its own so ending a session does not wait.
            std::thread::spawn(move || agentmux_common::process::kill_process_group(pid));
        }
    }

    /// Has this session ended (or gone)? A login confirmed after its session
    /// was replaced, cancelled or timed out must not be saved: a newer
    /// sign-in owns the directory now.
    pub fn ended(&self, session_id: &str) -> bool {
        self.is_terminal(session_id)
    }

    fn is_terminal(&self, session_id: &str) -> bool {
        self.sessions
            .lock()
            .unwrap()
            .get(session_id)
            .is_none_or(|s| s.status.is_terminal())
    }

    /// Register the PID of an auth subprocess (a PTY login's, or a piped one's, which leads its own process group)
    /// so `cancel_session` can terminate it and the group it started. Called by `auth.start` after spawning the
    /// login (in addition to `attach_process`).
    pub fn attach_pty_pid(&self, session_id: &str, pid: u32) {
        self.process_refs.lock().unwrap().pty_pids.insert(session_id.to_string(), pid);
        // Registered first, checked second: a session ended (replaced,
        // cancelled, timed out) before this, whose end found nothing to stop,
        // has its CLI stopped here; one ended after finds it registered.
        if self.is_terminal(session_id) {
            self.stop_process(session_id);
        }
    }

    /// Register the drain task + stdin sender for a session. Called
    /// by the handler immediately after spawning the CLI.
    pub fn attach_process(
        &self,
        session_id: &str,
        drain_task: tokio::task::JoinHandle<()>,
        stdin_sender: tokio::sync::mpsc::Sender<String>,
    ) {
        {
            let mut refs = self.process_refs.lock().unwrap();
            refs.drain_tasks.insert(session_id.to_string(), drain_task);
            refs.stdin_senders.insert(session_id.to_string(), stdin_sender);
        }
        // As in `attach_pty_pid`: a session that already ended stops now.
        if self.is_terminal(session_id) {
            self.stop_process(session_id);
        }
    }

    /// Forward a pasted callback URL to the spawned CLI's stdin.
    /// Returns true if the session has an attached stdin sender;
    /// false if the session never spawned a CLI or the sender's
    /// receiver was dropped.
    pub async fn send_to_stdin(&self, session_id: &str, line: String) -> bool {
        let sender = {
            let refs = self.process_refs.lock().unwrap();
            refs.stdin_senders.get(session_id).cloned()
        };
        match sender {
            Some(s) => s.send(line).await.is_ok(),
            None => false,
        }
    }

    /// Drop a session's process refs without aborting them. Called
    /// by the drain task itself when it exits normally so terminal
    /// state lookups still work but the resources are reclaimed.
    pub fn detach_process(&self, session_id: &str) {
        let mut refs = self.process_refs.lock().unwrap();
        refs.drain_tasks.remove(session_id);
        refs.stdin_senders.remove(session_id);
        refs.pty_pids.remove(session_id);
    }

    /// The account email scraped from this session's login transcript, if the
    /// provider printed one.
    ///
    /// Read *before* `finish_success`, which consumes the session — the
    /// account is persisted first (`identity_auth_spawn`) and needs the email
    /// at that point to record it on the account
    /// (`SPEC_ACCOUNT_EMAIL_IN_ARMORY_2026_09_23.md`). `None` when the
    /// provider reported no email, which is not an error: providers whose CLI
    /// does not surface one simply have no email to show.
    pub fn captured_email(&self, session_id: &str) -> Option<String> {
        self.sessions
            .lock()
            .unwrap()
            .get(session_id)
            .and_then(|s| s.captured_email.clone())
    }

    /// Read the full transcript of captured stdout/stderr lines.
    /// Used by integration tests; exposed for completeness even
    /// though no production caller currently reads it.
    #[allow(dead_code)]
    pub fn transcript(&self, session_id: &str) -> Option<Vec<String>> {
        self.sessions
            .lock()
            .unwrap()
            .get(session_id)
            .map(|s| s.transcript.clone())
    }

    /// Inject a force-elapsed `started_at` for the given session —
    /// test helper so we can exercise the timeout transition without
    /// actually waiting SESSION_TIMEOUT_SECS.
    #[cfg(test)]
    fn force_age(&self, session_id: &str) {
        if let Some(s) = self.sessions.lock().unwrap().get_mut(session_id) {
            s.started_at = Instant::now() - Duration::from_secs(SESSION_TIMEOUT_SECS + 1);
        }
    }

    /// Test helper: make a finished session look FINISHED_RETENTION_SECS old.
    #[cfg(test)]
    fn force_finished_long_ago(&self, session_id: &str) {
        if let Some(s) = self.sessions.lock().unwrap().get_mut(session_id) {
            s.finished_at = Some(Instant::now() - Duration::from_secs(FINISHED_RETENTION_SECS + 1));
        }
    }
}

fn timeout_error() -> String {
    format!("auth session timed out after {SESSION_TIMEOUT_SECS}s")
}

/// Best-effort kill of a child process by PID — `SIGTERM` on Unix,
/// `taskkill /F /T /PID` on Windows. This used to be a private copy that
/// described itself as a "mirror of the cef-side helper"; both now share
/// `agentmux_common::process::kill_pid`.
use agentmux_common::process::kill_pid;

#[cfg(test)]
mod tests {
    use super::*;

    fn mgr() -> AuthSessionManager {
        AuthSessionManager::new()
    }

    #[test]
    fn start_creates_pending_session() {
        let m = mgr();
        let r = m.start_session("claude".to_string(), None);
        assert!(!r.session_id.is_empty());
        assert!(r.auth_url.is_none());
        let p = m.poll_session(&r.session_id).expect("session exists");
        assert_eq!(p.provider_id, "claude");
        assert!(matches!(p.status, AuthSessionStatus::Pending));
    }

    #[test]
    fn url_line_transitions_to_url_available() {
        let m = mgr();
        let r = m.start_session("claude".to_string(), None);
        let _ = m.record_line(
            &r.session_id,
            "Open https://console.anthropic.com/oauth/authorize?state=xyz",
        );
        let p = m.poll_session(&r.session_id).unwrap();
        match p.status {
            AuthSessionStatus::UrlAvailable { auth_url } => {
                assert!(auth_url.contains("anthropic.com/oauth"));
            }
            other => panic!("expected UrlAvailable, got {other:?}"),
        }
    }

    #[test]
    fn device_code_line_transitions_to_code_emitted() {
        let m = mgr();
        let r = m.start_session("copilot".to_string(), None);
        let _ = m.record_line(&r.session_id, "! Copy your one-time code: ABCD-1234");
        let p = m.poll_session(&r.session_id).unwrap();
        match p.status {
            AuthSessionStatus::CodeEmitted {
                device_code,
                verification_url,
            } => {
                assert_eq!(device_code, "ABCD-1234");
                assert_eq!(verification_url, "https://github.com/login/device");
            }
            other => panic!("expected CodeEmitted, got {other:?}"),
        }
    }

    #[test]
    fn login_success_line_does_not_transition_state_alone() {
        // The CLI saying "logged in" isn't enough — the handler
        // confirms via authCheck before declaring Success.
        let m = mgr();
        let r = m.start_session("claude".to_string(), None);
        let _ = m.record_line(&r.session_id, "Successfully logged in as asaf@example.com");
        let p = m.poll_session(&r.session_id).unwrap();
        // Still pending — handler hasn't called finish_success yet.
        assert!(matches!(p.status, AuthSessionStatus::Pending));
    }

    #[test]
    fn finish_success_carries_email_from_transcript() {
        let m = mgr();
        let r = m.start_session("claude".to_string(), None);
        let _ = m.record_line(&r.session_id, "Successfully logged in as asaf@example.com");
        assert!(m.finish_success(&r.session_id, "bundle-1".to_string(), None));
        let p = m.poll_session(&r.session_id).unwrap();
        match p.status {
            AuthSessionStatus::Success { bundle_id, email, account_id } => {
                assert_eq!(bundle_id, "bundle-1");
                assert_eq!(email.as_deref(), Some("asaf@example.com"));
                assert_eq!(account_id, None);
            }
            other => panic!("expected Success, got {other:?}"),
        }
    }

    #[test]
    fn cancel_transitions_to_failed() {
        let m = mgr();
        let r = m.start_session("claude".to_string(), None);
        assert!(m.cancel_session(&r.session_id));
        let p = m.poll_session(&r.session_id).unwrap();
        match p.status {
            AuthSessionStatus::Failed { error } => assert!(error.contains("cancelled")),
            other => panic!("expected Failed, got {other:?}"),
        }
    }

    #[test]
    // FLAKY on low-uptime machines (CI runners): force_age does
    // `Instant::now() - Duration::from_secs(SESSION_TIMEOUT_SECS + 1)`, which
    // PANICS when monotonic uptime is less than the timeout (can't construct an
    // Instant that far in the past). Passes locally (high uptime), fails on a
    // freshly-booted CI runner. Production is unaffected — it never subtracts from
    // Instant. Ignored to unblock CI; fix = make the timeout mockable (deadline
    // model / injectable clock) so force_age doesn't underflow.
    // SPEC_CI_TEST_RUNNER_2026_06_22.md §6.4.
    #[ignore = "force_age underflows Instant on low-uptime CI runners; make the timeout mockable, then un-ignore"]
    fn timeout_transitions_pending_to_failed_on_poll() {
        let m = mgr();
        let r = m.start_session("claude".to_string(), None);
        m.force_age(&r.session_id);
        let p = m.poll_session(&r.session_id).unwrap();
        match p.status {
            AuthSessionStatus::Failed { error } => assert!(error.contains("timed out")),
            other => panic!("expected timeout Failed, got {other:?}"),
        }
    }

    #[test]
    fn terminal_states_cannot_be_re_transitioned() {
        let m = mgr();
        let r = m.start_session("claude".to_string(), None);
        assert!(m.finish_success(&r.session_id, "bundle-1".to_string(), None));
        // Second finish_failure is a no-op.
        assert!(!m.finish_failure(&r.session_id, "should be ignored".to_string()));
        let p = m.poll_session(&r.session_id).unwrap();
        assert!(matches!(p.status, AuthSessionStatus::Success { .. }));
    }

    #[test]
    fn multiple_url_lines_keep_the_first_url() {
        // If the CLI emits the URL again later (some do), we don't
        // overwrite — the first URL is what the user saw + pasted.
        let m = mgr();
        let r = m.start_session("claude".to_string(), None);
        let _ = m.record_line(
            &r.session_id,
            "Open https://console.anthropic.com/oauth/authorize?state=first",
        );
        let _ = m.record_line(
            &r.session_id,
            "Open https://console.anthropic.com/oauth/authorize?state=second",
        );
        let p = m.poll_session(&r.session_id).unwrap();
        match p.status {
            AuthSessionStatus::UrlAvailable { auth_url } => {
                assert!(auth_url.contains("state=first"));
            }
            _ => panic!("expected UrlAvailable"),
        }
    }

    #[test]
    fn status_serializes_with_camelcase_field_names() {
        // Codex P2 on PR #840: the per-variant fields used to
        // serialize as auth_url / device_code / etc. (snake_case)
        // while the rest of the wire is camelCase. Now uniformly
        // camelCase via rename_all_fields.
        let s = AuthSessionStatus::UrlAvailable {
            auth_url: "https://example.com/oauth".to_string(),
        };
        let v = serde_json::to_value(&s).unwrap();
        assert_eq!(
            v,
            serde_json::json!({
                "status": "url-available",
                "authUrl": "https://example.com/oauth"
            })
        );

        let s = AuthSessionStatus::CodeEmitted {
            device_code: "ABCD-1234".to_string(),
            verification_url: "https://github.com/login/device".to_string(),
        };
        let v = serde_json::to_value(&s).unwrap();
        assert_eq!(
            v,
            serde_json::json!({
                "status": "code-emitted",
                "deviceCode": "ABCD-1234",
                "verificationUrl": "https://github.com/login/device"
            })
        );

        let s = AuthSessionStatus::Success {
            bundle_id: "bundle-1".to_string(),
            email: Some("asaf@example.com".to_string()),
            account_id: None,
        };
        let v = serde_json::to_value(&s).unwrap();
        assert_eq!(
            v,
            serde_json::json!({
                "status": "success",
                "bundleId": "bundle-1",
                "email": "asaf@example.com"
            })
        );

        // Direct-account mode (issue #1624 PR-C Part B) — accountId
        // appears on the wire; bundleId is present but empty.
        let s = AuthSessionStatus::Success {
            bundle_id: String::new(),
            email: Some("asaf@example.com".to_string()),
            account_id: Some("acc-1".to_string()),
        };
        let v = serde_json::to_value(&s).unwrap();
        assert_eq!(
            v,
            serde_json::json!({
                "status": "success",
                "bundleId": "",
                "email": "asaf@example.com",
                "accountId": "acc-1"
            })
        );
    }

    #[test]
    fn unknown_session_polls_to_none() {
        let m = mgr();
        assert!(m.poll_session("does-not-exist").is_none());
    }

    #[test]
    fn transcript_records_all_lines_including_non_matching() {
        let m = mgr();
        let r = m.start_session("claude".to_string(), None);
        let _ = m.record_line(&r.session_id, "Starting auth flow...");
        let _ = m.record_line(&r.session_id, "Open https://console.anthropic.com/oauth/authorize");
        let _ = m.record_line(&r.session_id, "Waiting for callback...");
        let t = m.transcript(&r.session_id).unwrap();
        assert_eq!(t.len(), 3);
        assert_eq!(t[0], "Starting auth flow...");
        assert!(t[1].contains("anthropic.com/oauth"));
        assert_eq!(t[2], "Waiting for callback...");
    }

    #[tokio::test]
    async fn sweep_ends_a_timed_out_session_nobody_polls_and_drops_its_stdin() {
        let m = mgr();
        let r = m.start_session("claude".to_string(), None);
        let (tx, _rx) = tokio::sync::mpsc::channel::<String>(1);
        m.attach_process(&r.session_id, tokio::spawn(async {}), tx);
        m.force_age(&r.session_id);

        m.sweep();

        let status = m.sessions.lock().unwrap().get(&r.session_id).unwrap().status.clone();
        assert!(matches!(status, AuthSessionStatus::Failed { ref error } if error.contains("timed out")), "{status:?}");
        assert!(!m.send_to_stdin(&r.session_id, "code".to_string()).await, "stdin should be gone");
    }

    #[test]
    fn sweep_drops_a_session_finished_long_ago_and_keeps_a_recent_one() {
        let m = mgr();
        let old = m.start_session("claude".to_string(), None);
        let recent = m.start_session("claude".to_string(), None);
        m.finish_failure(&old.session_id, "x".to_string());
        m.finish_failure(&recent.session_id, "x".to_string());
        m.force_finished_long_ago(&old.session_id);

        m.sweep();

        assert!(m.poll_session(&old.session_id).is_none());
        assert!(m.poll_session(&recent.session_id).is_some());
    }

    #[test]
    fn a_new_login_for_the_same_account_dir_replaces_the_live_one() {
        let m = mgr();
        let dir = Some("/home/u/.agentmux/accounts/claude-1".to_string());
        let first = m.start_session("claude".to_string(), dir.clone());
        let other = m.start_session("claude".to_string(), Some("/elsewhere".to_string()));
        let second = m.start_session("claude".to_string(), dir);

        let first_status = m.poll_session(&first.session_id).unwrap().status;
        assert!(
            matches!(first_status, AuthSessionStatus::Failed { ref error } if error.contains("replaced")),
            "{first_status:?}"
        );
        assert_eq!(m.poll_session(&second.session_id).unwrap().status, AuthSessionStatus::Pending);
        assert_eq!(m.poll_session(&other.session_id).unwrap().status, AuthSessionStatus::Pending);
    }

    #[tokio::test]
    async fn a_cli_attached_after_its_session_was_replaced_is_stopped_at_once() {
        let m = mgr();
        let dir = Some("/home/u/.agentmux/accounts/claude-1".to_string());
        let older = m.start_session("claude".to_string(), dir.clone());
        // The newer start replaces the older session before its CLI exists.
        let _newer = m.start_session("claude".to_string(), dir);
        // The older request's CLI arrives afterwards.
        let (tx, _rx) = tokio::sync::mpsc::channel::<String>(1);
        m.attach_process(&older.session_id, tokio::spawn(std::future::pending::<()>()), tx);

        assert!(!m.send_to_stdin(&older.session_id, "code".to_string()).await, "the replaced CLI keeps no stdin");
        assert!(m.process_refs.lock().unwrap().drain_tasks.get(&older.session_id).is_none());
    }

    #[tokio::test]
    async fn a_new_login_stops_the_cli_of_a_finished_session_for_the_same_dir() {
        let m = mgr();
        let dir = Some("/home/u/.agentmux/accounts/claude-1".to_string());
        let done = m.start_session("claude".to_string(), dir.clone());
        let (tx, _rx) = tokio::sync::mpsc::channel::<String>(1);
        m.attach_process(&done.session_id, tokio::spawn(std::future::pending::<()>()), tx);
        // Success was recorded, but its CLI hasn't exited yet.
        m.finish_success(&done.session_id, String::new(), Some("acct".to_string()));

        let _newer = m.start_session("claude".to_string(), dir);

        assert!(m.process_refs.lock().unwrap().drain_tasks.get(&done.session_id).is_none(), "its CLI was stopped");
        assert!(matches!(m.poll_session(&done.session_id).unwrap().status, AuthSessionStatus::Success { .. }), "a finished session keeps its result");
    }

    #[tokio::test]
    async fn sweep_stops_a_still_running_cli_before_dropping_its_finished_session() {
        let m = mgr();
        let r = m.start_session("claude".to_string(), Some("/d".to_string()));
        let (tx, _rx) = tokio::sync::mpsc::channel::<String>(1);
        m.attach_process(&r.session_id, tokio::spawn(std::future::pending::<()>()), tx);
        m.finish_success(&r.session_id, String::new(), None);
        m.force_finished_long_ago(&r.session_id);

        m.sweep();

        assert!(m.poll_session(&r.session_id).is_none());
        assert!(m.process_refs.lock().unwrap().drain_tasks.get(&r.session_id).is_none(), "its CLI was stopped");
    }

    #[test]
    fn ended_is_true_once_replaced_and_for_an_unknown_session() {
        let m = mgr();
        let first = m.start_session("claude".to_string(), Some("/d".to_string()));
        assert!(!m.ended(&first.session_id));
        let _second = m.start_session("claude".to_string(), Some("/d".to_string()));
        assert!(m.ended(&first.session_id));
        assert!(m.ended("auth-nope"));
    }

    /// Codex prints the link and, on the next line, the code: the session reports both together.
    #[test]
    fn a_device_code_on_its_own_line_takes_the_link_from_the_line_before() {
        let m = AuthSessionManager::new();
        let id = m.start_session("codex".into(), None).session_id;
        // A code with no link yet is not a device code.
        m.record_line(&id, "RC63-52E85");
        assert_eq!(m.poll_session(&id).unwrap().status, AuthSessionStatus::Pending);
        m.record_line(&id, "   https://auth.openai.com/codex/device");
        assert_eq!(m.poll_session(&id).unwrap().status, AuthSessionStatus::Pending, "the link waits for its code");
        m.record_line(&id, "   RC63-52E85");
        assert_eq!(
            m.poll_session(&id).unwrap().status,
            AuthSessionStatus::CodeEmitted { device_code: "RC63-52E85".into(), verification_url: "https://auth.openai.com/codex/device".into() }
        );
    }

    /// A Codex sign-in that is not the device-code page (the browser flow) is offered as soon as its link is printed.
    #[test]
    fn a_codex_browser_link_is_offered_at_once() {
        let m = AuthSessionManager::new();
        let id = m.start_session("codex".into(), None).session_id;
        m.record_line(&id, "   https://auth.openai.com/oauth/authorize?client_id=x&state=y");
        assert!(matches!(m.poll_session(&id).unwrap().status, AuthSessionStatus::UrlAvailable { .. }));
    }

    /// Grok prints the URL, a prompt, then the code. The poll must not open the URL until the code is in it.
    #[test]
    fn grok_stays_pending_until_the_code_follows_the_prompt() {
        let m = mgr();
        let id = m.start_session("grok".into(), None).session_id;
        m.record_line(&id, "WXYZ-9999");
        assert!(matches!(m.poll_session(&id).unwrap().status, AuthSessionStatus::Pending));
        m.record_line(&id, "Open https://auth.x.ai/device");
        assert!(matches!(m.poll_session(&id).unwrap().status, AuthSessionStatus::Pending));
        m.record_line(&id, "Confirm this code in your browser:");
        m.record_line(&id, "");
        m.record_line(&id, "  ABCD-EFGH");
        assert_eq!(
            m.poll_session(&id).unwrap().status,
            AuthSessionStatus::CodeEmitted {
                device_code: "ABCD-EFGH".into(),
                verification_url: "https://auth.x.ai/device?user_code=ABCD-EFGH".into(),
            }
        );
    }

    #[test]
    fn grok_code_printed_before_the_url_is_attached_when_the_url_arrives() {
        let m = mgr();
        let id = m.start_session("grok".into(), None).session_id;
        m.record_line(&id, "\x1b[32mThen enter this code:\x1b[0m");
        m.record_line(&id, "\x1b[1;34mABCD-EFGH\x1b[0m");
        assert!(matches!(m.poll_session(&id).unwrap().status, AuthSessionStatus::Pending));
        m.record_line(&id, "https://auth.x.ai/device");
        assert_eq!(
            m.poll_session(&id).unwrap().status,
            AuthSessionStatus::CodeEmitted {
                device_code: "ABCD-EFGH".into(),
                verification_url: "https://auth.x.ai/device?user_code=ABCD-EFGH".into(),
            }
        );
    }

    #[test]
    fn grok_url_that_already_carries_the_code_is_available_at_once() {
        let m = mgr();
        let id = m.start_session("grok".into(), None).session_id;
        let url = "https://auth.x.ai/device?user_code=ABCD-EFGH";
        m.record_line(&id, url);
        assert_eq!(m.poll_session(&id).unwrap().status, AuthSessionStatus::UrlAvailable { auth_url: url.into() });
    }

    /// Two panes of one account share a sign-in: one pane's Cancel leaves it running for the other.
    #[test]
    fn a_joined_sign_in_ends_only_when_its_last_caller_cancels() {
        let m = mgr();
        let key = Some("container-login:a".to_string());
        let (first, joined) = m.join_or_start_session("claude".into(), key.clone());
        assert!(!joined);
        let (second, joined) = m.join_or_start_session("claude".into(), key);
        assert!(joined);
        assert_eq!(first.session_id, second.session_id);
        m.cancel_session(&first.session_id);
        assert!(matches!(m.poll_session(&first.session_id).unwrap().status, AuthSessionStatus::Pending));
        m.cancel_session(&first.session_id);
        assert!(matches!(m.poll_session(&first.session_id).unwrap().status, AuthSessionStatus::Failed { .. }));
    }
}

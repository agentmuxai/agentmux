// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The per-user local endpoint `agentmux jekt` reaches without a token — the tmux support spec
//! §7.2 and §11.
//!
//! It is reachable only by the same operating-system user: a named pipe whose access list is this account
//! and the system on Windows, a Unix socket at mode 0600 in the instance's 0700 runtime folder elsewhere.
//! The address is derived from the data home (`agentmux_common::jekt_local`), never from `AGENTMUX_*`, and
//! the instance key is neither used nor accepted.
//!
//! A token is honoured only when its sender's process can be identified as the agent's it was issued to, as on srv's HTTP
//! API (`token_origin`).
//!
//! It serves two calls and nothing else:
//!
//! * `{"op":"send","to":"<agent>","message":"<text>","token":<string|null>}` — with a token (the agent's
//!   existing MuxAPI identity token, `X-Agent-Token` semantics) the message carries that agent's real
//!   identity and its `TRUST` is computed as for any delivery. Without one AgentMux labels it unproven:
//!   `TIER=info`, `TRUST=self-declared`, sender `?local-program`, and nothing in its text can make it sensitive.
//!   Unproven sends are rate limited per host (10 a minute and 100 an hour in all, 3 a minute to one agent) and
//!   the `jekt:tokenless_sends` setting (on by default) turns them off altogether.
//! * `{"op":"inbox","token":"<string>","peek":false}` — the agent's waiting messages, exactly as
//!   `Message inbox` returns them (`server::jekt_inbox`).
//!
//! One request per connection, newline-delimited JSON: the request is one line (at most 1 MiB, 10 s), the
//! answer one line.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};

use super::token_origin::{self, Sender, Verdict};
use super::AppState;
use crate::backend::reactive::types::InjectionRequest;

/// The most a request line may be; a message is capped far below this by the reactive handler.
const MAX_REQUEST: usize = 1024 * 1024;
/// How long a request may take to arrive and be read.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
/// Unproven sends allowed from this host in a minute, and in an hour, in all.
const UNPROVEN_PER_MINUTE: usize = 10;
const UNPROVEN_PER_HOUR: usize = 100;
/// Unproven sends allowed to one target agent in a minute.
const UNPROVEN_PER_TARGET_MINUTE: usize = 3;
const MINUTE: Duration = Duration::from_secs(60);
const HOUR: Duration = Duration::from_secs(60 * 60);

/// What a caller is told when `jekt:tokenless_sends` is off: the setting by name and where it is, and the way that
/// still works, so the refusal reads as a choice someone made and not as a broken endpoint.
const TOKENLESS_OFF: &str = "not sent: messages from a local program without a token are turned off in this AgentMux's settings (jekt:tokenless_sends, Settings > Devices). Pass an agent's token with --token-file or --token-fd to send as that agent, or turn the setting on";

/// One request. Unknown fields are ignored, except `from`: an unproven message may not name a sender.
#[derive(Debug, Deserialize)]
struct Request {
    op: String,
    #[serde(default)]
    to: Option<String>,
    #[serde(default)]
    message: Option<String>,
    #[serde(default)]
    token: Option<String>,
    #[serde(default)]
    from: Option<String>,
    #[serde(default)]
    peek: bool,
}

/// A reply, and the messages to mark read once the reply has been written: the inbox marks nothing
/// until the reader actually has the answer, so a lost answer leaves the messages for a retry.
#[derive(Debug)]
pub(crate) struct Answer {
    pub(crate) reply: Value,
    pub(crate) mark_read: Option<(String, Vec<String>)>,
}

impl Answer {
    fn reply(reply: Value) -> Self {
        Self { reply, mark_read: None }
    }
}

/// What a running endpoint needs: the server, and the unproven-send budget.
pub(crate) struct EndpointCtx {
    pub(crate) state: AppState,
    pub(crate) unproven: tokio::sync::Mutex<UnprovenLimiter>,
}

/// The per-host budget for sends with no token (§7.2): 10 a minute and 100 an hour in all, 3 a minute to
/// one agent. A send with a token is never counted. Checked and recorded in one call, under one lock.
#[derive(Default)]
pub(crate) struct UnprovenLimiter {
    minute: VecDeque<Instant>,
    hour: VecDeque<Instant>,
    per_target: HashMap<String, VecDeque<Instant>>,
}

impl UnprovenLimiter {
    /// Admit one unproven send to `target`, or say which limit it met and when that clears. Nothing is
    /// queued when it is refused.
    pub(crate) fn admit(&mut self, target: &str, now: Instant) -> Result<(), String> {
        prune(&mut self.minute, now, MINUTE);
        prune(&mut self.hour, now, HOUR);
        if self.minute.len() >= UNPROVEN_PER_MINUTE {
            return Err(clears_in("unproven sends are limited to 10 a minute from this computer", self.minute.front().copied(), now, MINUTE));
        }
        if self.hour.len() >= UNPROVEN_PER_HOUR {
            return Err(clears_in("unproven sends are limited to 100 an hour from this computer", self.hour.front().copied(), now, HOUR));
        }
        {
            let per_target = self.per_target.entry(target.to_string()).or_default();
            prune(per_target, now, MINUTE);
            if per_target.len() >= UNPROVEN_PER_TARGET_MINUTE {
                return Err(clears_in(
                    &format!("unproven sends to {target} are limited to 3 a minute"),
                    per_target.front().copied(),
                    now,
                    MINUTE,
                ));
            }
        }
        self.minute.push_back(now);
        self.hour.push_back(now);
        self.per_target.entry(target.to_string()).or_default().push_back(now);
        Ok(())
    }
}

fn prune(queue: &mut VecDeque<Instant>, now: Instant, window: Duration) {
    // A process younger than the window has nothing older than it to drop (and `Instant - window` would
    // overflow), so it trims nothing.
    let Some(cutoff) = now.checked_sub(window) else { return };
    while queue.front().is_some_and(|at| *at <= cutoff) {
        queue.pop_front();
    }
}

fn clears_in(what: &str, oldest: Option<Instant>, now: Instant, window: Duration) -> String {
    let clears_at = oldest.map(|at| at + window);
    let secs = clears_at.map_or(1, |at| at.saturating_duration_since(now).as_secs().max(1));
    format!("{what}; nothing was queued. The limit clears in {secs} s, so try again then.")
}

fn error(message: &str) -> Value {
    json!({ "ok": false, "error": message })
}

/// The agent `token` belongs to, when this AgentMux issued it and `sender` is in that agent's process tree; otherwise why
/// not.
async fn resolve_token(state: &AppState, token: &str, sender: &Sender) -> Result<String, &'static str> {
    let Some(uid) = state.mstore.token_index().and_then(|index| index.uid_for(token)) else {
        return Err("the token is not one this AgentMux issued (or it belongs to another channel)");
    };
    match token_origin::check_sender(state, sender, &uid).await {
        Verdict::Honour => Ok(uid),
        Verdict::Refuse | Verdict::AdmitUndetermined => Err(token_origin::REFUSED_TEXT),
    }
}

/// Handle one request line and answer with the reply object (the connection writes it as one line).
pub(crate) async fn handle_line(ctx: &EndpointCtx, line: &[u8], sender: &Sender) -> Answer {
    let request: Request = match serde_json::from_slice(line) {
        Ok(request) => request,
        Err(e) => return Answer::reply(error(&format!("bad request: {e}"))),
    };
    match request.op.as_str() {
        "send" => send(ctx, request, sender).await,
        "inbox" => inbox(ctx, request, sender).await,
        other => Answer::reply(error(&format!("unknown op {other:?}: this endpoint serves \"send\" and \"inbox\" only"))),
    }
}

async fn send(ctx: &EndpointCtx, request: Request, sender: &Sender) -> Answer {
    let Some(to) = request.to.as_deref().map(str::trim).filter(|to| !to.is_empty()) else {
        return Answer::reply(error("send needs \"to\": the agent's name"));
    };
    let Some(message) = request.message.as_deref().filter(|message| !message.trim().is_empty()) else {
        return Answer::reply(error("send needs \"message\": the text to send"));
    };
    if message.len() > agentmux_common::jekt_local::MAX_MESSAGE_BYTES {
        return Answer::reply(error(&format!("the message is longer than {} bytes", agentmux_common::jekt_local::MAX_MESSAGE_BYTES)));
    }
    // The sender is the token's agent, or nobody. A `from` field could only be a claim nothing proves.
    if request.from.as_deref().is_some_and(|from| !from.trim().is_empty()) {
        return Answer::reply(error("a send does not name its sender: with a token the sender is that agent, and without one it is unproven"));
    }
    // A token that is present must name an agent this AgentMux issued, to this sender; unknown, empty or someone else's
    // is an error, never a silent downgrade to unproven.
    let uid = match request.token.as_deref() {
        Some(raw) => {
            let token = raw.trim();
            if token.is_empty() {
                return Answer::reply(error("the token is empty; nothing was sent"));
            }
            match resolve_token(&ctx.state, token, sender).await {
                Ok(uid) => uid,
                Err(why) => return Answer::reply(error(&format!("{why}; nothing was sent"))),
            }
        }
        None => String::new(),
    };
    let unproven = uid.is_empty();
    if unproven {
        // `jekt:tokenless_sends` (on by default): the one setting over an unproven send. Read before anything else
        // about it, so "the setting is off" is what the caller is told rather than a generic refusal.
        if ctx.state.config_watcher.get_full_config().settings.jekt_tokenless_sends == Some(false) {
            return Answer::reply(error(TOKENLESS_OFF));
        }
        // A transcript request asks for an agent's conversation: it is never released as an unproven
        // message, because unproven is TIER=info by §7.2 while a transcript request is always sensitive.
        if crate::backend::reactive::transcript_request::parse_transcript_request(message).is_some() {
            return Answer::reply(error("a transcript request needs a token: without one the message is unproven, and a transcript request is never released as sensitive"));
        }
        // The unproven label is server state on the held row; it does not ride a forwarding hop. So an
        // unproven send goes only to an agent of this channel, where the message is held here for its
        // inbox rather than forwarded to another install (where it would be re-tiered from its text).
        let mstore = ctx.state.mstore.clone();
        let target = to.to_string();
        let resolved = tokio::task::spawn_blocking(move || super::reactive::defined_here(&mstore, &target)).await.unwrap_or(None);
        let Some((uid_key, _)) = resolved else {
            return Answer::reply(error("an unproven message goes only to an agent on this computer; pass a token (--token-file or --token-fd) to send as an agent"));
        };
        let mut limiter = ctx.unproven.lock().await;
        // Keyed by the resolved agent, not the spelling the caller used: its other names are the
        // same agent and must not open another budget.
        if let Err(why) = limiter.admit(&uid_key, Instant::now()) {
            return Answer::reply(error(&why));
        }
    }

    let mut request = InjectionRequest {
        target_agent: to.to_string(),
        message: message.to_string(),
        request_id: Some(uuid::Uuid::new_v4().to_string()),
        delivery_tier: Some("host".to_string()),
        ..Default::default()
    };
    if unproven {
        // The sender cannot claim anything: no name, and the tier rule below cannot be raised by the text.
        request.unproven = true;
        request.jekt_tier = Some(crate::backend::reactive::types::JektTier::Info);
    }
    let answer = super::reactive::deliver(&ctx.state, super::ReactiveAuthVia::FullAuthKey, &uid, request).await;
    let id = answer.get("request_id").and_then(Value::as_str).filter(|id| !id.is_empty()).map(str::to_string);
    let text = outcome_text(to, &answer);
    // Delivered or held are the two outcomes that stand; a refusal or a delivery failure is
    // `ok: false` with its reason, so the CLI exits 1 rather than reporting success.
    let accepted = answer.get("success").and_then(Value::as_bool) == Some(true) || answer.get("held").and_then(Value::as_bool) == Some(true);
    if accepted {
        Answer::reply(json!({ "ok": true, "id": id, "result": text }))
    } else {
        Answer::reply(json!({ "ok": false, "id": id, "error": text, "result": text }))
    }
}

async fn inbox(ctx: &EndpointCtx, request: Request, sender: &Sender) -> Answer {
    let Some(token) = request.token.as_deref().map(str::trim).filter(|token| !token.is_empty()) else {
        return Answer::reply(error("inbox needs the agent's token (--token-file or --token-fd); without one there is no agent to read for"));
    };
    let uid = match resolve_token(&ctx.state, token, sender).await {
        Ok(uid) => uid,
        Err(why) => return Answer::reply(error(&format!("{why}; the inbox was not read"))),
    };
    let inbox = match super::jekt_inbox::inbox(&ctx.state, &uid, request.peek).await {
        Ok(inbox) => inbox,
        Err(why) => return Answer::reply(error(&why)),
    };
    // The reader has these once this line is written; `handle_connection` marks them then. A withheld
    // message has not been released, so it is not marked and stays for the person's decision.
    let mark_ids: Vec<String> = if request.peek {
        Vec::new()
    } else {
        inbox
            .messages
            .iter()
            .filter(|message| message.status != "waiting for the person")
            .map(|message| message.msgid.clone())
            .collect()
    };
    let reply = json!({ "ok": true, "count": inbox.count, "messages": inbox.messages });
    Answer { reply, mark_read: (!mark_ids.is_empty()).then(|| (uid, mark_ids)) }
}

/// What the sender is told a send did, from the delivery answer. The first word keeps the meaning every
/// other send answer has (`Delivered`, `QUEUED`, `HELD`, `NOT SENT`); the id is the receiver's `MSGID=`.
fn outcome_text(to: &str, answer: &Value) -> String {
    let id = answer.get("request_id").and_then(Value::as_str).filter(|id| !id.is_empty()).map_or(String::new(), |id| format!(" id={id}"));
    if answer.get("refused").and_then(Value::as_bool) == Some(true) {
        let why = answer.get("error").and_then(Value::as_str).unwrap_or("refused");
        return format!("NOT SENT to {to} — {why}{id}");
    }
    if let Some(reason) = answer.get("refused_reason").and_then(Value::as_str) {
        let why = answer.get("error").and_then(Value::as_str).unwrap_or(reason);
        let retry = answer.get("retry_when").and_then(Value::as_str).map_or(String::new(), |retry| format!(" ({retry})"));
        return format!("NOT SENT to {to} — {why}{retry}{id}");
    }
    if answer.get("success").and_then(Value::as_bool) == Some(true) {
        if answer.get("deferred").and_then(Value::as_bool) == Some(true) {
            return format!("QUEUED for {to} — their agent cannot take it yet; it is delivered as soon as it can.{id}");
        }
        if answer.get("block_id").and_then(Value::as_str).is_some() {
            return format!("Delivered to {to} — injected into their running conversation.{id}");
        }
        return format!("Sent to {to} — queued for delivery.{id}");
    }
    if answer.get("held").and_then(Value::as_bool) == Some(true) {
        if let Some(why) = answer.get("error").and_then(Value::as_str) {
            return format!("{why}{id}");
        }
        return format!("HELD for {to} — it is delivered when the agent can take it.{id}");
    }
    match answer.get("error").and_then(Value::as_str) {
        Some(why) => format!("Message delivery failed to {to}: {why}{id}"),
        None => format!("Message delivery failed to {to}.{id}"),
    }
}

/// Start the endpoint for this instance, from the data paths srv was started with. A machine where the
/// paths cannot be resolved (a test harness) simply has no local endpoint.
pub(crate) fn spawn(state: AppState) {
    let Some(paths) = agentmux_common::DataPaths::from_env() else {
        tracing::warn!("jekt endpoint: this srv has no data paths; the local endpoint is not started");
        return;
    };
    spawn_at(state, paths.instance_runtime_dir, Sender::Process);
}

/// Start the endpoint on the runtime folder `runtime_dir` (tests call this with their own). `sender_of` says who a
/// connection's process is: `Sender::Process`, except in a test, whose own process is no agent's.
pub(crate) fn spawn_at(state: AppState, runtime_dir: PathBuf, sender_of: fn(Option<u32>) -> Sender) {
    let endpoint = agentmux_common::jekt_local::endpoint(&runtime_dir);
    let ctx = Arc::new(EndpointCtx { state, unproven: tokio::sync::Mutex::new(UnprovenLimiter::default()) });
    #[cfg(target_os = "windows")]
    {
        let name = endpoint.pipe_name().to_string();
        match create_pipe(&name, true) {
            Ok(first) => {
                tracing::info!(pipe = %name, "jekt endpoint: listening");
                tokio::spawn(serve_pipe(name, first, ctx, sender_of));
            }
            Err(e) => tracing::warn!(pipe = %name, error = %e, "jekt endpoint: could not bind the named pipe; agentmux jekt cannot send here"),
        }
    }
    #[cfg(unix)]
    {
        let path = endpoint.socket_path().to_path_buf();
        match bind_socket(&path) {
            Ok(listener) => {
                tracing::info!(path = %path.display(), "jekt endpoint: listening");
                tokio::spawn(serve_socket(listener, ctx, sender_of));
            }
            Err(e) => tracing::warn!(path = %path.display(), error = %e, "jekt endpoint: could not bind the socket; agentmux jekt cannot send here"),
        }
    }
}

#[cfg(target_os = "windows")]
fn create_pipe(name: &str, first: bool) -> std::io::Result<tokio::net::windows::named_pipe::NamedPipeServer> {
    use std::ffi::c_void;
    use tokio::net::windows::named_pipe::ServerOptions;
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
    use windows_sys::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};

    let sid = agentmux_common::owner_only::user_sid().ok_or_else(|| std::io::Error::other("cannot find this Windows account"))?;
    // Generic all for this account and the system, nothing inherited: another account of this computer is
    // refused by the kernel before it can send anything. Administrators keep the right to take the object.
    let sddl = format!("D:P(A;;GA;;;{sid})(A;;GA;;;SY)");
    let wide: Vec<u16> = sddl.encode_utf16().chain(std::iter::once(0)).collect();
    let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    // SAFETY: `wide` is NUL-terminated and outlives the call; `sd` is a LocalAlloc'd descriptor freed below,
    // after the only call that reads it (CreateNamedPipe copies it into the pipe instance's security).
    unsafe {
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(wide.as_ptr(), SDDL_REVISION_1, &mut sd, std::ptr::null_mut()) == 0 || sd.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        let mut attributes = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd,
            bInheritHandle: 0,
        };
        let mut options = ServerOptions::new();
        // The endpoint is for this machine only: no named-pipe client from another computer, ever.
        options.reject_remote_clients(true);
        if first {
            // FILE_FLAG_FIRST_PIPE_INSTANCE: the bind is the single-instance signal, and a second srv
            // cannot quietly share the name. Later instances of the same pipe must not set it.
            options.first_pipe_instance(true);
        }
        let made = options.create_with_security_attributes_raw(name, &mut attributes as *mut SECURITY_ATTRIBUTES as *mut c_void);
        LocalFree(sd);
        made
    }
}

#[cfg(target_os = "windows")]
async fn serve_pipe(
    name: String,
    first: tokio::net::windows::named_pipe::NamedPipeServer,
    ctx: Arc<EndpointCtx>,
    sender_of: fn(Option<u32>) -> Sender,
) {
    use tokio::net::windows::named_pipe::NamedPipeServer;
    let mut current = first;
    loop {
        if let Err(e) = current.connect().await {
            tracing::warn!(error = %e, "jekt endpoint: a pipe connect failed; recreating the instance");
            match create_pipe(&name, false) {
                Ok(next) => {
                    current = next;
                    continue;
                }
                Err(e) => {
                    tracing::error!(error = %e, "jekt endpoint: could not recreate the pipe; the endpoint stops");
                    return;
                }
            }
        }
        let accepted: NamedPipeServer = current;
        let sender = sender_of(client_of_pipe(&accepted));
        match create_pipe(&name, false) {
            Ok(next) => {
                current = next;
                tokio::spawn(handle_connection(accepted, ctx.clone(), sender));
            }
            Err(e) => {
                tracing::error!(error = %e, "jekt endpoint: could not create the next pipe instance; the endpoint stops");
                tokio::spawn(handle_connection(accepted, ctx, sender));
                return;
            }
        }
    }
}

/// The process at the other end of a connected pipe.
#[cfg(target_os = "windows")]
fn client_of_pipe(pipe: &tokio::net::windows::named_pipe::NamedPipeServer) -> Option<u32> {
    use std::os::windows::io::AsRawHandle;
    let mut pid = 0u32;
    // SAFETY: the handle is this connected pipe's, alive for the call, and `pid` is ours to be written.
    let ok = unsafe { windows_sys::Win32::System::Pipes::GetNamedPipeClientProcessId(pipe.as_raw_handle() as _, &mut pid) } != 0;
    (ok && pid != 0).then_some(pid)
}

/// The process at the other end of a connected socket.
#[cfg(unix)]
fn client_of_socket(stream: &tokio::net::UnixStream) -> Option<u32> {
    stream.peer_cred().ok()?.pid().and_then(|pid| u32::try_from(pid).ok()).filter(|pid| *pid != 0)
}

#[cfg(unix)]
fn bind_socket(path: &std::path::Path) -> std::io::Result<tokio::net::UnixListener> {
    use std::os::unix::fs::PermissionsExt;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
        // The client refuses an endpoint in a folder it cannot see is private to this user; the
        // folder may have been made by `ensure_dirs` with the umask, so make it private here.
        std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700))?;
    }
    let listener = match tokio::net::UnixListener::bind(path) {
        Ok(listener) => listener,
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
            // A live server of this channel would be a second instance; a socket left by a crash is removed.
            match std::os::unix::net::UnixStream::connect(path) {
                Ok(_) => {
                    return Err(std::io::Error::new(std::io::ErrorKind::AddrInUse, "another AgentMux is already listening on the jekt endpoint"));
                }
                Err(_) => {
                    std::fs::remove_file(path)?;
                    tokio::net::UnixListener::bind(path)?
                }
            }
        }
        Err(e) => return Err(e),
    };
    // Only this user, as the pipe's access list is on Windows.
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    Ok(listener)
}

#[cfg(unix)]
async fn serve_socket(listener: tokio::net::UnixListener, ctx: Arc<EndpointCtx>, sender_of: fn(Option<u32>) -> Sender) {
    loop {
        match listener.accept().await {
            Ok((stream, _)) => {
                // The socket's folder is 0700, but a wrong mode must not be the only guard: the peer
                // must be this same operating-system user, checked on every connection.
                if !peer_is_me(&stream) {
                    tracing::warn!("jekt endpoint: refused a connection from another user");
                    continue;
                }
                let sender = sender_of(client_of_socket(&stream));
                tokio::spawn(handle_connection(stream, ctx.clone(), sender));
            }
            Err(e) => {
                tracing::warn!(error = %e, "jekt endpoint: accept failed");
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
    }
}

/// Whether the process on the other end of `stream` runs as this server's own user (Linux
/// `SO_PEERCRED`; `getpeereid` on macOS and the BSDs). A platform that cannot answer refuses.
#[cfg(unix)]
fn peer_is_me(stream: &tokio::net::UnixStream) -> bool {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        return stream.peer_cred().map(|cred| is_our_uid(cred.uid())).unwrap_or(false);
    }
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    {
        use std::os::unix::io::AsRawFd;
        let (mut uid, mut gid) = (0u32, 0u32);
        // SAFETY: a plain `getpeereid` on this connection's own descriptor; the two out-pointers are ours.
        let ok = unsafe { libc::getpeereid(stream.as_raw_fd(), &mut uid, &mut gid) } == 0;
        return ok && is_our_uid(uid);
    }
}

/// The comparison itself, so it can be tested without a second user.
#[cfg(unix)]
fn is_our_uid(uid: u32) -> bool {
    // SAFETY: `geteuid` has no preconditions.
    uid == unsafe { libc::geteuid() }
}

/// One request and one answer on a connection. Nothing of the request is logged: it may be a message.
async fn handle_connection<S>(stream: S, ctx: Arc<EndpointCtx>, sender: Sender)
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let (read_half, mut write_half) = tokio::io::split(stream);
    let mut reader = BufReader::new(read_half);
    let mut line = Vec::new();
    let answer = match tokio::time::timeout(REQUEST_TIMEOUT, read_line_capped(&mut reader, &mut line)).await {
        Ok(Ok(())) => handle_line(&ctx, &line, &sender).await,
        Ok(Err(e)) => Answer::reply(error(&format!("the request could not be read: {e}"))),
        Err(_) => Answer::reply(error("the request timed out")),
    };
    let Answer { reply, mark_read } = answer;
    let mut out = serde_json::to_vec(&reply).unwrap_or_else(|_| b"{\"ok\":false,\"error\":\"the answer could not be made\"}".to_vec());
    out.push(b'\n');
    // Mark only once the line is actually written: if the client never gets it, the messages stay
    // unread and its next inbox returns the same ones.
    let written = write_half.write_all(&out).await.is_ok() && write_half.flush().await.is_ok();
    if written {
        if let Some((uid, msgids)) = mark_read {
            if let Err(e) = super::jekt_inbox::mark_read(&ctx.state, &uid, msgids).await {
                tracing::warn!(error = %e, "jekt endpoint: the inbox answer was written but could not be marked read");
            }
        }
    }
}

/// Read one line into `line`, refusing more than [`MAX_REQUEST`] bytes. EOF ends it as well.
async fn read_line_capped<R: AsyncRead + Unpin>(reader: &mut BufReader<R>, line: &mut Vec<u8>) -> std::io::Result<()> {
    loop {
        let available = reader.fill_buf().await?;
        if available.is_empty() {
            return Ok(());
        }
        let (take, newline) = match available.iter().position(|byte| *byte == b'\n') {
            Some(at) => (at + 1, true),
            None => (available.len(), false),
        };
        if line.len() + take > MAX_REQUEST {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "the request is larger than 1 MiB"));
        }
        line.extend_from_slice(&available[..take]);
        reader.consume(take);
        if newline {
            return Ok(());
        }
    }
}

#[cfg(test)]
#[path = "tests/jekt_endpoint_tests.rs"]
mod tests;

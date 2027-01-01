// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A note from an agent to the person's phone, through AgentMux Cloud.
//!
//! The agent's words are sealed on this machine to each of the person's phones, with the phone's own key
//! ([`super::push_seal`]); AgentMux Cloud, Apple and Google carry only ciphertext and a fixed, generic line.
//! The note is attributed to the agent whose token made the call, as `<agent>@<this computer>`: the label is built
//! here from that token's agent, never from anything the caller wrote.
//!
//! Sending never blocks the agent and never fails its turn: every outcome (not signed in, no phone, a limit, a
//! preference the person set, the cloud unreachable) is an answer with `delivered_to` and, when nothing was delivered,
//! `held` and a plain `message`. A title or body that looks like a secret is refused before anything is sealed.

use std::future::Future;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use agentmux_common::server_kind::{server_kind, ServerKind};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::push_seal::{seal, Sealed};

/// The one kind of note this build sends.
pub const KIND_INFO: &str = "info";
pub const MAX_TITLE_CHARS: usize = 60;
pub const MAX_BODY_CHARS: usize = 500;
pub const MAX_THREAD_CHARS: usize = 64;
/// How long a note stays worth delivering.
const NOTE_LIFETIME_MS: u64 = 60 * 60 * 1000;
/// The phone list is read again after this long, or when a send says a phone is gone.
const DEVICES_FRESH_MS: u64 = 30_000;
const CALL_TIMEOUT: Duration = Duration::from_secs(8);
/// The whole trip of one note: the phone list (when it is not cached) and the send, each up to [`CALL_TIMEOUT`], and the
/// sign-in's token before each. The Notify tool waits longer than this (`crates/mcp/src/tools/notify_tool.rs`), so the
/// agent always gets this answer and never a bare timeout while the note may still go out.
pub const TOTAL_BUDGET: Duration = Duration::from_secs(18);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Priority {
    /// Kept in the phone's history, with no buzz.
    Info,
    Normal,
    Urgent,
}

impl Priority {
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "" | "normal" => Some(Self::Normal),
            "info" => Some(Self::Info),
            "urgent" => Some(Self::Urgent),
            _ => None,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Normal => "normal",
            Self::Urgent => "urgent",
        }
    }
}

/// What an agent asks to send.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotifyRequest {
    pub title: String,
    pub body: String,
    pub priority: Priority,
    pub thread: Option<String>,
}

impl NotifyRequest {
    /// Reads and checks the fields of a call. The error is a sentence the agent is shown.
    pub fn from_args(title: &str, body: &str, priority: &str, thread: Option<&str>) -> Result<Self, String> {
        let title = title.trim().to_string();
        let body = body.trim().to_string();
        let thread = thread.map(str::trim).filter(|t| !t.is_empty()).map(str::to_string);
        if title.is_empty() {
            return Err("title is required (up to 60 characters)".into());
        }
        if title.chars().count() > MAX_TITLE_CHARS {
            return Err(format!("title is at most {MAX_TITLE_CHARS} characters"));
        }
        if title.chars().any(char::is_control) {
            return Err("title is one line of plain text".into());
        }
        if body.chars().count() > MAX_BODY_CHARS {
            return Err(format!("body is at most {MAX_BODY_CHARS} characters"));
        }
        if body.chars().any(|c| c.is_control() && c != '\n' && c != '\t') {
            return Err("body is plain text".into());
        }
        if thread.as_deref().is_some_and(|t| t.chars().count() > MAX_THREAD_CHARS) {
            return Err(format!("thread is at most {MAX_THREAD_CHARS} characters"));
        }
        let priority = Priority::parse(priority).ok_or_else(|| "priority is info, normal or urgent".to_string())?;
        // A notification passes through the phone maker's servers and sits on a lock screen: no secret goes in one.
        if crate::backend::agent_env::looks_like_secret(&title) || crate::backend::agent_env::looks_like_secret(&body) {
            return Err("the text looks like a secret (a key, token or password); a notification never carries one, so keep secrets in the Vault".into());
        }
        Ok(Self { title, body, priority, thread })
    }
}

/// One of the person's phones, as the cloud lists it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Device {
    pub device_id: String,
    #[serde(default)]
    pub name: String,
    /// The phone's P-256 public key (65-byte point), standard base64.
    pub push_pub: String,
    #[serde(default)]
    pub enabled: bool,
}

/// Why the cloud could not be asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelayError {
    /// Not signed in to AgentMux Cloud, or the sign-in was refused.
    SignedOut,
    Unreachable,
}

/// What the cloud said to a send.
#[derive(Debug, Clone, PartialEq)]
pub struct SendReply {
    pub status: u16,
    pub body: Value,
}

/// AgentMux Cloud, as far as a note needs it.
pub trait Relay {
    fn devices(&self) -> impl Future<Output = Result<Vec<Device>, RelayError>> + Send;
    fn send(&self, body: Value) -> impl Future<Output = Result<SendReply, RelayError>> + Send;
    /// A phone the cloud no longer knows: the next call reads the list again.
    fn forget_devices(&self);
}

/// What the agent is told.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NotifyAnswer {
    pub ok: bool,
    /// How many phones the cloud handed the note to.
    pub delivered_to: usize,
    /// Why nothing was delivered, when nothing was.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub held: Option<String>,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retry_after_seconds: Option<u64>,
}

impl NotifyAnswer {
    fn held(reason: &str, message: impl Into<String>) -> Self {
        Self { ok: false, delivered_to: 0, held: Some(reason.into()), message: message.into(), retry_after_seconds: None }
    }

    /// There is no sign-in to send with. A cloud workspace has none and offers none, so signing in is not the way out there.
    fn signed_out(kind: ServerKind) -> Self {
        let message = if super::person_account_relay_allowed_for(kind) {
            "not signed in to AgentMux Cloud, so there is no phone to notify"
        } else {
            "this is a cloud workspace: it can't send notes to the person's phone"
        };
        Self::held("signed_out", message)
    }
}

/// The cloud's reason for keeping a note off the phones, in a sentence.
fn held_message(reason: &str) -> String {
    match reason {
        "off" => "the person turned notifications off in the app; the note is in the app's history".into(),
        "muted" => "the person muted this agent; the note is in the app's history".into(),
        "quiet_hours" => "it is the person's quiet hours; the note is in the app's history".into(),
        "info_priority" => "an info note goes to the app's history without a buzz; use normal or urgent to notify".into(),
        "device_off" => "the person turned notifications off on every phone; the note is in the app's history".into(),
        other => format!("not delivered ({other})"),
    }
}

/// [`notify`] that answers within `budget`: a cloud that is slow on both of its calls gives the agent a plain answer.
pub async fn notify_within<R: Relay>(relay: &R, agent_id: &str, host: &str, req: &NotifyRequest, now_ms: u64, budget: Duration) -> NotifyAnswer {
    tokio::time::timeout(budget, notify(relay, agent_id, host, req, now_ms))
        .await
        .unwrap_or_else(|_| NotifyAnswer::held("timed_out", "AgentMux Cloud did not answer in time; the note may or may not have reached the phone"))
}

/// Sends a note as `agent_id` (the agent's id here) from this computer `host`.
pub async fn notify<R: Relay>(relay: &R, agent_id: &str, host: &str, req: &NotifyRequest, now_ms: u64) -> NotifyAnswer {
    let from = format!("{agent_id}@{host}").to_lowercase();
    let agent_id = agent_id.to_lowercase();
    let devices = match relay.devices().await {
        Ok(d) => d,
        Err(RelayError::SignedOut) => return NotifyAnswer::signed_out(server_kind()),
        Err(RelayError::Unreachable) => return NotifyAnswer::held("relay_unreachable", "AgentMux Cloud could not be reached; nothing was sent"),
    };
    let phones: Vec<&Device> = devices.iter().filter(|d| d.enabled).collect();
    if phones.is_empty() {
        let message = if devices.is_empty() { "no phone is registered: sign in to AgentMux Mobile with the same account and allow notifications" } else { "every registered phone has notifications turned off" };
        return NotifyAnswer::held("no_devices", message);
    }
    let expires_at = now_ms + NOTE_LIFETIME_MS;
    let mut plaintext = json!({
        "v": 1,
        "kind": KIND_INFO,
        "from": from,
        "title": req.title,
        "body": req.body,
        "sent_at": now_ms,
        "expires_at": expires_at,
    });
    if let Some(thread) = &req.thread {
        plaintext["thread"] = json!(thread);
    }
    let plaintext = plaintext.to_string();
    let mut items = Vec::new();
    for phone in &phones {
        let Ok(key) = STANDARD.decode(&phone.push_pub) else { continue };
        let Ok(blob) = seal(&key, plaintext.as_bytes(), &phone.device_id, KIND_INFO) else { continue };
        items.push(json!({ "device_id": phone.device_id, "blob": blob_json(&blob) }));
    }
    if items.is_empty() {
        return NotifyAnswer::held("no_devices", "none of the registered phones has a usable key; open AgentMux Mobile once to register it again");
    }
    let mut body = json!({
        "agent_id": agent_id,
        "from": from,
        "kind": KIND_INFO,
        "priority": req.priority.as_str(),
        "expires_at": expires_at,
        "items": items,
    });
    if let Some(thread) = &req.thread {
        body["thread"] = json!(thread);
    }
    match relay.send(body).await {
        Err(RelayError::SignedOut) => NotifyAnswer::signed_out(server_kind()),
        Err(RelayError::Unreachable) => NotifyAnswer::held("relay_unreachable", "AgentMux Cloud could not be reached; nothing was sent"),
        Ok(reply) => answer_of(relay, reply),
    }
}

fn blob_json(b: &Sealed) -> Value {
    json!({ "v": b.v, "epk": b.epk, "nonce": b.nonce, "ct": b.ct })
}

/// The cloud's reply, as the agent is told it.
fn answer_of<R: Relay>(relay: &R, reply: SendReply) -> NotifyAnswer {
    let text = |key: &str| reply.body.get(key).and_then(Value::as_str).map(str::to_string);
    match reply.status {
        200..=299 => {
            let delivered = reply.body.get("delivered_to").and_then(Value::as_u64).unwrap_or(0) as usize;
            let results = reply.body.get("results").and_then(Value::as_array).cloned().unwrap_or_default();
            // A phone the cloud no longer knows or has dropped: read the list again next time.
            if results.iter().any(|r| matches!(r.get("state").and_then(Value::as_str), Some("unknown_device" | "gone"))) {
                relay.forget_devices();
            }
            if delivered > 0 {
                let plural = if delivered == 1 { "phone" } else { "phones" };
                return NotifyAnswer { ok: true, delivered_to: delivered, held: None, message: format!("sent to {delivered} {plural}"), retry_after_seconds: None };
            }
            match text("held") {
                Some(reason) => NotifyAnswer::held(&reason, held_message(&reason)),
                None => {
                    // Held per phone (a phone switched off), or the cloud could not hand it to Apple or Google.
                    let reason = results.iter().find_map(|r| r.get("reason").and_then(Value::as_str)).unwrap_or("not_delivered").to_string();
                    NotifyAnswer::held(&reason, held_message(&reason))
                }
            }
        }
        429 => {
            let wait = reply.body.get("retry_after_seconds").and_then(Value::as_u64);
            let mut a = NotifyAnswer::held("rate_limited", format!("too many notifications from this agent or account{}", wait.map(|w| format!("; try again in {w} s")).unwrap_or_default()));
            a.retry_after_seconds = wait;
            a
        }
        401 => NotifyAnswer::signed_out(server_kind()),
        403 => NotifyAnswer::held("refused", text("message").unwrap_or_else(|| "AgentMux Cloud refused the note".into())),
        404 => NotifyAnswer::held("not_available", "this AgentMux Cloud does not offer phone notifications yet"),
        400 => NotifyAnswer::held("rejected", text("message").unwrap_or_else(|| "AgentMux Cloud did not accept the note".into())),
        _ => NotifyAnswer::held("relay_unavailable", "AgentMux Cloud could not take the note just now"),
    }
}

// ── The real cloud ────────────────────────────────────────────────────────────

/// The cloud as this srv reaches it: with the AgentMux Cloud sign-in's token, as the other cloud reads here.
pub struct CloudRelay {
    id_store: Arc<crate::backend::storage::store::Store>,
    http: reqwest::Client,
    devices: Mutex<DeviceCache>,
}

/// The phone list as last read, for [`DEVICES_FRESH_MS`]. It belongs to one cloud account: an account change or a
/// phone the cloud dropped ends it ([`DeviceCache::invalidate`]), and a read that began before that is not let in.
#[derive(Default)]
struct DeviceCache {
    entry: Option<(u64, Vec<Device>)>,
    /// Counts [`DeviceCache::invalidate`]s.
    generation: u64,
}

impl DeviceCache {
    fn fresh(&self, now_ms: u64) -> Option<Vec<Device>> {
        let (at, list) = self.entry.as_ref()?;
        (now_ms.saturating_sub(*at) < DEVICES_FRESH_MS).then(|| list.clone())
    }

    /// Keeps `list`, read at `now_ms` by a read that began at `generation`; false (and nothing kept) when the cache has been
    /// invalidated since.
    fn store(&mut self, generation: u64, now_ms: u64, list: Vec<Device>) -> bool {
        if self.generation != generation {
            return false;
        }
        self.entry = Some((now_ms, list));
        true
    }

    fn invalidate(&mut self) {
        self.generation += 1;
        self.entry = None;
    }
}

impl CloudRelay {
    pub fn new(id_store: Arc<crate::backend::storage::store::Store>, http: reqwest::Client) -> Self {
        Self { id_store, http, devices: Mutex::new(DeviceCache::default()) }
    }

    async fn token(&self) -> Result<String, RelayError> {
        let Some(scheduler) = crate::broker::get_global() else { return Err(RelayError::SignedOut) };
        if scheduler.state(crate::muxbus::CREDENTIAL_ID).is_none() {
            return Err(RelayError::SignedOut);
        }
        crate::muxbus::cloud_subscriber::load_valid_token(&self.id_store, &scheduler).await.ok_or(RelayError::SignedOut)
    }

    fn url(path: &str) -> String {
        format!("{}{path}", crate::muxbus::relay::rest_base_url().trim_end_matches('/'))
    }

    fn cache(&self) -> std::sync::MutexGuard<'_, DeviceCache> {
        self.devices.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Relay for CloudRelay {
    async fn devices(&self) -> Result<Vec<Device>, RelayError> {
        let now = agentmux_common::time::now_ms_u64();
        let generation = {
            let cache = self.cache();
            if let Some(list) = cache.fresh(now) {
                return Ok(list);
            }
            cache.generation
        };
        let token = self.token().await?;
        let reply = self
            .http
            .get(Self::url("/push/devices"))
            .header("Authorization", format!("Bearer {token}"))
            .header("User-Agent", crate::muxbus::relay::USER_AGENT)
            .timeout(CALL_TIMEOUT)
            .send()
            .await
            .map_err(|_| RelayError::Unreachable)?;
        match reply.status().as_u16() {
            401 => return Err(RelayError::SignedOut),
            // An older cloud has no such route: no phones.
            404 => return Ok(Vec::new()),
            200..=299 => {}
            _ => return Err(RelayError::Unreachable),
        }
        let body: Value = reply.json().await.map_err(|_| RelayError::Unreachable)?;
        let list: Vec<Device> = body
            .get("devices")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(|d| serde_json::from_value(d.clone()).ok()).collect())
            .unwrap_or_default();
        self.cache().store(generation, now, list.clone());
        Ok(list)
    }

    async fn send(&self, body: Value) -> Result<SendReply, RelayError> {
        let token = self.token().await?;
        let reply = self
            .http
            .post(Self::url("/push/send"))
            .header("Authorization", format!("Bearer {token}"))
            .header("User-Agent", crate::muxbus::relay::USER_AGENT)
            .timeout(CALL_TIMEOUT)
            .json(&body)
            .send()
            .await
            .map_err(|_| RelayError::Unreachable)?;
        let status = reply.status().as_u16();
        let body = reply.json::<Value>().await.unwrap_or(Value::Null);
        Ok(SendReply { status, body })
    }

    fn forget_devices(&self) {
        self.cache().invalidate();
    }
}

static CLOUD: OnceLock<CloudRelay> = OnceLock::new();

/// Start sending with this srv's sign-in. The first call wins.
pub fn install(id_store: Arc<crate::backend::storage::store::Store>, http: reqwest::Client) {
    let _ = CLOUD.set(CloudRelay::new(id_store, http));
}

/// The cloud sign-in changed (a sign-in, a sign-out or another account): the phones of the old account are dropped, and a
/// read still out for it is not let into the cache. Called with `cloud_installs::invalidate`.
pub fn cloud_account_changed() {
    if let Some(cloud) = CLOUD.get() {
        cloud.forget_devices();
    }
}

/// Sends a note as `agent_id` through AgentMux Cloud, answering within [`TOTAL_BUDGET`]. Before [`install`] (a build with no
/// sign-in) it answers "signed out".
pub async fn send_note(agent_id: &str, req: &NotifyRequest) -> NotifyAnswer {
    let Some(cloud) = CLOUD.get() else {
        return NotifyAnswer::signed_out(server_kind());
    };
    let host = crate::backend::reactive::registry::local_host_label();
    notify_within(cloud, agent_id, &host, req, agentmux_common::time::now_ms_u64(), TOTAL_BUDGET).await
}

#[cfg(test)]
mod tests;

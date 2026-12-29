// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Outbound cloud relay — jekt delivery **tier 4**.
//!
//! Tiers 1–3 (local handler, same-host registry including this machine's
//! other AgentMux channels, LAN peer) all live in `server/reactive.rs`, and
//! so does the hold: a known agent of this AgentMux that no tier found
//! running is held there before this tier is tried, unless the relay says
//! another install runs it. Tier 4 was, until this module existed, a comment
//! there — `// 4. Return original error (muxbus-client will fall back to cloud
//! relay)` — delegating to a "muxbus-client" that the callers agents actually
//! use are not. The MCP `Message` tool's send POSTs to `/agentmux/reactive/inject`
//! and bails on `success != true`, so the tier chain silently stopped at three
//! while the tool's own description promised "local → LAN → cloud". See
//! `REPORT_NETWORK_ARCHITECTURE_DRYNESS_AND_ROBUST_LAN_2026_09_06` §5.
//!
//! This module makes tier 4 real and owned by the same handler as the other
//! three, so every caller inherits it instead of re-implementing it.
//!
//! ## What "success" means here
//!
//! Tier 4 is **store-and-forward, not delivery**. The cloud persists the
//! injection and broadcasts a wake signal; the recipient's srv picks it up on
//! its next sync, which may be seconds away or never (that instance may be
//! offline). A 2xx here therefore means *queued*, and [`RelayOutcome::Queued`]
//! is deliberately not named anything that reads as delivered — the tier-3
//! forward path had exactly that confusion and it produced a real bug (see
//! `forward_inject_to_peer`'s "one behaviour unified" note).

use std::sync::Arc;

use crate::backend::storage::store::Store;

/// The cloud rejects anything larger (10 KB maximum). Checked locally so an oversized message fails with a
/// useful error instead of a bare 400 after a round trip.
pub const MAX_RELAY_MESSAGE_BYTES: usize = 10240;

/// The longest delivery lifetime the cloud route accepts, in seconds (24 h).
/// A sender's later deadline is clamped to it: the route cannot hold a message
/// longer, and asking for longer is a 400 that would fail the send outright.
const MAX_RELAY_TTL_SECONDS: i64 = 86_400;

/// Bounds how long a failed local delivery can block on the cloud before the
/// caller gets its answer. Tier 4 runs only after tiers 1–3 have already
/// failed, so this is additive to a request that is already slow.
const RELAY_TIMEOUT_SECS: u64 = 10;

/// Base URL of the muxbus REST API.
///
/// The env override exists for tests and for running against a local muxbus
/// server (`http://localhost:3100`, registered in the dev Cognito app client).
/// Previously private to `pkce.rs`; promoted here because tier 4 needs the same
/// resolution and two copies of "where is the cloud" is exactly the drift this
/// report set out to remove.
pub fn rest_base_url() -> String {
    crate::muxbus::gateway::rest_base_url()
}

/// What the desktop's relay calls send as `User-Agent`, so the relay can tell
/// app versions apart (reqwest sends none of its own).
pub(crate) const USER_AGENT: &str = concat!("agentmux/", env!("CARGO_PKG_VERSION"));

/// The most agents one batch request may name (the relay's own limit).
pub(crate) const MAX_BATCH_AGENTS: usize = 50;

/// How long to stop asking a relay that answered 404 to a batch route
/// (`/reactive/pending-batch`, `/agents/lease/renew-batch`): it predates them.
const BATCH_ROUTES_RETRY: std::time::Duration = std::time::Duration::from_secs(600);

static BATCH_ROUTES_MISSING: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<String, std::time::Instant>>> =
    std::sync::LazyLock::new(Default::default);

/// Whether the relay at `base` recently answered 404 to a batch route. Its
/// callers then ask per agent, as before the batch routes existed. Keyed by
/// relay, so a relay without them never switches them off for another.
pub(crate) fn batch_routes_missing(base: &str) -> bool {
    BATCH_ROUTES_MISSING
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(base)
        .is_some_and(|until| *until > std::time::Instant::now())
}

/// Note a 404 from the relay at `base` to a batch route.
pub(crate) fn note_batch_routes_missing(base: &str) {
    tracing::info!("relay has no batch routes yet: asking per agent for now");
    BATCH_ROUTES_MISSING
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(base.to_string(), std::time::Instant::now() + BATCH_ROUTES_RETRY);
}

/// What a refused batch pull means for the agents it asked for. A relay that says to slow down (429), or that it cannot serve
/// now (503), gets no pull per agent on top: each is answered as a failed pull, and is pulled again at the next wake or
/// catch-up. Any other refusal answers nothing, so they are pulled one by one.
pub(crate) fn batch_refusal_answers<S: AsRef<str>>(status: reqwest::StatusCode, agents: &[S]) -> Vec<(String, serde_json::Value)> {
    let busy = matches!(status.as_u16(), 429 | 503);
    tracing::warn!(status = %status, pulled_one_by_one = !busy, "cloud_subscriber: batch pull non-2xx");
    if !busy {
        return Vec::new();
    }
    agents.iter().map(|agent| (agent.as_ref().trim().to_lowercase(), serde_json::json!({ "error": "busy" }))).collect()
}

/// The W3-S carried tuple (`SPEC_WAN_JEKT_VERIFICATION_2026_09_24.md` §2.1):
/// the sender's WAN signature and the exact values it signed, so a receiver
/// can re-check it. Field names are the cloud's; an old cloud silently
/// drops them.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct WanCarried {
    pub wan_sig: String,
    pub wan_msg_id: String,
    pub wan_ts_secs: i64,
    pub wan_source_agent: String,
    pub wan_target_agent: String,
    pub wan_source_host: String,
    pub wan_source_channel: String,
    pub wan_key_fp: String,
}

/// The cloud's caps: signature ≤ 128 chars, identifiers ≤ 256.
const MAX_CARRIED_SIG_CHARS: usize = 128;
const MAX_CARRIED_ID_CHARS: usize = 256;

/// What a Jekt v2 envelope for a WAN message is signed with: the sending agent's WAN key, and the instance it is certified under.
#[derive(Debug, Clone)]
pub struct EnvelopeSigner {
    pub seed: [u8; 32],
    pub instance_id: String,
    /// The install's instance key, which signs the quote of a person's words (draft 8.3).
    pub instance_seed: [u8; 32],
}

/// The key a WAN message's envelope is signed with, when the WAN signature that follows it can be made: conditions 1 and 2 of
/// [`wan_sign_at_origin`] (the request's token names the sender; its key is in `wan.db` and published to `directory`). `None`
/// otherwise, and the message goes as it is.
pub fn wan_envelope_signer(
    req: &crate::backend::reactive::types::InjectionRequest,
    signer: Option<&str>,
    wan: Option<&crate::backend::storage::wan_identity::WanIdentityStore>,
    directory: Option<&str>,
) -> Option<EnvelopeSigner> {
    let wan = wan?;
    let source = req.source_agent.as_deref().filter(|s| !s.is_empty())?;
    if signer != Some(source) {
        return None;
    }
    let key = wan.agent_key_load(source).ok().flatten()?;
    if !wan.agent_key_is_published_to(source, &key, directory?).unwrap_or(false) {
        return None;
    }
    let seed = agentmux_common::jekt_sign::decode_key(&key.private_key)?.try_into().ok()?;
    let instance = wan.instance_ensure(&crate::backend::reactive::registry::local_host_label()).ok()?;
    Some(EnvelopeSigner { seed, instance_id: instance.instance_id, instance_seed: instance.private_key })
}

/// Sign a WAN jekt at the instance that relays it, for the agent its token
/// names (`docs/specs/SPEC_WAN_JEKT_SIGNED_BY_SRV_2026_10_14.md` §3). The
/// tuple rides the relay only if **every** condition holds; otherwise the
/// message is relayed exactly as before, with nothing carried, so every gap
/// degrades to "unsigned", never to a false forgery alarm at the receiver.
/// `Err` names the first condition that failed, for the "queued" log line.
///
/// 1. `signer` is the jekt's `source_agent`, established by the caller from
///    the request's own agent token (`actor::uid_has_slug`), and only at the
///    origin: a forwarded hop has no token, so `None`. Do not drop this gate:
///    without it, any local process holding the instance key could have srv
///    sign as any agent.
/// 2. `wan.db` holds the agent's key, and the directory this relay sends
///    into (this relay plus the signed-in account,
///    `wan_publish::directory_id`) is confirmed to hold it, so a receiver can
///    find it. A key published under another account or relay doesn't count.
/// 3. Both ids are well-formed and every field is within the cloud's caps.
///
/// Every signed field but the message and target is srv's own: its instance,
/// its channel, its clock. A `wan_sig`, host or timestamp in the request body
/// is not read (agents signed these themselves before; see the spec §2).
pub fn wan_sign_at_origin(
    req: &crate::backend::reactive::types::InjectionRequest,
    signer: Option<&str>,
    wan: Option<&crate::backend::storage::wan_identity::WanIdentityStore>,
    directory: Option<&str>,
    local_channel: &str,
    now_secs: i64,
    priority_signed: bool,
) -> Result<WanCarried, &'static str> {
    use crate::backend::reactive::sanitize::validate_agent_id;

    let wan = wan.ok_or("no wan.db")?;
    // 1
    let source = req.source_agent.as_deref().filter(|s| !s.is_empty()).ok_or("no source agent")?;
    if signer != Some(source) {
        return Err(if signer.is_none() { "no agent token" } else { "token names another agent" });
    }
    // The caller's id when it sent one (the MCP does), else a fresh one: the
    // receiver's replay check only needs it unique per sender.
    let minted;
    let msg_id = match req.request_id.as_deref().filter(|s| !s.is_empty()) {
        Some(id) => id,
        None => {
            minted = uuid::Uuid::new_v4().to_string();
            &minted
        }
    };
    // 2
    let key = wan.agent_key_load(source).ok().flatten().ok_or("no key in wan.db")?;
    let directory = directory.ok_or("no account to publish under")?;
    if !wan.agent_key_is_published_to(source, &key, directory).unwrap_or(false) {
        return Err("key not published to this directory");
    }
    // 3
    if !validate_agent_id(source) || !validate_agent_id(&req.target_agent) {
        return Err("malformed agent id");
    }
    let instance = wan
        .instance_ensure(&crate::backend::reactive::registry::local_host_label())
        .map_err(|_| "no instance")?;
    if [msg_id, &instance.instance_id, local_channel].iter().any(|s| s.len() > MAX_CARRIED_ID_CHARS) || now_secs <= 0 {
        return Err("over the cloud's caps");
    }
    let public = key.public_key_bytes().ok_or("malformed key")?;
    let private = agentmux_common::jekt_sign::decode_key(&key.private_key).ok_or("malformed key")?;
    let sig = if priority_signed {
        // The priority the body carries (`relay_inject`), and no reply: the relay doesn't carry one.
        let priority = req.priority.as_deref().unwrap_or("normal");
        agentmux_common::jekt_sign::sign_wan_jekt_v2(
            &private, msg_id, source, &instance.instance_id, local_channel, &req.target_agent, now_secs, priority, "", &req.message,
        )
    } else {
        agentmux_common::jekt_sign::sign_wan_jekt(
            &private, msg_id, source, &instance.instance_id, local_channel, &req.target_agent, now_secs, &req.message,
        )
    }
    .ok_or("malformed key")?;
    if sig.len() > MAX_CARRIED_SIG_CHARS {
        return Err("over the cloud's caps");
    }
    Ok(WanCarried {
        wan_sig: sig,
        wan_msg_id: msg_id.to_string(),
        wan_ts_secs: now_secs,
        wan_source_agent: source.to_string(),
        wan_target_agent: req.target_agent.clone(),
        wan_source_host: instance.instance_id,
        wan_source_channel: local_channel.to_string(),
        wan_key_fp: agentmux_common::jekt_sign::wan_key_fingerprint(&public),
    })
}

/// Outcome of a tier-4 relay attempt.
///
/// There is deliberately no "cloud not configured" variant: that condition is
/// answered earlier and more cheaply by [`relay_token`] returning `None`, so
/// reaching this function at all already means tier 4 exists here.
#[derive(Debug)]
pub enum RelayOutcome {
    /// The relay already holds a message under this idempotency key, and it says something else: nothing was stored.
    KeyUsed,
    /// The cloud accepted and persisted the injection. **Queued, not
    /// delivered** — see the module doc.
    Queued {
        injection_id: Option<String>,
        /// Whether the target is one of the sender's own account's agents,
        /// when the relay says. `Some(false)` is a likely
        /// typo: the relay accepts any name.
        target_in_account: Option<bool>,
        /// The delivery window the relay declared for the message, in
        /// seconds, when its answer carries one: how long it keeps the
        /// message before dropping it unpicked-up.
        delivery_ttl_seconds: Option<i64>,
    },
    /// AgentMux Cloud refused it for a limit (a free allowance spent, free capacity paused, too many starts): the plain-words answer for
    /// the sender (`cloud_limits`). Nothing was sent; trying again before the time it names does not help.
    Limited(String),
    /// `Limited` for the month's messages: the sender is told the same words, and the person is told once.
    MessagesSpent { plain: String, spent: super::cloud_limits::MessagesSpent },
    /// The cloud was reachable and said no, or the request never landed.
    Failed(String),
}

/// The body the cloud route takes, as this srv sends it: the message plus the
/// carried signature tuple, files, the declared tier, and the sender's own
/// deadline as the route's `ttl_seconds` (issue #3894).
fn relay_body(
    target_agent: &str,
    message: &str,
    priority: &str,
    wan: Option<&WanCarried>,
    files: Option<&[agentmux_common::jekt_files::CloudFile]>,
    jekt_tier: Option<&crate::backend::reactive::types::JektTier>,
    expires_at_ms: Option<i64>,
    idempotency_key: Option<&str>,
    receipt_for: Option<&str>,
) -> serde_json::Value {
    let mut body = serde_json::json!({
        "target_agent": target_agent,
        "message": message,
        "priority": priority,
    });
    // W3-S: the carried tuple rides alongside, only when the carry gate
    // passed. Without it the body is byte-for-byte the old shape.
    if let (Some(wan), Some(obj)) = (wan, body.as_object_mut()) {
        if let Ok(serde_json::Value::Object(fields)) = serde_json::to_value(wan) {
            obj.extend(fields);
        }
    }
    // Files sent with it, uploaded already (server::jekt_cloud).
    if let (Some(files), Some(obj)) = (files, body.as_object_mut()) {
        obj.insert("files".to_string(), serde_json::to_value(files).unwrap_or_default());
    }
    // The tier the sender declared, when it declared one, so the receiver
    // renders the same tier it would for a local jekt. The receiver's own
    // trust rules still apply on top: a declared tier can raise a message to
    // `sensitive`, never lower what those rules decide.
    if let (Some(tier), Some(obj)) = (jekt_tier, body.as_object_mut()) {
        obj.insert("jekt_tier".to_string(), serde_json::Value::String(tier.to_string()));
    }
    // Sent as the remaining lifetime, the unit the route takes, so the message
    // cannot outlive its sender's window on the way and arrive stale. Clamped
    // into the route's accepted range; a deadline already past never gets here
    // — relay_inject drops it first.
    if let Some(expires_at_ms) = expires_at_ms {
        let remaining = (expires_at_ms - agentmux_common::time::now_ms()).div_euclid(1000);
        let ttl = remaining.clamp(1, MAX_RELAY_TTL_SECONDS);
        if let Some(obj) = body.as_object_mut() {
            obj.insert("ttl_seconds".to_string(), serde_json::json!(ttl));
        }
    }
    // The sender's idempotency key for this message: a submit retried after an ambiguous
    // outcome (the same message sent again) is answered with the row the first submit stored
    // instead of storing a second copy. The origin message id: unique per message, and the
    // same across a resend of that message.
    if let (Some(key), Some(obj)) = (idempotency_key, body.as_object_mut()) {
        obj.insert("idempotency_key".to_string(), serde_json::json!(key));
    }
    // A receipt says which message it answers, by the key that message was submitted under:
    // the receipt itself may be sealed, so the relay could not read it there.
    if let (Some(msg), Some(obj)) = (receipt_for, body.as_object_mut()) {
        obj.insert("receipt_for".to_string(), serde_json::json!(msg));
    }
    body
}

/// The idempotency key to relay a message under: its origin message id when the relay route
/// would take it (1–128 printable ASCII characters, the route's own rule), else none — a key
/// the route refuses must never cost the message its relaying.
pub fn relay_idempotency_key(msg_id: &str) -> Option<&str> {
    let key = msg_id.trim();
    (!key.is_empty() && key.len() <= 128 && key.bytes().all(|b| b.is_ascii_graphic())).then_some(key)
}

/// POST one injection to the cloud relay.
///
/// Deliberately takes `base_url` and `token` rather than resolving them
/// internally: that keeps this function a pure HTTP operation with no globals,
/// so the tests can point it at a stub relay without mutating process-wide env
/// (which would race the rest of the test binary).
///
/// ## Contract (verified against the cloud relay)
///
/// - `source_agent` travels in the **`X-Agent-ID` header, not the body** — the
///   route 400s without it and derives the sender from it alone.
/// - `X-Client-Wrapped: true` is required. Without it the cloud wraps the
///   message in its own `[JEKT:...]` marker before storing; the receiving srv
///   then wraps it *again* in `Handler::inject_message`, so the recipient sees
///   a doubled marker. Sending raw + telling the cloud not to wrap yields
///   exactly one marker, applied by the receiver — identical to how tiers 2
///   and 3 already behave.
#[allow(clippy::too_many_arguments)]
pub async fn relay_inject(
    base_url: &str,
    http: &reqwest::Client,
    token: &str,
    source_agent: &str,
    target_agent: &str,
    message: &str,
    priority: &str,
    wan: Option<&WanCarried>,
    files: Option<&[agentmux_common::jekt_files::CloudFile]>,
    jekt_tier: Option<&crate::backend::reactive::types::JektTier>,
    expires_at_ms: Option<i64>,
) -> RelayOutcome {
    relay_inject_keyed(base_url, http, token, source_agent, target_agent, message, priority, wan, files, jekt_tier, expires_at_ms, None, None).await
}

/// [`relay_inject`] with the sender's idempotency key for the message, when it has one
/// ([`relay_idempotency_key`]): a submit retried after an ambiguous outcome is answered with
/// the row the first submit stored instead of storing a second copy. `receipt_for`: for a
/// receipt, the key of the message it answers.
#[allow(clippy::too_many_arguments)]
pub async fn relay_inject_keyed(
    base_url: &str,
    http: &reqwest::Client,
    token: &str,
    source_agent: &str,
    target_agent: &str,
    message: &str,
    priority: &str,
    wan: Option<&WanCarried>,
    files: Option<&[agentmux_common::jekt_files::CloudFile]>,
    jekt_tier: Option<&crate::backend::reactive::types::JektTier>,
    expires_at_ms: Option<i64>,
    idempotency_key: Option<&str>,
    receipt_for: Option<&str>,
) -> RelayOutcome {
    if message.len() > MAX_RELAY_MESSAGE_BYTES {
        return RelayOutcome::Failed(format!(
            "message is {} bytes; the cloud relay accepts at most {}",
            message.len(),
            MAX_RELAY_MESSAGE_BYTES
        ));
    }

    // A deadline already past: the sender said delivering it is worth less
    // than dropping it (issue #3894), so nothing goes to the relay — it would
    // only be stored to expire there, and the recipient would never see it.
    if expires_at_ms.is_some_and(|expires| expires <= agentmux_common::time::now_ms()) {
        return RelayOutcome::Failed(
            "the sender's deadline has passed; the message was dropped, not relayed".to_string(),
        );
    }
    let url = format!("{}/reactive/inject", base_url.trim_end_matches('/'));
    let body = relay_body(target_agent, message, priority, wan, files, jekt_tier, expires_at_ms, idempotency_key, receipt_for);
    let resp = http
        .post(&url)
        .header("Authorization", format!("Bearer {token}"))
        .header("X-Agent-ID", source_agent)
        .header("X-Client-Wrapped", "true")
        .timeout(std::time::Duration::from_secs(RELAY_TIMEOUT_SECS))
        .json(&body)
        .send()
        .await;
    crate::connectivity::report_http(crate::connectivity::Service::Muxbus, &resp);

    let resp = match resp {
        Ok(r) => r,
        Err(e) => return RelayOutcome::Failed(format!("cloud relay unreachable: {e}")),
    };

    let status = resp.status();
    if status.is_success() {
        let body: serde_json::Value = resp.json().await.unwrap_or_default();
        // The route returns `success: true` alongside the id; treat an
        // explicit non-true as a failure rather than assuming 2xx means yes —
        // the same stricter reading tier 2/3 settled on.
        if body.get("success").and_then(|v| v.as_bool()) != Some(true) {
            return RelayOutcome::Failed(format!(
                "cloud relay returned {status} without success:true"
            ));
        }
        return RelayOutcome::Queued {
            injection_id: body
                .get("injection_id")
                .and_then(|v| v.as_str())
                .map(str::to_string),
            target_in_account: body.get("target_in_account").and_then(|v| v.as_bool()),
            delivery_ttl_seconds: body.get("delivery_ttl_seconds").and_then(|v| v.as_i64()),
        };
    }

    // 402 is the free-tier quota wall, 503 a pause of free capacity and 429 a pace limit: conditions to act on, not bugs.
    // The cloud's own sentence reaches the sender with what to do about it (`cloud_limits`), not the raw body.
    let detail = resp.text().await.unwrap_or_default();
    if status.as_u16() == 409 && detail.contains("idempotency_key was already used") {
        return RelayOutcome::KeyUsed;
    }
    if let Some(plain) = super::cloud_limits::plain_refusal(status.as_u16(), &detail) {
        return match super::cloud_limits::messages_spent(status.as_u16(), &detail) {
            Some(spent) => RelayOutcome::MessagesSpent { plain, spent },
            None => RelayOutcome::Limited(plain),
        };
    }
    RelayOutcome::Failed(format!("cloud relay rejected: HTTP {status} — {detail}"))
}

/// Whether the relay says the injection `injection_id` that `source_agent` sent was picked up. `None` when it can't be asked.
pub async fn injection_delivered(base_url: &str, http: &reqwest::Client, token: &str, source_agent: &str, injection_id: &str) -> Option<bool> {
    if injection_id.is_empty() || !injection_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return None;
    }
    let url = format!("{}/reactive/status/{injection_id}", base_url.trim_end_matches('/'));
    let resp = http
        .get(&url)
        .header("Authorization", format!("Bearer {token}"))
        .header("X-Agent-ID", source_agent)
        .header("User-Agent", USER_AGENT)
        .timeout(std::time::Duration::from_secs(RELAY_TIMEOUT_SECS))
        .send()
        .await
        .ok()?;
    // Not there any more: nothing says it was picked up.
    if resp.status() == reqwest::StatusCode::NOT_FOUND {
        return Some(false);
    }
    if !resp.status().is_success() {
        return None;
    }
    let body: serde_json::Value = resp.json().await.ok()?;
    Some(body.get("status").and_then(|v| v.as_str())? == "delivered")
}

/// Resolve the credential to relay as, preferring one bound to this specific
/// sender over the shared account token — the same precedence the inbound
/// path (`cloud_subscriber::sync_agent_reactive`) already uses, so a
/// binding-enforced account behaves consistently in both directions.
///
/// `None` means the account isn't logged in to muxbus at all, i.e. tier 4
/// doesn't exist here.
///
/// **`store` must be the one muxbus credentials actually live in —
/// `AppState::id_store`,** the same store `CloudSubscriber::init_global` and
/// every `muxbus.login`/`status`/`disconnect` handler use. Passing the
/// per-channel `mstore` finds nothing whenever the shared root resolves (the
/// normal case), so tier 4 would silently never fire for a logged-in user
/// (reagent #3023 P0). Note this deliberately does NOT follow `AppState`'s
/// general steer toward `identity_store` for new muxbus call sites: the
/// credentials are written to `id_store`, and reading from a store the writer
/// doesn't use would reintroduce the same bug whenever
/// one of two stores is redirected and the other is not.
///
/// Ordering matters. The shared account token is a purely local read, so it is
/// checked FIRST: no credential means the account isn't logged in, and there is
/// nothing for a per-agent credential to be provisioned against. Doing it the
/// other way round makes `ensure_agent_credential` attempt a cloud
/// provisioning round trip (`POST /agents/provision`) on a logged-out instance
/// — once per failed local inject, i.e. on the hot path of every message to an
/// unknown agent.
///
/// Returns the account too, read from the same shared token: the carry gate
/// needs the directory this send goes into, and reading the account
/// separately would let a sign-in in between pair one account's token with
/// another's directory (Codex P2 on #3994).
pub async fn relay_token(
    source_agent: &str,
    store: &Arc<Store>,
    http: &reqwest::Client,
) -> Option<RelayCredential> {
    let scheduler = crate::broker::get_global()?;
    let shared = crate::muxbus::cloud_subscriber::load_valid_token(store, &scheduler).await?;
    let account_sub = crate::muxbus::pkce::token_sub(&shared);

    let token = match crate::muxbus::agent_credentials::ensure_agent_credential(source_agent, store, http).await {
        Some(per_agent) => per_agent,
        None => shared,
    };
    // `ensure_agent_credential` loads the account token itself when it
    // provisions, so a sign-in to another account in between could hand back
    // the new account's per-agent token while `account_sub` is the old one's
    // (Codex P2 on #3994). Look again; if the account moved, bind no account
    // and the send goes unsigned rather than into the wrong directory.
    let after = crate::muxbus::cloud_subscriber::load_valid_token(store, &scheduler)
        .await
        .map(|t| crate::muxbus::pkce::token_sub(&t));
    Some(RelayCredential { token, account_sub: settled_account(account_sub, after) })
}

/// The account to bind a send to: the one its credential was resolved
/// under, if it's still the signed-in one afterwards; empty otherwise.
fn settled_account(before: String, after: Option<String>) -> String {
    if after.as_deref() == Some(before.as_str()) {
        before
    } else {
        String::new()
    }
}

/// What [`relay_token`] resolved: the bearer to send with, and the account
/// (`sub`) of the shared token it was resolved under — empty if that token
/// names none, which leaves the carry gate without a directory (unsigned).
pub struct RelayCredential {
    pub token: String,
    pub account_sub: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_busy_relay_answers_for_every_agent_and_another_refusal_for_none() {
        let agents = ["Lark".to_string(), "wren ".to_string()];
        for status in [429u16, 503] {
            let answers = batch_refusal_answers(reqwest::StatusCode::from_u16(status).unwrap(), &agents);
            assert_eq!(answers.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["lark", "wren"], "{status}");
            assert!(answers.iter().all(|(_, a)| a["error"] == "busy"), "{status}: each is a failed pull");
        }
        for status in [400u16, 401, 500, 502] {
            assert!(batch_refusal_answers(reqwest::StatusCode::from_u16(status).unwrap(), &agents).is_empty(), "{status}");
        }
    }

    /// A stub relay capturing the request it receives, so the tests can assert
    /// on the wire contract (headers especially) and not just the outcome.
    struct Captured {
        agent_id: Option<String>,
        client_wrapped: Option<String>,
        authorization: Option<String>,
        body: serde_json::Value,
    }

    async fn stub_relay(
        status: axum::http::StatusCode,
        response_body: &'static str,
    ) -> (
        String,
        std::sync::Arc<std::sync::Mutex<Option<Captured>>>,
        tokio_util::sync::DropGuard,
    ) {
        let seen = std::sync::Arc::new(std::sync::Mutex::new(None));
        let sink = seen.clone();
        let app = axum::Router::new().route(
            "/reactive/inject",
            axum::routing::post(
                move |headers: axum::http::HeaderMap, body: axum::Json<serde_json::Value>| {
                    let sink = sink.clone();
                    async move {
                        let get = |k: &str| {
                            headers
                                .get(k)
                                .and_then(|v| v.to_str().ok())
                                .map(str::to_string)
                        };
                        *sink.lock().unwrap() = Some(Captured {
                            agent_id: get("x-agent-id"),
                            client_wrapped: get("x-client-wrapped"),
                            authorization: get("authorization"),
                            body: body.0,
                        });
                        (
                            status,
                            [(axum::http::header::CONTENT_TYPE, "application/json")],
                            response_body,
                        )
                    }
                },
            ),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let token = tokio_util::sync::CancellationToken::new();
        let child = token.clone();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app)
                .with_graceful_shutdown(async move { child.cancelled().await })
                .await;
        });
        (format!("http://{addr}"), seen, token.drop_guard())
    }

    #[tokio::test]
    async fn a_key_the_relay_already_holds_is_told_apart_from_other_refusals() {
        let (url, _seen, _g) = stub_relay(axum::http::StatusCode::CONFLICT, r#"{"error":"idempotency_key was already used for a different message"}"#).await;
        let out = relay_inject(&url, &reqwest::Client::new(), "tok", "agent2", "clare", "hello", "normal", None, None, None, None).await;
        assert!(matches!(out, RelayOutcome::KeyUsed), "got {out:?}");
        let (url, _seen, _g) = stub_relay(axum::http::StatusCode::CONFLICT, r#"{"error":"something else"}"#).await;
        let out = relay_inject(&url, &reqwest::Client::new(), "tok", "agent2", "clare", "hello", "normal", None, None, None, None).await;
        assert!(matches!(out, RelayOutcome::Failed(_)), "got {out:?}");
    }

    #[tokio::test]
    async fn a_queued_injection_returns_its_id() {
        let (url, _seen, _g) = stub_relay(
            axum::http::StatusCode::OK,
            r#"{"success":true,"injection_id":"inj-42"}"#,
        )
        .await;
        let out = relay_inject(
            &url,
            &reqwest::Client::new(),
            "tok",
            "agent2",
            "clare",
            "hello",
            "normal",
            None, None, None, None,
        )
        .await;
        match out {
            RelayOutcome::Queued { injection_id, target_in_account, delivery_ttl_seconds } => {
                assert_eq!(injection_id.as_deref(), Some("inj-42"));
                // An older relay says nothing about the account.
                assert_eq!(target_in_account, None);
                // Nor about the window it declared.
                assert_eq!(delivery_ttl_seconds, None)
            }
            other => panic!("expected Queued, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn a_keyed_inject_sends_the_key_and_reads_the_declared_window() {
        let (url, seen, _g) = stub_relay(
            axum::http::StatusCode::OK,
            r#"{"success":true,"injection_id":"inj-k-1","delivery_ttl_seconds":2700}"#,
        )
        .await;
        let out = relay_inject_keyed(
            &url,
            &reqwest::Client::new(),
            "tok",
            "agent2",
            "clare",
            "hello",
            "normal",
            None, None, None, None,
            relay_idempotency_key("origin-msg-9"),
            None,
        )
        .await;
        match out {
            RelayOutcome::Queued { injection_id, delivery_ttl_seconds, .. } => {
                assert_eq!(injection_id.as_deref(), Some("inj-k-1"));
                assert_eq!(delivery_ttl_seconds, Some(2700));
            }
            other => panic!("expected Queued, got {other:?}"),
        }
        let seen = seen.lock().unwrap();
        let c = seen.as_ref().expect("stub relay saw no request");
        assert_eq!(c.body.get("idempotency_key").and_then(|v| v.as_str()), Some("origin-msg-9"));
        assert!(c.body.get("receipt_for").is_none(), "only a receipt answers a message");
    }

    #[tokio::test]
    async fn a_receipt_names_the_message_it_answers_to_the_relay() {
        let (url, seen, _g) = stub_relay(axum::http::StatusCode::OK, r#"{"success":true}"#).await;
        let _ = relay_inject_keyed(
            &url,
            &reqwest::Client::new(),
            "tok",
            "clare",
            "agent2",
            "a sealed or plain receipt",
            "normal",
            None, None, None, None,
            relay_idempotency_key("receipt-1"),
            Some("origin-msg-9"),
        )
        .await;
        let seen = seen.lock().unwrap();
        let c = seen.as_ref().expect("stub relay saw no request");
        assert_eq!(c.body.get("receipt_for").and_then(|v| v.as_str()), Some("origin-msg-9"));
    }

    #[test]
    fn a_key_the_route_would_refuse_is_no_key() {
        assert_eq!(relay_idempotency_key("origin-msg-9"), Some("origin-msg-9"));
        assert_eq!(relay_idempotency_key("550e8400-e29b-41d4-a716-446655440000"), Some("550e8400-e29b-41d4-a716-446655440000"));
        assert_eq!(relay_idempotency_key(""), None);
        assert_eq!(relay_idempotency_key("has space"), None);
        assert_eq!(relay_idempotency_key("tab\tkey"), None);
        assert_eq!(relay_idempotency_key(&"x".repeat(129)), None);
        assert_eq!(relay_idempotency_key(&"x".repeat(128)).map(|k| k.len()), Some(128));
    }

    /// The wire contract the cloud route actually enforces, pinned so a future
    /// edit can't quietly drop a header the server 400s (or double-wraps)
    /// without a test failing.
    #[tokio::test]
    async fn the_sender_travels_as_a_header_and_wrapping_is_declined() {
        let (url, seen, _g) =
            stub_relay(axum::http::StatusCode::OK, r#"{"success":true}"#).await;
        let _ = relay_inject(
            &url,
            &reqwest::Client::new(),
            "tok",
            "agent2",
            "clare",
            "hello",
            "urgent",
            None, None, None, None,
        )
        .await;

        let c = seen.lock().unwrap();
        let c = c.as_ref().expect("stub relay saw no request");
        assert_eq!(c.agent_id.as_deref(), Some("agent2"), "X-Agent-ID is required by the route");
        assert_eq!(
            c.client_wrapped.as_deref(),
            Some("true"),
            "without this the cloud wraps the marker and the receiver wraps it again"
        );
        assert_eq!(c.authorization.as_deref(), Some("Bearer tok"));
        // source_agent is NOT a body field — the route reads it from the header.
        assert!(c.body.get("source_agent").is_none());
        assert_eq!(c.body.get("target_agent").and_then(|v| v.as_str()), Some("clare"));
        assert_eq!(c.body.get("message").and_then(|v| v.as_str()), Some("hello"));
        assert_eq!(c.body.get("priority").and_then(|v| v.as_str()), Some("urgent"));
        assert!(c.body.get("ttl_seconds").is_none(), "no sender deadline: the route's own default applies");
    }

    /// Issue #3894: a jekt with a sender deadline tells the route how long it
    /// may hold the message, in the route's own unit.
    #[tokio::test]
    async fn a_sender_deadline_travels_as_the_remaining_lifetime() {
        let (url, seen, _g) = stub_relay(axum::http::StatusCode::OK, r#"{"success":true}"#).await;
        let expires = agentmux_common::time::now_ms() + 600_000;
        let _ = relay_inject(
            &url,
            &reqwest::Client::new(),
            "tok",
            "agent2",
            "clare",
            "hello",
            "normal",
            None, None, None,
            Some(expires),
        )
        .await;
        let c = seen.lock().unwrap();
        let ttl = c
            .as_ref()
            .expect("stub relay saw no request")
            .body
            .get("ttl_seconds")
            .and_then(|v| v.as_i64())
            .expect("ttl_seconds reaches the route");
        assert!((590..=600).contains(&ttl), "about ten minutes, got {ttl}");
    }

    /// Issue #3894: a request whose deadline has already passed is dropped,
    /// not submitted — the relay must not store a message the sender said was
    /// no longer worth delivering.
    #[tokio::test]
    async fn a_past_deadline_is_dropped_before_the_route_sees_it() {
        let (url, seen, _g) = stub_relay(axum::http::StatusCode::OK, r#"{"success":true}"#).await;
        let out = relay_inject(
            &url,
            &reqwest::Client::new(),
            "tok",
            "agent2",
            "clare",
            "hello",
            "normal",
            None, None, None,
            Some(agentmux_common::time::now_ms() - 1_000),
        )
        .await;
        assert!(matches!(out, RelayOutcome::Failed(_)), "dropped, got {out:?}");
        assert!(seen.lock().unwrap().is_none(), "nothing reached the route");
    }

    async fn refused_with(status: axum::http::StatusCode, body: &'static str) -> RelayOutcome {
        let (url, _seen, _g) = stub_relay(status, body).await;
        relay_inject(&url, &reqwest::Client::new(), "tok", "agent2", "clare", "hello", "normal", None, None, None, None).await
    }

    #[tokio::test]
    async fn a_spent_allowance_reaches_the_sender_in_plain_words() {
        let out = refused_with(
            axum::http::StatusCode::PAYMENT_REQUIRED,
            r#"{"error":"quota_exceeded","resource":"jekt_messages","used":2000,"limit":2000,"period":"2026-12","next_reset":"2027-01-01T00:00:00.000Z","message":"You have used your 2,000 free messages for December. They come back on January 1.","retryable":false,"upgrade_url":"https://cloud.agentmux.ai/billing"}"#,
        )
        .await;
        match out {
            RelayOutcome::MessagesSpent { plain: t, spent } => {
                assert_eq!((spent.period.as_str(), spent.back_on.as_deref()), ("2026-12", Some("2027-01-01")));
                assert!(t.starts_with("You have used your 2,000 free messages for December."), "{t}");
                assert!(t.contains("do not retry until then"), "{t}");
                assert!(!t.contains("upgrade_url") && !t.contains('{'), "the raw body must not pass through: {t}");
            }
            other => panic!("expected MessagesSpent, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn a_pause_and_a_pace_limit_are_limits_too_and_say_it_is_not_the_allowance() {
        for (status, body) in [
            (axum::http::StatusCode::SERVICE_UNAVAILABLE, r#"{"error":"free_capacity","message":"Free workspaces are paused for today.","next_reset":"2026-12-09T00:00:00.000Z","retry_after_seconds":43200,"retryable":true}"#),
            (axum::http::StatusCode::TOO_MANY_REQUESTS, r#"{"error":"slow-down","message":"Too many starts today.","next_reset":"2026-12-09T00:00:00.000Z","retry_after_seconds":43200,"retryable":true}"#),
        ] {
            match refused_with(status, body).await {
                RelayOutcome::Limited(t) => assert!(t.contains("not your allowance") && t.contains("not in a loop"), "{t}"),
                other => panic!("expected Limited for {status}, got {other:?}"),
            }
        }
    }

    #[tokio::test]
    async fn a_refusal_that_is_not_a_limit_envelope_keeps_its_status_and_body() {
        match refused_with(axum::http::StatusCode::PAYMENT_REQUIRED, r#"{"detail":"payment required"}"#).await {
            RelayOutcome::Failed(e) => {
                assert!(e.contains("402"), "status should be visible: {e}");
                assert!(e.contains("payment required"), "{e}");
            }
            other => panic!("expected Failed, got {other:?}"),
        }
    }

    /// The relay says whether the target is one of the
    /// sender's own account's agents; `false` reaches the `Message` tool as a
    /// likely-typo hint.
    #[tokio::test]
    async fn a_queued_injection_carries_whether_the_target_is_the_senders() {
        for (body, want) in [
            (r#"{"success":true,"injection_id":"inj-7","target_in_account":false}"#, Some(false)),
            (r#"{"success":true,"injection_id":"inj-8","target_in_account":true}"#, Some(true)),
        ] {
            let (url, _seen, _g) = stub_relay(axum::http::StatusCode::OK, body).await;
            let out = relay_inject(&url, &reqwest::Client::new(), "tok", "agent2", "agnetx", "hello", "normal", None, None, None, None).await;
            match out {
                RelayOutcome::Queued { target_in_account, .. } => assert_eq!(target_in_account, want, "{body}"),
                other => panic!("expected Queued, got {other:?}"),
            }
        }
    }

    /// A 2xx that doesn't say `success: true` must not count — the same
    /// stricter reading the tier-2/3 forward helper settled on after the LAN
    /// tier was found treating a body without `success` as a delivery.
    #[tokio::test]
    async fn a_2xx_without_success_true_is_a_failure() {
        let (url, _seen, _g) =
            stub_relay(axum::http::StatusCode::OK, r#"{"injection_id":"inj-1"}"#).await;
        let out = relay_inject(
            &url,
            &reqwest::Client::new(),
            "tok",
            "agent2",
            "clare",
            "hello",
            "normal",
            None, None, None, None,
        )
        .await;
        assert!(matches!(out, RelayOutcome::Failed(_)), "got {out:?}");
    }

    /// Checked locally so the caller gets a useful message instead of a bare
    /// 400 after a wasted round trip. The unit is bytes of the text as sent
    /// (the wrapped message), so a multi-byte text is refused on its bytes
    /// even when its character count is well under the limit.
    #[tokio::test]
    async fn an_oversized_message_is_rejected_before_any_request() {
        let big = "é".repeat(MAX_RELAY_MESSAGE_BYTES / 2 + 1);
        let out = relay_inject(
            "http://127.0.0.1:1", // never contacted
            &reqwest::Client::new(),
            "tok",
            "agent2",
            "clare",
            &big,
            "normal",
            None, None, None, None,
        )
        .await;
        match out {
            RelayOutcome::Failed(e) => assert!(e.contains("10240"), "{e}"),
            other => panic!("expected Failed, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn an_unreachable_relay_fails_rather_than_hanging() {
        let url = {
            let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            format!("http://{}", l.local_addr().unwrap())
        };
        let out = relay_inject(
            &url,
            &reqwest::Client::new(),
            "tok",
            "agent2",
            "clare",
            "hello",
            "normal",
            None, None, None, None,
        )
        .await;
        assert!(matches!(out, RelayOutcome::Failed(_)), "got {out:?}");
    }

    // ── W3-S carry gate (§2.1) ──

    use crate::backend::reactive::types::InjectionRequest;
    use crate::backend::storage::wan_identity::WanIdentityStore;

    /// A wan.db with a published key for `camper`, and a request exactly as
    /// the MCP would send it: signed, host-verified, this instance.
    const TEST_DIR: &str = "https://relay.test#acct";

    #[test]
    fn a_send_is_bound_to_an_account_only_if_it_held_through_resolution() {
        // Codex P2 on #3994: a sign-in to another account while the per-agent
        // credential resolves can pair one account's token with the other's
        // directory. Then the send gets no account, so it goes unsigned.
        assert_eq!(settled_account("acct-a".into(), Some("acct-a".into())), "acct-a");
        assert_eq!(settled_account("acct-a".into(), Some("acct-b".into())), "");
        assert_eq!(settled_account("acct-a".into(), None), "", "logged out mid-way");
    }

    const NOW: i64 = 1_790_000_000;

    /// A jekt from "camper" to "agent2", as srv holds it at the origin, with
    /// camper's key in wan.db and published.
    fn origin_request() -> (tempfile::TempDir, WanIdentityStore, InjectionRequest) {
        let dir = tempfile::tempdir().unwrap();
        let wan = WanIdentityStore::open(&dir.path().join("wan.db")).unwrap();
        let key = wan.agent_key_ensure("camper", None).unwrap();
        wan.agent_key_mark_published("camper", &key.public_key, TEST_DIR).unwrap();
        let req = InjectionRequest {
            target_agent: "agent2".into(),
            message: "hello".into(),
            source_agent: Some("camper".into()),
            request_id: Some("msg-1".into()),
            ..Default::default()
        };
        (dir, wan, req)
    }

    #[test]
    fn srv_signs_for_the_agent_its_token_names_and_a_receiver_can_check_it() {
        let (_dir, wan, req) = origin_request();
        let carried = wan_sign_at_origin(&req, Some("camper"), Some(&wan), Some(TEST_DIR), "stable", NOW, false)
            .expect("every condition holds");
        let instance = wan.instance_ensure(&crate::backend::reactive::registry::local_host_label()).unwrap();
        let key = wan.agent_key_load("camper").unwrap().unwrap();
        assert_eq!(carried.wan_msg_id, "msg-1");
        assert_eq!(carried.wan_ts_secs, NOW, "srv's clock");
        assert_eq!(carried.wan_source_agent, "camper");
        assert_eq!(carried.wan_target_agent, "agent2");
        assert_eq!(carried.wan_source_host, instance.instance_id, "srv's own instance");
        assert_eq!(carried.wan_source_channel, "stable", "srv's own channel");
        assert_eq!(
            carried.wan_key_fp,
            agentmux_common::jekt_sign::wan_key_fingerprint(&key.public_key_bytes().unwrap())
        );
        // What a receiver will reconstruct verifies against the published record.
        let record = crate::muxbus::wan_publish::certify(&instance, "camper", "stable", &key).unwrap();
        let view = agentmux_common::jekt_sign::WanCarried {
            sig: &carried.wan_sig,
            msg_id: &carried.wan_msg_id,
            ts_secs: carried.wan_ts_secs,
            source_agent: &carried.wan_source_agent,
            target_agent: &carried.wan_target_agent,
            source_host: &carried.wan_source_host,
            source_channel: &carried.wan_source_channel,
            key_fp: &carried.wan_key_fp,
            priority: "normal",
            reply: "",
        };
        assert_eq!(agentmux_common::jekt_sign::verify_wan_against_record(&view, &record, "hello"), Ok(()));
        assert!(
            agentmux_common::jekt_sign::verify_wan_against_record(&view, &record, "hello!").is_err(),
            "the signature covers the message"
        );
    }

    /// What a receiver reconstructs from the carried tuple and the row's priority.
    fn check(carried: &WanCarried, record: &agentmux_common::jekt_sign::WanKeyRecord, priority: &str) -> bool {
        let view = agentmux_common::jekt_sign::WanCarried {
            sig: &carried.wan_sig,
            msg_id: &carried.wan_msg_id,
            ts_secs: carried.wan_ts_secs,
            source_agent: &carried.wan_source_agent,
            target_agent: &carried.wan_target_agent,
            source_host: &carried.wan_source_host,
            source_channel: &carried.wan_source_channel,
            key_fp: &carried.wan_key_fp,
            priority,
            reply: "",
        };
        agentmux_common::jekt_sign::verify_wan_against_record(&view, record, "hello").is_ok()
    }

    #[test]
    fn a_signature_that_covers_the_priority_fails_when_the_priority_changes_on_the_way() {
        let (_dir, wan, mut req) = origin_request();
        let instance = wan.instance_ensure(&crate::backend::reactive::registry::local_host_label()).unwrap();
        let key = wan.agent_key_load("camper").unwrap().unwrap();
        let record = crate::muxbus::wan_publish::certify(&instance, "camper", "stable", &key).unwrap();

        req.priority = Some("normal".into());
        let covered = wan_sign_at_origin(&req, Some("camper"), Some(&wan), Some(TEST_DIR), "stable", NOW, true).unwrap();
        assert!(check(&covered, &record, "normal"), "the priority the body carries");
        assert!(!check(&covered, &record, "urgent"), "raised on the way");
        req.priority = Some("urgent".into());
        let urgent = wan_sign_at_origin(&req, Some("camper"), Some(&wan), Some(TEST_DIR), "stable", NOW, true).unwrap();
        assert!(check(&urgent, &record, "urgent") && !check(&urgent, &record, "normal"), "lowered on the way");
        // No priority named is `normal`, the value the body carries.
        req.priority = None;
        let unnamed = wan_sign_at_origin(&req, Some("camper"), Some(&wan), Some(TEST_DIR), "stable", NOW, true).unwrap();
        assert!(check(&unnamed, &record, "normal"));
    }

    #[test]
    fn a_signature_made_for_a_receiver_that_does_not_know_v2_is_the_one_it_always_was() {
        let (_dir, wan, req) = origin_request();
        let instance = wan.instance_ensure(&crate::backend::reactive::registry::local_host_label()).unwrap();
        let key = wan.agent_key_load("camper").unwrap().unwrap();
        let record = crate::muxbus::wan_publish::certify(&instance, "camper", "stable", &key).unwrap();
        let v1 = wan_sign_at_origin(&req, Some("camper"), Some(&wan), Some(TEST_DIR), "stable", NOW, false).unwrap();
        // A receiver that checks v1 only reads it as before (and does not look at the priority).
        let public = key.public_key_bytes().unwrap();
        assert!(agentmux_common::jekt_sign::verify_wan_jekt(
            &public, &v1.wan_msg_id, &v1.wan_source_agent, &v1.wan_source_host, &v1.wan_source_channel, &v1.wan_target_agent, v1.wan_ts_secs, "hello", &v1.wan_sig,
        ));
        assert!(check(&v1, &record, "normal") && check(&v1, &record, "urgent"));
        // A v2 signature is not one an older receiver can read: it is why a sender signs v2 only for a lease that says it can.
        let v2 = wan_sign_at_origin(&req, Some("camper"), Some(&wan), Some(TEST_DIR), "stable", NOW, true).unwrap();
        assert!(!agentmux_common::jekt_sign::verify_wan_jekt(
            &public, &v2.wan_msg_id, &v2.wan_source_agent, &v2.wan_source_host, &v2.wan_source_channel, &v2.wan_target_agent, v2.wan_ts_secs, "hello", &v2.wan_sig,
        ));
    }

    #[test]
    fn a_request_with_no_id_is_signed_under_a_fresh_one() {
        // `muxsh agent send` sends none.
        let (_dir, wan, mut req) = origin_request();
        req.request_id = None;
        let a = wan_sign_at_origin(&req, Some("camper"), Some(&wan), Some(TEST_DIR), "stable", NOW, false).unwrap();
        let b = wan_sign_at_origin(&req, Some("camper"), Some(&wan), Some(TEST_DIR), "stable", NOW, false).unwrap();
        assert!(!a.wan_msg_id.is_empty());
        assert_ne!(a.wan_msg_id, b.wan_msg_id, "unique per send, so the receiver's replay check passes");
    }

    #[test]
    fn what_a_caller_puts_in_the_body_is_not_what_srv_signs() {
        let (_dir, wan, mut req) = origin_request();
        // An agent (or an older MCP) supplying its own signature, instance,
        // channel and time: none of it is read.
        req.wan_sig = Some("forged".into());
        req.wan_source_host = Some("another-instance".into());
        req.source_channel = Some("beta".into());
        req.ts_secs = Some(1);
        let carried = wan_sign_at_origin(&req, Some("camper"), Some(&wan), Some(TEST_DIR), "stable", NOW, false).unwrap();
        assert_ne!(carried.wan_sig, "forged");
        assert_ne!(carried.wan_source_host, "another-instance");
        assert_eq!((carried.wan_source_channel.as_str(), carried.wan_ts_secs), ("stable", NOW));
    }

    #[test]
    fn each_condition_failing_in_turn_sends_the_message_unsigned() {
        let sign = |req: &InjectionRequest, signer: Option<&str>, wan: Option<&WanIdentityStore>, dir: Option<&str>| {
            wan_sign_at_origin(req, signer, wan, dir, "stable", NOW, false).err()
        };
        let (_dir, wan, req) = origin_request();
        // 1: no token (a terminal's muxsh, a script, a forwarded hop) ...
        assert_eq!(sign(&req, None, Some(&wan), Some(TEST_DIR)), Some("no agent token"));
        // ... or a token naming another agent than the jekt's source.
        assert_eq!(sign(&req, Some("agent5"), Some(&wan), Some(TEST_DIR)), Some("token names another agent"));
        let mut sourceless = req.clone();
        sourceless.source_agent = None;
        assert_eq!(sign(&sourceless, Some("camper"), Some(&wan), Some(TEST_DIR)), Some("no source agent"));
        // 2
        assert_eq!(sign(&req, Some("camper"), None, Some(TEST_DIR)), Some("no wan.db"));
        assert_eq!(sign(&req, Some("camper"), Some(&wan), None), Some("no account to publish under"));
        assert_eq!(
            sign(&req, Some("camper"), Some(&wan), Some("https://relay.test#another-account")),
            Some("key not published to this directory")
        );
        wan.agent_keys_delete(&["camper".to_string()]).unwrap();
        assert_eq!(sign(&req, Some("camper"), Some(&wan), Some(TEST_DIR)), Some("no key in wan.db"));
        // A re-minted key isn't published yet.
        wan.agent_key_ensure("camper", None).unwrap();
        assert_eq!(
            sign(&req, Some("camper"), Some(&wan), Some(TEST_DIR)),
            Some("key not published to this directory")
        );
        // 3
        let (_dir, wan, mut bad) = origin_request();
        bad.target_agent = "not a name!".into();
        assert_eq!(sign(&bad, Some("camper"), Some(&wan), Some(TEST_DIR)), Some("malformed agent id"));
    }

    #[tokio::test]
    async fn the_carried_tuple_rides_the_body_and_its_absence_keeps_the_old_shape() {
        let (url, seen, _g) = stub_relay(axum::http::StatusCode::OK, r#"{"success":true}"#).await;
        let (_dir, wan, req) = origin_request();
        let carried = wan_sign_at_origin(&req, Some("camper"), Some(&wan), Some(TEST_DIR), "stable", NOW, false).unwrap();
        let _ = relay_inject(&url, &reqwest::Client::new(), "tok", "camper", "agent2", "hello", "normal", Some(&carried), None, None, None)
            .await;
        {
            let c = seen.lock().unwrap();
            let body = &c.as_ref().unwrap().body;
            for field in [
                "wan_sig", "wan_msg_id", "wan_ts_secs", "wan_source_agent", "wan_target_agent",
                "wan_source_host", "wan_source_channel", "wan_key_fp",
            ] {
                assert!(body.get(field).is_some(), "{field} missing from the relay body");
            }
            assert_eq!(body["wan_ts_secs"], serde_json::json!(NOW));
        }

        let _ = relay_inject(&url, &reqwest::Client::new(), "tok", "camper", "agent2", "hello", "normal", None, None, None, None).await;
        let c = seen.lock().unwrap();
        let keys: std::collections::BTreeSet<_> =
            c.as_ref().unwrap().body.as_object().unwrap().keys().cloned().collect();
        assert_eq!(
            keys,
            ["message", "priority", "target_agent"].into_iter().map(String::from).collect(),
            "unsigned relays keep exactly the old body"
        );
    }

    /// Files uploaded for a jekt ride its body as the manifest, keys and blob
    /// ids included (SPEC_JEKT_FILE_TRANSFER_2026_10_05.md §4.4).
    #[tokio::test]
    async fn a_cloud_manifest_rides_the_body() {
        let (url, seen, _g) = stub_relay(axum::http::StatusCode::OK, r#"{"success":true}"#).await;
        let files = vec![agentmux_common::jekt_files::CloudFile {
            file: agentmux_common::jekt_files::JektFile { sha256: "ab".repeat(32), name: "shot.png".into(), size: 3 },
            key: "A".repeat(43) + "=",
            blob_id: "blob-0123abcd-0000-4000-8000-0123456789ab".into(),
        }];
        let _ = relay_inject(&url, &reqwest::Client::new(), "tok", "camper", "agent2", "hello", "normal", None, Some(&files), None, None).await;
        let c = seen.lock().unwrap();
        let body = &c.as_ref().unwrap().body;
        assert_eq!(body["files"][0]["blob_id"], "blob-0123abcd-0000-4000-8000-0123456789ab");
        assert_eq!(body["files"][0]["sha256"], "ab".repeat(32), "the file's fields sit beside key and blob_id");
        assert_eq!(body["files"][0]["key"], "A".repeat(43) + "=");
    }

    /// A declared tier travels with a WAN jekt, as its lowercase name; with
    /// none declared the body has no `jekt_tier` key (the shape pinned in
    /// `the_carried_tuple_rides_the_body_and_its_absence_keeps_the_old_shape`).
    #[tokio::test]
    async fn a_declared_tier_rides_the_body() {
        use crate::backend::reactive::types::JektTier;
        let (url, seen, _g) = stub_relay(axum::http::StatusCode::OK, r#"{"success":true}"#).await;
        for (tier, want) in [(JektTier::Sensitive, "sensitive"), (JektTier::Info, "info"), (JektTier::Coord, "coord")] {
            let _ = relay_inject(&url, &reqwest::Client::new(), "tok", "camper", "agent2", "hello", "normal", None, None, Some(&tier), None).await;
            let c = seen.lock().unwrap();
            assert_eq!(c.as_ref().unwrap().body["jekt_tier"], want);
        }
    }
}

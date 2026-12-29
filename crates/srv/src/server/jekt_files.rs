// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Files sent with a jekt (`docs/specs/SPEC_JEKT_FILE_TRANSFER_2026_10_05.md`):
//! whether a request's files belong to it (§3.3), what the agent gets for
//! them (§6), and how they travel to another instance (§4).
//!
//! On the sender's instance the files are already in its attachment store:
//! the sender's MCP uploaded them before sending (§3.1). Another instance on
//! the same machine or the LAN gets them in the same request as the jekt,
//! after it, at `POST /agentmux/reactive/inject-files`; it checks the jekt
//! before reading a single file byte.

use agentmux_common::jekt_files;

use crate::backend::attachments::{self, prompt};
use crate::backend::reactive::sanitize::quote_in_jekt;
use crate::backend::reactive::types::{FilesDelivery, InjectionRequest};
use super::agent_handlers::turn_steps::rehome_for_container;
use super::lan_retry::{self, Reach};
use std::sync::Arc;

/// Why a request's files can't be accepted at all, before anything is
/// delivered: they're malformed, the msgid doesn't bind them, or they
/// would have to come from another instance. The text is for the sender.
pub(crate) fn check(req: &InjectionRequest) -> Result<(), String> {
    if req.files.is_none() {
        return Ok(());
    }
    check_manifest(req)?;
    // `/inject` names files by hash, so only this instance's own senders may
    // use it. Another instance's files come with them (`inject-files`).
    if req.delivery_tier.as_deref() != Some("host") {
        return Err("files refused: files from another AgentMux come with the request, not by name".to_string());
    }
    Ok(())
}

/// A request's manifest is well formed, within the limits of the tier it
/// arrived on, and its msgid binds it. Nothing has been read or written yet.
fn check_manifest(req: &InjectionRequest) -> Result<(), String> {
    let files = req.files.as_deref().unwrap_or_default();
    jekt_files::validate(files).map_err(|e| format!("files refused: {e}"))?;
    // A tier with no limits takes no files at all: the caller says so in its own words.
    let tier = req.delivery_tier.as_deref().unwrap_or("host");
    if jekt_files::tier_limits(tier).is_some() {
        jekt_files::check_tier_limits(files, tier).map_err(|e| format!("files refused: {e}"))?;
    }
    let msgid = req.request_id.as_deref().unwrap_or("");
    if !jekt_files::msgid_binds(msgid, files) {
        return Err("files refused: they don't match the message id they were sent under".to_string());
    }
    Ok(())
}

/// Why trust rules out delivering a jekt's files (§6.4), or `None`.
pub(crate) fn withheld_reason(req: &InjectionRequest) -> Option<&'static str> {
    let wan = req.wan_check();
    let failed = [req.sig_verified, req.reagent_verified, req.lan_verified, req.channel_verified].contains(&Some(false)) || wan.failed() || wan.revoked();
    if failed {
        return Some("the sender's signature failed verification");
    }
    if req.delivery_tier.as_deref() == Some("lan") && req.lan_verified != Some(true) {
        return Some("files over the LAN need a verified sender");
    }
    None
}

/// Put what the agent gets for this jekt's files in `req.files_delivery`:
/// the list, a line saying they were withheld, or (for a msgid that binds
/// files when none came) a line saying they didn't arrive. Leaves it `None`
/// for a text-only jekt.
pub(crate) async fn prepare(req: &mut InjectionRequest) {
    let destination = destination_of(&req.target_agent);
    prepare_inner(req, attachments::get(), destination, true).await;
}

/// Prepare the files for a message the reader pulls from its inbox: the list is built, but never with
/// inline content. A pull returns the marker only, so a list that said "shown above" would claim
/// content the agent never received.
pub(crate) async fn prepare_for_pull(req: &mut InjectionRequest) {
    let destination = destination_of(&req.target_agent);
    prepare_inner(req, attachments::get(), destination, false).await;
}

/// [`prepare`] with the attachment store and the target's file destination given.
async fn prepare_for(req: &mut InjectionRequest, svc: Option<Arc<attachments::Service>>, destination: Destination) {
    prepare_inner(req, svc, destination, true).await;
}

async fn prepare_inner(
    req: &mut InjectionRequest,
    svc: Option<Arc<attachments::Service>>,
    destination: Destination,
    allow_inline: bool,
) {
    let msgid = req.request_id.as_deref().unwrap_or("");
    let Some(files) = req.files.clone() else {
        if jekt_files::bound_digest(msgid).is_some() {
            req.files_delivery = Some(FilesDelivery {
                delivered: 0,
                text: "This message was sent with files that didn't arrive.".to_string(),
                inline: Vec::new(),
                inline_charge: None,
            });
        }
        return;
    };
    let count = files.len();
    let (noun, verb) = if count == 1 { ("file", "was") } else { ("files", "were") };
    if let Some(reason) = withheld_reason(req) {
        req.files_delivery = Some(FilesDelivery {
            delivered: 0,
            text: format!("{count} {noun} sent with this message {verb} withheld: {reason}."),
            inline: Vec::new(),
            inline_charge: None,
        });
        return;
    }
    let Some(svc) = svc else {
        req.files_delivery = Some(nothing_delivered(format!("{count} {noun} sent with this message couldn't be delivered: the attachment store isn't available.")));
        return;
    };
    if let Destination::Refused(why) = destination {
        req.files_delivery = Some(nothing_delivered(format!("{count} {noun} sent with this message couldn't be delivered: {why}")));
        return;
    }
    // For a proven sender: re-derive anything stored under an older
    // fingerprint. Either way, check each file's size against the manifest:
    // the hash names the file, the size is part of what was signed. A file
    // from a sender that is not proven is only measured, never read.
    let derive = derives_on_receipt(req);
    let present = files_present(&svc, &files, derive).await;
    let sender = quoted_sender(req);
    // Claude sees them inline only from a sender whose signature verified
    // (spec §6.4), and only when it is running to take them.
    let inline_to = allow_inline.then(|| sender_verified(req).then(|| inline_target(&req.target_agent)).flatten()).flatten();
    let delivery = tokio::task::spawn_blocking(move || {
        let mut found = Vec::new();
        let mut missing = Vec::new();
        for (i, (f, ok)) in files.iter().zip(present).enumerate() {
            let name = quote_in_jekt(&f.name);
            let target = ok.then(|| if derive { svc.send_target(&f.sha256, &name) } else { svc.unread_target(&f.sha256, &name) });
            match target.flatten() {
                Some(t) => found.push(prompt::Resolved {
                    number: i + 1,
                    name,
                    path: t.path,
                    mime: t.mime,
                    page_count: t.page_count,
                    note: t.note,
                }),
                None => missing.push(name),
            }
        }
        // A container agent can't open a path in the host's store: its copies go into its workspace.
        let (found, missing) = match &destination {
            Destination::Container(cwd) => rehome_for_container(found, missing, cwd),
            _ => (found, missing),
        };
        let (prepared, inline_charge) = match inline_to {
            Some(t) => {
                let prepared = svc.with_session_inline_budget(&t.session_key, Some(&t.new_session_key), t.session_bytes, |budget| {
                    let prepared = prompt::prepare_from(Some(&sender), &found, &missing, t.max_count, budget);
                    let spent = prompt::inline_bytes(&prepared.inline);
                    (prepared, spent)
                });
                let spent = prompt::inline_bytes(&prepared.inline);
                (prepared, (spent > 0).then_some((t.session_key, spent)))
            }
            None => (prompt::prepare_from(Some(&sender), &found, &missing, 0, 0), None),
        };
        FilesDelivery { delivered: found.len(), text: prepared.list, inline: prepared.inline, inline_charge }
    })
    .await
    .unwrap_or_else(|_| FilesDelivery {
        delivered: 0,
        text: format!("{count} {noun} sent with this message couldn't be delivered."),
        inline: Vec::new(),
        inline_charge: None,
    });
    req.files_delivery = Some(delivery);
}

/// The sender as the jekt marker shows it. Every name the sender controls is quoted before it is
/// used, so neither a name nor the path it gives a stored copy can close the jekt block or open a
/// list; a reserved name from afar and unsigned reads the way the marker shows it, with a leading `?`.
fn quoted_sender(req: &InjectionRequest) -> String {
    let tier = req.delivery_tier.as_deref().unwrap_or("host");
    match req.source_agent.as_deref() {
        Some(n) if crate::backend::reactive::sanitize::validate_agent_id(n) && !crate::backend::reactive::sender::is_shown_as_agent(n, tier, req.reagent_verified) => {
            quote_in_jekt(&format!("?{n}"))
        }
        other => quote_in_jekt(other.unwrap_or("Another agent")),
    }
}

/// Whether each of `files` is in the store at the size the manifest says. With
/// `derive`, anything stored under an older fingerprint is derived again; without
/// it the file is only measured, never read.
async fn files_present(svc: &Arc<attachments::Service>, files: &[jekt_files::JektFile], derive: bool) -> Vec<bool> {
    let mut present = Vec::with_capacity(files.len());
    for f in files {
        present.push(if derive {
            svc.open_derived(&f.sha256).await.is_some_and(|meta| meta.bytes == f.size)
        } else {
            svc.stored_len(&f.sha256) == Some(f.size)
        });
    }
    present
}

/// What the agent gets when none of a jekt's files can be delivered: the reason, no list.
fn nothing_delivered(text: String) -> FilesDelivery {
    FilesDelivery { text, ..Default::default() }
}

/// Where the files of a jekt must be put for its target to open them.
enum Destination {
    /// A host agent, or a target not resolved here: the store's own paths.
    Host,
    /// A container agent: the host folder behind its `/workspace`.
    Container(String),
    /// A container agent that has nowhere to put them; the reason is for the agent's list.
    Refused(&'static str),
}

/// The block of the agent `target` names, as a delivery finds it.
fn target_block(target: &str) -> Option<String> {
    use crate::backend::reactive::handler::LookupOutcome;
    let handler = crate::backend::reactive::get_global_handler();
    handler.block_for_uid(target).or_else(|| match handler.lookup_delivery_target(target) {
        LookupOutcome::One(reg) => Some(reg.block_id),
        _ => None,
    })
}

/// What preparing a jekt's files could learn of the agent it is for.
enum Found {
    /// The pane the target is bound to here, as the store has it.
    Pane(crate::backend::obj::Block),
    /// Bound to a pane here, but the store couldn't give the pane back.
    PaneUnreadable,
    /// Bound to no pane here (not running, starting, or on another instance); `container` is whether it is defined
    /// here as a container agent.
    Unbound { container: bool },
}

const PANE_UNREADABLE: &str = "this agent's pane couldn't be read just now, so its mounted folder can't be written: send the files again.";
const CONTAINER_NOT_RUNNING: &str = "this container agent has no running pane yet, so its mounted folder can't be written: send the files again once it is running.";

/// Where a target's files must be put. A container agent is never given the host store's paths because something
/// couldn't be looked up: a target that is a container agent, or might be, is refused with a reason that says so
/// (the sender's answer then counts the files as not delivered), and only a target known to be a host agent, or one
/// this instance knows nothing of, is sent the store's own paths.
fn destination_of(target: &str) -> Destination {
    let destination = destination_for(found_for(target));
    tracing::info!(destination = destination_name(&destination), "jekt files: where a target's files go");
    destination
}

fn destination_name(destination: &Destination) -> &'static str {
    match destination {
        Destination::Host => "host store",
        Destination::Container(_) => "container workspace",
        Destination::Refused(_) => "refused",
    }
}

fn found_for(target: &str) -> Found {
    let Some(store) = crate::backend::identity_spawn::row_store() else {
        return Found::Unbound { container: false };
    };
    match target_block(target) {
        Some(id) => match store.get::<crate::backend::obj::Block>(&id) {
            Ok(Some(block)) => Found::Pane(block),
            _ => Found::PaneUnreadable,
        },
        None => Found::Unbound { container: defined_as_container(store, target) },
    }
}

/// Whether `target` names an agent defined on this instance as a container agent.
fn defined_as_container(store: &crate::backend::storage::store::Store, target: &str) -> bool {
    super::reactive::defined_here(store, target)
        .and_then(|(uid, _slug)| store.agent_def_get(&uid).ok().flatten())
        .is_some_and(|def| def.runtime().is_container())
}

fn destination_for(found: Found) -> Destination {
    match found {
        Found::Pane(block) => destination_for_block(&block),
        Found::PaneUnreadable => Destination::Refused(PANE_UNREADABLE),
        Found::Unbound { container: true } => Destination::Refused(CONTAINER_NOT_RUNNING),
        Found::Unbound { container: false } => Destination::Host,
    }
}

fn destination_for_block(block: &crate::backend::obj::Block) -> Destination {
    match super::agent_handlers::turn_steps::attachment_destination(block) {
        Ok(Some(cwd)) => Destination::Container(cwd),
        Ok(None) => Destination::Host,
        Err(why) => Destination::Refused(why),
    }
}

/// Deliver on this instance, settling the inline budget for the attempt.
pub(crate) fn inject_here(state: &super::AppState, req: &InjectionRequest) -> crate::backend::reactive::types::InjectionResponse {
    let resp = state.reactive_handler.inject_message(req.clone());
    settle(req, resp.success);
    resp
}

/// After a delivery attempt: give back the inline budget it was charged when
/// it wasn't delivered (refused, rate-limited, retried later), so only a
/// delivered jekt counts against the session the user's own attachments use.
pub(crate) fn settle(req: &InjectionRequest, delivered: bool) {
    let Some((key, bytes)) = req.files_delivery.as_ref().and_then(|d| d.inline_charge.clone()) else {
        return;
    };
    if delivered {
        return;
    }
    if let Some(svc) = attachments::get() {
        svc.refund_session_inline(&key, bytes);
    }
}

/// Whether this jekt's sender is proven for this message, by the same rule that relaxes `ESCALATE`
/// (`deliver_steps::is_cryptographically_verified`, which `decide_tier` asks too): one check verified, on a tier where it
/// counts, and none failed.
fn sender_verified(req: &InjectionRequest) -> bool {
    crate::backend::reactive::handler::deliver_steps::is_cryptographically_verified(req, req.delivery_tier.as_deref().unwrap_or("host"))
}

/// Whether a file received with this jekt may be read for a type, preview or
/// text when it arrives or is delivered: only when the sender is proven for
/// this message (the marker's `host-verified`, `channel-verified`,
/// `lan-verified`, or `wan-verified` with an approved instance). Any other
/// file is stored as it came and read only when someone opens it.
pub(crate) fn derives_on_receipt(req: &InjectionRequest) -> bool {
    use crate::backend::message_origin::OriginTrust;
    let tier = req.delivery_tier.as_deref().unwrap_or("host");
    let wan_pinned = tier == "wan" && req.wan_check().approved();
    matches!(
        crate::backend::reactive::sanitize::jekt_trust(tier, req.sig_verified, req.lan_verified, req.channel_verified, wan_pinned.then_some(true), req.person_other()),
        OriginTrust::HostVerified | OriginTrust::ChannelVerified | OriginTrust::LanVerified | OriginTrust::WanVerified
    )
}

/// Where inline files may go: a persistent Claude agent that is running or
/// starting, so its stdin takes the image blocks. A target that would have
/// to be started gets a turn with the text alone, so it gets the list alone.
struct InlineTarget {
    max_count: usize,
    session_bytes: u64,
    /// The Claude session's inline budget, as the composer keys it
    /// (`agent_handlers/input.rs`): by session id, or by block until known.
    session_key: String,
    new_session_key: String,
}

fn inline_target(target: &str) -> Option<InlineTarget> {
    use crate::backend::blockcontroller::persistent::PersistentSubprocessController;
    let block = target_block(target)?;
    let ctrl = crate::backend::blockcontroller::get_controller(&block)?;
    let persistent = ctrl.as_any().downcast_ref::<PersistentSubprocessController>()?;
    let limits = attachments::get()?.limits();
    if persistent.needs_spawn() || limits.claude_inline_max == 0 {
        return None;
    }
    let new_session_key = format!("block:{block}:new");
    let session_key = persistent
        .session_id()
        .filter(|s| !s.is_empty())
        .map_or_else(|| new_session_key.clone(), |s| format!("session:{s}"));
    Some(InlineTarget {
        max_count: limits.claude_inline_max,
        session_bytes: limits.claude_session_inline_bytes,
        session_key,
        new_session_key,
    })
}

// ---- Moving the files to another instance (spec §4) ----

/// The longest a forward with files may take: the bytes go with it.
pub(crate) const TRANSFER_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(600);
/// The inject request in front of the files is small (a 10 KB message and
/// its signatures); anything longer is refused before it is read.
const MAX_REQUEST_JSON: u32 = 64 * 1024;
/// How long the request in front of the files may take to arrive.
const HEADER_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);
/// Transfers a receiver takes at once; another waits for the sender's retry.
static TRANSFERS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);
/// How long a LAN files jekt's msgid is remembered, so a captured request
/// can't be delivered twice: longer than any signature's freshness window.
const SEEN_FOR: std::time::Duration = std::time::Duration::from_secs(15 * 60);
static SEEN_LAN: std::sync::Mutex<Vec<(String, std::time::Instant)>> = std::sync::Mutex::new(Vec::new());

/// Claim this LAN files jekt's msgid for one delivery, under one lock so two
/// copies arriving at once can't both pass: `false` when it was delivered
/// here before or is being delivered now.
fn reserve(msgid: &str) -> bool {
    let mut seen = SEEN_LAN.lock().unwrap_or_else(|e| e.into_inner());
    seen.retain(|(_, at)| at.elapsed() < SEEN_FOR);
    if seen.iter().any(|(id, _)| id == msgid) {
        return false;
    }
    seen.push((msgid.to_string(), std::time::Instant::now()));
    true
}

/// Give a claim back after a delivery that failed, so the sender may retry.
fn release(msgid: &str) {
    SEEN_LAN.lock().unwrap_or_else(|e| e.into_inner()).retain(|(id, _)| id != msgid);
}

/// The body of a forward with files: the request's JSON length (u32,
/// big-endian), the JSON, then each file's bytes in manifest order, read
/// from this instance's store.
/// The first part, the request in front of the files, comes back too: it is what the sender's LAN envelope binds to.
pub(crate) async fn transfer_body(req: &InjectionRequest) -> Result<(reqwest::Body, Vec<u8>), String> {
    let svc = attachments::get().ok_or("files refused: the attachment store isn't available")?;
    let (stream, head) = transfer_parts(&svc, req).await?;
    Ok((reqwest::Body::wrap_stream(stream), head))
}

/// `fwd` with the body of a forward: the jekt as JSON, or with files the length-prefixed request and the files after it (and then the request's
/// bytes too, which the sender's LAN envelope binds to).
pub(crate) async fn forward_body(fwd: reqwest::RequestBuilder, req: &InjectionRequest) -> Result<(reqwest::RequestBuilder, Option<Vec<u8>>), String> {
    if req.files.is_none() {
        return Ok((fwd.json(req), None));
    }
    let (body, head) = transfer_body(req).await?;
    Ok((fwd.body(body).timeout(TRANSFER_TIMEOUT), Some(head)))
}

type ByteStream = futures_util::stream::BoxStream<'static, std::io::Result<axum::body::Bytes>>;

#[cfg(test)]
async fn transfer_stream(svc: &attachments::Service, req: &InjectionRequest) -> Result<ByteStream, String> {
    Ok(transfer_parts(svc, req).await?.0)
}

async fn transfer_parts(svc: &attachments::Service, req: &InjectionRequest) -> Result<(ByteStream, Vec<u8>), String> {
    use futures_util::StreamExt;
    let json = serde_json::to_vec(req).map_err(|e| e.to_string())?;
    // The receiver reads at most this much before the files; a message too
    // long for it would be refused there on every retry.
    if json.len() > MAX_REQUEST_JSON as usize {
        return Err(format!(
            "files refused: the message is too long to send with files ({} KB with its signatures; at most {} KB)",
            json.len() / 1024,
            MAX_REQUEST_JSON / 1024
        ));
    }
    let mut head = (json.len() as u32).to_be_bytes().to_vec();
    head.extend_from_slice(&json);
    let sent_head = head.clone();
    let mut parts = vec![futures_util::stream::once(async move { Ok::<_, std::io::Error>(axum::body::Bytes::from(head)) }).boxed()];
    for f in req.files.as_deref().unwrap_or_default() {
        let file = match svc.store().find_blob(&f.sha256) {
            Some((path, _)) => tokio::fs::File::open(path).await.ok(),
            None => None,
        };
        let Some(file) = file else {
            return Err(format!("files refused: {} is no longer in this AgentMux's store", f.name));
        };
        if file.metadata().await.map(|m| m.len()).ok() != Some(f.size) {
            return Err(format!("files refused: {} changed size in this AgentMux's store", f.name));
        }
        parts.push(tokio_util::io::ReaderStream::new(file).boxed());
    }
    Ok((futures_util::stream::iter(parts).flatten().boxed(), sent_head))
}

/// Whether the LAN peer at `url` takes files for `target`: its agent answer
/// lists the feature (spec §3.4). `Err` when the question went unanswered
/// (unreachable, an error status, a body that isn't JSON), which says
/// nothing about the peer's build; it is `Gone` when nothing was taken there (`lan_retry`).
pub(crate) async fn peer_accepts_files(client: &reqwest::Client, url: &str, auth_key: &str, target: &str) -> Result<bool, Reach> {
    crate::backend::lan::envelope_send::may_send(url, crate::backend::lan::gate::Surface::Lookup).await.map_err(|_| Reach::Known)?;
    let mut get = client.get(format!("{url}/agentmux/reactive/agent")).query(&[("id", target)]);
    if !auth_key.is_empty() {
        get = get.header(agentmux_common::AUTH_KEY_HEADER, auth_key);
    }
    let get = crate::backend::lan::envelope_send::attach(get, url);
    let resp = get.send().await.map_err(|e| lan_retry::reach_of_unanswered_question(&e))?;
    if !resp.status().is_success() {
        return Err(if resp.status() == reqwest::StatusCode::UNAUTHORIZED { Reach::Gone } else { Reach::Known });
    }
    let body = resp.json::<serde_json::Value>().await.map_err(|e| lan_retry::reach_of_unanswered_question(&e))?;
    Ok(
        body.get("jekt_features")
            .and_then(|f| f.as_array())
            .is_some_and(|f| f.iter().any(|v| v.as_str() == Some(jekt_files::FEATURE))),
    )
}

/// An answer that ends the sender's search: the files were refused for a
/// reason no other candidate would change.
pub(crate) fn refused(req: &InjectionRequest, error: impl Into<String>) -> serde_json::Value {
    serde_json::json!({
        "success": false,
        "files_refused": true,
        "request_id": req.request_id.clone().unwrap_or_default(),
        "error": error.into(),
        "timestamp": agentmux_common::time::now_ms_u64(),
    })
}

/// `POST /agentmux/reactive/inject-files`: a jekt from another instance on
/// this machine (full key) or a LAN peer (`lan_key`), with its files after it
/// (spec §4). The jekt is checked as `/agentmux/reactive/inject` checks one,
/// before any file byte is read; then each file is streamed into the store,
/// hashed as it goes, and the jekt is delivered with the ones that arrived
/// intact. It is never forwarded on.
pub(super) async fn handle_reactive_inject_files(
    axum::extract::State(state): axum::extract::State<super::AppState>,
    axum::extract::Extension(auth_via): axum::extract::Extension<super::ReactiveAuthVia>,
    caller: Option<axum::extract::Extension<super::caller::Caller>>,
    origin: Option<axum::extract::Extension<super::lan_gate::layer::OriginExt>>,
    bound: Option<axum::extract::Extension<super::lan_gate::layer::BodyBind>>,
    body: axum::body::Body,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    use futures_util::StreamExt;
    // A slot before any byte is read, so no connection waits outside the cap.
    let Ok(_slot) = TRANSFERS.try_acquire() else {
        // Not a verdict on this candidate: the sender moves on.
        let body = serde_json::json!({ "success": false, "error": "busy receiving other files" });
        return (axum::http::StatusCode::SERVICE_UNAVAILABLE, axum::Json(body)).into_response();
    };
    super::lan_watch::stage("reading the request");
    let stream = body.into_data_stream().map(|r| r.map_err(std::io::Error::other));
    let mut reader = tokio_util::io::StreamReader::new(stream);
    let header = tokio::time::timeout(HEADER_TIMEOUT, read_request_with_head(&mut reader)).await;
    let (mut req, head) = match header.unwrap_or_else(|_| Err("request timed out".to_string())) {
        Ok(read) => read,
        Err(e) => {
            let body = serde_json::json!({ "success": false, "error": e });
            return (axum::http::StatusCode::BAD_REQUEST, axum::Json(body)).into_response();
        }
    };
    // What the sender's envelope signed is this request, not another one sent under the same envelope.
    if let Some(refused) = super::lan_gate::layer::check_head(bound.as_deref(), &head) { return refused; }
    req.lan_origin = origin.map(|axum::extract::Extension(o)| o.0).unwrap_or_default();
    // An install the envelope proved is recorded for this jekt only when the first part (the request, with its words) was the one the
    // envelope signed: checked just above. A request that no signed hash bound has no origin (a lead's confirm reads it).
    if matches!(req.lan_origin, crate::backend::reactive::types::LanOrigin::Install(_)) && bound.is_none() {
        req.lan_origin = crate::backend::reactive::types::LanOrigin::NoEnvelope;
    }
    super::lan_watch::claimed(req.source_agent.as_deref().unwrap_or(""));
    super::lan_watch::stage("delivery");
    super::actor::check_actor(&state, caller.as_deref(), super::actor::ActorSite::Inject, req.source_agent.as_deref());
    let caller_uid = super::caller::attributed_uid(caller.as_deref());
    axum::Json(receive(&state, auth_via, &caller_uid, req, &mut reader).await).into_response()
}

#[cfg(test)]
async fn read_request<R: tokio::io::AsyncRead + Unpin>(reader: &mut R) -> Result<InjectionRequest, String> {
    Ok(read_request_with_head(reader).await?.0)
}

/// [`read_request`], with the bytes it read (the length and the JSON): what the sender's envelope signed.
async fn read_request_with_head<R: tokio::io::AsyncRead + Unpin>(reader: &mut R) -> Result<(InjectionRequest, Vec<u8>), String> {
    use tokio::io::AsyncReadExt;
    let len = reader.read_u32().await.map_err(|e| format!("no request: {e}"))?;
    if len == 0 || len > MAX_REQUEST_JSON {
        return Err(format!("request of {len} bytes refused"));
    }
    let mut json = vec![0u8; len as usize];
    reader.read_exact(&mut json).await.map_err(|e| format!("request cut short: {e}"))?;
    let req = serde_json::from_slice(&json).map_err(|e| format!("request unreadable: {e}"))?;
    let mut head = len.to_be_bytes().to_vec();
    head.extend_from_slice(&json);
    Ok((req, head))
}

pub(super) async fn receive<R: tokio::io::AsyncRead + Unpin>(
    state: &super::AppState,
    auth_via: super::ReactiveAuthVia,
    caller_uid: &str,
    mut req: InjectionRequest,
    reader: &mut R,
) -> serde_json::Value {
    use super::reactive::*;
    // The same steps as `deliver()`, up to the local delivery.
    req.delivery_tier = Some(resolve_delivery_tier(auth_via, req.delivery_tier.as_deref()));
    req.audit_source_uid = caller_uid.to_string();
    super::actor::source_from_token(&state.mstore, caller_uid, &mut req);
    if let Err(answer) = super::lan_gate::jekt::early(state, auth_via, &req).await { return answer; }
    verify_jekt_signature(state, &mut req);
    verify_reagent_signature(&mut req, agentmux_common::time::now_secs());
    verify_lan_signature(state, &mut req).await;
    if let Err(answer) = super::lan_gate::jekt::late(state, auth_via, &mut req).await { return answer; }
    moved_sender::settle(state, auth_via, &mut req);
    verify_cross_channel_signature(state, &mut req);
    let mut replay = replay::reserve(&mut req, agentmux_common::time::now_secs());
    req.route_unsigned_target();
    resolve_transcript_request_tier_fields(&state.mstore, &mut req);

    if req.files.is_none() {
        return refused(&req, "files refused: the request names no files");
    }
    if let Err(e) = check_manifest(&req) {
        return refused(&req, e);
    }
    let tier = req.delivery_tier.clone().unwrap_or_default();
    if tier != "channel" && tier != "lan" {
        return refused(&req, format!("files refused: not taken from the {tier} tier here"));
    }
    let files = req.files.clone().unwrap_or_default();
    // Not here: the sender looks further, as for any forward.
    let target = req.target_agent.clone();
    if !state.reactive_handler.has_live_name(&target) && !state.reactive_handler.has_uid_registration(&target) {
        return serde_json::json!({ "success": false, "error": format!("agent not found: {target}") });
    }
    let withheld = withheld_reason(&req).is_some();
    // An agent that can't work now, or one the message is no reason to start: answered or held (`jekt_hold`).
    let waits_for = match super::jekt_hold::before_files_are_read(state, auth_via, &req, withheld, &mut replay).await {
        Ok(unavailable) => unavailable,
        Err(answer) => return answer,
    };
    // Files over the LAN come only from a verified sender (spec §4.3): refuse
    // the rest before reading a byte, rather than drain what anyone holding
    // the broadcast LAN key chose to upload.
    if tier == "lan" && withheld {
        return refused(&req, format!("files refused: {}", withheld_reason(&req).unwrap_or_default()));
    }
    crate::backend::ack_policy::remember_arrival(&state.mstore, &req);
    let msgid = req.request_id.clone().unwrap_or_default();
    let claimed = tier == "lan" && !withheld;
    if claimed && !reserve(&msgid) {
        return refused(&req, "files refused: this message was already delivered");
    }

    // A transfer that stalls gives its slot back: what arrived whole is kept.
    let read = read_files(reader, &files, &tier, derives_on_receipt(&req), withheld);
    match tokio::time::timeout(TRANSFER_TIMEOUT, read).await {
        Err(_) => tracing::warn!(target = %target, "jekt files: transfer timed out"),
        Ok(Err(why)) => {
            if claimed {
                release(&msgid);
            }
            return refused(&req, format!("files refused: {why}"));
        }
        Ok(Ok(())) => {}
    }
    if let Some(answer) = super::jekt_hold::hold_received_files(state, auth_via, &req, waits_for.as_ref(), &mut replay).await {
        if claimed && answer.get("held").and_then(|h| h.as_bool()) != Some(true) {
            release(&msgid);
        }
        return answer;
    }
    prepare(&mut req).await;
    let resp = inject_here(state, &req);
    if resp.success {
        replay.delivered();
    }
    if claimed && !resp.success {
        release(&msgid);
    }
    with_count(serde_json::to_value(&resp).unwrap_or_default(), &req)
}

/// Take the jekt's files off the body: into the store, or (`withheld`) read
/// past unstored. `Err` says why the message is refused.
async fn read_files<R: tokio::io::AsyncRead + Unpin>(
    reader: &mut R,
    files: &[jekt_files::JektFile],
    tier: &str,
    derive: bool,
    withheld: bool,
) -> Result<(), String> {
    if withheld {
        // Same machine, full key: read past the files unstored, so the
        // sender gets this answer rather than a reset connection.
        let total = files.iter().fold(0u64, |sum, f| sum.saturating_add(f.size));
        let mut rest = tokio::io::AsyncReadExt::take(reader, total);
        let _ = tokio::io::copy(&mut rest, &mut tokio::io::sink()).await;
        return Ok(());
    }
    match attachments::get() {
        Some(svc) => store_files(&svc, files, reader, tier, derive).await,
        None => Ok(()),
    }
}

/// A file in `incoming/` that is removed when dropped, unless taken.
struct PartFile(Option<std::path::PathBuf>);

impl Drop for PartFile {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// How long to wait for a byte after the last file before taking the body as ended.
const TRAILING_WAIT: std::time::Duration = std::time::Duration::from_millis(500);

/// Stream each file into the store, keeping the ones whose bytes match
/// their hash and size. A file that doesn't is dropped, and the list says it
/// didn't arrive; a stream that ends early leaves the rest missing.
///
/// Held to the limits of `tier` here as well as by the caller's manifest
/// check: nothing is created for a file whose declared size, or the running
/// total of the message, is over them, and a body that goes on after the last
/// file is refused. At most the declared bytes of a file are ever written, and
/// a partial file is removed.
///
/// With `derive` unset (the sender is not proven) a file is stored as it
/// arrived and nothing is read from it: no type sniffing, preview or text.
async fn store_files<R: tokio::io::AsyncRead + Unpin>(
    svc: &std::sync::Arc<attachments::Service>,
    files: &[jekt_files::JektFile],
    reader: &mut R,
    tier: &str,
    derive: bool,
) -> Result<(), String> {
    use sha2::Digest;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    jekt_files::check_tier_limits(files, tier)?;
    let (per_file, per_jekt) = jekt_files::tier_limits(tier).unwrap_or((0, 0));
    let mut stored = 0u64;
    for f in files {
        if f.size > per_file || f.size > per_jekt.saturating_sub(stored) {
            return Err("more bytes than the limits allow were declared".to_string());
        }
        stored += f.size;
        let tmp = svc.store().new_incoming_path();
        // Removes the partial file even when the copy is dropped mid-read
        // (the transfer's deadline); kept only once the store has it.
        let mut guard = PartFile(Some(tmp.clone()));
        let copied = async {
            let mut out = tokio::fs::File::create(&tmp).await?;
            let mut hasher = sha2::Sha256::new();
            let mut left = f.size;
            let mut buf = vec![0u8; 64 * 1024];
            while left > 0 {
                let want = buf.len().min(left as usize);
                let n = reader.read(&mut buf[..want]).await?;
                if n == 0 {
                    return Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "cut short"));
                }
                hasher.update(&buf[..n]);
                out.write_all(&buf[..n]).await?;
                left -= n as u64;
            }
            out.flush().await?;
            Ok::<_, std::io::Error>(hex::encode(hasher.finalize()))
        }
        .await;
        match copied {
            Ok(sha) if sha == f.sha256 => {
                let placed = if derive {
                    svc.commit_upload(tmp.clone(), sha, f.name.clone()).await.map(|_| ())
                } else {
                    svc.store_undecoded(tmp.clone(), sha, f.name.clone()).await
                };
                match placed {
                    Ok(()) => guard.0 = None,
                    Err(e) => tracing::warn!(file = %f.name, error = %e.message, "jekt files: received file not stored"),
                }
            }
            Ok(_) => tracing::warn!(file = %f.name, "jekt files: received bytes don't match their hash"),
            Err(e) => {
                tracing::warn!(file = %f.name, error = %e, "jekt files: transfer cut short");
                return Ok(());
            }
        }
    }
    // The body ends with the last file: a byte after it was not declared.
    let mut extra = [0u8; 1];
    if let Ok(Ok(n)) = tokio::time::timeout(TRAILING_WAIT, reader.read(&mut extra)).await {
        if n > 0 {
            return Err("more bytes were sent than the message declared".to_string());
        }
    }
    Ok(())
}

/// Whether a same-machine candidate can take this jekt: any can take a text
/// jekt; one with files only if its registry entry advertises them. A
/// candidate passed over for that sets `too_old`.
pub(crate) fn entry_takes(req: &InjectionRequest, entry: &crate::backend::reactive::registry::AgentEntry, too_old: &mut bool) -> bool {
    if req.files.is_none() || entry.jekt_features.iter().any(|f| f == jekt_files::FEATURE) {
        return true;
    }
    // An entry whose process is gone is stale, not a running older build:
    // pass over it without calling the target too old.
    if crate::backend::reactive::registry::pid_alive(entry.pid) {
        *too_old = true;
    }
    false
}

/// Whether the LAN peer found for this jekt can take it. A jekt with files
/// needs the peer to advertise them (else `too_old`; a probe that went
/// unanswered sets `candidate_seen`, so the sender is told to try again), and
/// must be within the LAN's limits, or it is refused outright: no other
/// route is left for it.
pub(crate) async fn lan_peer_takes(
    client: &reqwest::Client,
    req: &InjectionRequest,
    url: &str,
    auth_key: &str,
    too_old: &mut bool,
    candidate_seen: &mut bool,
    reach: &mut Reach,
) -> Result<bool, serde_json::Value> {
    let Some(files) = req.files.as_deref() else {
        return Ok(true);
    };
    match peer_accepts_files(client, url, auth_key, &req.target_agent).await {
        Ok(true) => {}
        Ok(false) => {
            *too_old = true;
            return Ok(false);
        }
        Err(why) => {
            *candidate_seen = true;
            *reach = why;
            return Ok(false);
        }
    }
    jekt_files::check_tier_limits(files, "lan").map_err(|e| refused(req, format!("files refused: {e}")))?;
    Ok(true)
}

/// Why files were refused: the target runs an AgentMux that can't take them, and which version fixes that.
fn files_too_old_text(target: &str) -> String {
    format!("files refused: {target}'s AgentMux is too old to receive files: update it to AgentMux {} or newer; nothing was sent", crate::backend::remote_panes::host::own_version())
}

/// The answer for a jekt with files that no instance on this machine or the
/// LAN took: held for an agent defined here that isn't running, otherwise
/// refused with the reason. Files don't go through the relay yet (spec §8).
#[allow(clippy::too_many_arguments)]
pub(in crate::server) async fn no_route(
    state: &super::AppState,
    auth_via: super::ReactiveAuthVia,
    caller_uid: &str,
    req: &InjectionRequest,
    resp: &crate::backend::reactive::types::InjectionResponse,
    candidate_seen: bool,
    too_old: bool,
    replay: &mut super::reactive::replay::Reservation,
) -> serde_json::Value {
    use super::reactive::{hold_for_absent_target, route_for_absent, AbsentRoute, HoldReason};
    if too_old {
        // Alive in an older build, not absent: neither held nor relayed.
        return refused(req, files_too_old_text(&req.target_agent));
    }
    // As a text jekt: held here for an agent defined here that no install
    // runs, else through the relay (spec §4.4).
    if !candidate_seen && route_for_absent(state, auth_via, req, resp).await == AbsentRoute::HoldHere {
        if let Some(held) = hold_for_absent_target(state, auth_via, req, resp, HoldReason::NotRunning, replay).await {
            return held;
        }
    }
    match super::jekt_cloud::relay(state, req, caller_uid).await {
        Ok(Some(queued)) => return queued,
        Ok(None) => {}
        Err(why) => return refused(req, why),
    }
    if !candidate_seen {
        if let Some(held) = hold_for_absent_target(state, auth_via, req, resp, HoldReason::NotRunning, replay).await {
            return held;
        }
    }
    let target = &req.target_agent;
    refused(
        req,
        if candidate_seen {
            format!("files refused: {target} couldn't take them just now; nothing was sent, try again shortly")
        } else {
            format!("files refused: {target} isn't on this machine or the LAN, and the cloud relay didn't take them; nothing was sent")
        },
    )
}

/// The longest reason the sender is given for files that did not arrive.
const NOTE_MAX: usize = 300;

/// What the sender is told when only some of the files arrived: the agent's own list names paths on this machine, so
/// it is not passed on.
fn some_missing_note(delivered: usize, sent: usize) -> String {
    format!("{delivered} of {sent} files arrived; the others were missing or didn't match the size and hash that were signed")
}

/// `answer` with how many files the agent got, when the jekt had files, and `files_note`, the reason, when fewer
/// arrived than were sent: the words the agent is given when none arrived, a fixed line when some did.
pub(crate) fn with_count(mut answer: serde_json::Value, req: &InjectionRequest) -> serde_json::Value {
    if let (Some(d), Some(obj)) = (req.files_delivery.as_ref(), answer.as_object_mut()) {
        obj.insert("files_delivered".into(), d.delivered.into());
        let sent = req.files.as_ref().map_or(usize::MAX, Vec::len);
        let text = d.text.trim();
        if d.delivered == 0 && !text.is_empty() {
            obj.insert("files_note".into(), text.chars().take(NOTE_MAX).collect::<String>().into());
        } else if d.delivered < sent && sent != usize::MAX {
            obj.insert("files_note".into(), some_missing_note(d.delivered, sent).into());
        }
    }
    answer
}

#[cfg(test)]
#[path = "jekt_wan_check_tests.rs"]
mod wan_check_tests;

#[cfg(test)]
#[path = "jekt_files_start_tests.rs"]
mod start_tests;

#[cfg(test)]
#[path = "jekt_files_after_start_tests.rs"]
mod after_start_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::reactive::types::WanInstanceStatus;
    use agentmux_common::jekt_files::JektFile;

    fn files() -> Vec<JektFile> {
        vec![JektFile { sha256: "ab".repeat(32), name: "shot.png".into(), size: 3 }]
    }

    fn req_with(files: Vec<JektFile>, msgid: &str, tier: &str) -> InjectionRequest {
        InjectionRequest {
            target_agent: "agenta".into(),
            message: "look".into(),
            request_id: Some(msgid.into()),
            delivery_tier: Some(tier.into()),
            files: Some(files),
            ..Default::default()
        }
    }

    #[test]
    fn another_computers_own_sender_name_beside_files_is_not_marked() {
        let sender = crate::backend::lan::swarm_broadcast::instance_sender_id("atrium", "stable");
        for (name, shown) in [(sender.as_str(), sender.as_str()), ("cron", "?cron"), ("swarm-2", "?swarm-2")] {
            let req = InjectionRequest { source_agent: Some(name.into()), lan_verified: Some(true), ..req_with(files(), "m", "lan") };
            assert_eq!(quoted_sender(&req), shown);
        }
    }

    #[test]
    fn a_bound_manifest_on_this_instance_passes() {
        let f = files();
        assert_eq!(check(&req_with(f.clone(), &jekt_files::bind_msgid("m", &f), "host")), Ok(()));
    }

    #[test]
    fn a_manifest_the_msgid_does_not_bind_is_refused() {
        let f = files();
        let mut other = f.clone();
        other[0].size = 4;
        let err = check(&req_with(other, &jekt_files::bind_msgid("m", &f), "host")).unwrap_err();
        assert!(err.contains("don't match the message id"), "{err}");
        assert!(check(&req_with(f, "m", "host")).is_err(), "an unbound msgid");
    }

    #[test]
    fn files_named_by_hash_only_come_from_this_instance() {
        let f = files();
        let msgid = jekt_files::bind_msgid("m", &f);
        for tier in ["channel", "lan", "wan"] {
            assert!(check(&req_with(f.clone(), &msgid, tier)).is_err(), "{tier}");
        }
    }

    #[test]
    fn a_text_jekt_passes_untouched() {
        let req = InjectionRequest { request_id: Some("m".into()), ..Default::default() };
        assert_eq!(check(&req), Ok(()));
    }

    #[test]
    fn an_active_verification_failure_withholds_the_files() {
        let f = files();
        let mut req = req_with(f.clone(), &jekt_files::bind_msgid("m", &f), "host");
        assert_eq!(withheld_reason(&req), None, "self-declared on this instance");
        req.sig_verified = Some(false);
        assert!(withheld_reason(&req).is_some());
        req.sig_verified = Some(true);
        req.channel_verified = Some(false);
        assert!(withheld_reason(&req).is_some(), "any failed check withholds");
    }

    /// Inline needs proof for this message: a verified check and no failed one.
    #[test]
    fn only_a_verified_sender_gets_files_inline() {
        let f = files();
        let mut req = req_with(f.clone(), &jekt_files::bind_msgid("m", &f), "channel");
        assert!(!sender_verified(&req), "self-declared");
        req.channel_verified = Some(true);
        assert!(sender_verified(&req));
        req.lan_verified = Some(false);
        assert!(!sender_verified(&req), "a failed check rules it out");
        let mut wan = req_with(f.clone(), &jekt_files::bind_msgid("m", &f), "wan");
        wan.wan_verified = Some(true);
        assert!(!sender_verified(&wan), "a verdict with no instance proves no install");
        // A host signature counts on the host and channel tiers, where the marker's TRUST reads it, and not on a LAN or WAN
        // delivery, where it reads `network-claimed`.
        for (tier, counts) in [("host", true), ("channel", true), ("lan", false), ("wan", false)] {
            let mut signed = req_with(f.clone(), &jekt_files::bind_msgid("m", &f), tier);
            signed.sig_verified = Some(true);
            assert_eq!(sender_verified(&signed), counts, "{tier}");
        }
    }

    #[test]
    fn lan_files_need_a_verified_sender() {
        let f = files();
        let mut req = req_with(f.clone(), &jekt_files::bind_msgid("m", &f), "lan");
        assert!(withheld_reason(&req).is_some());
        req.lan_verified = Some(true);
        assert_eq!(withheld_reason(&req), None);
    }

    #[tokio::test]
    async fn withheld_and_missing_files_are_said_so() {
        let f = files();
        let mut req = req_with(f.clone(), &jekt_files::bind_msgid("m", &f), "host");
        req.sig_verified = Some(false);
        prepare(&mut req).await;
        let d = req.files_delivery.unwrap();
        assert_eq!(d.delivered, 0);
        assert!(d.text.contains("1 file sent with this message was withheld"), "{}", d.text);

        let mut bare = InjectionRequest { request_id: Some(jekt_files::bind_msgid("m", &f)), ..Default::default() };
        prepare(&mut bare).await;
        assert!(bare.files_delivery.unwrap().text.contains("didn't arrive"));

        let mut text = InjectionRequest { request_id: Some("m".into()), ..Default::default() };
        prepare(&mut text).await;
        assert_eq!(text.files_delivery, None);
    }

    // ---- Transfer to another instance (spec §4) ----


    fn service(dir: &std::path::Path) -> Arc<attachments::Service> {
        Arc::new(attachments::Service::new(
            attachments::store::Store::new(dir.join("attachments")),
            Arc::new(crate::backend::mps::Broker::new()),
            Arc::new(crate::backend::wconfig::ConfigState::new()),
        ))
    }

    fn sha(bytes: &[u8]) -> String {
        use sha2::Digest;
        hex::encode(sha2::Sha256::digest(bytes))
    }

    fn manifest_entry(name: &str, bytes: &[u8]) -> JektFile {
        JektFile { sha256: sha(bytes), name: name.into(), size: bytes.len() as u64 }
    }

    /// The framed body as a sender writes it, by hand.
    fn framed(req: &InjectionRequest, files: &[&[u8]]) -> Vec<u8> {
        let json = serde_json::to_vec(req).unwrap();
        let mut out = (json.len() as u32).to_be_bytes().to_vec();
        out.extend_from_slice(&json);
        for f in files {
            out.extend_from_slice(f);
        }
        out
    }

    #[tokio::test]
    async fn files_cross_from_one_store_to_another_intact() {
        let d = tempfile::tempdir().unwrap();
        let (sender, receiver) = (service(&d.path().join("a")), service(&d.path().join("b")));
        let bytes = b"File transfer test note.\n".to_vec();
        let src = d.path().join("notes.txt");
        std::fs::write(&src, &bytes).unwrap();
        let (tmp, id, _) = sender.store().copy_in(&src, |_| true).unwrap();
        sender.commit_upload(tmp, id.clone(), "notes.txt".into()).await.unwrap();

        let files = vec![manifest_entry("notes.txt", &bytes)];
        let req = req_with(files.clone(), &jekt_files::bind_msgid("m", &files), "channel");
        let mut reader = tokio_util::io::StreamReader::new(transfer_stream(&sender, &req).await.unwrap());
        let got = read_request(&mut reader).await.unwrap();
        assert_eq!(got.files, Some(files.clone()));
        assert_eq!(got.request_id, req.request_id, "the msgid that binds them travels too");
        assert!(got.files_delivery.is_none(), "a sender can't supply the list");

        store_files(&receiver, &files, &mut reader, "channel", true).await.unwrap();
        let (path, _) = receiver.store().find_blob(&id).expect("stored on the far side");
        assert_eq!(std::fs::read(path).unwrap(), bytes);
    }

    #[tokio::test]
    async fn a_file_whose_bytes_do_not_match_is_dropped_and_the_next_still_arrives() {
        let d = tempfile::tempdir().unwrap();
        let receiver = service(d.path());
        let files = vec![manifest_entry("a.txt", b"hello"), manifest_entry("b.txt", b"world")];
        let req = req_with(files.clone(), &jekt_files::bind_msgid("m", &files), "lan");
        let body = framed(&req, &[b"jello", b"world"]);
        let mut reader = &body[..];
        read_request(&mut reader).await.unwrap();
        store_files(&receiver, &files, &mut reader, "lan", true).await.unwrap();
        assert!(receiver.store().find_blob(&sha(b"hello")).is_none());
        assert!(receiver.store().find_blob(&sha(b"jello")).is_none(), "nothing stored under another hash");
        assert!(receiver.store().find_blob(&sha(b"world")).is_some());
        assert!(reader.is_empty(), "exactly the declared bytes were read");
    }

    #[tokio::test]
    async fn a_transfer_cut_short_stores_only_what_arrived_whole() {
        let d = tempfile::tempdir().unwrap();
        let receiver = service(d.path());
        let files = vec![manifest_entry("a.txt", b"hello"), manifest_entry("b.txt", b"world")];
        let req = req_with(files.clone(), &jekt_files::bind_msgid("m", &files), "lan");
        let body = framed(&req, &[b"hello", b"wor"]);
        let mut reader = &body[..];
        read_request(&mut reader).await.unwrap();
        store_files(&receiver, &files, &mut reader, "lan", true).await.unwrap();
        assert!(receiver.store().find_blob(&sha(b"hello")).is_some());
        assert!(receiver.store().find_blob(&sha(b"world")).is_none());
        let incoming = d.path().join("attachments").join("incoming");
        let left = std::fs::read_dir(&incoming).map(|r| r.count()).unwrap_or(0);
        assert_eq!(left, 0, "no partial file left behind");
    }

    const MIB: u64 = 1024 * 1024;

    fn incoming_count(dir: &std::path::Path) -> usize {
        std::fs::read_dir(dir.join("attachments").join("incoming")).map(|r| r.count()).unwrap_or(0)
    }

    fn sized(name: &str, size: u64) -> JektFile {
        JektFile { sha256: "ab".repeat(32), name: name.into(), size }
    }

    #[test]
    fn a_manifest_over_the_limit_of_its_tier_is_refused_before_anything_is_read() {
        for (tier, size, limit) in [("host", 101 * MIB, "100 MB"), ("channel", 101 * MIB, "100 MB"), ("lan", 51 * MIB, "50 MB")] {
            let f = vec![sized("big.bin", size)];
            let err = check_manifest(&req_with(f.clone(), &jekt_files::bind_msgid("m", &f), tier)).unwrap_err();
            assert!(err.contains(limit) && err.contains("big.bin"), "{tier}: {err}");
        }
        let f = vec![sized("a.bin", 40 * MIB), sized("b.bin", 40 * MIB), sized("c.bin", 40 * MIB)];
        let err = check_manifest(&req_with(f.clone(), &jekt_files::bind_msgid("m", &f), "lan")).unwrap_err();
        assert!(err.contains("100 MB limit per message"), "{err}");
        let ok = vec![sized("a.bin", 50 * MIB), sized("b.bin", 50 * MIB)];
        assert_eq!(check_manifest(&req_with(ok.clone(), &jekt_files::bind_msgid("m", &ok), "lan")), Ok(()));
        // The same comparison for a file named by hash on this machine.
        let f = vec![sized("big.bin", 101 * MIB)];
        assert!(check(&req_with(f.clone(), &jekt_files::bind_msgid("m", &f), "host")).is_err());
    }

    #[tokio::test]
    async fn the_store_writes_nothing_for_files_declared_over_the_limit() {
        let d = tempfile::tempdir().unwrap();
        let receiver = service(d.path());
        for files in [
            vec![sized("big.bin", 51 * MIB)],
            vec![sized("a.bin", 40 * MIB), sized("b.bin", 40 * MIB), sized("c.bin", 40 * MIB)],
        ] {
            let body = vec![7u8; 4096];
            let mut reader = &body[..];
            let err = store_files(&receiver, &files, &mut reader, "lan", true).await.unwrap_err();
            assert!(err.contains("limit"), "{err}");
            assert_eq!(reader.len(), body.len(), "not a byte of the files was read");
            assert_eq!(incoming_count(d.path()), 0, "nothing was created");
        }
        let mut empty = &b""[..];
        assert!(store_files(&receiver, &[sized("a", 1)], &mut empty, "elsewhere", true).await.is_err(), "a tier with no limits takes no files");
    }

    #[tokio::test]
    async fn bytes_beyond_the_declared_size_are_never_written_and_refuse_the_message() {
        let d = tempfile::tempdir().unwrap();
        let receiver = service(d.path());
        let files = vec![manifest_entry("a.txt", b"hello")];
        let mut body = b"hello".to_vec();
        body.extend_from_slice(b"and more that was never declared");
        let mut reader = &body[..];
        let err = store_files(&receiver, &files, &mut reader, "lan", true).await.unwrap_err();
        assert!(err.contains("more bytes were sent than the message declared"), "{err}");
        assert_eq!(incoming_count(d.path()), 0, "no partial file left behind");
        // A longer stream for a file than its declared size is never taken into that file.
        let (path, _) = receiver.store().find_blob(&sha(b"hello")).expect("the declared bytes arrived whole");
        assert_eq!(std::fs::read(path).unwrap(), b"hello");
    }

    #[tokio::test]
    async fn a_file_from_a_sender_that_is_not_proven_is_stored_unread_and_derived_when_opened() {
        let d = tempfile::tempdir().unwrap();
        let receiver = service(d.path());
        let files = vec![manifest_entry("notes.txt", NOTES)];
        let mut reader = NOTES;
        store_files(&receiver, &files, &mut reader, "channel", false).await.unwrap();
        let id = sha(NOTES);
        let fp = attachments::store::fingerprint(receiver.limits().send_max_edge);
        assert_eq!(receiver.stored_len(&id), Some(NOTES.len() as u64), "stored");
        assert!(receiver.store().meta(&id, &fp).is_none(), "nothing derived on receipt");
        assert_eq!(incoming_count(d.path()), 0);

        // Delivered: listed with a copy of the file, and still not derived.
        let mut req = req_with(files.clone(), &jekt_files::bind_msgid("m", &files), "channel");
        prepare_for(&mut req, Some(receiver.clone()), Destination::Host).await;
        let delivery = req.files_delivery.unwrap();
        assert_eq!(delivery.delivered, 1);
        assert!(delivery.text.contains("notes.txt") && delivery.text.contains("not opened"), "{}", delivery.text);
        assert!(!delivery.text.contains("text version") && delivery.inline.is_empty(), "{}", delivery.text);
        assert!(receiver.store().meta(&id, &fp).is_none(), "nothing derived on delivery");
        let listed = receiver.unread_target(&id, "notes.txt").unwrap();
        assert_eq!(std::fs::read(listed.path).unwrap(), NOTES, "the agent gets the bytes as they came");

        // Drawing its tile, or asking for its thumbnail, derives nothing: the tile is a type icon with the size.
        assert!(receiver.ensure_derived(&id).await.is_none());
        let shown = receiver.info(std::slice::from_ref(&id)).await;
        assert_eq!((shown.len(), shown[0].kind.as_str(), shown[0].bytes), (1, "other", NOTES.len() as u64));
        assert!(receiver.store().meta(&id, &fp).is_none(), "still nothing derived");

        // Opened (sent by the person in a message of their own): derived then.
        assert!(receiver.open_derived(&id).await.is_some());
        assert!(receiver.store().meta(&id, &fp).is_some());
        assert!(!receiver.store().is_unread(&id));
        assert!(receiver.ensure_derived(&id).await.is_some(), "and passive requests find it");
    }

    #[tokio::test]
    async fn a_file_stored_unread_is_derived_when_a_proven_sender_sends_the_same_bytes() {
        let d = tempfile::tempdir().unwrap();
        let receiver = service(d.path());
        let files = vec![manifest_entry("notes.txt", NOTES)];
        store_files(&receiver, &files, &mut &NOTES[..], "channel", false).await.unwrap();
        assert!(receiver.store().is_unread(&sha(NOTES)));
        store_files(&receiver, &files, &mut &NOTES[..], "channel", true).await.unwrap();
        let mut req = req_with(files.clone(), &jekt_files::bind_msgid("m", &files), "channel");
        req.channel_verified = Some(true);
        prepare_for(&mut req, Some(receiver.clone()), Destination::Host).await;
        assert_eq!(req.files_delivery.unwrap().delivered, 1);
        assert!(!receiver.store().is_unread(&sha(NOTES)), "derived for the proven sender");
    }

    #[tokio::test]
    async fn a_file_from_a_proven_sender_is_derived_on_receipt() {
        let d = tempfile::tempdir().unwrap();
        let receiver = service(d.path());
        let files = vec![manifest_entry("notes.txt", NOTES)];
        let mut reader = NOTES;
        store_files(&receiver, &files, &mut reader, "channel", true).await.unwrap();
        let fp = attachments::store::fingerprint(receiver.limits().send_max_edge);
        assert!(receiver.store().meta(&sha(NOTES), &fp).is_some());
    }

    #[tokio::test]
    async fn a_file_derived_before_is_listed_as_derived_even_from_an_unproven_sender() {
        let d = tempfile::tempdir().unwrap();
        let (svc, mut req) = jekt_with_notes(d.path()).await;
        req.delivery_tier = Some("channel".into());
        prepare_for(&mut req, Some(svc), Destination::Host).await;
        let text = req.files_delivery.unwrap().text;
        assert!(!text.contains("not opened"), "{text}");
    }

    #[test]
    fn only_a_sender_proven_for_the_message_has_its_files_derived_on_receipt() {
        let f = files();
        let msgid = jekt_files::bind_msgid("m", &f);
        let with = |tier: &str, set: &dyn Fn(&mut InjectionRequest)| {
            let mut r = req_with(f.clone(), &msgid, tier);
            set(&mut r);
            derives_on_receipt(&r)
        };
        assert!(!with("host", &|_| {}), "self-declared");
        assert!(with("host", &|r| r.sig_verified = Some(true)), "host-verified");
        assert!(!with("host", &|r| r.sig_verified = Some(false)), "unverified");
        assert!(!with("channel", &|_| {}), "self-declared over the channel");
        assert!(with("channel", &|r| r.channel_verified = Some(true)), "channel-verified");
        assert!(!with("lan", &|_| {}));
        assert!(!with("lan", &|r| r.lan_verified = Some(false)), "a failed check");
        assert!(with("lan", &|r| r.lan_verified = Some(true)), "lan-verified");
        assert!(!with("wan", &|r| r.wan_verified = Some(true)), "a verdict with no instance");
        for (status, derived) in [(WanInstanceStatus::Approved, true), (WanInstanceStatus::New, false), (WanInstanceStatus::Revoked, false)] {
            let got = with("wan", &|r| {
                r.wan_verified = Some(true);
                r.wan_instance = Some(crate::backend::reactive::types::WanInstanceInfo { id: "i".repeat(26), label: "host~iiiiiiii".into(), status });
            });
            assert_eq!(got, derived, "{status:?}");
        }
    }

    #[tokio::test]
    async fn a_message_too_long_to_carry_files_is_refused_by_the_sender() {
        let d = tempfile::tempdir().unwrap();
        let f = files();
        let mut req = req_with(f.clone(), &jekt_files::bind_msgid("m", &f), "channel");
        req.message = "x".repeat(MAX_REQUEST_JSON as usize);
        let err = transfer_stream(&service(d.path()), &req).await.err().unwrap();
        assert!(err.contains("too long to send with files"), "{err}");
    }

    #[tokio::test]
    async fn an_oversized_or_missing_request_header_is_refused_before_reading_on() {
        let big = (MAX_REQUEST_JSON + 1).to_be_bytes();
        assert!(read_request(&mut &big[..]).await.unwrap_err().contains("refused"));
        assert!(read_request(&mut &[0u8, 0, 0, 0][..]).await.is_err());
        assert!(read_request(&mut &[0u8, 0][..]).await.is_err());
    }

    #[test]
    fn only_a_candidate_that_advertises_files_gets_them() {
        let f = files();
        let with_files = req_with(f.clone(), &jekt_files::bind_msgid("m", &f), "host");
        let text = InjectionRequest { request_id: Some("m".into()), ..Default::default() };
        let mut entry: crate::backend::reactive::registry::AgentEntry = serde_json::from_value(serde_json::json!({
            "agent_id": "agenta", "local_url": "http://127.0.0.1:1", "block_id": "b", "pid": std::process::id(), "updated_at": 0
        }))
        .unwrap();
        let mut too_old = false;
        assert!(entry_takes(&text, &entry, &mut too_old) && !too_old, "any entry takes a text jekt");
        assert!(!entry_takes(&with_files, &entry, &mut too_old) && too_old, "an older build's entry");
        entry.jekt_features = vec![jekt_files::FEATURE.into()];
        let mut too_old = false;
        assert!(entry_takes(&with_files, &entry, &mut too_old) && !too_old);
        entry.jekt_features.clear();
        entry.pid = u32::MAX - 7;
        assert!(!entry_takes(&with_files, &entry, &mut too_old) && !too_old, "a stale entry is no evidence of an older build");
    }

    #[test]
    fn an_older_build_that_cannot_take_files_is_told_which_version_to_update_to() {
        let text = files_too_old_text("lazo");
        assert!(text.starts_with("files refused: lazo's AgentMux is too old to receive files: update it to AgentMux "), "{text}");
        assert!(text.ends_with(&format!("{} or newer; nothing was sent", crate::backend::remote_panes::host::own_version())), "{text}");
    }

    #[tokio::test]
    async fn an_unanswered_lan_probe_is_inconclusive_not_too_old() {
        let f = files();
        let req = req_with(f.clone(), &jekt_files::bind_msgid("m", &f), "host");
        let client = reqwest::Client::builder().timeout(std::time::Duration::from_secs(2)).build().unwrap();
        let (mut too_old, mut seen) = (false, false);
        let takes = lan_peer_takes(&client, &req, "http://127.0.0.1:1", "", &mut too_old, &mut seen, &mut Reach::Known).await;
        assert_eq!(takes.ok(), Some(false));
        assert!(!too_old && seen, "a peer that didn't answer may still be up to date");
    }

    #[test]
    fn a_lan_files_jekt_is_delivered_once() {
        let id = format!("m-{}", std::process::id());
        assert!(reserve(&id));
        assert!(!reserve(&id), "a copy arriving while the first is delivered, or after");
        release(&id);
        assert!(reserve(&id), "a delivery that failed may be retried");
        assert!(reserve(&format!("{id}-other")));
    }

    // ---- Files for a container agent: opened where it can read them ----

    const NOTES: &[u8] = b"Sent to a container agent.
";

    /// A service holding `notes.txt`, and the jekt that sends it.
    async fn jekt_with_notes(dir: &std::path::Path) -> (Arc<attachments::Service>, InjectionRequest) {
        let svc = service(dir);
        let src = dir.join("notes.txt");
        std::fs::write(&src, NOTES).unwrap();
        let (tmp, id, _) = svc.store().copy_in(&src, |_| true).unwrap();
        svc.commit_upload(tmp, id, "notes.txt".into()).await.unwrap();
        let files = vec![manifest_entry("notes.txt", NOTES)];
        let req = req_with(files.clone(), &jekt_files::bind_msgid("m", &files), "host");
        (svc, req)
    }

    fn container_block(cwd: Option<&str>) -> crate::backend::obj::Block {
        let mut block = crate::backend::obj::Block::default();
        block.meta.insert("agentMode".into(), serde_json::json!("container"));
        if let Some(cwd) = cwd {
            block.meta.insert("cmd:cwd".into(), serde_json::json!(cwd));
        }
        block
    }

    fn container_list_names_the_copy(text: &str, cwd: &std::path::Path, store_root: &std::path::Path) {
        let sha = sha(NOTES);
        let want = format!("/workspace/.agentmux-attachments/named/{sha}/notes.txt");
        assert!(text.contains(&want), "the list names the path inside the container: {text}");
        assert!(!text.contains(store_root.to_str().unwrap()) && !text.contains(cwd.to_str().unwrap()), "no host path is left: {text}");
        let on_host = cwd.join(".agentmux-attachments").join("named").join(&sha).join("notes.txt");
        assert_eq!(std::fs::read(on_host).unwrap(), NOTES, "the file is in the folder the container mounts as /workspace");
    }

    #[tokio::test]
    async fn a_file_sent_to_a_running_container_agent_is_copied_into_its_workspace() {
        let d = tempfile::tempdir().unwrap();
        let (svc, mut req) = jekt_with_notes(d.path()).await;
        let cwd = d.path().join("agent-workspace");
        std::fs::create_dir_all(&cwd).unwrap();
        let dest = destination_for_block(&container_block(Some(cwd.to_str().unwrap())));
        prepare_for(&mut req, Some(svc), dest).await;
        let delivery = req.files_delivery.unwrap();
        assert_eq!(delivery.delivered, 1);
        container_list_names_the_copy(&delivery.text, &cwd, &d.path().join("attachments"));
    }

    #[tokio::test]
    async fn a_queued_or_held_file_jekt_is_prepared_afresh_for_the_container_when_it_is_delivered() {
        // A held jekt is rebuilt from its row (no list) and prepared again at replay, as a queued one is
        // prepared when it is accepted: each time the copy lands in the workspace and the list names it.
        let d = tempfile::tempdir().unwrap();
        let (svc, req) = jekt_with_notes(d.path()).await;
        let cwd = d.path().join("agent-workspace");
        std::fs::create_dir_all(&cwd).unwrap();
        let block = container_block(Some(cwd.to_str().unwrap()));
        for _ in 0..2 {
            let mut replay = InjectionRequest { files_delivery: None, ..req.clone() };
            prepare_for(&mut replay, Some(svc.clone()), destination_for_block(&block)).await;
            container_list_names_the_copy(&replay.files_delivery.unwrap().text, &cwd, &d.path().join("attachments"));
        }
    }

    #[tokio::test]
    async fn the_sender_is_told_why_no_file_arrived_and_not_a_path_when_some_did() {
        let f = vec![
            JektFile { sha256: "ab".repeat(32), name: "a.md".into(), size: 3 },
            JektFile { sha256: "cd".repeat(32), name: "b.md".into(), size: 3 },
        ];
        let mut req = req_with(f.clone(), &jekt_files::bind_msgid("m", &f), "host");
        req.sig_verified = Some(false);
        prepare(&mut req).await;
        let answer = with_count(serde_json::json!({ "success": true }), &req);
        assert_eq!(answer["files_delivered"], 0);
        let note = answer["files_note"].as_str().expect("a reason comes with the count");
        assert!(note.contains("withheld") && note.contains("signature"), "{note}");

        req.files_delivery = Some(FilesDelivery { delivered: 1, text: "1. /home/me/store/a.md".into(), inline: Vec::new(), inline_charge: None });
        let some = with_count(serde_json::json!({ "success": true }), &req);
        let note = some["files_note"].as_str().expect("a partial delivery is explained too");
        assert!(note.contains("1 of 2") && !note.contains("/home"), "{note}");

        req.files_delivery = Some(FilesDelivery { delivered: 2, text: "list".into(), inline: Vec::new(), inline_charge: None });
        assert!(with_count(serde_json::json!({ "success": true }), &req).get("files_note").is_none(), "nothing to explain when all arrived");
    }

    #[tokio::test]
    async fn a_container_agent_with_no_working_folder_yet_is_told_the_files_could_not_be_delivered() {
        let d = tempfile::tempdir().unwrap();
        let (svc, mut req) = jekt_with_notes(d.path()).await;
        prepare_for(&mut req, Some(svc), destination_for_block(&container_block(None))).await;
        let delivery = req.files_delivery.unwrap();
        assert_eq!(delivery.delivered, 0);
        assert!(delivery.text.contains("couldn't be delivered") && delivery.text.contains("working folder"), "{}", delivery.text);
        assert!(!delivery.text.contains(d.path().to_str().unwrap()), "no host path: {}", delivery.text);
    }

    /// The files' list for `found`, after the lookup stage that picks where they go.
    async fn list_for(found: Found) -> (std::path::PathBuf, FilesDelivery) {
        let d = tempfile::tempdir().unwrap();
        let (svc, mut req) = jekt_with_notes(d.path()).await;
        prepare_for(&mut req, Some(svc), destination_for(found)).await;
        (d.path().to_path_buf(), req.files_delivery.unwrap())
    }

    #[tokio::test]
    async fn a_container_agent_the_registry_cant_place_never_gets_the_stores_host_path() {
        // The case the earlier tests skipped: the lookup that finds the pane fails or finds none. A container agent
        // must then be refused with a reason, not handed a path it cannot open, and the sender's count says 0.
        for found in [Found::PaneUnreadable, Found::Unbound { container: true }] {
            let (dir, delivery) = list_for(found).await;
            assert_eq!(delivery.delivered, 0, "the sender is told no file arrived");
            assert!(delivery.text.contains("couldn't be delivered") && delivery.text.contains("send the files again"), "{}", delivery.text);
            assert!(!delivery.text.contains(dir.to_str().unwrap()) && !delivery.text.contains(&sha(NOTES)), "no host path: {}", delivery.text);
        }
    }

    #[tokio::test]
    async fn a_target_known_to_be_a_host_agent_or_unknown_here_is_sent_the_stores_own_path() {
        for found in [Found::Unbound { container: false }, Found::Pane(crate::backend::obj::Block::default())] {
            let (_dir, delivery) = list_for(found).await;
            assert_eq!(delivery.delivered, 1);
            assert!(delivery.text.contains(&sha(NOTES)) && !delivery.text.contains("/workspace"), "{}", delivery.text);
        }
    }

    #[tokio::test]
    async fn a_pane_the_store_returns_for_a_container_agent_is_copied_into_its_workspace_by_the_same_lookup_stage() {
        let d = tempfile::tempdir().unwrap();
        let (svc, mut req) = jekt_with_notes(d.path()).await;
        let cwd = d.path().join("agent-workspace");
        std::fs::create_dir_all(&cwd).unwrap();
        prepare_for(&mut req, Some(svc), destination_for(Found::Pane(container_block(Some(cwd.to_str().unwrap()))))).await;
        container_list_names_the_copy(&req.files_delivery.unwrap().text, &cwd, &d.path().join("attachments"));
    }

    #[tokio::test]
    async fn a_host_agent_still_gets_the_stores_own_path() {
        let d = tempfile::tempdir().unwrap();
        let (svc, mut req) = jekt_with_notes(d.path()).await;
        let dest = destination_for_block(&crate::backend::obj::Block::default());
        prepare_for(&mut req, Some(svc), dest).await;
        let delivery = req.files_delivery.unwrap();
        assert_eq!(delivery.delivered, 1);
        assert!(delivery.text.contains(&sha(NOTES)) && !delivery.text.contains("/workspace"), "{}", delivery.text);
    }
}

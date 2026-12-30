// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The sending half (spec §4.1, §4.8): an agent asks this machine's srv to run an operation on
//! another machine. srv builds the envelope, signs it with the agent's own LAN key (the agent's
//! process never holds the signing step, as for a jekt from an agent that signed nothing), sends
//! it to the peer and returns the peer's answer. It writes `remote.request` to this machine's
//! audit trail, by `agent@machine`.
//!
//! `host` is a machine's name as `Agents list` shows it, or `name/channel` when a machine runs
//! several instances. It must be named on every call; a name that fits more than one instance
//! is an error, never a guess.

use std::time::Duration;

use axum::extract::{Extension, State};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};

use crate::server::remote_ops::op::{lan_audience, RemoteOp, RemoteOpResult, Requester, SignedRemoteOp, REMOTE_OP_VERSION};

use super::enabled;
use crate::backend::lan::discovery::{one_per_instance, LanInstance};
use crate::backend::lan::peer_words::{describe_peer, install_words};
use crate::server::actor::{self, ActorSite};
use crate::server::app_api::agent_move::signer::{MoveStep, ThisComputer};
use crate::server::{app_api_response, caller, AppState};

/// How long a peer gets to answer. An operation may wait on the peer's own countdown only by
/// answering `pending_veto` first, so this is a request's round trip, not a human's time.
const PEER_TIMEOUT: Duration = Duration::from_secs(30);
/// An agent move's commit: the destination opens, checks and places the whole archive before it answers.
const COMMIT_TIMEOUT: Duration = Duration::from_secs(10 * 60);

fn timeout_of(op: &str) -> Duration {
    if op == "agent.move.commit" {
        COMMIT_TIMEOUT
    } else {
        PEER_TIMEOUT
    }
}

#[derive(serde::Deserialize)]
pub(crate) struct RemoteOpRequest {
    /// The calling agent (must be one only the token's own agent answers to).
    pub agent_id: String,
    pub host: String,
    pub op: String,
    #[serde(default)]
    pub params: Value,
    #[serde(default)]
    pub reason: String,
}

/// A refusal because the agent isn't on that machine, with the machine said in words: the Store copy
/// of a host that runs no agents answers like a host that has none of this one.
pub(super) fn explain_not_found(result: &mut RemoteOpResult, peer: &LanInstance) {
    if result.refused_reason.as_deref() != Some("not_found") {
        return;
    }
    let said = format!("That was {}.", describe_peer(peer));
    match result.result.get("message").and_then(Value::as_str).map(str::to_string) {
        Some(message) => result.result["message"] = Value::String(format!("{message} {said}")),
        None => result.result = json!({ "message": said }),
    }
}

/// A refusal because the machine's AgentMux has no remote operations, or doesn't know this one, with the version it runs
/// (what it advertised, when that reads as a version) and the version of this machine to update it to. In this machine's
/// words: nothing of the peer's text goes into the sentence.
pub(super) fn explain_too_old(result: &mut RemoteOpResult, peer: &LanInstance) {
    let what = match result.refused_reason.as_deref() {
        Some("peer_cannot_do_remote_ops") => "do remote operations",
        Some("unknown_op") => "do this operation",
        _ => return,
    };
    let said = crate::backend::remote_panes::host::outdated_text(peer.hostname.trim(), &crate::backend::remote_panes::host::clean_version(&peer.version), what);
    result.result = json!({ "message": said });
}

/// The one LAN instance `host` names, or why not. `machine`, `machine/channel` or
/// `machine/channel/install` (`windows-store`, or "Microsoft Store"): two installs of one channel on a
/// host differ only by how they are installed. Any of them may end in `:port` (`stockroom/stable/macos-app:29702`), which
/// two instances that look alike are told apart by. An install's own id (`Agents list` shows it as the instance's `install_id`)
/// names it too, whatever else it looks like.
pub(crate) fn resolve_peer(peers: &[LanInstance], host: &str) -> Result<LanInstance, String> {
    let wanted = host.trim();
    if wanted.is_empty() {
        return Err("name the machine (host): remote operations never default to a machine".into());
    }
    // A trailing `:port` is the instance's port, not part of a name.
    let (named, port) = match wanted.rsplit_once(':') {
        Some((head, tail)) if !head.is_empty() && !tail.is_empty() && tail.bytes().all(|b| b.is_ascii_digit()) => (head.trim(), tail.parse::<u16>().ok()),
        _ => (wanted, None),
    };
    let mut parts = named.splitn(3, '/').map(str::trim);
    let name = parts.next().unwrap_or(named);
    let channel = parts.next();
    let install = parts.next();
    // One machine found at two addresses is one instance, not two to choose between.
    let peers = one_per_instance(peers.to_vec());
    if let Some(by_id) = peers.iter().find(|p| !p.install_id.is_empty() && p.install_id.eq_ignore_ascii_case(wanted)) {
        return Ok(by_id.clone());
    }
    let found: Vec<&LanInstance> = peers
        .iter()
        .filter(|p| {
            p.hostname.trim().eq_ignore_ascii_case(name)
                && port.is_none_or(|n| p.port == n)
                && channel.is_none_or(|c| p.channel.eq_ignore_ascii_case(c))
                && install.is_none_or(|i| p.install.eq_ignore_ascii_case(i) || install_words(&p.install).eq_ignore_ascii_case(i))
        })
        .collect();
    match found.as_slice() {
        [one] => Ok((*one).clone()),
        [] if peers.is_empty() => Err(format!("no machine {wanted:?} among the LAN peers: none is known")),
        [] => {
            let known: Vec<String> = peers.iter().map(describe_peer).collect();
            Err(format!("no machine {wanted:?} among the LAN peers; they are: {}", known.join(", ")))
        }
        many => {
            // Said so that a name can be copied: the install part tells two of one channel apart, and the port two that
            // look alike in everything else.
            let base_of = |p: &LanInstance| {
                let base = format!("{}/{}", p.hostname.trim(), p.channel);
                if p.install.is_empty() { base } else { format!("{base}/{}", p.install) }
            };
            let bases: Vec<String> = many.iter().map(|p| base_of(p)).collect();
            let names: Vec<String> = many
                .iter()
                .zip(&bases)
                .map(|(p, base)| if bases.iter().filter(|b| *b == base).count() > 1 { format!("{base}:{}", p.port) } else { base.clone() })
                .collect();
            Err(format!("{wanted:?} fits more than one instance: name one of {}", names.join(", ")))
        }
    }
}

/// The host name that [`resolve_peer`] takes to find `peer` among `all` and no other: `name/channel` (just `name` for a peer that does
/// not advertise a channel), with `/install` added when another instance of the same name runs the same channel, which is all that
/// tells two installs of one channel apart.
pub(crate) fn host_for(peer: &LanInstance, all: &[LanInstance]) -> String {
    let name = peer.hostname.trim();
    if peer.channel.is_empty() {
        return name.to_string();
    }
    let others = || all.iter().filter(|q| (q.address != peer.address || q.port != peer.port) && q.hostname.trim().eq_ignore_ascii_case(name) && q.channel.eq_ignore_ascii_case(&peer.channel));
    let base = if others().next().is_some() && !peer.install.is_empty() { format!("{name}/{}/{}", peer.channel, peer.install) } else { format!("{name}/{}", peer.channel) };
    // Two that even the install does not tell apart: the port does.
    if others().any(|q| q.install.eq_ignore_ascii_case(&peer.install)) {
        format!("{base}:{}", peer.port)
    } else {
        base
    }
}

fn fresh_nonce() -> String {
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("{}-{}-{n}-{}", agentmux_common::time::now_ms_u64(), std::process::id(), &uuid::Uuid::new_v4().simple().to_string()[..8])
}

/// Run `op` on `host` as the agent `slug` and return the machine's answer. A failure to reach or
/// sign is a `failed` result, so every caller gets one shape back. The srv-side door for
/// operations that other features make: the fleet Global Memory sync (`fleet_sync`) is the first.
pub(crate) async fn call(state: &AppState, slug: &str, host: &str, op: &str, params: Value, reason: &str) -> RemoteOpResult {
    let answered = match signing_uid(state, slug) {
        Ok(uid) => send_as_agent(state, slug, &uid, host, Ask { op, params, reason, by_agent: false }).await,
        Err(none) => Err(none),
    };
    answered.unwrap_or_else(|unsent| *unsent)
}

/// A request that never left this machine, with the result its caller gets.
type Unsent = Box<RemoteOpResult>;

fn unsent(result: RemoteOpResult) -> Result<RemoteOpResult, Unsent> {
    Err(Box::new(result))
}

fn signing_uid(state: &AppState, slug: &str) -> Result<String, Unsent> {
    crate::backend::agent_resolve::resolve_agent_id(&state.mstore, slug).map_err(|e| Box::new(RemoteOpResult::failed(&format!("no agent {slug:?} here: {e}"))))
}

/// [`call`], for a caller that has the machine itself and says something of it. It goes to `peer` and no other: two machines can
/// have one name, which [`resolve_peer`] then refuses. `Err` is a request that was not sent, so the reason in it is this machine's
/// own and nothing the other one did.
pub(super) async fn call_peer_if_sent(state: &AppState, slug: &str, peer: &LanInstance, op: &str, params: Value, reason: &str) -> Result<RemoteOpResult, Unsent> {
    if !enabled(state) {
        return unsent(RemoteOpResult::refused("remote_ops_off"));
    }
    let uid = signing_uid(state, slug)?;
    send_to(state, &By::agent(state, slug, &uid)?, peer.hostname.trim(), peer, Ask { op, params, reason, by_agent: false }).await
}

/// A step of a move that this computer runs, signed with the computer's own key (`agent_move::signer`). The only way that key signs an
/// operation: it takes a [`ThisComputer`], which only the move's own code makes, and a [`MoveStep`], not the name of an operation. The row
/// here names who asked, and the reason that goes with it names the agent that moves and who asked.
pub(crate) async fn call_as_this_computer(state: &AppState, this: &ThisComputer, host: &str, step: MoveStep, params: Value, reason: &str) -> RemoteOpResult {
    let sender = crate::backend::lan::swarm_broadcast::this_sender_id(&state.hostname);
    let by = By { slug: &sender, uid: &sender, source: this.source().to_string() };
    let ask = Ask { op: step.op(), params, reason: &this.reason(reason), by_agent: false };
    send_by(state, &by, host, ask).await.unwrap_or_else(|unsent| *unsent)
}

/// Who signs a request, and who the row of it here names.
struct By<'a> {
    slug: &'a str,
    uid: &'a str,
    source: String,
}

impl<'a> By<'a> {
    /// An agent, as every request but a step of a move is signed. The name this computer signs with is no agent's, whatever a stored
    /// agent is called.
    fn agent(state: &AppState, slug: &'a str, uid: &'a str) -> Result<Self, Unsent> {
        if slug.trim().eq_ignore_ascii_case(&crate::backend::lan::swarm_broadcast::this_sender_id(&state.hostname)) {
            return Err(Box::new(RemoteOpResult::failed("no agent signs with this computer's own key")));
        }
        Ok(By { slug, uid, source: format!("{slug}@{}", state.hostname) })
    }
}

/// What is asked of the other machine, and whether an agent asks it itself (or a feature of this machine, in an agent's name).
struct Ask<'a> {
    op: &'a str,
    params: Value,
    reason: &'a str,
    by_agent: bool,
}

async fn send_as_agent(state: &AppState, slug: &str, uid: &str, host: &str, ask: Ask<'_>) -> Result<RemoteOpResult, Unsent> {
    send_by(state, &By::agent(state, slug, uid)?, host, ask).await
}

async fn send_by(state: &AppState, by: &By<'_>, host: &str, ask: Ask<'_>) -> Result<RemoteOpResult, Unsent> {
    if !enabled(state) {
        return unsent(RemoteOpResult::refused("remote_ops_off"));
    }
    match resolve_peer(&state.lan_discovery.get_instances(), host) {
        Ok(peer) => send_to(state, by, host, &peer, ask).await,
        Err(e) => unsent(RemoteOpResult::failed(&e)),
    }
}

/// Signs what is asked and sends it to `peer`, which the asker named `host`.
async fn send_to(state: &AppState, by: &By<'_>, host: &str, peer: &LanInstance, ask: Ask<'_>) -> Result<RemoteOpResult, Unsent> {
    let By { slug, uid, source } = by;
    let (slug, uid) = (*slug, *uid);
    let Ask { op, params, reason, by_agent } = ask;
    let Some(key) = state.mstore.agent_lan_key_ensure(slug).ok().and_then(|k| agentmux_common::jekt_sign::decode_key(&k.private_key)) else {
        return unsent(RemoteOpResult::failed("this agent has no LAN key to sign with"));
    };
    let instance_id = state
        .mstore
        .wan_identity()
        .or_else(crate::backend::storage::wan_identity::global)
        .and_then(|wan| wan.instance_ensure(&crate::backend::reactive::registry::local_host_label()).ok())
        .map(|i| i.instance_id)
        .unwrap_or_default();
    let envelope = RemoteOp {
        v: REMOTE_OP_VERSION,
        op: op.to_string(),
        params,
        requester: Requester { agent_uid: uid.to_string(), slug: slug.to_string(), instance_id },
        audience: lan_audience(&peer.auth_key),
        ts: agentmux_common::time::now_secs(),
        nonce: fresh_nonce(),
        reason: crate::server::remote_ops::op::clip_reason(reason),
    };
    let nonce = envelope.nonce.clone();
    let target = envelope.params.get("target_agent").and_then(Value::as_str).unwrap_or_default().to_string();
    let envelope_params = if op == "app.upgrade" { envelope.params.clone() } else { Value::Null };
    let Some(signed) = envelope.sign_with(&key, super::max_params_of(op)) else {
        return unsent(RemoteOpResult::failed("the request could not be signed (too long, or a malformed field)"));
    };
    let posted = post_within(state, peer, &signed, timeout_of(op)).await;
    let sent = posted.is_ok();
    let mut result = posted.unwrap_or_else(|unsent| *unsent);
    explain_not_found(&mut result, peer);
    explain_too_old(&mut result, peer);
    if op == "tasks.enqueue" {
        crate::server::task_flow_notes::note_remote_filed(slug, &peer.hostname, &target, &result.result);
    }
    if op == "app.upgrade" {
        super::upgrade_watch::note_asked(state, slug, uid, host, &envelope_params, &result);
    }
    let ok = matches!(result.status, crate::server::remote_ops::op::OpStatus::Done | crate::server::remote_ops::op::OpStatus::Queued | crate::server::remote_ops::op::OpStatus::PendingVeto);
    let note = result.refused_reason.clone().or_else(|| result.result.get("error").and_then(Value::as_str).map(str::to_string));
    let ended = |result| if sent { Ok(result) } else { unsent(result) };
    // A read of the Audit is no row in it, whatever the answer: the Audit asks again every few seconds while it is
    // shown, and a row (a refusal from a computer that does not share, say) would make it ask again at once.
    if super::sent_with_no_audit_row(op, by_agent) {
        return ended(result);
    }
    state.reactive_handler.log_fleet_action_audit(
        Some(source.as_str()),
        peer.hostname.trim(),
        "",
        &format!("remote.request {op}"),
        ok,
        note.as_deref(),
        &nonce,
        (!reason.is_empty()).then_some(reason),
    );
    ended(result)
}

pub(crate) async fn post(state: &AppState, peer: &LanInstance, signed: &SignedRemoteOp) -> RemoteOpResult {
    post_within(state, peer, signed, PEER_TIMEOUT).await.unwrap_or_else(|unsent| *unsent)
}

/// The machine's answer, or why there is none; `Err` when this machine may not send to it, so nothing was sent.
async fn post_within(state: &AppState, peer: &LanInstance, signed: &SignedRemoteOp, within: Duration) -> Result<RemoteOpResult, Unsent> {
    let base = crate::backend::lan::discovery::peer_base_url(&peer.address, peer.port);
    if let Err(why) = crate::server::lan_gate::may_send(state, &base, crate::backend::lan::gate::Surface::RemoteOp).await {
        return unsent(RemoteOpResult::refused(&why));
    }
    let url = format!("{base}/agentmux/remote/op");
    let request = state.local_http_client.post(url).header(agentmux_common::AUTH_KEY_HEADER, &peer.auth_key).timeout(within).json(signed);
    let response = crate::backend::lan::envelope_send::attach(request, &base).send().await;
    Ok(match response {
        Ok(resp) if resp.status().is_success() => resp.json::<RemoteOpResult>().await.unwrap_or_else(|e| RemoteOpResult::failed(&format!("that machine's answer was not understood: {e}"))),
        // A machine too old to have the route answers 404, or 405 when something else owns the path.
        Ok(resp) if matches!(resp.status(), reqwest::StatusCode::NOT_FOUND | reqwest::StatusCode::METHOD_NOT_ALLOWED) => RemoteOpResult::refused("peer_cannot_do_remote_ops"),
        // A machine whose gate refused this one (a build before the refusal became a result) says why in the body.
        Ok(resp) if resp.status() == reqwest::StatusCode::FORBIDDEN => refusal_in(resp.json::<Value>().await.ok()),
        Ok(resp) => RemoteOpResult::failed(&format!("that machine answered {}", resp.status())),
        Err(e) => RemoteOpResult::failed(&format!("couldn't reach that machine: {e}")),
    })
}

/// A 403 from the peer's gate: `{ "error": <sentence>, "reason": <name> }`. Shown as the refusal it is, with the sentence, not as "answered 403".
fn refusal_in(body: Option<Value>) -> RemoteOpResult {
    let said = body.as_ref().and_then(|b| b["error"].as_str()).filter(|e| !e.is_empty());
    let Some(sentence) = said else { return RemoteOpResult::failed("that machine answered 403 Forbidden") };
    let name = body.as_ref().and_then(|b| b["reason"].as_str()).filter(|r| !r.is_empty()).unwrap_or("refused");
    let mut result = RemoteOpResult::refused(name);
    result.result = json!({ "message": sentence });
    result
}

/// `POST /api/v1/agent/remote/op`: backs the `host` argument of the MuxAPI tools. The agent is
/// the one its token proves; the body's word is only checked against it.
pub(crate) async fn handle_agent_remote_op(
    State(state): State<AppState>,
    who: Option<Extension<caller::Caller>>,
    Json(req): Json<RemoteOpRequest>,
) -> Response {
    let (slug, uid) = match actor::require_token_actor(&state, who.as_deref(), ActorSite::RemoteOp, &req.agent_id).await {
        Ok(found) => found,
        Err(e) => return app_api_response::<()>(Err(e)).into_response(),
    };
    let ask = Ask { op: &req.op, params: req.params, reason: &req.reason, by_agent: true };
    let result = send_as_agent(&state, &slug, &uid, &req.host, ask).await.unwrap_or_else(|unsent| *unsent);
    Json(json!(result)).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_moves_commit_gets_longer_than_a_round_trip() {
        assert!(timeout_of("agent.move.commit") >= Duration::from_secs(5 * 60));
        assert_eq!(timeout_of("agent.move.chunk"), PEER_TIMEOUT);
    }

    #[test]
    fn a_403_with_a_reason_is_shown_as_the_refusal_it_is() {
        let said = refusal_in(Some(json!({ "success": false, "error": "not paired with this machine: it unpaired this machine", "reason": "not_paired" })));
        assert_eq!(said.refused_reason.as_deref(), Some("not_paired"));
        assert_eq!(said.result["message"], "not paired with this machine: it unpaired this machine");
        assert!(matches!(said.status, crate::server::remote_ops::op::OpStatus::Refused));
    }

    #[test]
    fn a_403_with_no_sentence_stays_a_plain_answer() {
        for body in [None, Some(json!({})), Some(json!({ "error": "" })), Some(json!("nope"))] {
            let said = refusal_in(body);
            assert!(matches!(said.status, crate::server::remote_ops::op::OpStatus::Failed));
            assert_eq!(said.result["error"], "that machine answered 403 Forbidden");
        }
    }
}

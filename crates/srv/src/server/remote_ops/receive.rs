// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The receiving half: `POST /agentmux/remote/op` on the peer listener
//! (spec §4.1-4.2, §6). Every refusal is an answer, `status: refused` with a
//! `refused_reason`, never a prompt and never a downgrade; the order below is the
//! order of the checks.
//!
//! 1. the call came over the LAN key (a peer), not a local credential;
//! 2. this machine takes remote operations at all (`network:remote_ops`);
//! 3. the envelope is well formed, and meant for this machine (`audience`);
//! 4. it is fresh (a minute either way) and not older than this srv: the nonce store is in
//!    memory, so a request signed before a restart could be replayed after it;
//! 5. its signature verifies under the key this machine pins for that agent
//!    (`reactive::lan_signer`, the same judgement a LAN jekt gets), and the install
//!    the agent's certificate names, when one is on hand, is the install it claims;
//! 6. the operation exists, and a state-changing one has a caller whose key is vouched for by a
//!    fresh certificate from an install this machine trusts;
//! 7. the nonce is new, or the first answer is repeated (an operation that is safe to repeat runs again instead);
//! 8. the operation runs under a [`RemoteCaller`].
//!
//! The broadcast `lan_key` only gets a request here; it never authorizes one.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use axum::extract::{ConnectInfo, Extension, State};
use axum::Json;

use crate::server::remote_ops::op::{OpStatus, RemoteOp, RemoteOpResult, SignedRemoteOp, REMOTE_OP_MAX_SKEW_SECS};

use super::{lookup, Op, RemoteCaller, RemoteResult, Verification};
use crate::server::reactive::lan_signer::{self, SignerKey};
use crate::server::{AppState, ReactiveAuthVia};

/// How long an operation gets to run before the requester is told it failed.
const RUN_TIMEOUT: Duration = Duration::from_secs(25);

/// Longer than the clock window on both sides of it, so a request can't outlive its nonce.
pub(crate) const NONCE_TTL_SECS: i64 = 2 * REMOTE_OP_MAX_SKEW_SECS + 60;
/// Answers kept at most. Past this, with every entry still live, a new request is refused
/// rather than evict a nonce a captured copy could then pass as.
pub(crate) const MAX_NONCES: usize = 5_000;
/// One sender's share of [`MAX_NONCES`], so that one can't leave the others answered `busy`.
pub(super) const MAX_NONCES_PER_SENDER: usize = 1_000;
/// Nonces of safe-to-repeat operations remembered at most; past it a repeat is written to the audit again.
const MAX_REPEATABLE: usize = 50_000;

enum Seen {
    /// The first copy is still running.
    Running,
    Done(RemoteOpResult),
}

struct Entry {
    sender: String,
    until: i64,
    seen: Seen,
}

static NONCES: LazyLock<Mutex<HashMap<(String, String), Entry>>> = LazyLock::new(Default::default);

static REPEATABLE: LazyLock<Mutex<HashMap<(String, String), i64>>> = LazyLock::new(Default::default);

/// When this srv started, in Unix seconds: forced when the routes are built.
static STARTED_AT: LazyLock<i64> = LazyLock::new(agentmux_common::time::now_secs);

pub(crate) fn mark_started() {
    LazyLock::force(&STARTED_AT);
}

/// What a nonce said when it came in.
enum Reservation {
    First,
    Repeat(RemoteOpResult),
}

/// Whose share a request takes: the install a certificate named, else the agent.
fn sender_of(caller: &RemoteCaller) -> String {
    if caller.instance_id.is_empty() {
        format!("agent:{}", caller.slug.to_ascii_lowercase())
    } else {
        format!("install:{}", caller.instance_id)
    }
}

/// Whether this safe-to-repeat request came in already: it runs again, and is not written to the audit twice.
fn seen_before(key: &(String, String), now: i64) -> bool {
    let mut seen = REPEATABLE.lock().unwrap_or_else(|e| e.into_inner());
    if seen.get(key).is_some_and(|until| *until > now) {
        return true;
    }
    if seen.len() >= MAX_REPEATABLE {
        seen.retain(|_, until| *until > now);
    }
    if seen.len() < MAX_REPEATABLE {
        seen.insert(key.clone(), now + NONCE_TTL_SECS);
    }
    false
}

fn reserve(key: &(String, String), sender: String, now: i64) -> Result<Reservation, &'static str> {
    let mut nonces = NONCES.lock().unwrap_or_else(|e| e.into_inner());
    nonces.retain(|_, e| e.until > now);
    match nonces.get(key) {
        Some(Entry { seen: Seen::Done(result), .. }) => return Ok(Reservation::Repeat(result.clone())),
        Some(Entry { seen: Seen::Running, .. }) => return Err("in_progress"),
        None => {}
    }
    if nonces.len() >= MAX_NONCES || nonces.values().filter(|e| e.sender == sender).count() >= MAX_NONCES_PER_SENDER {
        return Err("busy");
    }
    nonces.insert(key.clone(), Entry { sender, until: now + NONCE_TTL_SECS, seen: Seen::Running });
    Ok(Reservation::First)
}

fn settle(key: &(String, String), result: &RemoteOpResult) {
    let mut nonces = NONCES.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(entry) = nonces.get_mut(key) {
        entry.seen = Seen::Done(result.clone());
    }
}

/// The name of the machine at `from`, among the LAN `peers`; a short label when none is known.
pub(crate) fn machine_in(peers: &[crate::backend::lan::discovery::LanInstance], from: Option<SocketAddr>) -> String {
    let Some(ip) = from.map(|a| a.ip().to_string()) else { return "unknown machine".into() };
    peers
        .iter()
        .find(|p| p.address == ip && !p.hostname.trim().is_empty())
        .map(|p| p.hostname.trim().to_string())
        .unwrap_or_else(|| "unknown machine".into())
}

fn machine_name(state: &AppState, from: Option<SocketAddr>) -> String {
    // Every entry, not one per instance: the sender may connect from any address it was found at.
    machine_in(&state.lan_discovery.get_all_instances(), from)
}

/// Peers whose unproven refusal was written to the audit trail lately, so a flood of bad requests
/// from one address makes one row a minute, not a row each.
static UNPROVEN_AUDITED: LazyLock<Mutex<HashMap<(String, String), i64>>> = LazyLock::new(Default::default);
const UNPROVEN_AUDIT_EVERY_SECS: i64 = 60;
const UNPROVEN_AUDIT_MAX_PEERS: usize = 256;

/// A request refused before its signature verified: nobody is proven, so the row names the peer's
/// address, not the agent the request claims to be, and keeps none of the request's own text.
fn audit_unproven(state: &AppState, from: Option<SocketAddr>, reason: &str, now: i64) {
    let peer = from.map(|a| a.ip().to_string()).unwrap_or_else(|| "unknown peer".into());
    {
        let mut seen = UNPROVEN_AUDITED.lock().unwrap_or_else(|e| e.into_inner());
        seen.retain(|_, at| now - *at < UNPROVEN_AUDIT_EVERY_SECS);
        let key = (peer.clone(), reason.to_string());
        if seen.contains_key(&key) || seen.len() >= UNPROVEN_AUDIT_MAX_PEERS {
            return;
        }
        seen.insert(key, now);
    }
    state.reactive_handler.log_fleet_action_audit(
        Some(&format!("unproven peer {peer}")),
        "remote-op",
        "",
        "remote.refused (unproven)",
        false,
        Some(reason),
        "",
        None,
    );
}

/// The audit row on this machine: `remote.<op>`, by `agent@machine`, with how it was proven and how it ended.
fn audit(state: &AppState, who: &str, op: &str, proof: &str, result: &RemoteOpResult, nonce: &str, reason: &str) {
    let ok = matches!(result.status, OpStatus::Done | OpStatus::Queued | OpStatus::PendingVeto);
    // A read of the Audit is no row in it, whatever the answer: the Audit asks again every few seconds while it is
    // shown, and a row (a refusal for a computer that does not share, say) would make it ask again at once.
    if super::leaves_no_audit_row(op) {
        return;
    }
    let note = result.refused_reason.clone().or_else(|| result.result.get("error").and_then(|e| e.as_str()).map(str::to_string));
    state.reactive_handler.log_fleet_action_audit(
        Some(who),
        "remote-op",
        "",
        &format!("remote.{op} ({proof})"),
        ok,
        note.as_deref(),
        nonce,
        (!reason.is_empty()).then_some(reason),
    );
}

pub(crate) async fn handle_remote_op(
    State(state): State<AppState>,
    via: Option<Extension<ReactiveAuthVia>>,
    peer: Option<ConnectInfo<SocketAddr>>,
    Json(signed): Json<SignedRemoteOp>,
) -> Json<RemoteOpResult> {
    crate::server::lan_watch::claimed(&signed.op.requester.slug);
    let peer_ip = peer.map(|c| c.0);
    let via = via.map(|Extension(v)| v);
    Json(receive(&state, via, peer_ip, signed, agentmux_common::time::now_secs(), *STARTED_AT).await)
}

/// One request on its way in: who sent it, from where, and when it arrived. Each refusal is an
/// answer written to the audit under the proof the request had reached by then.
struct Intake<'a> {
    state: &'a AppState,
    from: Option<SocketAddr>,
    now: i64,
    who: String,
    op: &'a RemoteOp,
}

impl Intake<'_> {
    fn refuse(&self, reason: &str, proof: &str) -> RemoteOpResult {
        let result = RemoteOpResult::refused(reason);
        if proof == "unproven" {
            audit_unproven(self.state, self.from, reason, self.now);
        } else {
            audit(self.state, &self.who, &self.op.op, proof, &result, &self.op.nonce, &self.op.reason);
        }
        result
    }

    /// Checks 1 to 5: a peer call, remote operations on, a well-formed fresh request meant for this machine,
    /// and a signature that verifies. Gives the key it verified under.
    async fn verified_key(&self, via: Option<ReactiveAuthVia>, signed: &SignedRemoteOp, started_at: i64) -> Result<Vec<u8>, RemoteOpResult> {
        let (state, op) = (self.state, self.op);
        if via != Some(ReactiveAuthVia::LanKey) {
            return Err(self.refuse("not_a_peer", "unproven"));
        }
        if !super::enabled(state) {
            return Err(self.refuse("remote_ops_off", "unproven"));
        }
        let max_params = super::max_params_of(&op.op);
        if let Err(why) = op.check_shape_with(max_params) {
            return Err(self.refuse(why, "unproven"));
        }
        if op.audience != crate::server::remote_ops::op::lan_audience(&state.lan_key) {
            return Err(self.refuse("wrong_audience", "unproven"));
        }
        if (self.now - op.ts).abs() > REMOTE_OP_MAX_SKEW_SECS {
            return Err(self.refuse("stale_request", "unproven"));
        }
        if op.ts < started_at {
            return Err(self.refuse("signed_before_restart", "unproven"));
        }
        let key = match crate::server::lan_watch::during("sender key lookup", lan_signer::resolve(state, &op.requester.slug)).await {
            SignerKey::Pinned(key) => key,
            // A sync request from an agent no peer shows now (this machine just started, and has not heard the other one yet) is judged by
            // what this machine already holds of it: the key it pinned and the install that key was bound to.
            SignerKey::Unknown => match self.held_key() {
                Some(key) => key,
                None => return Err(self.refuse("unknown_sender", "unproven")),
            },
            SignerKey::Unproven | SignerKey::Refused => return Err(self.refuse("unverified_sender", "unproven")),
        };
        if !signed.verify_with(&key, max_params) {
            return Err(self.refuse("bad_signature", "unproven"));
        }
        crate::server::lan_watch::during("sender continuity", crate::server::reactive::lan_continuity::bind_after_verified(state, &op.requester.slug, &key)).await;
        Ok(key)
    }

    /// For a sync request only: the key this machine pinned for the requesting agent, when that pin is bound to an install. Nothing is taken from
    /// the network: the signature is checked against it, and the install it names is still judged by [`Self::vouch`].
    fn held_key(&self) -> Option<Vec<u8>> {
        use base64::Engine as _;
        if !self.op.op.starts_with("sync.") {
            return None;
        }
        let slug = &self.op.requester.slug;
        let (pinned, _) = self.state.mstore.lan_peer_pubkey_pin_since(slug).ok()??;
        self.state.mstore.lan_pin_installed(slug).ok()??;
        base64::engine::general_purpose::STANDARD.decode(pinned).ok().filter(|k| k.len() == 32)
    }

    /// The install a sync request's agent was bound to when this machine pinned its key, for when no certificate is cached (see [`Self::held_key`]).
    fn held_install(&self, key: &[u8]) -> Option<String> {
        use base64::Engine as _;
        if !self.op.op.starts_with("sync.") {
            return None;
        }
        let slug = &self.op.requester.slug;
        let (pinned, _) = self.state.mstore.lan_peer_pubkey_pin_since(slug).ok()??;
        if pinned != base64::engine::general_purpose::STANDARD.encode(key) {
            return None;
        }
        self.state.mstore.lan_pin_installed(slug).ok()?.map(|p| p.instance_id)
    }

    /// The caller a verified request stands for. The install is named by the certificate its agent's host
    /// issued, when this machine holds one; the request's own claim must agree with it. A certificate counts
    /// only if it certifies this agent's name and exactly this key, on the LAN channel, and is fresh
    /// (`lan_continuity::check_cert`).
    fn caller_for(&self, key: &[u8]) -> Result<RemoteCaller, RemoteOpResult> {
        let op = self.op;
        let cert = self
            .state
            .lan_discovery
            .cached_lan_cert(&op.requester.slug)
            .filter(|cert| crate::server::reactive::lan_continuity::check_cert(cert, &op.requester.slug, key, 0, self.now).is_ok());
        let held = if cert.is_none() { self.held_install(key) } else { None };
        let instance_id = match cert {
            Some(cert) if !op.requester.instance_id.is_empty() && cert.instance_id != op.requester.instance_id => {
                return Err(self.refuse("install_mismatch", "lan-verified"));
            }
            Some(cert) => cert.instance_id,
            None => match held {
                Some(install) if !op.requester.instance_id.is_empty() && install != op.requester.instance_id => {
                    return Err(self.refuse("install_mismatch", "lan-verified"));
                }
                Some(install) => install,
                None => String::new(),
            },
        };
        Ok(RemoteCaller {
            agent_uid: op.requester.agent_uid.clone(),
            slug: op.requester.slug.clone(),
            machine: machine_name(self.state, self.from),
            instance_id,
            install_trusted: false,
            verification: Verification::Lan,
            reason: op.reason.clone(),
        })
    }

    /// An operation that changes state, or reads account data, needs a caller whose install a certificate
    /// vouches for and this machine trusts.
    async fn vouch(&self, operation: &Op, caller: &mut RemoteCaller) -> Result<(), RemoteOpResult> {
        let proof = caller.verification.as_str();
        if !(operation.changes_state || operation.needs_approved_install) {
            return Ok(());
        }
        if caller.instance_id.is_empty() {
            return Err(self.refuse("needs_certificate", proof));
        }
        // A certificate any install can issue for itself proves nothing about who hosts the agent:
        // the install must be one this machine already trusts, as for moving a pinned key.
        if let Err(why) = crate::server::lan_watch::during("install trust check", crate::server::reactive::lan_continuity::instance_trust(self.state, &caller.instance_id)).await {
            tracing::info!(agent = %caller.slug, install = %caller.instance_id, %why, "remote operation refused: the install that vouches for the agent is not trusted here");
            return Err(self.refuse("install_not_trusted", proof));
        }
        caller.install_trusted = true;
        Ok(())
    }
}

/// What the requester is told of how the operation ended.
fn answer_of(ran: RemoteResult) -> RemoteOpResult {
    match ran {
        Ok(value) => RemoteOpResult::done(value),
        Err(refusal) if refusal.code == "failed" => RemoteOpResult::failed(&refusal.message),
        Err(refusal) => {
            let mut r = RemoteOpResult::refused(refusal.code);
            r.result = serde_json::json!({ "message": refusal.message });
            r
        }
    }
}

/// [`handle_remote_op`] without the HTTP: `now` is the clock and `started_at` when this srv began.
pub(super) async fn receive(
    state: &AppState,
    via: Option<ReactiveAuthVia>,
    from: Option<SocketAddr>,
    signed: SignedRemoteOp,
    now: i64,
    started_at: i64,
) -> RemoteOpResult {
    let op = &signed.op;
    let intake = Intake { state, from, now, who: format!("{}@{}", op.requester.slug, machine_name(state, from)), op };
    let key = match intake.verified_key(via, &signed, started_at).await {
        Ok(key) => key,
        Err(refused) => return refused,
    };
    let mut caller = match intake.caller_for(&key) {
        Ok(caller) => caller,
        Err(refused) => return refused,
    };
    let proof = caller.verification.as_str();
    let Some(operation) = lookup(&op.op) else {
        return intake.refuse("unknown_op", proof);
    };
    if let Err(refused) = intake.vouch(&operation, &mut caller).await {
        return refused;
    }
    let nonce_key = (op.requester.slug.to_ascii_lowercase(), op.nonce.clone());
    let repeated = operation.safe_to_repeat && seen_before(&nonce_key, now);
    if !operation.safe_to_repeat {
        match reserve(&nonce_key, sender_of(&caller), now) {
            Ok(Reservation::First) => {}
            Ok(Reservation::Repeat(first)) => return first,
            Err(why) => return intake.refuse(why, proof),
        }
    }
    let ran: RemoteResult = match tokio::time::timeout(RUN_TIMEOUT, crate::server::lan_watch::during(&format!("operation {}", op.op), (operation.run)(state, &caller, op.params.clone()))).await {
        Ok(ran) => ran,
        Err(_) => Err(crate::server::lan_watch::timed_out(super::RemoteRefusal::failed("the operation did not finish in time"))),
    };
    let mut result = answer_of(ran);
    result.audit_id = op.nonce.clone();
    if !repeated {
        audit(state, &caller.actor(), &op.op, proof, &result, &op.nonce, &op.reason);
    }
    settle(&nonce_key, &result);
    result
}

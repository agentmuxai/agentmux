//! Identity M4d-6 (`SPEC_AGENT_IDENTITY_CARRIED_NOT_DERIVED_2026_09_23.md`
//! §6.5.10): the LAN v2 signature, checked once the v1 LAN signature verified.
//! LAN peers are unauthenticated, so a UID it proves is recorded only as
//! claimed by that LAN path: never verified, never matched to a local row.
//! A sender that presents a UID and a v2 signature has made a claim, though: a
//! claim that does not hold up counts as a failed signature, like a name key
//! that does not match its pin.
//!
//! [`sign_at_origin`] is the sending half for an agent whose own process
//! signed nothing (`SPEC_LAN_JEKT_SIGNED_BY_SRV_2026_10_25.md`).

use super::{AppState, InjectionRequest};
use crate::server::lan_retry::{reach_of_unanswered_question, Reach};

/// [`sign_at_origin_why`], and one INFO line saying what became of the signature
/// of a request about to go to the LAN peer at `peer_url`.
pub(super) fn sign_and_log(
    mstore: &crate::backend::storage::store::Store,
    caller_uid: &str,
    req: InjectionRequest,
    peer_url: &str,
) -> InjectionRequest {
    let (req, signature) = sign_at_origin_why(mstore, caller_uid, req);
    tracing::info!(target = %req.target_agent, source = req.source_agent.as_deref().unwrap_or(""), peer = %peer_url, v2 = req.lan_sig_v2.is_some(), "LAN forward: {signature}");
    req
}

/// One INFO line for a request that arrived over the LAN: what was made of its signature. Called for
/// every request `deliver` takes, so it also tells `relay_watch` that the sender is reachable.
pub(super) fn log_receipt(req: &InjectionRequest) {
    crate::muxbus::relay_watch::heard_from(req.source_agent.as_deref(), &req.target_agent);
    if let Some(note) = receipt_note(req) {
        tracing::info!(target = %req.target_agent, source = req.source_agent.as_deref().unwrap_or(""), v2 = req.lan_sig_v2.is_some(), "LAN receipt: {note}");
    }
}

/// In a word, what the receiving side made of a LAN request's signature, for
/// the log line of every LAN receipt: a peer that sees `network-claimed` on a
/// message can then be told whether nothing was signed or nothing could be
/// checked. `None` for a request that did not arrive over the LAN.
pub(super) fn receipt_note(req: &InjectionRequest) -> Option<&'static str> {
    if req.delivery_tier.as_deref() != Some("lan") {
        return None;
    }
    // The gate checked this signature before it marked the message as theirs, and then cleared the verdict, which stands
    // for an agent of my own.
    if req.person_other() {
        return Some("signature verified, another person's agent");
    }
    Some(match req.lan_verified {
        Some(true) => "signature verified",
        Some(false) => "signature failed verification",
        None if req.lan_sig.is_none() => "unverified: no signature came with it",
        None if req.source_agent.as_deref().is_none_or(str::is_empty) => "unverified: signed, but names no sender",
        None => "unverified: signed, but no key for the sender was found among the LAN peers",
    })
}

/// Record `source_uid` as claimed by this LAN path when the answering peer
/// gave that UID's key for `claimed`, the `(name, uid)` pin matches, and the
/// v2 signature verifies under it. Only once the v1 check passed, so the
/// name pin already matched: the UID pin is set only beside it.
///
/// A request that carries both a UID and a v2 signature but fails any of those
/// checks (the peer gave another UID for the name, the pin holds a different
/// key, the signature does not verify, the pin store cannot be read) is no
/// longer verified: `lan_verified` becomes `Some(false)`. A request with no v2
/// at all is left as v1 decided it, and so is one whose peer gave no UID key
/// for a name that never gave one: there is nothing to contradict. Once a UID
/// is pinned under the name, the peer owes its key again: a cache that no
/// longer holds it is asked afresh (`name_key` must come back unchanged), and
/// an answer without it fails the jekt rather than fall back to v1.
pub(super) async fn claim_uid(state: &AppState, req: &mut InjectionRequest, claimed: &str, name_key: &[u8]) {
    if req.lan_verified != Some(true) {
        return;
    }
    super::lan_continuity::bind_after_verified(state, claimed, name_key).await;
    let (Some(sig), Some(uid)) = (req.lan_sig_v2.clone(), req.source_uid.clone().filter(|u| !u.is_empty())) else {
        return;
    };
    let record = crate::backend::agent_resolve::record_uid_fallback;
    let Some((answered_uid, key)) = uid_key_owed(state, claimed, name_key).await else {
        if state.mstore.lan_peer_uid_pin_exists(claimed).unwrap_or(true) {
            record("m4d.lan_v2_pinned_peer_gave_no_uid_key");
            req.lan_verified = Some(false);
        }
        return;
    };
    if answered_uid != uid {
        record("m4d.lan_v2_other_uid");
        req.lan_verified = Some(false);
        return;
    }
    use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
    let key_b64 = BASE64.encode(&key);
    // A UID key is pinned only once the message verifies under it, so a key a peer merely shows (after a
    // move cleared the UID pins, or for a UID not seen before) pins nothing.
    let verified = agentmux_common::jekt_sign::verify_lan_jekt_v2(
        &key,
        req.request_id.as_deref().unwrap_or(""),
        claimed,
        &uid,
        &req.target_agent,
        req.ts_secs.unwrap_or(0),
        &req.message,
        &sig,
    );
    if !verified {
        record("m4d.lan_v2_bad_sig");
        req.lan_verified = Some(false);
        return;
    }
    match state.mstore.lan_peer_uid_pin_get_or_set(claimed, &uid, &key_b64) {
        Ok(pinned) if pinned == key_b64 => req.lan_claimed_uid = uid,
        Ok(_) => {
            record("m4d.lan_v2_pin_mismatch");
            req.lan_verified = Some(false);
        }
        Err(_) => req.lan_verified = Some(false), // fail closed, as for the name pin
    }
}

/// The UID key the peer gave beside `claimed`'s name key: the cached answer,
/// or, when a UID is already pinned under the name and the cache has none, one
/// fresh ask.
async fn uid_key_owed(state: &AppState, claimed: &str, name_key: &[u8]) -> Option<(String, Vec<u8>)> {
    if let Some(answer) = state.lan_discovery.cached_lan_uid_key(claimed) {
        return Some(answer);
    }
    if !state.mstore.lan_peer_uid_pin_exists(claimed).unwrap_or(true) {
        return None;
    }
    state.lan_discovery.refetch_lan_uid_key(claimed, name_key, &state.local_http_client).await
}

/// The LAN forward of a jekt from an agent that signed nothing itself. A Codex
/// agent's jekts arrived at every LAN peer with no signature (so
/// `TRUST=network-claimed`, however good the receiver's checks) though srv held
/// the agent's key and its token named it. As for WAN
/// (`SPEC_WAN_JEKT_SIGNED_BY_SRV_2026_10_14.md` §3.1), srv signs, here at the
/// origin, for the agent the request's own token names, and only then:
///
/// 1. `caller_uid` is non-empty: this srv saw the agent's token, so this is
///    the origin, not a hop (a hop carries no `Caller`).
/// 2. The request is host-tier, as every origin request is.
/// 3. Nothing is signed yet: an agent's own `lan_sig` is never replaced.
/// 4. The token's row owns `source_agent` alone (`actor::wan_signer`).
///
/// It signs with that name's LAN key (v1), and with the UID-keyed key (v2) when
/// the sender carried no UID of its own, the same two signatures the MCP makes.
/// The receiver checks exactly what it checked before; nothing there changes.
/// Any unmet condition, or a missing key, returns the request as it came.
#[cfg(test)]
pub(super) fn sign_at_origin(
    mstore: &crate::backend::storage::store::Store,
    caller_uid: &str,
    req: InjectionRequest,
) -> InjectionRequest {
    sign_at_origin_why(mstore, caller_uid, req).0
}

/// [`sign_at_origin`], and in a word what became of the signature: the agent
/// signed it itself, srv signed it, or why neither (for the log line of a LAN
/// forward, so a peer that sees `network-claimed` can be explained).
pub(super) fn sign_at_origin_why(
    mstore: &crate::backend::storage::store::Store,
    caller_uid: &str,
    mut req: InjectionRequest,
) -> (InjectionRequest, &'static str) {
    if req.lan_sig.is_some() {
        return (req, "signed by the agent's own process");
    }
    if req.delivery_tier.as_deref() != Some("host") {
        return (req, "unsigned: a forwarded request, not the origin (not host-tier)");
    }
    let Some(signer) = crate::server::actor::wan_signer(mstore, caller_uid, &req).map(str::to_string) else {
        return (req, "unsigned: no agent token names the sender (or its row doesn't own the name alone)");
    };
    let Some(key) = mstore.agent_lan_key_ensure(&signer).ok().and_then(|k| agentmux_common::jekt_sign::decode_key(&k.private_key)) else {
        return (req, "unsigned: no LAN key for the sender");
    };
    let (msgid, ts) = msgid_and_ts(&req);
    let Some(sig) = agentmux_common::jekt_sign::sign_lan_jekt(&key, &msgid, &signer, &req.target_agent, ts, &req.message) else {
        return (req, "unsigned: signing failed");
    };
    req.request_id = Some(msgid.clone());
    req.ts_secs = Some(ts);
    req.lan_sig = Some(sig);
    if req.lan_sig_v2.is_none() && req.source_uid.as_deref().is_none_or(str::is_empty) {
        let uid_key = mstore.agent_uid_keys_ensure(caller_uid).ok().flatten()
            .and_then(|(keys, _)| agentmux_common::jekt_sign::decode_key(&keys.lan.private_key));
        if let Some(v2) = uid_key.and_then(|k| agentmux_common::jekt_sign::sign_lan_jekt_v2(&k, &msgid, &signer, caller_uid, &req.target_agent, ts, &req.message)) {
            req.source_uid = Some(caller_uid.to_string());
            req.lan_sig_v2 = Some(v2);
        }
    }
    tracing::info!(agent_id = %signer, "LAN jekt signed at the origin: the sender's process signed nothing");
    (req, "signed by srv at the origin")
}

/// What a LAN peer says it speaks for an agent: its `jekt_versions` and `jekt_features`.
pub(super) struct PeerJekt {
    pub versions: Vec<u64>,
    pub features: Vec<String>,
}

/// What the LAN peer at `url` says it speaks for `target` (its agent answer's `jekt_versions` and `jekt_features`), kept for a minute:
/// `None` when it says no version or the question went unanswered, which is a version 1 peer to this sender. `reach` says
/// [`Reach::Gone`] when the question met no connection, no answer in time or a 401: nothing that knows this key was asked.
pub(super) async fn peer_jekt(state: &AppState, url: &str, auth_key: &str, target: &str, reach: &mut Reach) -> Option<std::sync::Arc<PeerJekt>> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};
    type Seen = Mutex<HashMap<(String, String), (Instant, Option<std::sync::Arc<PeerJekt>>)>>;
    static SEEN: OnceLock<Seen> = OnceLock::new();
    let seen = SEEN.get_or_init(Default::default);
    let key = (url.to_string(), target.to_lowercase());
    if let Some((at, answer)) = seen.lock().ok()?.get(&key) {
        if at.elapsed() < Duration::from_secs(60) {
            return answer.clone();
        }
    }
    crate::backend::lan::envelope_send::may_send(url, crate::backend::lan::gate::Surface::Lookup).await.ok()?;
    let mut get = state.local_http_client.get(format!("{url}/agentmux/reactive/agent")).query(&[("id", target)]);
    if !auth_key.is_empty() {
        get = get.header(agentmux_common::AUTH_KEY_HEADER, auth_key);
    }
    let resp = match crate::backend::lan::envelope_send::attach(get, url).send().await {
        Ok(resp) => resp,
        Err(e) => {
            *reach = reach_of_unanswered_question(&e);
            return None;
        }
    };
    if !resp.status().is_success() {
        if resp.status() == reqwest::StatusCode::UNAUTHORIZED {
            *reach = Reach::Gone;
        }
        return None;
    }
    let body = resp.json::<serde_json::Value>().await.ok()?;
    let versions = body.get("jekt_versions").and_then(|v| v.as_array()).map(|v| v.iter().filter_map(|n| n.as_u64()).collect::<Vec<_>>());
    let features = body.get("jekt_features").and_then(|v| v.as_array()).map(|v| v.iter().filter_map(|n| n.as_str().map(str::to_string)).collect::<Vec<_>>());
    let peer = versions.map(|versions| std::sync::Arc::new(PeerJekt { versions, features: features.unwrap_or_default() }));
    if let Ok(mut seen) = seen.lock() {
        if seen.len() > 512 {
            seen.clear();
        }
        seen.insert(key, (Instant::now(), peer.clone()));
    }
    peer
}

/// A message from an agent here, for the LAN peer at `peer_url`: when the peer says it speaks Jekt v2 and nothing in the request
/// stops it, the text becomes a signed envelope (`backend::jekt_v2`) and the signatures that covered the old text are dropped, so
/// [`sign_and_log`] makes them again over the new one. Anything else goes as it came: a peer that says nothing, a message with
/// files, one this srv did not see the sender's token for, or one the envelope cannot hold. `reach` is [`peer_jekt`]'s.
pub(super) async fn wrap_for_peer(
    state: &AppState,
    caller_uid: &str,
    req: InjectionRequest,
    peer_url: &str,
    peer_auth_key: &str,
    reach: &mut Reach,
) -> InjectionRequest {
    let (target, asked_quote) = (req.target_agent.clone(), crate::backend::jekt_v2::Terms::of(&req).quote_of.is_some());
    // Boxed: the delivery path is awaited from a test's own thread, and what this future holds is not worth its stack.
    let out = Box::pin(wrap_for_peer_inner(state, caller_uid, req, peer_url, peer_auth_key, reach)).await;
    if asked_quote && !out.message.starts_with(crate::backend::jekt_v2::PREFIX) {
        // Version 1 carries no quote: the words arrive as the sender's claim only.
        tracing::warn!(target = %target, peer = %peer_url, "a quote was asked for and goes without: the message did not go as a Jekt v2 envelope to this peer");
    }
    out
}

async fn wrap_for_peer_inner(
    state: &AppState,
    caller_uid: &str,
    mut req: InjectionRequest,
    peer_url: &str,
    peer_auth_key: &str,
    reach: &mut Reach,
) -> InjectionRequest {
    use crate::backend::jekt_v2;
    if req.delivery_tier.as_deref() != Some("host") || req.files.is_some() || req.message.starts_with(jekt_v2::PREFIX) || req.message.starts_with(crate::backend::jekt_receipts::PREFIX) {
        return req;
    }
    let Some(signer) = crate::server::actor::wan_signer(&state.mstore, caller_uid, &req).map(str::to_string) else {
        return req;
    };
    let request = serde_json::to_string(&req).ok();
    let peer = peer_jekt(state, peer_url, peer_auth_key, &req.target_agent, reach).await;
    if !jekt_v2::peer_speaks_v2(peer.as_ref().map(|p| p.versions.as_slice())) {
        return req;
    }
    let resend = peer.as_ref().is_some_and(|p| p.features.iter().any(|f| f == jekt_v2::RESEND_FEATURE));
    let Some(seed) = state.mstore.agent_lan_key_ensure(&signer).ok().and_then(|k| agentmux_common::jekt_sign::decode_key(&k.private_key)) else {
        return req;
    };
    let Some(instance) = crate::backend::storage::wan_identity::global().and_then(|w| w.instance_get().ok().flatten()) else {
        return req;
    };
    let instance_id = instance.instance_id.clone();
    let (msgid, ts) = msgid_and_ts(&req);
    let mut terms = crate::backend::jekt_v2::Terms::of(&req);
    // A full outbox takes no new message and drops none (Jekt 2.1, section 4.8): the sender is told, before anything is made or recorded. A message that already has its entry (tried on another candidate) reuses that entry instead.
    if !crate::backend::jekt_outbox::may_send(&msgid) {
        refuse_forward(&msgid, "outbox_full", "this machine keeps as many Jekt messages waiting for a receipt as it may: send it again when some have been answered");
        req.request_id = Some(msgid);
        return req;
    }
    // A message that asks for a sensitive action goes only to a machine that checks a chain (Jekt 2.2, section 7).
    if terms.action.is_some() && !peer.as_ref().is_some_and(|p| p.features.iter().any(|f| f == jekt_v2::CHAIN_FEATURE)) {
        refuse_forward(&msgid, "not_sent", "that machine does not check a signed chain (Jekt 2.2), and a message that asks for a `sensitive_action` goes only to one that does");
        req.request_id = Some(msgid);
        return req;
    }
    // Kept in the outbox, a message lives as long as its sender said, or a day (Jekt 2.1, section 4.1).
    terms.expires_in = terms.expires_in.or(Some(crate::backend::jekt_outbox::LIFETIME_SECS));
    // A peer that orders gets each message numbered in its conversation (Jekt 2.1, section 5.1); one that does not is sent no number.
    // A number is taken here, before the envelope is made: if making it then fails, a number this call took
    // fresh goes back (`give_back`), or the receiver would wait out its ordering timeout for a number that
    // never arrives. A number an earlier candidate already gave this message is not fresh, and never goes
    // back: it stays on the message that was made with it.
    let mut taken: Option<(String, String, u64)> = None;
    if peer.as_ref().is_some_and(|p| p.features.iter().any(|f| f == jekt_v2::SEQ_FEATURE)) {
        let conversation = format!("{signer}\n{}\n{}\n{}", instance.instance_id, req.target_agent, terms.thread.unwrap_or(""));
        match state.mstore.jekt_seq_take(&conversation, &msgid, ts) {
            Ok(took) => {
                terms.seq = took.map(|(n, _)| n);
                taken = took.filter(|(_, fresh)| *fresh).map(|(n, _)| (conversation, msgid.clone(), n));
            }
            Err(e) => tracing::warn!(msg = %msgid, error = %e, "[lan_v2] could not take the conversation number: the message goes to this peer without one"),
        }
    }
    let known_as = crate::server::lan_pairing::known_as_at(state, peer_auth_key);
    let quote = crate::backend::jekt_quotes::for_send_as(&signer, terms.quote_of, &msgid, &req.target_agent, ts, Some(&instance.private_key), known_as.as_deref());
    // The signed chain of what the agent acts on, made from this machine's record of the delivery (Jekt 2.2): a message that asks for a
    // sensitive action is not sent without it.
    let chain = match crate::backend::jekt_chain::for_send_as(&signer, &terms, &msgid, &req.target_agent, ts, Some(&instance.private_key), known_as.as_deref()) {
        Ok(chain) => chain,
        Err(why) => {
            give_back(&state.mstore, &taken);
            refuse_forward(&msgid, "not_sent", &why);
            req.request_id = Some(msgid);
            return req;
        }
    };
    let outgoing = jekt_v2::Outgoing {
        msgid: &msgid,
        source: &signer,
        target: &req.target_agent,
        instance_id: &instance.instance_id,
        created: ts,
        text: &req.message,
        priority: req.priority.as_deref(),
        terms: crate::backend::jekt_v2::Terms { quote: quote.as_ref(), chain: chain.as_ref(), ..terms },
        in_reply_to: req.in_reply_to.as_deref(),
    };
    let Some(wire) = jekt_v2::wrap(&outgoing, &seed) else {
        give_back(&state.mstore, &taken);
        return req;
    };
    let wire = jekt_v2::with_cert(&wire, &seed, &instance.private_key, &signer, ts);
    if let Some(request) = request {
        crate::backend::jekt_outbox::register(&request, caller_uid, &msgid, &wire, resend, ts);
    }
    req.request_id = Some(msgid);
    req.ts_secs = Some(ts);
    req.message = wire;
    (req.lan_sig, req.lan_sig_v2, req.source_uid) = (None, None, None);
    req
}

/// A conversation number taken for a message that was never made (its chain or envelope could not be built) goes
/// back to the counter: a number burned with no message behind it leaves a gap the receiver waits out its ordering
/// timeout for. `taken` is (conversation, msgid, number) as [`wrap_for_peer_inner`] took it.
fn give_back(store: &crate::backend::storage::store::Store, taken: &Option<(String, String, u64)>) {
    if let Some((conversation, msgid, seq)) = taken {
        if let Err(e) = store.jekt_seq_give_back(conversation, msgid, *seq) {
            tracing::warn!(msg = %msgid, error = %e, "[lan_v2] could not give back the conversation number of a message that was never made");
        }
    }
}

/// Messages this machine will not forward, by id, and why: set where the message is made, taken where it would be sent. Kept off the request,
/// which the delivery futures carry by value and which must not grow.
fn refused_forwards() -> std::sync::MutexGuard<'static, std::collections::HashMap<String, (&'static str, String)>> {
    static MAP: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<String, (&'static str, String)>>> = std::sync::LazyLock::new(Default::default);
    MAP.lock().unwrap_or_else(|e| e.into_inner())
}

fn refuse_forward(msgid: &str, code: &'static str, why: &str) {
    let mut map = refused_forwards();
    if map.len() >= 1_000 {
        map.clear(); // an entry is taken in the same send it is made in; this only bounds a mistake
    }
    map.insert(msgid.to_string(), (code, why.to_string()));
}

/// Why `req` is not forwarded, if it was refused when it was made (`refuse_forward`): said once.
pub(super) fn refused_forward(req: &InjectionRequest) -> Option<(&'static str, String)> {
    refused_forwards().remove(req.request_id.as_deref()?)
}

/// The answer to the sending agent for a message this machine will not forward.
pub(super) fn refusal(req: &InjectionRequest, (code, why): &(&str, String)) -> serde_json::Value {
    serde_json::json!({
        "success": false,
        "refused": true,
        "refused_reason": code,
        "request_id": req.request_id.clone().unwrap_or_default(),
        "error": why,
        "timestamp": agentmux_common::time::now_ms_u64(),
    })
}

/// The message of an outbox row, as an envelope for its next attempt (Jekt 2.1, section 3): the same id and words, a new `created` and
/// `attempt`, what the first envelope fixed said again, and a new signature. `None` when it can no longer be made (its agent is
/// gone, or has no key).
pub(super) fn wrap_again(state: &AppState, row: &crate::backend::jekt_outbox::Row, mut req: InjectionRequest) -> Option<InjectionRequest> {
    use crate::backend::jekt_v2;
    let signer = crate::server::actor::wan_signer(&state.mstore, &row.caller_uid, &req).map(str::to_string)?;
    let seed = state.mstore.agent_lan_key_ensure(&signer).ok().and_then(|k| agentmux_common::jekt_sign::decode_key(&k.private_key))?;
    let instance = crate::backend::storage::wan_identity::global().and_then(|w| w.instance_get().ok().flatten())?;
    let (msgid, ts) = (row.state.msg.clone(), agentmux_common::time::now_secs());
    let outgoing = jekt_v2::Outgoing {
        msgid: &msgid,
        source: &signer,
        target: &req.target_agent,
        instance_id: &instance.instance_id,
        created: ts,
        text: &req.message,
        priority: req.priority.as_deref(),
        terms: jekt_v2::Terms { quote: None, ..jekt_v2::Terms::of(&req) },
        in_reply_to: req.in_reply_to.as_deref(),
    };
    let wire = jekt_v2::wrap_again(&outgoing, &seed, &row.again())?;
    let wire = jekt_v2::with_cert(&wire, &seed, &instance.private_key, &signer, ts);
    req.request_id = Some(msgid);
    req.ts_secs = Some(ts);
    req.message = wire;
    req.resent = true;
    (req.lan_sig, req.lan_sig_v2, req.source_uid) = (None, None, None);
    Some(req)
}

/// The message id and time a signature covers. The MCP sets both; a sender that did not (a shell's
/// `muxsh agent send`) gets them here, so the signature has something to cover.
fn msgid_and_ts(req: &InjectionRequest) -> (String, i64) {
    let msgid = req.request_id.clone().filter(|m| !m.is_empty()).unwrap_or_else(|| {
        static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        format!("{}-{}-s{n}", agentmux_common::time::now_ms_u64(), std::process::id())
    });
    (msgid, req.ts_secs.filter(|t| *t > 0).unwrap_or_else(agentmux_common::time::now_secs))
}

/// The same-machine, other-instance counterpart of [`sign_at_origin`]: the cross-channel signatures
/// (`channel_sig`, and `channel_sig_v2` when the sender carried no UID of its own) for an agent whose own
/// process signed nothing, so the receiving instance still finds a published key's signature on it. The
/// conditions are `sign_at_origin`'s, and a signature already there is never replaced.
pub(super) fn channel_sign_at_origin(
    mstore: &crate::backend::storage::store::Store,
    caller_uid: &str,
    mut req: InjectionRequest,
) -> InjectionRequest {
    if req.channel_sig.is_some() || req.delivery_tier.as_deref() != Some("host") {
        return req;
    }
    let Some(signer) = crate::server::actor::wan_signer(mstore, caller_uid, &req).map(str::to_string) else {
        return req;
    };
    let Some(key) = mstore.agent_lan_key_ensure(&signer).ok().and_then(|k| agentmux_common::jekt_sign::decode_key(&k.private_key)) else {
        return req;
    };
    let (msgid, ts) = msgid_and_ts(&req);
    let channel = crate::backend::reactive::registry::local_channel_id();
    let Some(sig) = agentmux_common::jekt_sign::sign_channel_jekt(&key, &msgid, &signer, &channel, &req.target_agent, ts, &req.message) else {
        return req;
    };
    req.request_id = Some(msgid.clone());
    req.ts_secs = Some(ts);
    req.channel_sig = Some(sig);
    if req.channel_sig_v2.is_none() && req.source_uid.as_deref().is_none_or(str::is_empty) {
        let uid_key = mstore.agent_uid_keys_ensure(caller_uid).ok().flatten()
            .and_then(|(keys, _)| agentmux_common::jekt_sign::decode_key(&keys.lan.private_key));
        if let Some(v2) = uid_key.and_then(|k| agentmux_common::jekt_sign::sign_channel_jekt_v2(&k, &msgid, &signer, caller_uid, &channel, &req.target_agent, ts, &req.message)) {
            req.source_uid = Some(caller_uid.to_string());
            req.channel_sig_v2 = Some(v2);
        }
    }
    req.source_channel = Some(channel);
    tracing::info!(agent_id = %signer, "cross-channel jekt signed at the origin: the sender's process signed nothing");
    req
}

#[cfg(test)]
#[path = "../tests/reactive/lan_v2_tests.rs"]
mod tests;

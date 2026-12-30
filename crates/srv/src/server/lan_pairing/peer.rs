// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What the other machine calls while it pairs (`POST /agentmux/lan/pair/<message>`). Each body is one signed message
//! (`backend::lan::pairing::wire`); each handler checks the signature, that the message names this install, the session and the step, and
//! then lets the session state machine decide. None of them does anything for a person: the hello only waits to be shown.

use std::net::SocketAddr;

use axum::extract::{ConnectInfo, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::Json;

use super::{clean, me, no, nonce_of, now, ok, peer_of, post, publish, refused, registry, Me};
use crate::backend::lan::pairing::code::Party;
use crate::backend::lan::pairing::wire::{self, AbortData, AcceptData, AnswerData, HelloData, NoticeData, Opened, RevealData, SealData, Signed};
use crate::backend::storage::wan_identity::pairings::Relation;
use crate::server::AppState;

async fn me_or(state: &AppState) -> Result<Me, Response> {
    me(state).await.map_err(|why| no(StatusCode::SERVICE_UNAVAILABLE, &why))
}

fn open<T: serde::de::DeserializeOwned>(msg: &Signed, kind: &str, me: &Me) -> Result<Opened<T>, Response> {
    wire::open(msg, kind, &me.id, now()).map_err(|e| no(StatusCode::FORBIDDEN, e.reason()))
}

/// `POST /agentmux/lan/pair/hello`: a machine asks to pair. Nothing happens until the person here presses Pair.
pub(crate) async fn handle_hello(State(state): State<AppState>, ConnectInfo(addr): ConnectInfo<SocketAddr>, Json(msg): Json<Signed>) -> Response {
    let me = match me_or(&state).await {
        Ok(me) => me,
        Err(r) => return r,
    };
    let opened: Opened<HelloData> = match open(&msg, wire::HELLO, &me) {
        Ok(o) => o,
        Err(r) => return r,
    };
    let (from, d) = (opened.head.from.clone(), opened.data);
    if d.commit.len() != 64 || !d.commit.bytes().all(|b| b.is_ascii_hexdigit()) || opened.head.sid.len() != 32 || !opened.head.sid.bytes().all(|b| b.is_ascii_hexdigit()) {
        return no(StatusCode::BAD_REQUEST, "the pairing request is malformed");
    }
    if super::wan(&state).is_some_and(|w| w.lan_pairing_get(&from).ok().flatten().is_some()) {
        return no(StatusCode::CONFLICT, "this machine is already paired with that one: unpair it first");
    }
    let mut peer = match peer_of(&from, opened.key, &d.person_id, &d.name, &d.host, &d.seal_pub, &d.seal_sig) {
        Ok(p) => p,
        Err(why) => return no(StatusCode::BAD_REQUEST, why),
    };
    peer.same_account = me.same_account_as(&peer.person_id, &opened.head.sid, &from, &d.account_proof);
    let person_id = peer.person_id.clone();
    let sid = opened.head.sid;
    if let Err(why) = registry().on_hello(now(), sid.clone(), Some(addr.ip()), peer, d.commit.to_ascii_lowercase()) {
        return refused(&why);
    }
    super::watch(&state, &me, &sid, &from);
    publish(&state, &from, &person_id, "requested", "another machine wants to pair");
    ok(serde_json::json!({}))
}

/// `POST /agentmux/lan/pair/accept`: the machine that was asked pressed Pair. Its nonce arrives, the code is known, and this side reveals its own.
pub(crate) async fn handle_accept(State(state): State<AppState>, Json(msg): Json<Signed>) -> Response {
    let me = match me_or(&state).await {
        Ok(me) => me,
        Err(r) => return r,
    };
    let opened: Opened<AcceptData> = match open(&msg, wire::ACCEPT, &me) {
        Ok(o) => o,
        Err(r) => return r,
    };
    let (from, sid, d) = (opened.head.from.clone(), opened.head.sid.clone(), opened.data);
    let Some(nonce_b) = nonce_of(&d.nonce) else { return no(StatusCode::BAD_REQUEST, "the pairing answer is malformed") };
    let mut peer = match peer_of(&from, opened.key, &d.person_id, &d.name, &d.host, &d.seal_pub, &d.seal_sig) {
        Ok(p) => p,
        Err(why) => return no(StatusCode::BAD_REQUEST, why),
    };
    peer.same_account = me.same_account_as(&peer.person_id, &sid, &from, &d.account_proof);
    let person_id = peer.person_id.clone();
    let revealed = registry().on_accept(&sid, peer, nonce_b, Party { id: &me.id, key: &me.key }, now());
    let nonce_a = match revealed {
        Ok(n) => n,
        Err(why) => return refused(&why),
    };
    publish(&state, &from, &person_id, "progress", "the code is ready");
    // Answer at once; the nonce goes in a message of its own, so neither machine waits on the other inside a request.
    let reveal = wire::sign(&me.seed, wire::REVEAL, &me.head(&sid, &from), &RevealData { nonce: hex::encode(nonce_a) });
    tokio::spawn(async move {
        let Some(peer) = super::peer_on_network(&state, &from) else { return };
        if let Err(why) = post(&state, &peer, "reveal", &reveal).await {
            registry().cancel(&sid, &why, now());
            publish(&state, &from, &person_id, "failed", &why);
        }
    });
    ok(serde_json::json!({}))
}

/// `POST /agentmux/lan/pair/reveal`: the asking machine's nonce. A nonce that does not open its commitment ends the session.
pub(crate) async fn handle_reveal(State(state): State<AppState>, Json(msg): Json<Signed>) -> Response {
    let me = match me_or(&state).await {
        Ok(me) => me,
        Err(r) => return r,
    };
    let opened: Opened<RevealData> = match open(&msg, wire::REVEAL, &me) {
        Ok(o) => o,
        Err(r) => return r,
    };
    let Some(nonce_a) = nonce_of(&opened.data.nonce) else { return no(StatusCode::BAD_REQUEST, "the pairing message is malformed") };
    let from = opened.head.from.clone();
    let result = registry().on_reveal(&opened.head.sid, &from, nonce_a, Party { id: &me.id, key: &me.key }, now());
    let person_id = registry().peer(&opened.head.sid).map(|p| p.person_id).unwrap_or_default();
    match result {
        Ok(()) => {
            publish(&state, &from, &person_id, "progress", "type the code shown on the other machine");
            ok(serde_json::json!({}))
        }
        Err(why) => {
            publish(&state, &from, &person_id, "failed", &why.reason());
            refused(&why)
        }
    }
}

/// `POST /agentmux/lan/pair/answer`: one person's answer. On the asking side it is the asked person's, sent once the code matched; on the asked
/// side it is the asking person's, with their sealing record, and it completes the pairing here.
pub(crate) async fn handle_answer(State(state): State<AppState>, Json(msg): Json<Signed>) -> Response {
    let me = match me_or(&state).await {
        Ok(me) => me,
        Err(r) => return r,
    };
    let opened: Opened<AnswerData> = match open(&msg, wire::ANSWER, &me) {
        Ok(o) => o,
        Err(r) => return r,
    };
    let (from, sid) = (opened.head.from.clone(), opened.head.sid.clone());
    let Some(view) = registry().get(&sid) else { return no(StatusCode::NOT_FOUND, "there is no such pairing") };
    let person_id = view.person_id.clone();
    match (view.role, opened.data.seal) {
        (crate::backend::lan::pairing::session::Role::Asking, None) => {
            if let Err(why) = registry().on_their_answer(&sid, &from, opened.data.relation, &opened.data.proof, now()) {
                publish(&state, &from, &person_id, "failed", &why.reason());
                return refused(&why);
            }
            publish(&state, &from, &person_id, "progress", "the other person answered");
            ok(serde_json::json!({}))
        }
        (crate::backend::lan::pairing::session::Role::Asked, Some(record)) => finish_asked(&state, &me, &sid, &from, opened.data.relation, &record).await,
        _ => no(StatusCode::CONFLICT, "that is not the next step of this pairing"),
    }
}

/// The asked side, once the asking person's answer and record arrived: both answers are known, so the record is checked and kept, and this side's own is sent.
async fn finish_asked(state: &AppState, me: &Me, sid: &str, from: &str, theirs: Relation, record: &Signed) -> Response {
    let relation = match registry().on_final_answer(sid, from, theirs) {
        Ok(r) => r,
        Err(why) => return refused(&why),
    };
    let Some(peer) = registry().peer(sid) else { return no(StatusCode::NOT_FOUND, "there is no such pairing") };
    if let Err(why) = super::ops::finish(state, me, sid, &peer, relation, record) {
        registry().cancel(sid, &why, now());
        publish(state, from, &peer.person_id, "failed", &why);
        return no(StatusCode::FORBIDDEN, &why);
    }
    let Some(mine) = super::ops::signed_record(me, &peer, relation) else { return no(StatusCode::INTERNAL_SERVER_ERROR, "this machine's sealing key could not be made") };
    let seal = wire::sign(&me.seed, wire::SEAL, &me.head(sid, from), &SealData { seal: mine });
    let (state, from, sid) = (state.clone(), from.to_string(), sid.to_string());
    tokio::spawn(async move {
        if let Some(peer) = super::peer_on_network(&state, &from) {
            if let Err(why) = post(&state, &peer, "seal", &seal).await {
                tracing::warn!(reason = %why, session = %sid, "lan pairing: the sealing record did not reach the peer");
            }
        }
    });
    ok(serde_json::json!({}))
}

/// `POST /agentmux/lan/pair/seal`: the asked machine's sealing record, the last message: the asking side keeps its pairing.
pub(crate) async fn handle_seal(State(state): State<AppState>, Json(msg): Json<Signed>) -> Response {
    let me = match me_or(&state).await {
        Ok(me) => me,
        Err(r) => return r,
    };
    let opened: Opened<SealData> = match open(&msg, wire::SEAL, &me) {
        Ok(o) => o,
        Err(r) => return r,
    };
    let (from, sid) = (opened.head.from.clone(), opened.head.sid.clone());
    let Some(peer) = registry().peer(&sid).filter(|p| p.install_id == from) else { return no(StatusCode::NOT_FOUND, "there is no such pairing") };
    let relation = {
        let r = registry();
        match (r.get(&sid), r.relation_of(&sid)) {
            (Some(v), Some(rel)) if v.phase == crate::backend::lan::pairing::session::Phase::Sealing && v.role == crate::backend::lan::pairing::session::Role::Asking => rel,
            _ => return no(StatusCode::CONFLICT, "that is not the next step of this pairing"),
        }
    };
    match super::ops::finish(&state, &me, &sid, &peer, relation, &opened.data.seal) {
        Ok(()) => ok(serde_json::json!({})),
        Err(why) => {
            registry().cancel(&sid, &why, now());
            publish(&state, &from, &peer.person_id, "failed", &why);
            no(StatusCode::FORBIDDEN, &why)
        }
    }
}

/// `POST /agentmux/lan/pair/abort`: the other machine's person cancelled, or its side failed.
pub(crate) async fn handle_abort(State(state): State<AppState>, Json(msg): Json<Signed>) -> Response {
    let me = match me_or(&state).await {
        Ok(me) => me,
        Err(r) => return r,
    };
    let opened: Opened<AbortData> = match open(&msg, wire::ABORT, &me) {
        Ok(o) => o,
        Err(r) => return r,
    };
    let from = opened.head.from.clone();
    let why = clean(&opened.data.reason, 160);
    let why = if why.is_empty() { "the other machine ended the pairing".to_string() } else { format!("the other machine ended the pairing: {why}") };
    let person_id = registry().peer(&opened.head.sid).map(|p| p.person_id).unwrap_or_default();
    if registry().on_abort(&opened.head.sid, &from, &why, now()) {
        publish(&state, &from, &person_id, "failed", &why);
    }
    ok(serde_json::json!({}))
}

/// `POST /agentmux/lan/pair/status`: the asking machine, still waiting for Pair to be pressed, asks whether this side failed to connect back
/// to it. It is told that and nothing else.
pub(crate) async fn handle_status(State(state): State<AppState>, Json(msg): Json<Signed>) -> Response {
    let me = match me_or(&state).await {
        Ok(me) => me,
        Err(r) => return r,
    };
    let opened: Opened<NoticeData> = match open(&msg, wire::STATUS, &me) {
        Ok(o) => o,
        Err(r) => return r,
    };
    let unreached = registry().unreached(&opened.head.sid, &opened.head.from);
    ok(serde_json::json!({ "unreached": unreached }))
}

/// `POST /agentmux/lan/pair/unpair`: a paired install ended the pairing.
pub(crate) async fn handle_unpair(State(state): State<AppState>, Json(msg): Json<Signed>) -> Response {
    match me_or(&state).await {
        Ok(me) => super::ops::on_notice(&state, &me, &msg),
        Err(r) => r,
    }
}

/// `POST /agentmux/lan/pair/share`: the agents a paired person shares with this machine.
pub(crate) async fn handle_share(State(state): State<AppState>, Json(msg): Json<Signed>) -> Response {
    match me_or(&state).await {
        Ok(me) => super::ops::on_share(&state, &me, &msg),
        Err(r) => r,
    }
}

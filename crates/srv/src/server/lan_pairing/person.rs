// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What the person does while they pair, from the app: `POST /api/v1/host/lan_pairing` (the desktop, relayed by the host with its own token) and
//! `POST /api/v1/person/lan_pairing` (the confirmed browser session of a Headless instance). The instance key, which every agent holds, is
//! not enough for either, and MuxAPI has no action for any of it (`SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE` section 4.4).

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use axum::{Extension, Json};
use serde::Deserialize;
use serde_json::{json, Value};

use super::{ip_of, new_sid, no, now, ok, peer_on_network, post, publish, refused, registry, wan, Me};
use crate::backend::lan::pairing::code;
use crate::backend::lan::pairing::wire::{self, AbortData, AcceptData, AnswerData, HelloData};
use crate::backend::lan::pairing::session::{Phase, Role};
use crate::backend::storage::wan_identity::pairings::Relation;
use crate::server::AppState;

/// One thing the person did. Only the fields an action uses are read.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct Action {
    pub action: String,
    #[serde(default)]
    pub sid: String,
    #[serde(default)]
    pub install_id: String,
    #[serde(default)]
    pub code: String,
    #[serde(default)]
    pub same: bool,
    #[serde(default)]
    pub relation: Option<Relation>,
    #[serde(default)]
    pub nickname: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub agents: Vec<String>,
}

/// `POST /api/v1/host/lan_pairing`.
pub(crate) async fn handle_host_lan_pairing(State(state): State<AppState>, headers: HeaderMap, Json(action): Json<Action>) -> Response {
    if !crate::server::ui_handlers::from_host(&state, &headers).await {
        return no(StatusCode::FORBIDDEN, "only the AgentMux host can pair this machine");
    }
    act(&state, action).await
}

/// `POST /api/v1/person/lan_pairing`: the same, from the person's own confirmed browser on a Headless instance, which has no host.
pub(crate) async fn handle_person_lan_pairing(State(state): State<AppState>, session: Option<Extension<crate::server::local_session::SessionId>>, Json(action): Json<Action>) -> Response {
    if let Err(refused) = crate::server::local_session_routes::require_person(session.as_ref().map(|s| &s.0)) {
        return refused;
    }
    act(&state, action).await
}

pub(crate) async fn act(state: &AppState, a: Action) -> Response {
    let me = match super::me(state).await {
        Ok(me) => me,
        Err(why) => return no(StatusCode::SERVICE_UNAVAILABLE, &why),
    };
    match a.action.as_str() {
        "list" => list(state, &me).await,
        "new_id" => new_id(state, &me).await,
        "people" => ok(json!({ "people": super::lists::people_now(state) })),
        "peers" => ok(json!({ "peers": super::lists::peers_now(state).await })),
        "legacy_mine" => super::legacy::confirm(state, &me, &a.install_id, Relation::Own).await,
        "legacy_other" => super::legacy::confirm(state, &me, &a.install_id, Relation::Other).await,
        "legacy_unpair" => super::legacy::forget(state, &a.install_id),
        "ask" => ask(state, &me, &a.install_id).await,
        "accept" => accept(state, &me, &a.sid).await,
        "ignore" => {
            let ignored = registry().ignore(&a.sid);
            if ignored { ok(json!({})) } else { no(StatusCode::NOT_FOUND, "there is no such request") }
        }
        "code" => type_code(state, &a.sid, &a.code),
        "show_here" => match registry().show_here(&a.sid, now()) {
            Ok(code) => ok(json!({ "code": code })),
            Err(why) => refused(&why),
        },
        "compare" => compare(state, &a.sid, a.same),
        "answer" => answer(state, &me, &a).await,
        "cancel" => cancel(state, &me, &a.sid).await,
        "unpair" => super::ops::unpair(state, &me, &a.install_id).await,
        "nickname" => nickname(state, &a.install_id, &a.nickname),
        "rename_me" => rename_me(state, &a.name),
        "share" => match super::ops::share(state, &me, &a.install_id, &a.agents).await {
            Ok(done) => ok(json!({ "shared": done.shared, "not_shared": done.not_shared })),
            Err(why) => no(StatusCode::CONFLICT, &why),
        },
        other => no(StatusCode::BAD_REQUEST, &format!("unknown action {other:?}")),
    }
}

/// The paired computers as the page lists them. `handle` is how a message is addressed to another person's agents
/// (`name@handle`), which the name they go by may not be.
pub(crate) fn pairings_listed(state: &AppState) -> Vec<Value> {
    let store = wan(state);
    let all = store.as_ref().map(|w| w.lan_pairings_list().unwrap_or_default()).unwrap_or_default();
    all.iter()
        .map(|p| {
            // What this machine shares with that person, and what that install shares with this one.
            let mine = store.as_ref().and_then(|w| w.lan_shares_get(&p.person_id, crate::server::lan_gate::people::SHARE_AGENT).ok()).unwrap_or_default();
            let theirs: Vec<String> = store.as_ref().and_then(|w| w.lan_person_agents_list(&p.install_id).ok()).unwrap_or_default().into_iter().map(|(name, _)| name).collect();
            let again = crate::server::lan_gate::people::unclear_shares(state, &p.person_id);
            let handle = (p.relation == Relation::Other).then(|| crate::server::lan_gate::people::handle_for(state, p, &all));
            json!({ "handle": handle, "choose_again": again, "install_id": p.install_id, "host": p.host_hint, "person_id": p.person_id, "name": p.person_name, "nickname": p.nickname, "relation": p.relation, "made": p.made.as_str(), "paired_at": p.paired_at, "last_seen_at": p.last_seen_at, "shared": mine, "shared_with_me": theirs })
        })
        .collect()
}

/// The sessions (open, and failed ones kept for a while), the pairings and this machine's own person.
async fn list(state: &AppState, me: &Me) -> Response {
    let pairings = pairings_listed(state);
    let sessions = {
        let mut r = registry();
        r.sweep(now());
        r.list(now())
    };
    // At "whose computer is this": say when both go by one person id, and what keeps this computer from taking a new one.
    let sessions: Vec<_> = sessions
        .into_iter()
        .map(|s| {
            let shared = matches!(s.phase, Phase::Relation) && s.person_id == me.person_id;
            let mut listed = json!(s);
            if shared {
                listed["shared_id"] = json!(true);
                listed["new_id_blocked"] = json!(new_id_blocked(state, me));
            }
            listed
        })
        .collect();
    let refusals: Vec<_> = crate::server::lan_gate::refusals::list().into_iter().map(|r| json!({ "install_id": r.install_id, "count": r.count, "last_at": r.last_at, "reason": r.reason })).collect();
    let legacy = super::legacy::list(state).await;
    ok(json!({ "me": { "install_id": me.id, "person_id": me.person_id, "name": me.name }, "sessions": sessions, "pairings": pairings, "refusals": refusals, "legacy": legacy }))
}

/// The person pressed Pair on a machine that is listed: a session, and the hello.
async fn ask(state: &AppState, me: &Me, install_id: &str) -> Response {
    let Some(peer) = peer_on_network(state, install_id) else { return no(StatusCode::NOT_FOUND, "that machine is not on the network now") };
    if wan(state).is_some_and(|w| w.lan_pairing_get(install_id).ok().flatten().is_some()) {
        return no(StatusCode::CONFLICT, "that machine is already paired with this one");
    }
    let Some((seal_pub, seal_sig)) = crate::backend::lan_seal::offer(&me.seed) else { return no(StatusCode::INTERNAL_SERVER_ERROR, "this machine's sealing key could not be made") };
    let nonce = code::fresh_nonce();
    let sid = new_sid();
    if let Err(why) = registry().ask(now(), sid.clone(), install_id, ip_of(&peer), nonce) {
        return refused(&why);
    }
    let hello = wire::sign(&me.seed, wire::HELLO, &me.head(&sid, install_id), &HelloData { person_id: me.person_id.clone(), name: me.name.clone(), host: me.host.clone(), commit: code::commitment(&nonce), seal_pub, seal_sig, account_proof: me.account_proof(&sid, install_id) });
    if let Err(why) = post(state, &peer, "hello", &hello).await {
        registry().cancel(&sid, &why, now());
        return no(StatusCode::BAD_GATEWAY, &why);
    }
    publish(state, install_id, "", "progress", "waiting for the other person to press Pair");
    super::watch(state, me, &sid, install_id);
    ok(json!({ "sid": sid }))
}

/// The person pressed Pair on a request: this side's nonce goes to the asking machine.
async fn accept(state: &AppState, me: &Me, sid: &str) -> Response {
    let Some(peer) = registry().peer(sid) else { return no(StatusCode::NOT_FOUND, "there is no such request") };
    let Some(on_net) = peer_on_network(state, &peer.install_id) else { return no(StatusCode::NOT_FOUND, "that machine is not on the network now") };
    let Some((seal_pub, seal_sig)) = crate::backend::lan_seal::offer(&me.seed) else { return no(StatusCode::INTERNAL_SERVER_ERROR, "this machine's sealing key could not be made") };
    let nonce = code::fresh_nonce();
    if let Err(why) = registry().accept(sid, nonce, now()) {
        return refused(&why);
    }
    let msg = wire::sign(&me.seed, wire::ACCEPT, &me.head(sid, &peer.install_id), &AcceptData { person_id: me.person_id.clone(), name: me.name.clone(), host: me.host.clone(), nonce: hex::encode(nonce), seal_pub, seal_sig, account_proof: me.account_proof(sid, &peer.install_id) });
    if let Err(why) = post(state, &on_net, "accept", &msg).await {
        registry().cancel(sid, &why, now());
        return no(StatusCode::BAD_GATEWAY, &why);
    }
    ok(json!({}))
}

/// The asked person typed the code. A wrong one is told how many tries are left, and the third ends the session (and the asking machine is told).
fn type_code(state: &AppState, sid: &str, typed: &str) -> Response {
    let result = registry().type_code(sid, typed, now());
    after_check(state, sid, result)
}

fn compare(state: &AppState, sid: &str, same: bool) -> Response {
    let result = registry().confirm_compare(sid, same, now());
    after_check(state, sid, result)
}

fn after_check(state: &AppState, sid: &str, result: Result<(), crate::backend::lan::pairing::session::Refusal>) -> Response {
    use crate::backend::lan::pairing::session::Refusal;
    match result {
        Ok(()) => ok(json!({})),
        Err(Refusal::Wrong(left)) => no(StatusCode::CONFLICT, &Refusal::Wrong(left).reason()),
        Err(why) => {
            // The session ended: tell the asking machine so its person is not left looking at a code.
            let (peer, state, sid, reason) = (registry().peer(sid), state.clone(), sid.to_string(), why.reason());
            if let Some(peer) = peer {
                tokio::spawn(async move {
                    abort(&state, &peer.install_id, &sid, &reason).await;
                });
            }
            refused(&why)
        }
    }
}

/// Send the other machine an abort for `sid`, if it is on the network. Best effort.
async fn abort(state: &AppState, install_id: &str, sid: &str, reason: &str) {
    let Ok(me) = super::me(state).await else { return };
    let Some(peer) = peer_on_network(state, install_id) else { return };
    let msg = wire::sign(&me.seed, wire::ABORT, &me.head(sid, install_id), &AbortData { reason: reason.to_string() });
    let _ = post(state, &peer, "abort", &msg).await;
}

/// Why a computer that goes by this one's person id is not paired as another person's.
pub(crate) const SHARED_ID: &str = "Both computers use the same person ID. This can happen when they were once paired as your own computers.";

/// Why a pairing under way ended when this computer took a new id; the panel says it in its own words.
pub(crate) const NEW_ID: &str = "this computer has a new person ID";

/// Why this computer cannot take a new person id now. The panel words it from the reason and the names.
#[derive(serde::Serialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
enum Blocked {
    SignedIn,
    Unread,
    Own { names: Vec<String> },
}

impl Blocked {
    /// As the route's refusal says it.
    fn said(&self) -> String {
        match self {
            Blocked::SignedIn => "this computer is signed in, so its person ID comes from the account".to_string(),
            Blocked::Unread => "what is paired with this computer could not be read".to_string(),
            Blocked::Own { names } => format!("unpair {} first", names.join(", ")),
        }
    }
}

fn new_id_blocked(state: &AppState, me: &Me) -> Option<Blocked> {
    if me.account.is_some() {
        return Some(Blocked::SignedIn);
    }
    let pairings = match wan(state).map(|w| w.lan_pairings_list()) {
        Some(Ok(pairings)) => pairings,
        _ => return Some(Blocked::Unread),
    };
    let names: Vec<String> = pairings
        .iter()
        .filter(|p| p.relation == Relation::Own)
        .map(|p| [&p.nickname, &p.host_hint, &p.person_name].into_iter().find(|n| !n.is_empty()).cloned().unwrap_or_else(|| p.install_id.clone()))
        .collect();
    (!names.is_empty()).then_some(Blocked::Own { names })
}

/// A new person id for this computer, at the person's word. Computers already paired go on being told the id they know.
async fn new_id(state: &AppState, me: &Me) -> Response {
    if let Some(why) = new_id_blocked(state, me) {
        return no(StatusCode::CONFLICT, &why.said());
    }
    let Some(wan) = wan(state) else { return no(StatusCode::SERVICE_UNAVAILABLE, "no identity store") };
    let id = crate::backend::lan::pairing::person::new_local_person_id();
    // The one left is the id another computer may go by too, whether this one took it or made it.
    let kept = wan
        .lan_person_taken_note(&me.person_id)
        .and_then(|()| wan.lan_person_given_up_note(&me.person_id))
        .and_then(|()| wan.lan_person_own_id(&id))
        .and_then(|()| wan.lan_person_set(&id, &me.name));
    if let Err(e) = kept {
        return no(StatusCode::INTERNAL_SERVER_ERROR, &format!("the new ID could not be kept: {e}"));
    }
    let _ = wan.lan_person_before_clear();
    // A pairing under way began under the old id: it starts again.
    let listed: Vec<(String, String)> = {
        let mut r = registry();
        r.sweep(now());
        r.list(now()).into_iter().map(|s| (s.sid.clone(), s.install_id.clone())).collect()
    };
    for (sid, install_id) in listed {
        // Only one still under way: a pairing that finished or failed stays listed for a while.
        if !registry().cancel(&sid, NEW_ID, now()) {
            continue;
        }
        abort(state, &install_id, &sid, "cancelled by the other person").await;
        publish(state, &install_id, "", "failed", NEW_ID);
    }
    ok(json!({}))
}

/// "My own machine" or "another person's". On the asked side the answer goes to the asking machine; on the asking side both answers are
/// known, so the lower is the relation and the signed record goes with the answer.
async fn answer(state: &AppState, me: &Me, a: &Action) -> Response {
    let Some(relation) = a.relation else { return no(StatusCode::BAD_REQUEST, "say whose machine it is") };
    let nickname = super::clean(&a.nickname, 24);
    if !nickname.is_empty() {
        if let Err(why) = crate::server::lan_gate::people::handle_ok(state, &nickname) {
            return no(StatusCode::BAD_REQUEST, why);
        }
    }
    let Some(view) = registry().get(&a.sid) else { return no(StatusCode::NOT_FOUND, "there is no such pairing") };
    let Some(peer) = registry().peer(&a.sid) else { return no(StatusCode::NOT_FOUND, "there is no such pairing") };
    let Some(on_net) = peer_on_network(state, &peer.install_id) else { return no(StatusCode::NOT_FOUND, "that machine is not on the network now") };
    // Two computers that go by one person id cannot be two persons to each other: one takes a new id first.
    let shared = peer.person_id == me.person_id;
    if shared && relation == Relation::Other {
        return no(StatusCode::CONFLICT, SHARED_ID);
    }
    let lower = match registry().my_answer(&a.sid, relation, now()) {
        Ok(lower) => lower,
        Err(why) => return refused(&why),
    };
    if shared && lower == Some(Relation::Other) {
        registry().cancel(&a.sid, SHARED_ID, now());
        abort(state, &peer.install_id, &a.sid, SHARED_ID).await;
        return no(StatusCode::CONFLICT, SHARED_ID);
    }
    registry().set_nickname(&a.sid, &nickname);
    let data = match (view.role, lower) {
        (Role::Asking, Some(lower)) => match super::ops::signed_record(me, &peer, lower) {
            Some(record) => AnswerData { relation, seal: Some(record), proof: String::new() },
            None => return no(StatusCode::INTERNAL_SERVER_ERROR, "this machine's sealing key could not be made"),
        },
        (Role::Asked, None) => AnswerData { relation, seal: None, proof: registry().proof_of(&a.sid) },
        _ => return no(StatusCode::CONFLICT, "that is not the next step of this pairing"),
    };
    debug_assert!(matches!(view.phase, Phase::Relation));
    let msg = wire::sign(&me.seed, wire::ANSWER, &me.head(&a.sid, &peer.install_id), &data);
    if let Err(why) = post(state, &on_net, "answer", &msg).await {
        registry().cancel(&a.sid, &why, now());
        return no(StatusCode::BAD_GATEWAY, &why);
    }
    ok(json!({ "relation": lower }))
}

/// The person cancelled: the session ends, and the other machine is told.
async fn cancel(state: &AppState, me: &Me, sid: &str) -> Response {
    let peer = registry().peer(sid);
    if !registry().cancel(sid, "you cancelled the pairing", now()) {
        return no(StatusCode::NOT_FOUND, "there is no such pairing");
    }
    if let Some(peer) = peer {
        abort(state, &peer.install_id, sid, "cancelled by the other person").await;
        publish(state, &peer.install_id, &peer.person_id, "failed", "you cancelled the pairing");
    }
    let _ = me;
    ok(json!({}))
}

/// The person's own name for a paired machine; never sent. A name that is reserved or an agent of this machine is refused with the reason.
fn nickname(state: &AppState, install_id: &str, nickname: &str) -> Response {
    let nickname = super::clean(nickname, 24);
    if !nickname.is_empty() {
        if let Err(why) = crate::server::lan_gate::people::handle_ok(state, &nickname) {
            return no(StatusCode::BAD_REQUEST, why);
        }
    }
    let Some(wan) = wan(state) else { return no(StatusCode::SERVICE_UNAVAILABLE, "no identity store") };
    let Some(mut pairing) = wan.lan_pairing_get(install_id).ok().flatten() else { return no(StatusCode::NOT_FOUND, "that machine is not paired with this one") };
    pairing.nickname = nickname;
    match wan.lan_pairing_put(&pairing) {
        Ok(()) => ok(json!({})),
        Err(e) => no(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}

/// The name this person shows when they pair (a claim of this machine until the other person has paired it).
fn rename_me(state: &AppState, name: &str) -> Response {
    let name = super::clean(name, 64);
    if name.is_empty() {
        return no(StatusCode::BAD_REQUEST, "a name is needed");
    }
    let Some(wan) = wan(state) else { return no(StatusCode::SERVICE_UNAVAILABLE, "no identity store") };
    let id = wan.lan_person_get().ok().flatten().map(|(id, _)| id);
    match id {
        Some(id) => match wan.lan_person_set(&id, &name) {
            Ok(()) => ok(json!({})),
            Err(e) => no(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
        },
        // Not made yet (signed in, or never paired): the name is kept with the id made the first time it is needed.
        None => {
            let id = crate::backend::lan::pairing::person::new_local_person_id();
            match wan.lan_person_own_id(&id).and_then(|()| wan.lan_person_set(&id, &name)) {
                Ok(()) => ok(json!({})),
                Err(e) => no(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
            }
        }
    }
}

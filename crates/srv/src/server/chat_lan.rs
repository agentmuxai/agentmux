// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! Chat on the LAN tier (docs/specs/SPEC_CHAT_COLLABORATIVE_PANE_2026_12_07.md 3.4.4): a conversation with people of
//! another machine in it is kept by every member's machine, and the machine that started it, its home, orders its messages.
//!
//! - Out: what a person does here (start a conversation, add or remove a member, post) is told to the peers that hold a copy,
//!   through an outbox that survives a restart and is retried while the peer does not answer.
//! - In: `POST /agentmux/chat/lan`. The body is sealed to this install by the peer's (`lan_seal`), the envelope names the peer's
//!   install, and the person who speaks is the one that install's pairing says it is, never one the payload names.
//!
//! What a peer may do here: as a member, post to a conversation this machine is home of; as a home, make or change the copy of a
//! conversation it started and add messages to it. Nothing else, and nothing to an agent: a message from another machine
//! never reaches an agent's context (no jekt is made for it).

use std::collections::HashSet;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Extension;

use crate::backend::chat::wire::{role_of, Ids, WireAnswer, WireConversation, WireMember, WireMessage, WireOp, MAX_WIRE_BYTES, MAX_WIRE_MEMBERS, WIRE_VERSION};
use crate::backend::chat::{local_person, ChatConversation, ChatConversationKind, ChatError, ChatMessage, ChatMessageState, ChatPrincipal, ChatPrincipalKind, ChatRole};
use crate::backend::lan::gate::Surface;
use crate::backend::reactive::types::LanOrigin;
use crate::backend::storage::chat::NewMessage;
use crate::backend::storage::chat_lan::{Mirror, OutboxRow};
use crate::backend::storage::wan_identity::pairings::{Pairing, Relation};
use crate::backend::storage::wan_identity::WanIdentityStore;
use crate::server::lan_gate::layer::OriginExt;
use crate::server::{AppState, ReactiveAuthVia};
use agentmux_common::time::now_ms;

/// The route a peer posts to.
pub(crate) const PATH: &str = "/agentmux/chat/lan";
/// How long one request to a peer may take.
const SEND_TIMEOUT: Duration = Duration::from_secs(8);
/// How often what waits in the outbox is tried again.
const RETRY_EVERY: Duration = Duration::from_secs(20);
/// What one delivery pass takes from a peer's outbox.
const PASS: i64 = 50;

fn wan(state: &AppState) -> Option<Arc<WanIdentityStore>> {
    state.mstore.wan_identity().or_else(crate::backend::storage::wan_identity::global)
}

async fn my_person(state: &AppState) -> Option<String> {
    crate::server::lan_pairing::me(state).await.ok().map(|m| m.person_id)
}

fn ids_of(me: &str, pairing: &Pairing) -> Ids {
    Ids { me: me.to_string(), peer: pairing.person_id.clone(), peer_is_me: pairing.relation == Relation::Own }
}

/// A person of another machine, by the LAN id a member's principal id stands for.
fn remote_person_id(who: &ChatPrincipal) -> Option<String> {
    if who.kind != ChatPrincipalKind::Person {
        return None;
    }
    let person = who.id.replacen('_', ":", 1);
    (person.starts_with("acct:") || person.starts_with("loc:")).then_some(person)
}

// ---------------------------------------------------------------------- what a person does here

/// Before a conversation is made or a member added: every person of another machine in `members` must be one this machine is paired
/// with, by a code, so what is said can be sealed. The sentence is what the person is told.
pub(crate) fn members_reachable(state: &AppState, members: &[ChatPrincipal]) -> Result<(), ChatError> {
    let remote: Vec<String> = members.iter().filter_map(remote_person_id).collect();
    if remote.is_empty() {
        return Ok(());
    }
    let pairings = wan(state).and_then(|w| w.lan_pairings_list().ok()).unwrap_or_default();
    for person in remote {
        let sealable = pairings.iter().any(|p| p.person_id == person && p.relation == Relation::Other && crate::backend::lan_seal::peer_key(p).is_some());
        if !sealable {
            return Err(ChatError::Forbidden("that person is not paired with this machine by a code, so a conversation with them cannot be kept private".to_string()));
        }
    }
    Ok(())
}

/// The installs that hold a copy of a conversation this machine is home of: the machines of the people of other machines in it.
fn copy_holders(state: &AppState, conversation: &ChatConversation) -> Vec<Pairing> {
    let people: HashSet<String> = conversation.members.iter().filter_map(|m| remote_person_id(&m.principal)).collect();
    wan(state)
        .and_then(|w| w.lan_pairings_list().ok())
        .unwrap_or_default()
        .into_iter()
        .filter(|p| p.relation == Relation::Other && people.contains(&p.person_id))
        .collect()
}

fn conversation_op(conversation: &ChatConversation, ids: &Ids) -> WireOp {
    let members = conversation
        .members
        .iter()
        .filter_map(|m| Some(WireMember { person: ids.to_wire(&m.principal)?, name: m.principal.name.clone(), owner: m.role == ChatRole::Owner }))
        .collect();
    WireOp::Conv {
        v: WIRE_VERSION,
        conversation: WireConversation {
            id: conversation.id.clone(),
            kind: conversation.kind,
            name: conversation.name.clone(),
            topic: conversation.topic.clone(),
            created: conversation.members.iter().map(|m| m.joined).min().unwrap_or_else(now_ms),
            members,
        },
    }
}

/// A message as a peer is told of it; None when its author is not a person (an agent's words stay on this machine for now), or it
/// is only files (they are not sent over the LAN yet).
fn message_of(message: &ChatMessage, ids: &Ids) -> Option<WireMessage> {
    if message.body.trim().is_empty() {
        return None;
    }
    Some(WireMessage {
        id: message.id.clone(),
        conversation: message.conversation.clone(),
        author: ids.to_wire(&message.author)?,
        author_name: message.author.name.clone(),
        body: message.body.clone(),
        reply_to: message.reply_to.clone(),
        created: message.created,
        mentions: message.mentions.iter().filter_map(|k| k.strip_prefix("person:")).filter_map(|id| ids.to_wire(&ChatPrincipal { kind: ChatPrincipalKind::Person, id: id.to_string(), name: String::new() })).collect(),
    })
}

/// A conversation made here, or whose members changed here, is told to every machine that holds a copy: the members it has now, and
/// the machines of `also` (people just taken out learn they are out). The ones that cannot be reached are told when they can.
pub(crate) fn conversation_changed(state: &AppState, conversation: &str, also: Vec<Pairing>) {
    let state = state.clone();
    let conversation = conversation.to_string();
    spawn(async move {
        let Some(me) = my_person(&state).await else { return };
        // As a member of it sees it: the local person may just have left.
        let Ok(conv) = state.mstore.chat_conversation_any(&conversation) else { return };
        if conv.kind == ChatConversationKind::System || state.mstore.chat_home(&conversation).ok().flatten().is_some() {
            return;
        }
        let mut targets = copy_holders(&state, &conv);
        for p in also {
            if !targets.iter().any(|t| t.install_id == p.install_id) {
                targets.push(p);
            }
        }
        for peer in targets {
            queue(&state, &peer.install_id, &conversation_op(&conv, &ids_of(&me, &peer)), None);
            deliver(&state, &peer.install_id).await;
        }
    });
}

/// The machines of the people of other machines who are in `conversation` now: what [`conversation_changed`] takes as `also` before a removal.
pub(crate) fn holders_of(state: &AppState, conversation: &str) -> Vec<Pairing> {
    state.mstore.chat_conversation_for(conversation, &local_person()).map(|c| copy_holders(state, &c)).unwrap_or_default()
}

/// A message just stored here. In a conversation this machine is home of, the machines that hold a copy are told. In one another
/// machine started, it waits for that home (its state is `sending`) and is sent to it.
pub(crate) fn message_stored(state: &AppState, message: &ChatMessage) {
    let state = state.clone();
    let message = message.clone();
    spawn(async move {
        let me = my_person(&state).await;
        match (state.mstore.chat_home(&message.conversation), me) {
            (Ok(Some(home)), me) => {
                // A message that cannot be sent to its home at all (no person here, the home no longer paired, nothing to say) is failed now,
                // not left `sending`: nothing would ever settle it.
                let wire = me.zip(pairing_of(&state, &home)).and_then(|(me, peer)| message_of(&message, &ids_of(&me, &peer)));
                match wire {
                    Some(wire) => {
                        queue(&state, &home, &WireOp::Post { v: WIRE_VERSION, message: wire }, Some(&message.id));
                        deliver(&state, &home).await;
                    }
                    None => set_state(&state, &message.id, ChatMessageState::Failed),
                }
            }
            (Ok(None), Some(me)) => fan_out(&state, &me, &message, None).await,
            _ => {}
        }
    });
}

/// Tell each machine that holds a copy of the message's conversation (but `except`, which sent it) about the message.
async fn fan_out(state: &AppState, me: &str, message: &ChatMessage, except: Option<&str>) {
    let Ok(conv) = state.mstore.chat_conversation_for(&message.conversation, &local_person()) else { return };
    for peer in copy_holders(state, &conv) {
        if except == Some(peer.install_id.as_str()) {
            continue;
        }
        if let Some(wire) = message_of(message, &ids_of(me, &peer)) {
            queue(state, &peer.install_id, &WireOp::Msg { v: WIRE_VERSION, message: wire }, None);
            deliver(state, &peer.install_id).await;
        }
    }
}

/// Run `work` in the background, when there is a runtime to run it in (a store test has none, and has nobody to tell).
fn spawn(work: impl std::future::Future<Output = ()> + Send + 'static) {
    if let Ok(runtime) = tokio::runtime::Handle::try_current() {
        runtime.spawn(work);
    }
}

fn pairing_of(state: &AppState, install_id: &str) -> Option<Pairing> {
    wan(state)?.lan_pairing_get(install_id).ok().flatten()
}

fn queue(state: &AppState, install_id: &str, op: &WireOp, message: Option<&str>) {
    let Ok(payload) = serde_json::to_string(op) else { return };
    match state.mstore.chat_outbox_add(install_id, &payload, message, now_ms()) {
        Ok(dropped) => dropped.iter().for_each(|m| set_state(state, m, ChatMessageState::Failed)),
        Err(e) => tracing::warn!("chat: could not queue a message for a peer: {e}"),
    }
}

fn set_state(state: &AppState, message: &str, to: ChatMessageState) {
    if let Ok(m) = state.mstore.chat_message_state_set(message, to) {
        crate::server::chat_handlers::ChatHandle::new(state).changed(&local_person(), &m.conversation, Some(&m.id), false);
    }
}

// ---------------------------------------------------------------------- the outbox

fn in_flight() -> &'static Mutex<HashSet<String>> {
    static SET: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    SET.get_or_init(Default::default)
}

/// Send what waits for a peer, oldest first, until one does not get through (the rest keep their order and wait). One pass per peer at a time.
pub(crate) async fn deliver(state: &AppState, install_id: &str) {
    if !in_flight().lock().unwrap().insert(install_id.to_string()) {
        return;
    }
    deliver_pass(state, install_id).await;
    in_flight().lock().unwrap().remove(install_id);
}

async fn deliver_pass(state: &AppState, install_id: &str) {
    let Some(peer) = pairing_of(state, install_id) else {
        // No longer paired: nothing more is said to it, and what was waiting for it failed.
        for m in state.mstore.chat_outbox_forget(install_id).unwrap_or_default() {
            set_state(state, &m, ChatMessageState::Failed);
        }
        return;
    };
    let rows = state.mstore.chat_outbox_for(install_id, PASS).unwrap_or_default();
    for row in rows.clone() {
        let Ok(op) = serde_json::from_str::<WireOp>(&row.payload) else {
            let _ = state.mstore.chat_outbox_done(row.id);
            continue;
        };
        match send(state, &peer, &op).await {
            Ok(answer) if answer.ok => {
                let _ = state.mstore.chat_outbox_done(row.id);
                if let Some(m) = &row.message {
                    set_state(state, m, ChatMessageState::Delivered);
                }
            }
            // Not taken for now: it waits like a peer that does not answer.
            Ok(answer) if answer.retry => {
                held_behind(state, &rows_after(&rows, row.id));
                return;
            }
            Ok(answer) => {
                tracing::info!("chat: a peer did not take a message: {}", answer.why);
                let _ = state.mstore.chat_outbox_done(row.id);
                if let Some(m) = &row.message {
                    set_state(state, m, ChatMessageState::Failed);
                }
            }
            Err(why) => {
                tracing::debug!("chat: a peer is not reachable: {why}");
                held_behind(state, &rows_after(&rows, row.id));
                return;
            }
        }
    }
}

/// The rows of a pass from `id` on: the one that did not get through and what waits behind it.
fn rows_after(rows: &[OutboxRow], id: i64) -> Vec<OutboxRow> {
    rows.iter().filter(|r| r.id >= id).cloned().collect()
}

/// A peer that does not take what waits for it: each is counted as tried, and a message that had not been tried before is `held` now,
/// whichever place in the queue it has.
fn held_behind(state: &AppState, rows: &[OutboxRow]) {
    for row in rows {
        let _ = state.mstore.chat_outbox_tried(row.id);
        if let (Some(m), 0) = (&row.message, row.tries) {
            set_state(state, m, ChatMessageState::Held);
        }
    }
}

/// One sealed request to a peer, and its sealed answer.
async fn send(state: &AppState, peer: &Pairing, op: &WireOp) -> Result<WireAnswer, String> {
    let plain = serde_json::to_vec(op).map_err(|e| e.to_string())?;
    let sealed = crate::backend::lan_seal::seal(&peer.install_id, &plain).map_err(|e| format!("this conversation needs the machines paired by a code: {}", e.reason()))?;
    let found = state.lan_discovery.get_all_instances().into_iter().find(|i| i.install_id == peer.install_id).ok_or("that machine is not on the network now")?;
    let base = crate::backend::lan::discovery::peer_base_url(&found.address, found.port);
    crate::server::lan_gate::may_send(state, &base, Surface::Chat).await?;
    let request = state
        .http_client
        .post(format!("{base}{PATH}"))
        .header(agentmux_common::AUTH_KEY_HEADER, &found.auth_key)
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .timeout(SEND_TIMEOUT)
        .body(sealed);
    let response = crate::backend::lan::envelope_send::attach(request, &base).send().await.map_err(|e| format!("couldn't reach that machine: {e}"))?;
    if !response.status().is_success() {
        return Err(format!("that machine answered {}", response.status()));
    }
    let bytes = response.bytes().await.map_err(|e| e.to_string())?;
    let opened = crate::backend::lan_seal::open(&peer.install_id, &bytes).map_err(|e| format!("that machine's answer could not be opened: {}", e.reason()))?;
    serde_json::from_slice(&opened).map_err(|e| format!("that machine's answer was not understood: {e}"))
}

/// Start of the loop that tries again what waits for a peer, and lets go of what has waited a day.
pub(crate) fn start(state: &AppState) {
    let state = state.clone();
    spawn(async move {
        loop {
            tokio::time::sleep(RETRY_EVERY).await;
            for m in state.mstore.chat_outbox_expire(now_ms()).unwrap_or_default() {
                set_state(&state, &m, ChatMessageState::Failed);
            }
            for install in state.mstore.chat_outbox_installs().unwrap_or_default() {
                deliver(&state, &install).await;
            }
        }
    });
}

// ---------------------------------------------------------------------- what a peer does here

fn sealed_answer(install_id: &str, answer: &WireAnswer) -> Response {
    let body = serde_json::to_vec(answer).unwrap_or_default();
    match crate::backend::lan_seal::seal(install_id, &body) {
        Ok(sealed) => (StatusCode::OK, [(header::CONTENT_TYPE, "application/octet-stream")], sealed).into_response(),
        Err(e) => (StatusCode::FORBIDDEN, e.reason()).into_response(),
    }
}

/// `POST /agentmux/chat/lan`: one sealed [`WireOp`] from a paired peer. The gate has already refused an install that is not paired
/// (`Surface::Chat`) and a request that is not signed; what is left is whose words these are, and whether they may say this.
pub(crate) async fn handle_chat_lan(State(state): State<AppState>, via: Option<Extension<ReactiveAuthVia>>, origin: Option<Extension<OriginExt>>, body: Bytes) -> Response {
    let LanOrigin::Install(install) = origin.map(|o| o.0 .0).unwrap_or(LanOrigin::NoEnvelope) else {
        return (StatusCode::FORBIDDEN, "this route is for paired machines").into_response();
    };
    let _ = via;
    if body.len() > MAX_WIRE_BYTES {
        return (StatusCode::PAYLOAD_TOO_LARGE, "too large").into_response();
    }
    let Some(peer) = pairing_of(&state, &install) else {
        return (StatusCode::FORBIDDEN, "chat needs the machines paired by a code").into_response();
    };
    let Ok(plain) = crate::backend::lan_seal::open(&install, &body) else {
        return (StatusCode::FORBIDDEN, "that message could not be opened").into_response();
    };
    let Ok(op) = serde_json::from_slice::<WireOp>(&plain) else {
        return sealed_answer(&install, &WireAnswer::no("not understood"));
    };
    if op.version() != WIRE_VERSION {
        return sealed_answer(&install, &WireAnswer::no("another version of chat"));
    }
    let Some(me) = my_person(&state).await else { return sealed_answer(&install, &WireAnswer::later("this machine has no person yet")) };
    let ids = ids_of(&me, &peer);
    let answer = match apply(&state, &peer, &ids, op) {
        Ok(()) => WireAnswer::yes(),
        // The store failing is this machine's trouble and may pass; the rest is a refusal that asking again will not change.
        Err(e @ ChatError::Store(_)) => WireAnswer::later(e.to_string()),
        Err(e) => WireAnswer::no(e.to_string()),
    };
    sealed_answer(&install, &answer)
}

fn apply(state: &AppState, peer: &Pairing, ids: &Ids, op: WireOp) -> Result<(), ChatError> {
    let handle = crate::server::chat_handlers::ChatHandle::new(state);
    match op {
        WireOp::Conv { conversation, .. } => {
            let members: Vec<(ChatPrincipal, ChatRole)> =
                conversation.members.iter().take(MAX_WIRE_MEMBERS).filter_map(|m| Some((ids.to_local(&m.person, &m.name)?, role_of(m.owner)))).collect();
            let mirror = Mirror { id: conversation.id.clone(), kind: conversation.kind, name: conversation.name, topic: conversation.topic, created: conversation.created, members };
            state.mstore.chat_mirror_conversation(&mirror, &peer.install_id, &local_person(), now_ms())?;
            handle.changed(&local_person(), &conversation.id, None, true);
            Ok(())
        }
        WireOp::Msg { message, .. } => {
            // Only the conversation's home tells a copy about messages, and it cannot put words in the local person's mouth.
            if state.mstore.chat_home(&message.conversation)?.as_deref() != Some(peer.install_id.as_str()) {
                return Err(ChatError::Forbidden("that conversation is not kept by this machine from you".to_string()));
            }
            let author = ids.to_local(&message.author, &message.author_name).ok_or_else(|| ChatError::Invalid("an author is a person of the LAN".to_string()))?;
            if author.key() == local_person().key() {
                // My own message coming back from the home: it is there, and delivered; one that I never wrote is refused.
                let mine = state.mstore.chat_message(&message.id, &local_person()).map_err(|_| ChatError::Forbidden("the home cannot write as you".to_string()))?;
                set_state(state, &mine.id, ChatMessageState::Delivered);
                return Ok(());
            }
            store_message(state, &handle, &message, &author, ids)?;
            Ok(())
        }
        WireOp::Post { message, .. } => {
            // A member's install posts to the home: this machine. The author is the person the pairing says, whatever the payload names.
            if state.mstore.chat_home(&message.conversation)?.is_some() {
                return Err(ChatError::Forbidden("this machine does not keep that conversation".to_string()));
            }
            let author = ids.author(&peer.person_name).ok_or_else(|| ChatError::Invalid("that machine has no person".to_string()))?;
            let conv = state.mstore.chat_conversation_for(&message.conversation, &author)?;
            if conv.kind == ChatConversationKind::System {
                return Err(ChatError::Forbidden("a system conversation is not shared".to_string()));
            }
            if let Some(stored) = store_message(state, &handle, &message, &author, ids)? {
                let state = state.clone();
                let except = peer.install_id.clone();
                spawn(async move {
                    if let Some(me) = my_person(&state).await {
                        fan_out(&state, &me, &stored, Some(&except)).await;
                    }
                });
            }
            Ok(())
        }
    }
}

/// Store a message of another machine's person; Some when it is new.
fn store_message(state: &AppState, handle: &crate::server::chat_handlers::ChatHandle, message: &WireMessage, author: &ChatPrincipal, ids: &Ids) -> Result<Option<ChatMessage>, ChatError> {
    let mentions = message.mentions.iter().filter_map(|p| ids.to_local(p, "")).map(|p| p.key()).collect();
    let new = NewMessage {
        body: message.body.clone(),
        reply_to: message.reply_to.clone(),
        client_id: None,
        mentions,
        attachments: Vec::new(),
        via: None,
        id: Some(message.id.clone()),
        created: Some(message.created),
        sending: false,
        ..Default::default()
    };
    let (stored, inserted) = state.mstore.chat_post(&message.conversation, author, &new, now_ms())?;
    if inserted {
        handle.changed(&local_person(), &stored.conversation, Some(&stored.id), false);
    }
    Ok(inserted.then_some(stored))
}

#[cfg(test)]
#[path = "chat_lan_tests.rs"]
mod tests;

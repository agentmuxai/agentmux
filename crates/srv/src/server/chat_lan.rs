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

use agentmux_common::jekt_files::{self, JektFile};
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Extension;

use crate::backend::chat::wire::{role_of, Ids, FILE_CHUNK, WireAnswer, WireChange, WireConversation, WireMember, WireMembers, WireMessage, WireOp, MAX_WIRE_BYTES, MAX_WIRE_MEMBERS, SYNC_PAGE, WIRE_VERSION};
use crate::backend::chat::{local_person, ChatAttachment, ChatAttachmentKind, ChatAttachmentRef, ChatPeopleResult, ChatPerson, ChatPresenceResult, ChatPresenceState, ChatConversation, ChatConversationKind, ChatError, ChatMessage, ChatMessageState, ChatPrincipal, ChatPrincipalKind, ChatRole};
use crate::backend::lan::gate::Surface;
use crate::backend::reactive::types::LanOrigin;
use crate::backend::storage::chat::{NewConversation, NewMessage};
use crate::backend::storage::chat_lan::{Mirror, OutboxRow};
use crate::backend::storage::wan_identity::pairings::{Pairing, Relation};
use crate::backend::storage::wan_identity::WanIdentityStore;
use crate::server::lan_retry::{reach_of_error, reach_of_status, to_computer, Reach};
use crate::server::lan_gate::layer::OriginExt;
use crate::server::{AppState, ReactiveAuthVia};
use agentmux_common::time::now_ms;

/// The route a peer posts to.
pub(crate) const PATH: &str = "/agentmux/chat/lan";
/// How long one request to a peer may take.
const SEND_TIMEOUT: Duration = Duration::from_secs(8);
/// How often what waits in the outbox is tried again.
const RETRY_EVERY: Duration = Duration::from_secs(20);
/// How many retry rounds make five minutes.
const SYNC_EVERY_TICKS: u32 = 15;
/// The most pages one sync asks a home for in a row.
const SYNC_ROUNDS: u32 = 25;
/// What one delivery pass takes from a peer's outbox.
const PASS: i64 = 50;

fn wan(state: &AppState) -> Option<Arc<WanIdentityStore>> {
    state.mstore.wan_identity().or_else(crate::backend::storage::wan_identity::global)
}

async fn my_person(state: &AppState) -> Option<String> {
    crate::server::lan_pairing::me(state).await.ok().map(|m| m.person_id)
}

fn ids_of(me: &str, pairing: &Pairing) -> Ids {
    let peer_says = crate::backend::lan_seal::announced_person(pairing).unwrap_or_else(|| pairing.person_id.clone());
    Ids { me: me.to_string(), peer: pairing.person_id.clone(), peer_says, peer_is_me: pairing.relation == Relation::Own, held: Vec::new() }
}

/// [`ids_of`] with this computer named as that one knows it (`lan_pairing::known_as`), else by `me`.
fn ids_toward(state: &AppState, me: &str, pairing: &Pairing) -> Ids {
    ids_of(&crate::server::lan_pairing::known_as(state, pairing).unwrap_or_else(|| me.to_string()), pairing)
}

/// The ids this machine's person has had. A failed read is an error: what a peer sent is then not applied, so a copy is
/// never removed because an earlier id of mine could not be read.
fn held_ids(state: &AppState) -> Result<Vec<String>, ChatError> {
    match wan(state) {
        Some(wan) => wan.lan_person_held().map_err(|e| ChatError::Forbidden(format!("this machine's person ids could not be read: {e}"))),
        None => Ok(Vec::new()),
    }
}

/// [`held_ids`] as they count in what `peer` says. To a computer of another person, an id this computer no longer goes by is not me
/// when it took it from another of its own or replaced it with a new one. The id that computer knows this one by is `Ids::me`.
fn held_toward(state: &AppState, peer: &Pairing) -> Result<Vec<String>, ChatError> {
    let mut held = held_ids(state)?;
    let Some(wan) = wan(state).filter(|_| peer.relation == Relation::Other) else { return Ok(held) };
    let unread = |e: crate::backend::storage::error::StoreError| ChatError::Forbidden(format!("this machine's person ids could not be read: {e}"));
    let current = wan.lan_person_get().map_err(unread)?.map(|(id, _)| id);
    let mut left = wan.lan_person_taken().map_err(unread)?;
    left.extend(wan.lan_person_given_up().map_err(unread)?);
    held.retain(|id| Some(id) == current.as_ref() || !left.contains(id));
    Ok(held)
}

/// A person of another machine, by the LAN id a member's principal id stands for.
fn remote_person_id(who: &ChatPrincipal) -> Option<String> {
    if who.kind != ChatPrincipalKind::Person {
        return None;
    }
    let person = who.id.replacen('_', ":", 1);
    (person.starts_with("acct:") || person.starts_with("loc:")).then_some(person)
}

// ---------------------------------------------------------------------- changing a message

/// What a person does to a message that is already there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Change {
    Edit(String),
    Delete,
    React { emoji: String, on: bool },
}

impl Change {
    fn wire(&self) -> WireChange {
        match self {
            Self::Edit(body) => WireChange::Edit { body: body.clone() },
            Self::Delete => WireChange::Delete,
            Self::React { emoji, on } => WireChange::React { emoji: emoji.clone(), on: *on },
        }
    }

    fn of(wire: WireChange) -> Self {
        match wire {
            WireChange::Edit { body } => Self::Edit(body),
            WireChange::Delete => Self::Delete,
            WireChange::React { emoji, on } => Self::React { emoji, on },
        }
    }

    /// Do it to the stored message, as `by`: the store's own rules say whether `by` may (the author edits; the author or a channel's owner deletes; a member reacts).
    fn run(&self, state: &AppState, message: &str, by: &ChatPrincipal) -> Result<ChatMessage, ChatError> {
        match self {
            Self::Edit(body) => state.mstore.chat_edit(message, by, body, now_ms()),
            Self::Delete => state.mstore.chat_delete(message, by, now_ms()),
            Self::React { emoji, on } => state.mstore.chat_react(message, by, emoji, *on, now_ms()),
        }
    }
}

/// The window changes a message. In a conversation this machine keeps (or in one with no other machine in it) it is done here and the machines
/// that hold a copy are told; in a copy, the machine that keeps the conversation is asked first and the change is made here only when it took it,
/// so the two never differ. A home that does not answer is an error to read, not a change that waits.
pub(crate) async fn change(state: &AppState, handle: &crate::server::chat_handlers::ChatHandle, message_id: &str, change: Change) -> Result<ChatMessage, ChatError> {
    if crate::server::chat_system::is_channel_post(state, message_id) {
        return Err(ChatError::Forbidden("a post in a repository's channel is not edited, deleted or reacted to".to_string()));
    }
    let me = local_person();
    let message = state.mstore.chat_message(message_id, &me)?;
    let Some(home) = state.mstore.chat_home(&message.conversation)? else {
        return match &change {
            Change::Edit(body) => handle.edit(&me, crate::backend::chat::CommandChatEditData { message_id: message_id.to_string(), body: body.clone() }),
            Change::Delete => handle.delete(&me, crate::backend::chat::CommandChatDeleteData { message_id: message_id.to_string() }),
            Change::React { emoji, on } => handle.react(&me, crate::backend::chat::CommandChatReactData { message_id: message_id.to_string(), emoji: emoji.clone(), on: *on }),
        };
    };
    let peer = pairing_of(state, &home).ok_or_else(|| ChatError::Forbidden("the machine that keeps this conversation is not paired with this one any more".to_string()))?;
    let op = WireOp::Change { v: WIRE_VERSION, conversation: message.conversation.clone(), message: message_id.to_string(), change: change.wire() };
    let answer = send(state, &peer, &op).await.map_err(|why| ChatError::Forbidden(format!("couldn't reach the machine that keeps this conversation: {why}")))?;
    if !answer.ok {
        return Err(ChatError::Forbidden(answer.why));
    }
    let done = change.run(state, message_id, &me)?;
    handle.changed(&me, &done.conversation, Some(&done.id), false);
    Ok(done)
}

/// A message was just changed here in a conversation this machine keeps: the machines that hold a copy are told by whom.
pub(crate) fn change_stored(state: &AppState, conversation: &str, by: &ChatPrincipal, message: &str, change: Change) {
    if !state.mstore.chat_is_shared(conversation).unwrap_or(false) || state.mstore.chat_home(conversation).ok().flatten().is_some() {
        return;
    }
    let (state, conversation, by, message) = (state.clone(), conversation.to_string(), by.clone(), message.to_string());
    spawn(async move {
        if let Some(me) = my_person(&state).await {
            fan_out_change(&state, &me, &conversation, &by, &message, &change, None).await;
        }
    });
}

async fn fan_out_change(state: &AppState, me: &str, conversation: &str, by: &ChatPrincipal, message: &str, change: &Change, except: Option<&str>) {
    let Ok(conv) = state.mstore.chat_conversation_any(conversation) else { return };
    for peer in copy_holders(state, &conv) {
        if except == Some(peer.install_id.as_str()) {
            continue;
        }
        // An agent's words are not on the other machines, so a change to them is not either.
        let Some(by_wire) = ids_toward(state, me, &peer).to_wire(by) else { continue };
        let op = if conv.kind == ChatConversationKind::Dm {
            WireOp::DmChange { v: WIRE_VERSION, message: message.to_string(), change: change.wire() }
        } else {
            WireOp::Changed { v: WIRE_VERSION, conversation: conversation.to_string(), message: message.to_string(), by: by_wire, change: change.wire() }
        };
        queue(state, &peer.install_id, &op, None);
        deliver(state, &peer.install_id).await;
    }
}

// ---------------------------------------------------------------------- changing who is in it

/// What a member does to who is in a conversation that another machine keeps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum MemberChange {
    Add(ChatPrincipal),
    /// Take out the person with this key (the caller's own key is leaving).
    Remove(String),
}

/// Nobody is added to a conversation whose keeper's person has left it (their machine refuses, and the newcomer's would refuse a
/// conversation without them): the person is told so, by name, without asking.
fn keeper_is_in(conversation: &ChatConversation, keeper: &Pairing) -> Result<(), ChatError> {
    let Some(person) = ids_of("", keeper).author(&keeper.person_name) else { return Ok(()) };
    if conversation.members.iter().any(|m| m.principal.key() == person.key()) {
        return Ok(());
    }
    let what = if conversation.kind == ChatConversationKind::Channel { "channel" } else { "group" };
    let name = if person.name.is_empty() { "That person" } else { person.name.as_str() };
    Err(ChatError::Forbidden(format!("{name}'s computer keeps this {what} and {name} has left, so nobody can be added. Start a new {what}.")))
}

/// The window changes who is in a conversation this machine only holds a copy of: the machine that keeps it (`home`) is asked, as the local person, and
/// its own rules say whether that is allowed; the copy is then made as the home says it is now. None when the caller is no longer in it.
pub(crate) async fn members_in_copy(state: &AppState, handle: &crate::server::chat_handlers::ChatHandle, home: &str, conversation: &str, change: MemberChange) -> Result<Option<ChatConversation>, ChatError> {
    let me = local_person();
    let here = state.mstore.chat_conversation_for(conversation, &me)?;
    let peer = pairing_of(state, home).ok_or_else(|| ChatError::Forbidden("the machine that keeps this conversation is not paired with this one any more".to_string()))?;
    if matches!(change, MemberChange::Add(_)) {
        keeper_is_in(&here, &peer)?;
    }
    let my_id = my_person(state).await.ok_or_else(|| ChatError::Forbidden("this machine has no person yet".to_string()))?;
    let ids = ids_toward(state, &my_id, &peer);
    let named = |who: &ChatPrincipal| ids.to_wire(who).ok_or_else(|| ChatError::Forbidden("only people are in a conversation shared with other machines".to_string()));
    let wire = match &change {
        MemberChange::Add(member) => {
            members_reachable(state, std::slice::from_ref(member))?;
            WireMembers::Add { person: named(member)?, name: member.name.clone() }
        }
        MemberChange::Remove(key) => {
            let id = key.strip_prefix("person:").ok_or_else(|| ChatError::Forbidden("only people are in a conversation shared with other machines".to_string()))?;
            WireMembers::Remove { person: named(&ChatPrincipal { kind: ChatPrincipalKind::Person, id: id.to_string(), name: String::new() })? }
        }
    };
    let op = WireOp::Members { v: WIRE_VERSION, conversation: conversation.to_string(), change: wire };
    let answer = send(state, &peer, &op).await.map_err(|why| ChatError::Forbidden(format!("couldn't reach the machine that keeps this conversation: {why}")))?;
    if !answer.ok {
        return Err(ChatError::Forbidden(answer.why));
    }
    match answer.conversation {
        Some(snapshot) => apply(state, &peer, &ids, WireOp::Conv { v: WIRE_VERSION, conversation: snapshot })?,
        // The home says the caller is out of it: the copy goes.
        None if answer.gone => {
            if state.mstore.chat_copy_drop(conversation, &peer.install_id).unwrap_or(false) {
                handle.changed(&me, conversation, None, true);
            }
        }
        // Done at the home, but nothing came back to copy: the next sync does it.
        None => {}
    }
    Ok(state.mstore.chat_conversation_for(conversation, &me).ok())
}

/// A member of a conversation this machine keeps asks to add or take out a person: as the person the pairing says, under the store's rules (a group's
/// member adds, a channel's owner adds and removes, anyone leaves), and only a person this machine can seal to. Every machine that holds a copy is told.
fn members_apply(state: &AppState, handle: &crate::server::chat_handlers::ChatHandle, peer: &Pairing, ids: &Ids, conversation: &str, change: WireMembers) -> Result<(), ChatError> {
    if state.mstore.chat_home(conversation)?.is_some() {
        return Err(ChatError::Forbidden("this machine does not keep that conversation".to_string()));
    }
    let author = ids.author(&peer.person_name).ok_or_else(|| ChatError::Invalid("that machine has no person".to_string()))?;
    let person = |who: &str, name: &str| ids.told_of(who, name, &peer.person_name).ok_or_else(|| ChatError::Invalid("a member is a person of the LAN".to_string()));
    // The machines of the people in it now, before one is taken out: they are all told who is left (the one taken out learns it is out).
    let holders = state.mstore.chat_conversation_any(conversation).map(|c| copy_holders(state, &c)).unwrap_or_default();
    match change {
        WireMembers::Add { person: who, name } => {
            let member = person(&who, &name)?;
            members_reachable(state, std::slice::from_ref(&member))?;
            state.mstore.chat_add_member(conversation, &author, &member, now_ms())?;
        }
        WireMembers::Remove { person: who } => {
            state.mstore.chat_remove_member(conversation, &author, &person(&who, "")?.key())?;
        }
    }
    handle.changed(&local_person(), conversation, None, true);
    conversation_changed(state, conversation, holders);
    Ok(())
}

/// What the home answers a member change: the conversation as the asker sees it now, or that the asker is out of it.
fn members_answer(state: &AppState, peer: &Pairing, ids: &Ids, conversation: &str) -> WireAnswer {
    let Some(author) = ids.author(&peer.person_name) else { return WireAnswer::yes() };
    match state.mstore.chat_conversation_for(conversation, &author) {
        Ok(conv) => match conversation_op(&conv, ids) {
            WireOp::Conv { conversation: snapshot, .. } => WireAnswer { conversation: Some(snapshot), ..WireAnswer::yes() },
            _ => WireAnswer::yes(),
        },
        Err(ChatError::NotFound(_) | ChatError::NotMember) => WireAnswer { gone: true, ..WireAnswer::yes() },
        // The store failing says nothing about whether the asker is in: the copy is left as it is for the next sync.
        Err(_) => WireAnswer::yes(),
    }
}

// ---------------------------------------------------------------------- who can be added

/// The people of other machines this machine is paired with, for the member picker: one entry a person, whichever of their machines is on the network.
pub(crate) fn people(state: &AppState) -> ChatPeopleResult {
    let on_network: HashSet<String> = state.lan_discovery.get_all_instances().into_iter().map(|i| i.install_id).filter(|i| !i.is_empty()).collect();
    let mut people: Vec<ChatPerson> = Vec::new();
    for p in wan(state).and_then(|w| w.lan_pairings_list().ok()).unwrap_or_default().into_iter().filter(|p| p.relation == Relation::Other) {
        let Some(principal) = Ids { me: String::new(), peer: p.person_id.clone(), peer_says: p.person_id.clone(), peer_is_me: false, held: Vec::new() }.to_local(&p.person_id, &p.person_name) else { continue };
        let (reachable, can_chat) = (on_network.contains(&p.install_id), crate::backend::lan_seal::peer_key(&p).is_some());
        match people.iter_mut().find(|x| x.principal.key() == principal.key()) {
            Some(known) => {
                known.reachable |= reachable;
                known.can_chat |= can_chat;
            }
            None => people.push(ChatPerson { principal, reachable, can_chat }),
        }
    }
    people.sort_by(|a, b| a.principal.name.to_lowercase().cmp(&b.principal.name.to_lowercase()).then_with(|| a.principal.id.cmp(&b.principal.id)));
    ChatPeopleResult { people }
}

/// A conversation's member list read as presence: a person of another machine is online when one of their machines is on the network, else offline
/// (the pane shows that as unreachable). Everything else is left as it was.
pub(crate) fn remote_presence(state: &AppState, result: &mut ChatPresenceResult) {
    let reachable: HashSet<String> = people(state).people.into_iter().filter(|p| p.reachable).map(|p| p.principal.key()).collect();
    for entry in result.members.iter_mut().filter(|e| remote_person_id(&e.principal).is_some()) {
        entry.state = if reachable.contains(&entry.principal.key()) { ChatPresenceState::Online } else { ChatPresenceState::Offline };
    }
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
/// has nothing in it (no words and no files). Its files are named, not carried: the other machine fetches them.
fn message_of(message: &ChatMessage, ids: &Ids) -> Option<WireMessage> {
    if message.body.trim().is_empty() && message.attachments.is_empty() {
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
        files: wire_files(message),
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
        // A system conversation is nobody else's, and a direct message has no home that tells copies (each side makes its own).
        if matches!(conv.kind, ChatConversationKind::System | ChatConversationKind::Dm) || state.mstore.chat_home(&conversation).ok().flatten().is_some() {
            return;
        }
        let mut targets = copy_holders(&state, &conv);
        for p in also {
            if !targets.iter().any(|t| t.install_id == p.install_id) {
                targets.push(p);
            }
        }
        for peer in targets {
            queue(&state, &peer.install_id, &conversation_op(&conv, &ids_toward(&state, &me, &peer)), None);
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
                let wire = me.zip(pairing_of(&state, &home)).and_then(|(me, peer)| message_of(&message, &ids_toward(&state, &me, &peer)));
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
    let mut told = 0;
    for peer in copy_holders(state, &conv) {
        if except == Some(peer.install_id.as_str()) {
            continue;
        }
        if let Some(wire) = message_of(message, &ids_toward(state, me, &peer)) {
            told += 1;
            // A direct message goes to the other person's machine as theirs to keep; the sender's state follows what that machine answers.
            let (op, waiting) = if conv.kind == ChatConversationKind::Dm { (WireOp::Dm { v: WIRE_VERSION, message: wire }, Some(message.id.as_str())) } else { (WireOp::Msg { v: WIRE_VERSION, message: wire }, None) };
            queue(state, &peer.install_id, &op, waiting);
            deliver(state, &peer.install_id).await;
        }
    }
    // A direct message waits for the other person's machine: with no paired machine of theirs to send it to (or nothing to send), nothing would ever settle it.
    if told == 0 && conv.kind == ChatConversationKind::Dm && except.is_none() {
        set_state(state, &message.id, ChatMessageState::Failed);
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
    let found = state.lan_discovery.entry_of_install(&peer.install_id).ok_or("that machine is not on the network now")?;
    let bytes = post_sealed(state, &found, sealed).await?;
    let opened = crate::backend::lan_seal::open(&peer.install_id, &bytes).map_err(|e| format!("that machine's answer could not be opened: {}", e.reason()))?;
    serde_json::from_slice(&opened).map_err(|e| format!("that machine's answer was not understood: {e}"))
}

/// The sealed bytes to the machine at its LAN address, and the sealed bytes it answers.
pub(crate) async fn post_sealed(state: &AppState, found: &crate::backend::lan::discovery::LanInstance, sealed: Vec<u8>) -> Result<Vec<u8>, String> {
    to_computer(state, found, |found| post_sealed_once(state, found, sealed.clone())).await
}

/// One attempt at [`post_sealed`], saying whether the machine may have it.
async fn post_sealed_once(state: &AppState, found: crate::backend::lan::discovery::LanInstance, sealed: Vec<u8>) -> Result<Vec<u8>, (String, Reach)> {
    let base = crate::backend::lan::discovery::peer_base_url(&found.address, found.port);
    crate::server::lan_gate::may_send(state, &base, Surface::Chat).await.map_err(|why| (why, Reach::Known))?;
    let request = state
        .local_http_client
        .post(format!("{base}{PATH}"))
        .header(agentmux_common::AUTH_KEY_HEADER, &found.auth_key)
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .timeout(SEND_TIMEOUT)
        .body(sealed);
    let response = crate::backend::lan::envelope_send::attach(request, &base).send().await.map_err(|e| (format!("couldn't reach that machine: {e}"), reach_of_error(&e)))?;
    if !response.status().is_success() {
        return Err((format!("that machine answered {}", response.status()), reach_of_status(response.status())));
    }
    response.bytes().await.map(|b| b.to_vec()).map_err(|e| (e.to_string(), Reach::MayHaveIt))
}

/// Start of the loop that tries again what waits for a peer, and lets go of what has waited a day.
pub(crate) fn start(state: &AppState) {
    let state = state.clone();
    spawn(async move {
        let mut tick: u32 = 0;
        loop {
            tokio::time::sleep(RETRY_EVERY).await;
            tick = tick.wrapping_add(1);
            for m in state.mstore.chat_outbox_expire(now_ms()).unwrap_or_default() {
                set_state(&state, &m, ChatMessageState::Failed);
            }
            for install in state.mstore.chat_outbox_installs().unwrap_or_default() {
                deliver(&state, &install).await;
            }
            // Soon after start, then every five minutes: ask each home what the copies missed.
            if tick % SYNC_EVERY_TICKS == 2 {
                sync_copies(&state).await;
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
    let ids = ids_toward(&state, &me, &peer);
    let answer = match &op {
        WireOp::Sync { conversation, after, .. } => serve_sync(&state, &peer, &ids, conversation, after.as_deref()),
        WireOp::File { sha256, offset, .. } => serve_file(&state, &peer, &ids, sha256, *offset).await,
        _ => {
            let asked = if let WireOp::Members { conversation, .. } = &op { Some(conversation.clone()) } else { None };
            match apply(&state, &peer, &ids, op) {
                Ok(()) => asked.map_or_else(WireAnswer::yes, |conversation| members_answer(&state, &peer, &ids, &conversation)),
                // The store failing is this machine's trouble and may pass; the rest is a refusal that asking again will not change.
                Err(e @ ChatError::Store(_)) => WireAnswer::later(e.to_string()),
                Err(e) => WireAnswer::no(e.to_string()),
            }
        }
    };
    sealed_answer(&install, &answer)
}

/// What a copy missed, for a member's machine that asks: the conversation as it is now and the messages after the one it has, as that member may
/// see them (from when they joined). Only an asker who is not in it is answered "gone".
fn serve_sync(state: &AppState, peer: &Pairing, ids: &Ids, conversation: &str, after: Option<&str>) -> WireAnswer {
    if matches!(state.mstore.chat_home(conversation), Ok(Some(_))) {
        return WireAnswer::no("this machine does not keep that conversation");
    }
    let Some(author) = ids.author(&peer.person_name) else { return WireAnswer::no("that machine has no person") };
    // A copy told it is gone is dropped with its history. A conversation that is not here at all does not say the asker is out: this machine's
    // database may have been rolled back or begun again. Nor does a store that fails.
    let conv = match state.mstore.chat_conversation_for(conversation, &author) {
        Ok(c) if c.kind != ChatConversationKind::System => c,
        Ok(_) | Err(ChatError::NotMember) => return WireAnswer::gone(),
        Err(e @ (ChatError::Store(_) | ChatError::NotFound(_))) => return WireAnswer::later(e.to_string()),
        Err(e) => return WireAnswer::no(e.to_string()),
    };
    // Oldest first, page by page. A cursor this machine does not know is no reason to bring nothing: from where the member joined.
    let (page, more) = match state.mstore.chat_sync_page(conversation, &author, after, SYNC_PAGE) {
        Ok(page) => page,
        Err(e @ ChatError::Store(_)) => return WireAnswer::later(e.to_string()),
        Err(e) => return WireAnswer::no(e.to_string()),
    };
    let upto = page.last().map(|m| m.id.clone());
    let messages = page.iter().filter(|m| !m.deleted).filter_map(|m| message_of(m, ids)).collect();
    let WireOp::Conv { conversation: snapshot, .. } = conversation_op(&conv, ids) else { return WireAnswer::no("not understood") };
    WireAnswer { conversation: Some(snapshot), messages, upto, more, ..WireAnswer::yes() }
}

/// Ask each home for what this machine's copies missed (a gap after the outbox gave up, a member list change that was not told): the
/// conversation as it is now, and the messages after where the last sync got to. A home this machine is no longer paired with is left alone.
pub(crate) async fn sync_copies(state: &AppState) {
    let Some(me) = my_person(state).await else { return };
    for (conversation, home) in state.mstore.chat_copies().unwrap_or_default() {
        let Some(peer) = pairing_of(state, &home) else { continue };
        let ids = ids_toward(state, &me, &peer);
        // A copy that was long away is caught up page by page, in this pass.
        for _ in 0..SYNC_ROUNDS {
            let after = state.mstore.chat_sync_after(&conversation).ok().flatten();
            let op = WireOp::Sync { v: WIRE_VERSION, conversation: conversation.clone(), after };
            let Ok(answer) = send(state, &peer, &op).await else { break };
            if !apply_sync_answer(state, &peer, &ids, &conversation, answer) {
                break;
            }
        }
    }
}

/// What a home answered a sync: the copy goes when the home says it is not kept for this machine; otherwise the conversation and the messages are taken
/// as if the home had told them (each by the same rules: only from the home, never a message of the local person that it never wrote).
/// True when there is more to ask for.
pub(crate) fn apply_sync_answer(state: &AppState, peer: &Pairing, ids: &Ids, conversation: &str, answer: WireAnswer) -> bool {
    if answer.gone {
        if state.mstore.chat_copy_drop(conversation, &peer.install_id).unwrap_or(false) {
            crate::server::chat_handlers::ChatHandle::new(state).changed(&local_person(), conversation, None, true);
        }
        return false;
    }
    if !answer.ok {
        return false;
    }
    if let Some(snapshot) = answer.conversation {
        // The messages may be from members this adds: with the store failing, none are taken and the next sync starts where this one did.
        if let Err(ChatError::Store(_)) = apply(state, peer, ids, WireOp::Conv { v: WIRE_VERSION, conversation: snapshot }) {
            return false;
        }
    }
    let (mut reached, mut all) = (None, true);
    for message in answer.messages.into_iter().take(SYNC_PAGE as usize) {
        let id = message.id.clone();
        // A store that fails may take it next time: the next sync starts before it.
        if let Err(ChatError::Store(_)) = apply(state, peer, ids, WireOp::Msg { v: WIRE_VERSION, message }) {
            all = false;
            break;
        }
        reached = Some(id);
    }
    // All taken: past what the home looked at and did not send too. A home that does not say leaves the last it sent.
    let reached = if all { answer.upto.or(reached) } else { reached };
    let Some(reached) = reached else { return false };
    state.mstore.chat_sync_reached(conversation, &reached).is_ok() && all && answer.more
}

pub(crate) fn apply(state: &AppState, peer: &Pairing, ids: &Ids, op: WireOp) -> Result<(), ChatError> {
    let handle = crate::server::chat_handlers::ChatHandle::new(state);
    let ids = &Ids { held: held_toward(state, peer)?, ..ids.clone() };
    match op {
        WireOp::Sync { .. } => Err(ChatError::Invalid("a sync is asked of a home, it is not told to a copy".to_string())),
        WireOp::Change { conversation, message, change, .. } => {
            // A member's install asks this machine, the home, to change a message: as the person the pairing says, and in a conversation this machine keeps.
            if state.mstore.chat_home(&conversation)?.is_some() {
                return Err(ChatError::Forbidden("this machine does not keep that conversation".to_string()));
            }
            let author = ids.author(&peer.person_name).ok_or_else(|| ChatError::Invalid("that machine has no person".to_string()))?;
            // A system conversation is visible to any principal, so it is refused by what it is, as a post to it is.
            if state.mstore.chat_conversation_for(&conversation, &author)?.kind == ChatConversationKind::System {
                return Err(ChatError::Forbidden("a system conversation is not shared".to_string()));
            }
            let stored = state.mstore.chat_message(&message, &author)?;
            if stored.conversation != conversation {
                return Err(ChatError::Invalid("that message is in another conversation".to_string()));
            }
            let change = Change::of(change);
            let done = change.run(state, &message, &author)?;
            handle.changed(&local_person(), &done.conversation, Some(&done.id), false);
            let (state, except) = (state.clone(), peer.install_id.clone());
            spawn(async move {
                if let Some(me) = my_person(&state).await {
                    fan_out_change(&state, &me, &conversation, &author, &message, &change, Some(&except)).await;
                }
            });
            Ok(())
        }
        WireOp::File { .. } => Err(ChatError::Invalid("a file is asked of a machine, it is not told".to_string())),
        WireOp::Dm { message, .. } => dm_received(state, &handle, peer, ids, &message),
        WireOp::DmChange { message, change, .. } => dm_changed(state, &handle, peer, ids, &message, change),
        WireOp::Members { conversation, change, .. } => members_apply(state, &handle, peer, ids, &conversation, change),
        WireOp::Changed { conversation, message, by, change, .. } => changed_received(state, &handle, peer, ids, &conversation, &message, &by, change),
        WireOp::Conv { conversation, .. } => {
            let members: Vec<(ChatPrincipal, ChatRole)> =
                conversation.members.iter().take(MAX_WIRE_MEMBERS).filter_map(|m| Some((ids.told_of(&m.person, &m.name, &peer.person_name)?, role_of(m.owner)))).collect();
            let mirror = Mirror { id: conversation.id.clone(), kind: conversation.kind, name: conversation.name, topic: conversation.topic, created: conversation.created, members };
            // The first time a conversation arrives, the person whose machine keeps it has to be in it. One already here stays when they leave.
            let keeper = ids.author(&peer.person_name).map(|p| p.key());
            if state.mstore.chat_conversation_any(&mirror.id).is_err() && !mirror.members.iter().any(|(p, _)| Some(p.key()) == keeper) {
                return Err(ChatError::Forbidden("the person whose computer keeps a conversation is one of its members".to_string()));
            }
            state.mstore.chat_mirror_conversation(&mirror, &peer.install_id, &local_person(), now_ms())?;
            handle.changed(&local_person(), &conversation.id, None, true);
            Ok(())
        }
        WireOp::Msg { message, .. } => {
            // Only the conversation's home tells a copy about messages, and it cannot put words in the local person's mouth.
            if state.mstore.chat_home(&message.conversation)?.as_deref() != Some(peer.install_id.as_str()) {
                return Err(ChatError::Forbidden("that conversation is not kept by this machine from you".to_string()));
            }
            let author = ids.told_of(&message.author, &message.author_name, &peer.person_name).ok_or_else(|| ChatError::Invalid("an author is a person of the LAN".to_string()))?;
            if author.key() == local_person().key() {
                // My own message coming back from the home: it is there, and delivered; one that I never wrote is refused.
                let mine = state.mstore.chat_message(&message.id, &local_person()).map_err(|_| ChatError::Forbidden("the home cannot write as you".to_string()))?;
                // A sync tells it again: the person hears of it only when it changes.
                if mine.state != ChatMessageState::Delivered {
                    set_state(state, &mine.id, ChatMessageState::Delivered);
                }
                return Ok(());
            }
            store_message(state, &handle, peer, &message, &author, ids)?;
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
            if let Some(stored) = store_message(state, &handle, peer, &message, &author, ids)? {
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

/// The home tells a copy that a message was changed, by whom: only the conversation's home, and never in the local person's name.
fn changed_received(state: &AppState, handle: &crate::server::chat_handlers::ChatHandle, peer: &Pairing, ids: &Ids, conversation: &str, message: &str, by: &str, change: WireChange) -> Result<(), ChatError> {
    // Only the conversation's home tells a copy that a message was changed, and never in the local person's name.
    if state.mstore.chat_home(conversation)?.as_deref() != Some(peer.install_id.as_str()) {
        return Err(ChatError::Forbidden("that conversation is not kept by this machine from you".to_string()));
    }
    let by = ids.to_local(by, "").ok_or_else(|| ChatError::Invalid("a change is by a person of the LAN".to_string()))?;
    if by.key() == local_person().key() {
        return Err(ChatError::Forbidden("the home cannot change a message as you".to_string()));
    }
    let stored = match state.mstore.chat_message(message, &by) {
        Ok(stored) => stored,
        // A message this copy never had (a gap that a sync has yet to close) has nothing to change.
        Err(ChatError::NotFound(_)) => return Ok(()),
        Err(e) => return Err(e),
    };
    if stored.conversation != conversation {
        return Err(ChatError::Invalid("that message is in another conversation".to_string()));
    }
    let done = Change::of(change).run(state, message, &by)?;
    handle.changed(&local_person(), &done.conversation, Some(&done.id), false);
    Ok(())
}

/// A direct message from the other person's machine: kept in this machine's own direct message with them (made when there is none), as the person
/// the pairing says, with the id and date it was sent with; a retry stores nothing twice.
fn dm_received(state: &AppState, handle: &crate::server::chat_handlers::ChatHandle, peer: &Pairing, ids: &Ids, message: &WireMessage) -> Result<(), ChatError> {
    let author = ids.author(&peer.person_name).ok_or_else(|| ChatError::Invalid("that machine has no person".to_string()))?;
    if author.key() == local_person().key() {
        return Err(ChatError::Forbidden("a direct message is between two people".to_string()));
    }
    let new = NewConversation { kind: ChatConversationKind::Dm, name: None, topic: None, members: vec![author.clone()] };
    let conversation = state.mstore.chat_conversation_create(&new, &local_person(), now_ms())?;
    if conversation.members.len() != 2 {
        return Err(ChatError::Invalid("a direct message is between two people".to_string()));
    }
    handle.changed(&local_person(), &conversation.id, None, true);
    let message = WireMessage { conversation: conversation.id.clone(), ..message.clone() };
    store_message(state, handle, peer, &message, &author, ids)?;
    Ok(())
}

/// A change to a message of a direct message, from the other person's machine: made as the person the pairing says, to the message of that id in the
/// direct message with them, under the store's rules. A message this machine never had is nothing to change.
fn dm_changed(state: &AppState, handle: &crate::server::chat_handlers::ChatHandle, peer: &Pairing, ids: &Ids, message: &str, change: WireChange) -> Result<(), ChatError> {
    let author = ids.author(&peer.person_name).ok_or_else(|| ChatError::Invalid("that machine has no person".to_string()))?;
    let stored = match state.mstore.chat_message(message, &author) {
        Ok(stored) => stored,
        Err(ChatError::NotFound(_) | ChatError::NotMember) => return Ok(()),
        Err(e) => return Err(e),
    };
    if state.mstore.chat_conversation_for(&stored.conversation, &author)?.kind != ChatConversationKind::Dm {
        return Err(ChatError::Forbidden("that message is not in a direct message".to_string()));
    }
    let done = Change::of(change).run(state, message, &author)?;
    handle.changed(&local_person(), &done.conversation, Some(&done.id), false);
    Ok(())
}

// ---------------------------------------------------------------------- files

/// How many files this machine fetches at once, and how many times it asks a machine that does not have one yet (about ten minutes).
static FETCHES: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);
const FILE_TRIES: u32 = 30;
/// Why a download gave up on a machine that did not answer or did not have the file.
const PEER_GONE: &str = "that machine did not have the file";

fn fetching() -> &'static Mutex<HashSet<String>> {
    static SET: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    SET.get_or_init(Default::default)
}

/// What a message of this machine carries, as a peer is told of it.
fn wire_files(message: &ChatMessage) -> Vec<JektFile> {
    message.attachments.iter().map(|a| JektFile { sha256: a.hash.clone(), name: a.name.clone(), size: u64::try_from(a.size).unwrap_or(0) }).collect()
}

/// The files a message of another machine names, held to the LAN limits (the count, a clean name, the size of each and of all): refused as a whole when they are not.
fn received_files(files: &[JektFile]) -> Result<Vec<JektFile>, ChatError> {
    if !files.is_empty() {
        jekt_files::validate_for_tier(files, "lan").map_err(ChatError::Invalid)?;
    }
    Ok(files.to_vec())
}

/// A file as the message shows it until the reader opens it: a file, never an image shown inline (nothing is decoded from what a peer sent).
fn shown_file(file: &JektFile) -> ChatAttachment {
    ChatAttachment { hash: file.sha256.clone(), name: file.name.clone(), mime: "application/octet-stream".to_string(), size: i64::try_from(file.size).unwrap_or(i64::MAX), kind: ChatAttachmentKind::File }
}

/// The files of a message that just arrived are fetched from the machine that sent it, in the background: the message shows at once, and a file opens when it is here.
fn fetch_in_background(state: &AppState, from: &Pairing, files: Vec<JektFile>) {
    // A test has no peer to ask, and must not touch the attachment store of the machine it runs on.
    if files.is_empty() || cfg!(test) {
        return;
    }
    let (state, from) = (state.clone(), from.clone());
    spawn(async move { fetch_files(&state, &from, files).await });
}

/// Whether this machine has a file a message names. One it has is marked sent: the message names it for as long as the message is kept,
/// and a file nothing marked is removed after a week.
fn keep_if_here(store: &crate::backend::attachments::store::Store, sha256: &str) -> bool {
    let here = store.has_blob(sha256);
    if here {
        store.mark_sent(sha256);
    }
    here
}

async fn fetch_files(state: &AppState, from: &Pairing, files: Vec<JektFile>) {
    let svc = crate::backend::attachments::init(state.broker.clone(), state.config_watcher.clone());
    for file in files {
        if keep_if_here(svc.store(), &file.sha256) || !fetching().lock().unwrap().insert(file.sha256.clone()) {
            continue;
        }
        let tmp = svc.store().new_incoming_path();
        let result = match download(state, from, &file, &tmp).await {
            Ok(()) => svc.store_undecoded(tmp.clone(), file.sha256.clone(), file.name.clone()).await.map_err(|e| e.message),
            Err(why) => Err(why),
        };
        if result.is_ok() {
            keep_if_here(svc.store(), &file.sha256);
        }
        if let Err(why) = result {
            let _ = tokio::fs::remove_file(&tmp).await;
            tracing::info!("chat: a file from another machine was not fetched: {why}");
            if why == PEER_GONE {
                // The machine is not answering: the rest of this message's files wait for the message to be told again, not for a slot.
                fetching().lock().unwrap().remove(&file.sha256);
                return;
            }
        }
        fetching().lock().unwrap().remove(&file.sha256);
    }
}

/// One file, a chunk at a time, into `tmp`: sealed like everything else, checked against its hash and size, and given up on after a while of asking
/// a machine that does not have it yet.
async fn download(state: &AppState, from: &Pairing, file: &JektFile, tmp: &std::path::Path) -> Result<(), String> {
    use sha2::Digest;
    use tokio::io::AsyncWriteExt;
    let mut out = tokio::fs::File::create(tmp).await.map_err(|e| e.to_string())?;
    let mut hasher = sha2::Sha256::new();
    let (mut offset, mut waits) = (0u64, 0u32);
    while offset < file.size {
        let op = WireOp::File { v: WIRE_VERSION, sha256: file.sha256.clone(), offset };
        // A slot is held for the request only, never while waiting to ask again.
        let reply = {
            let _slot = FETCHES.acquire().await.map_err(|e| e.to_string())?;
            send(state, from, &op).await
        };
        let answer = match reply {
            Ok(a) if a.ok => a,
            Ok(a) if !a.retry => return Err(a.why),
            _ => {
                waits += 1;
                if waits > FILE_TRIES {
                    return Err(PEER_GONE.to_string());
                }
                tokio::time::sleep(RETRY_EVERY).await;
                continue;
            }
        };
        let chunk = chunk_of(&answer, offset, file.size)?;
        hasher.update(&chunk);
        out.write_all(&chunk).await.map_err(|e| e.to_string())?;
        offset += chunk.len() as u64;
        waits = 0;
    }
    out.flush().await.map_err(|e| e.to_string())?;
    if hex::encode(hasher.finalize()) != file.sha256 {
        return Err("the bytes did not match their hash".to_string());
    }
    Ok(())
}

/// The bytes of an answer to a file request, when they are what was asked: the file's size as sent, and a chunk that starts where the last ended and stays inside it.
fn chunk_of(answer: &WireAnswer, offset: u64, size: u64) -> Result<Vec<u8>, String> {
    use base64::Engine as _;
    let data = answer.data.as_deref().ok_or("that machine sent no bytes")?;
    if answer.total != size {
        return Err("that machine's file is not the size it was sent as".to_string());
    }
    let bytes = base64::engine::general_purpose::STANDARD.decode(data).map_err(|_| "the bytes were not understood".to_string())?;
    if bytes.is_empty() || bytes.len() > FILE_CHUNK || offset.saturating_add(bytes.len() as u64) > size {
        return Err("that machine sent more or less than was asked for".to_string());
    }
    Ok(bytes)
}

/// A chunk of a stored file from `offset`, and the file's size.
async fn read_chunk(path: &std::path::Path, offset: u64) -> std::io::Result<(Vec<u8>, u64)> {
    use tokio::io::{AsyncReadExt, AsyncSeekExt};
    let mut file = tokio::fs::File::open(path).await?;
    let total = file.metadata().await?.len();
    let mut bytes = vec![0u8; usize::try_from(total.saturating_sub(offset).min(FILE_CHUNK as u64)).unwrap_or(0)];
    if !bytes.is_empty() {
        file.seek(std::io::SeekFrom::Start(offset)).await?;
        file.read_exact(&mut bytes).await?;
    }
    Ok((bytes, total))
}

/// A peer asks for a chunk of a file: only a person who is in a conversation it was sent to, and only a file this machine has (one still on its way
/// here is "ask again").
async fn serve_file(state: &AppState, peer: &Pairing, ids: &Ids, sha256: &str, offset: u64) -> WireAnswer {
    use base64::Engine as _;
    let Some(author) = ids.author(&peer.person_name) else { return WireAnswer::no("that machine has no person") };
    if sha256.len() != 64 || !sha256.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
        return WireAnswer::no("not a file");
    }
    match state.mstore.chat_file_visible(sha256, &author, &peer.install_id) {
        Ok(true) => {}
        Ok(false) => return WireAnswer::no("that file is not one you may read here"),
        Err(e) => return WireAnswer::later(e.to_string()),
    }
    let svc = crate::backend::attachments::init(state.broker.clone(), state.config_watcher.clone());
    let Some((path, _)) = svc.store().find_blob(sha256) else { return WireAnswer::later("this machine does not have that file yet") };
    match read_chunk(&path, offset).await {
        Ok((bytes, total)) if total <= jekt_files::tier_limits("lan").map_or(0, |l| l.0) => WireAnswer { data: Some(base64::engine::general_purpose::STANDARD.encode(bytes)), total, ..WireAnswer::yes() },
        Ok(_) => WireAnswer::no("that file is over the limit for the LAN"),
        Err(e) => WireAnswer::later(e.to_string()),
    }
}

/// Store a message of another machine's person; Some when it is new.
fn store_message(state: &AppState, handle: &crate::server::chat_handlers::ChatHandle, from: &Pairing, message: &WireMessage, author: &ChatPrincipal, ids: &Ids) -> Result<Option<ChatMessage>, ChatError> {
    let mentions = message.mentions.iter().filter_map(|p| ids.to_local(p, "")).map(|p| p.key()).collect();
    let files = received_files(&message.files)?;
    // The message answered may never have come here (an agent's words are not sent to other machines, nor is what was said before a member
    // joined): the answer is kept, without the link.
    let reply_to = message.reply_to.clone().filter(|id| state.mstore.chat_message(id, author).is_ok_and(|m| m.conversation == message.conversation));
    let new = NewMessage {
        body: message.body.clone(),
        reply_to,
        client_id: None,
        mentions,
        attachments: files.iter().map(|f| ChatAttachmentRef { hash: f.sha256.clone(), name: f.name.clone() }).collect(),
        details: files.iter().map(shown_file).collect(),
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
    // Also for a message that was here already: a retry is a second chance at a file that did not come.
    fetch_in_background(state, from, files);
    Ok(inserted.then_some(stored))
}

#[cfg(test)]
#[path = "chat_lan_tests.rs"]
mod tests;

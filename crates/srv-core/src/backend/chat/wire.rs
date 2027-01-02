// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! What two AgentMux installs on a LAN say to each other about a shared conversation (spec 3.4.4), and how a person is
//! named on the wire and at home. Pure: nothing here reads a store or a socket, so every rule is tested by itself.
//!
//! A person has one id on the LAN (`acct:…` or `loc:…`, from the pairing). In Chat a principal id has no colon, so a
//! remote person is `person:acct_…` here, and the local person is `person:local`. The pair of functions in [`Ids`] is the
//! only place the two are converted, and a peer's author is never read from what it sent: [`Ids::author`] is the person the
//! pairing says it is.

use agentmux_common::jekt_files::JektFile;
use serde::{Deserialize, Serialize};

use super::rules::{valid_principal_id, MAX_ID_CHARS};
use super::types::{ChatConversationKind, ChatPrincipal, ChatPrincipalKind, ChatRole};

/// The wire format's version. A peer that sends another is refused, not guessed at.
pub const WIRE_VERSION: u32 = 1;
/// The most members a snapshot lists, and the most mentions on a wire message.
pub const MAX_WIRE_MEMBERS: usize = 200;
/// The most messages one sync brings back.
pub const SYNC_PAGE: u32 = 200;
/// The most bytes of a file one answer carries (it travels as text, a third bigger).
pub const FILE_CHUNK: usize = 512 * 1024;
/// The longest sealed body taken from a peer, in bytes (a post is at most 8 kB; a snapshot of 200 people fits).
pub const MAX_WIRE_BYTES: usize = 256 * 1024;

/// One member of a shared conversation, named by LAN person id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireMember {
    pub person: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub owner: bool,
}

/// A conversation as its home tells it to the other members' installs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireConversation {
    pub id: String,
    pub kind: ChatConversationKind,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub topic: String,
    pub created: i64,
    pub members: Vec<WireMember>,
}

/// A message in flight. Its id is the author's own (a ULID), so a retry stores nothing twice.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireMessage {
    pub id: String,
    pub conversation: String,
    /// The author's LAN person id. Read only when a home tells a mirror whose message it is: a post to a home takes its author
    /// from the pairing, whatever this says.
    pub author: String,
    #[serde(default)]
    pub author_name: String,
    pub body: String,
    #[serde(default)]
    pub reply_to: Option<String>,
    pub created: i64,
    /// LAN person ids of the people it mentions.
    #[serde(default)]
    pub mentions: Vec<String>,
    /// The files it carries: only what they are (hash, name, size). The bytes are fetched, sealed, from the machine that sent the message.
    #[serde(default)]
    pub files: Vec<JektFile>,
}

/// What is done to a message that is already there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WireChange {
    Edit { body: String },
    Delete,
    React { emoji: String, on: bool },
}

/// Who is in a conversation, changed by one of its members from a machine that only holds a copy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WireMembers {
    /// Add this person (named by LAN person id).
    Add { person: String, #[serde(default)] name: String },
    /// Take this person out; the asker's own id is leaving.
    Remove { person: String },
}

/// What one install sends another: sealed, in the body of `POST /agentmux/chat/lan`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum WireOp {
    /// From a home: this conversation, with these members, now (it makes the mirror, or updates it; a member who is not listed is out).
    Conv { v: u32, conversation: WireConversation },
    /// From a home: this message is in the conversation.
    Msg { v: u32, message: WireMessage },
    /// From a member's install to the home: post this as me.
    Post { v: u32, message: WireMessage },
    /// From a member's install to the home: what have I missed? The conversation as it is now, and the messages after `after` (the newest
    /// the copy has; none when it has none).
    Sync { v: u32, conversation: String, after: Option<String> },
    /// From a member's install to the home: change my message (or, in a channel I own, any), or put my reaction on one.
    Change { v: u32, conversation: String, message: String, change: WireChange },
    /// From a home: `by` changed this message. `by` is read as the person the home says; a copy never takes it for the local person.
    Changed { v: u32, conversation: String, message: String, by: String, change: WireChange },
    /// From a member's install to the home: add a person to the conversation, or take one out (or leave), as me. The home's own rules say
    /// whether I may; its answer carries the conversation as it is then.
    Members { v: u32, conversation: String, change: WireMembers },
    /// A direct message has no home: each side keeps its own copy, under its own conversation id. From the author's install to the other
    /// person's: this message (its `author` and `conversation` are not read: the author is the person the pairing says, and the other side
    /// finds or makes its own direct message with that person).
    Dm { v: u32, message: WireMessage },
    /// The same for a change to a message of a direct message, which both sides know by its id.
    DmChange { v: u32, message: String, change: WireChange },
    /// From any install to the one that sent it a message with files: the bytes of a file of that message from `offset` on, one chunk. It answers
    /// only a person who is in a conversation the file was sent to.
    File { v: u32, sha256: String, offset: u64 },
}

impl WireOp {
    pub fn version(&self) -> u32 {
        match self {
            Self::Conv { v, .. } | Self::Msg { v, .. } | Self::Post { v, .. } | Self::Sync { v, .. } | Self::Change { v, .. } | Self::Changed { v, .. } | Self::Members { v, .. } | Self::Dm { v, .. } | Self::DmChange { v, .. } | Self::File { v, .. } => *v,
        }
    }
}

/// What a home answers a post: the message is stored (or was already), or why not.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireAnswer {
    pub ok: bool,
    #[serde(default)]
    pub why: String,
    /// Not taken for now and worth asking again (the home has no person yet, or its store failed): the message waits, it does not fail.
    #[serde(default)]
    pub retry: bool,
    /// For a sync: the home has no such conversation, or the asker is not in it any more. The copy goes.
    #[serde(default)]
    pub gone: bool,
    /// For a sync: the conversation as it is now, and what the asker missed, oldest first.
    #[serde(default)]
    pub conversation: Option<WireConversation>,
    #[serde(default)]
    pub messages: Vec<WireMessage>,
    /// For a sync: the last message the home looked at for this answer, sent or not (an agent's is not): the next one starts after it.
    #[serde(default)]
    pub upto: Option<String>,
    /// For a sync: there is more after `upto`.
    #[serde(default)]
    pub more: bool,
    /// For a file: the chunk asked for, base64, and the file's whole size.
    #[serde(default)]
    pub data: Option<String>,
    #[serde(default)]
    pub total: u64,
}

impl WireAnswer {
    pub fn yes() -> Self {
        Self { ok: true, why: String::new(), retry: false, gone: false, conversation: None, messages: Vec::new(), upto: None, more: false, data: None, total: 0 }
    }
    pub fn no(why: impl Into<String>) -> Self {
        Self { ok: false, why: why.into(), ..Self::yes() }
    }
    pub fn later(why: impl Into<String>) -> Self {
        Self { ok: false, why: why.into(), retry: true, ..Self::yes() }
    }
    /// A sync of a conversation the home does not have, or the asker is not in.
    pub fn gone() -> Self {
        Self { ok: false, why: "that conversation is not kept for you here".to_string(), gone: true, ..Self::yes() }
    }
}

/// Who is who between this install and one peer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ids {
    /// This install's person on the LAN.
    pub me: String,
    /// The peer's person, from the pairing record.
    pub peer: String,
    /// What the peer's machine calls its person. The same as `peer`, unless the pairing is kept under another id (`ops::finish`).
    pub peer_says: String,
    /// Whether the pairing says the peer's machine is mine (the same person).
    pub peer_is_me: bool,
    /// Ids this install's person has had before (`lan_person_held`): a home that still lists one of them means me.
    pub held: Vec<String>,
}

impl Ids {
    /// A wire person as a principal here: me (by my id, by one I have had, or by the peer's own id when the peer is my
    /// machine) is the local person. An id I have had that is now another person's paired machine is that person.
    pub fn to_local(&self, person: &str, name: &str) -> Option<ChatPrincipal> {
        self.at_home(self.swapped(person), name)
    }

    /// [`Self::to_local`] for a person the peer's install tells of, with the name it gives. Its own person it names as it
    /// names itself ("You"), so that one takes the name the pairing has for it (`peer_name`).
    pub fn told_of(&self, person: &str, name: &str, peer_name: &str) -> Option<ChatPrincipal> {
        let who = self.to_local(person, name)?;
        match self.author(peer_name) {
            Some(peer) if peer.id == who.id => Some(peer),
            _ => Some(who),
        }
    }

    /// What that machine calls itself is the person its pairing is kept under here. When the two ids differ, whoever here has the
    /// id it calls itself (another person, or me) is named to it by the kept one, so no two people share a wire id. Its own
    /// inverse; nothing to do for my own machine.
    fn swapped<'a>(&'a self, id: &'a str) -> &'a str {
        match id {
            _ if self.peer_is_me => id,
            _ if id == self.peer => &self.peer_says,
            _ if id == self.peer_says => &self.peer,
            _ => id,
        }
    }

    /// The principal of a person id as this machine keeps it. The peer's person is me only when the peer's machine is
    /// mine: another person's computer is never me, whatever its id.
    fn at_home(&self, person: &str, name: &str) -> Option<ChatPrincipal> {
        let mine = if person == self.peer { self.peer_is_me } else { person == self.me || self.held.iter().any(|id| id == person) };
        if mine {
            return Some(super::rules::local_person());
        }
        let id = person.replacen(':', "_", 1);
        if !valid_principal_id(&id) || !(id.starts_with("acct_") || id.starts_with("loc_")) {
            return None;
        }
        Some(ChatPrincipal { kind: ChatPrincipalKind::Person, id, name: name.chars().take(80).collect() })
    }

    /// A local person principal as a wire person to this peer: the local person is me, or, to my own machine, the person that machine
    /// knows as itself. Agents and drones are not people and are not named on the wire.
    pub fn to_wire(&self, who: &ChatPrincipal) -> Option<String> {
        if who.kind != ChatPrincipalKind::Person {
            return None;
        }
        if who.id == "local" {
            return Some(if self.peer_is_me { self.peer.clone() } else { self.swapped(&self.me).to_string() });
        }
        let person = self.swapped(&who.id.replacen('_', ":", 1)).to_string();
        (person.starts_with("acct:") || person.starts_with("loc:")).then_some(person).filter(|p| p.chars().count() <= MAX_ID_CHARS)
    }

    /// The person who sent a request from the peer's install: the peer's person (the local one, when the peer is my own machine).
    pub fn author(&self, name: &str) -> Option<ChatPrincipal> {
        self.at_home(&self.peer, name)
    }
}

/// A principal's role on the wire.
pub fn role_of(owner: bool) -> ChatRole {
    if owner {
        ChatRole::Owner
    } else {
        ChatRole::Member
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(peer_is_me: bool) -> Ids {
        let peer: String = if peer_is_me { "acct:aaaa".into() } else { "loc:bbbb".into() };
        Ids { me: "acct:aaaa".into(), peer_says: peer.clone(), peer, peer_is_me, held: vec![] }
    }

    #[test]
    fn an_id_i_have_had_is_me_and_a_paired_persons_id_is_theirs() {
        let ids = Ids { held: vec!["loc:before".into(), "loc:bbbb".into()], ..ids(false) };
        assert_eq!(ids.to_local("loc:before", "").unwrap().key(), "person:local");
        assert_eq!(ids.to_local("loc:bbbb", "Bob").unwrap().key(), "person:loc_bbbb", "the peer is not me");
        assert_eq!(ids.author("Bob").unwrap().key(), "person:loc_bbbb");
        assert_eq!(ids.to_wire(&super::super::rules::local_person()).as_deref(), Some("acct:aaaa"), "I am named by the id I have now");
        assert_eq!(ids.to_local("loc:cccc", "Cy").unwrap().key(), "person:loc_cccc");
    }

    #[test]
    fn a_machine_kept_under_another_id_is_understood_by_what_it_calls_itself() {
        // It announces "loc:bbbb", which this machine already keeps for someone else, so it is kept as "loc:cccc".
        let second = Ids { me: "acct:aaaa".into(), peer: "loc:cccc".into(), peer_says: "loc:bbbb".into(), peer_is_me: false, held: vec![] };
        let them = second.to_local("loc:bbbb", "Pat").unwrap();
        assert_eq!(them.key(), "person:loc_cccc", "its own id is the person it is kept as, never the other one");
        assert_eq!(second.to_wire(&them).as_deref(), Some("loc:bbbb"), "and it is told of itself by the id it knows");
        assert_eq!(second.author("Pat").unwrap().key(), "person:loc_cccc");
        assert_eq!(second.to_local("acct:aaaa", "Me").unwrap().key(), "person:local");
    }

    #[test]
    fn two_people_a_machine_would_call_by_one_id_stay_two_on_the_wire() {
        // A second machine announces "loc:bbbb", already kept for another person here, so it is kept as "loc:cccc".
        let second = Ids { me: "acct:aaaa".into(), peer: "loc:cccc".into(), peer_says: "loc:bbbb".into(), peer_is_me: false, held: vec![] };
        let first = ChatPrincipal { kind: ChatPrincipalKind::Person, id: "loc_bbbb".into(), name: "Pat".into() };
        let it = second.author("Pat").unwrap();
        assert_eq!((second.to_wire(&it).as_deref(), second.to_wire(&first).as_deref()), (Some("loc:bbbb"), Some("loc:cccc")));
        // What comes back under each names the same person again.
        assert_eq!(second.to_local("loc:bbbb", "Pat").unwrap().key(), it.key());
        assert_eq!(second.to_local("loc:cccc", "Pat").unwrap().key(), first.key());
    }

    #[test]
    fn a_machine_that_calls_itself_by_my_id_is_not_taken_for_me() {
        let same = Ids { me: "acct:aaaa".into(), peer: "acct:dddd".into(), peer_says: "acct:aaaa".into(), peer_is_me: false, held: vec![] };
        assert_eq!(same.to_local("acct:aaaa", "Them").unwrap().key(), "person:acct_dddd");
        assert_eq!(same.author("Them").unwrap().key(), "person:acct_dddd");
        let mine = same.to_wire(&super::super::rules::local_person()).unwrap();
        assert_eq!(mine, "acct:dddd", "I am named apart from the id it calls itself");
        assert_eq!(same.to_local(&mine, "Me").unwrap().key(), "person:local");
    }

    #[test]
    fn a_person_is_named_one_way_on_the_wire_and_another_at_home() {
        let other = ids(false);
        let bob = other.to_local("loc:bbbb", "Bob").unwrap();
        assert_eq!(bob.key(), "person:loc_bbbb");
        assert_eq!(other.to_wire(&bob).as_deref(), Some("loc:bbbb"));
        assert_eq!(other.to_local("acct:aaaa", "Me").unwrap().key(), "person:local", "my own id is the local person");
        assert_eq!(other.to_wire(&super::super::rules::local_person()).as_deref(), Some("acct:aaaa"));
    }

    #[test]
    fn my_own_machine_knows_me_by_its_own_person_id() {
        let own = Ids { me: "acct:aaaa".into(), peer: "loc:mine".into(), peer_says: "loc:mine".into(), peer_is_me: true, held: vec![] };
        assert_eq!(own.to_local("loc:mine", "").unwrap().key(), "person:local");
        assert_eq!(own.to_wire(&super::super::rules::local_person()).as_deref(), Some("loc:mine"));
        assert_eq!(own.author("x").unwrap().key(), "person:local", "a post from my own machine is mine");
    }

    #[test]
    fn a_peer_is_never_the_author_it_names() {
        let other = ids(false);
        // The payload may say any author; the one used is the pairing's.
        assert_eq!(other.author("Bob").unwrap().key(), "person:loc_bbbb");
        // Only people with a LAN person id are named, and an id is not made of anything but what it should be.
        assert!(other.to_local("agent:jory", "").is_none());
        assert!(other.to_local("loc:a,b", "").is_none());
        assert!(other.to_local("", "").is_none());
        assert!(other.to_wire(&ChatPrincipal { kind: ChatPrincipalKind::Agent, id: "jory".into(), name: String::new() }).is_none());
        assert!(other.to_wire(&ChatPrincipal { kind: ChatPrincipalKind::Person, id: "someone".into(), name: String::new() }).is_none());
    }

    #[test]
    fn a_message_names_its_files_and_a_file_is_asked_for_by_hash_and_offset() {
        let mut message = WireMessage { id: "01H".into(), conversation: "c".into(), author: "loc:bbbb".into(), author_name: String::new(), body: String::new(), reply_to: None, created: 5, mentions: vec![], files: vec![] };
        // A peer that sends no files (an older one) is read as sending none.
        assert!(serde_json::from_str::<WireMessage>("{\"id\":\"a\",\"conversation\":\"c\",\"author\":\"loc:b\",\"body\":\"x\",\"created\":1}").unwrap().files.is_empty());
        message.files.push(JektFile { sha256: "ab".repeat(32), name: "plan.pdf".into(), size: 10 });
        let text = serde_json::to_string(&message).unwrap();
        assert_eq!(serde_json::from_str::<WireMessage>(&text).unwrap(), message);
        let ask = WireOp::File { v: WIRE_VERSION, sha256: "ab".repeat(32), offset: 5 };
        assert!(serde_json::to_string(&ask).unwrap().contains("\"op\":\"file\""));
        assert_eq!(serde_json::from_str::<WireOp>(&serde_json::to_string(&ask).unwrap()).unwrap(), ask);
    }

    #[test]
    fn a_direct_message_round_trips_without_naming_a_conversation_it_belongs_to() {
        let op = WireOp::DmChange { v: WIRE_VERSION, message: "01H".into(), change: WireChange::Delete };
        let text = serde_json::to_string(&op).unwrap();
        assert!(text.contains("\"op\":\"dm_change\""));
        assert_eq!(serde_json::from_str::<WireOp>(&text).unwrap(), op);
    }

    #[test]
    fn a_member_change_round_trips_and_names_what_it_does() {
        let op = WireOp::Members { v: WIRE_VERSION, conversation: "c".into(), change: WireMembers::Add { person: "loc:cccc".into(), name: "Cy".into() } };
        let text = serde_json::to_string(&op).unwrap();
        assert!(text.contains("\"op\":\"members\"") && text.contains("\"kind\":\"add\""));
        assert_eq!(serde_json::from_str::<WireOp>(&text).unwrap(), op);
        assert_eq!(op.version(), WIRE_VERSION);
        assert!(serde_json::from_str::<WireOp>("{\"op\":\"members\",\"v\":1,\"conversation\":\"c\",\"change\":{\"kind\":\"promote\",\"person\":\"x\"}}").is_err());
    }

    #[test]
    fn the_wire_format_round_trips() {
        let op = WireOp::Post {
            v: WIRE_VERSION,
            message: WireMessage { id: "01H".into(), conversation: "c".into(), author: "loc:bbbb".into(), author_name: "Bob".into(), body: "hi".into(), reply_to: None, created: 5, mentions: vec![], files: vec![] },
        };
        let text = serde_json::to_string(&op).unwrap();
        assert!(text.contains("\"op\":\"post\""));
        assert_eq!(serde_json::from_str::<WireOp>(&text).unwrap(), op);
        assert!(serde_json::from_str::<WireOp>("{\"op\":\"rm\"}").is_err());
    }

    #[test]
    fn another_persons_computer_is_never_me_whatever_its_id() {
        let theirs = Ids { me: "acct:aaaa".into(), peer: "acct:aaaa".into(), peer_says: "acct:aaaa".into(), peer_is_me: false, held: vec![] };
        assert_eq!(theirs.author("Pat").unwrap().key(), "person:acct_aaaa");
        assert_eq!(theirs.to_local("acct:aaaa", "Pat").unwrap().key(), "person:acct_aaaa");
        // Nor when their computer is kept under an id this machine once had.
        let earlier = Ids { me: "loc:now".into(), peer: "loc:then".into(), peer_says: "loc:then".into(), peer_is_me: false, held: vec!["loc:then".into()] };
        assert_eq!(earlier.author("Pat").unwrap().key(), "person:loc_then");
        assert_eq!(earlier.to_local("loc:then", "Pat").unwrap().key(), "person:loc_then");
    }

    /// A computer that keeps a group with two that once shared an id keeps them apart, and names each to the other by the id it keeps
    /// it under.
    #[test]
    fn a_third_computer_names_each_of_two_that_shared_an_id_by_the_one_it_keeps() {
        let toward_b = Ids { me: "loc:c".into(), peer: "loc:kept-for-b".into(), peer_says: "loc:shared".into(), peer_is_me: false, held: vec![] };
        let a = crate::backend::chat::ChatPrincipal { kind: crate::backend::chat::ChatPrincipalKind::Person, id: "loc_shared".into(), name: "A".into() };
        assert_eq!(toward_b.to_wire(&a).as_deref(), Some("loc:kept-for-b"));
        let at_b = Ids { me: "loc:b".into(), peer: "loc:c".into(), peer_says: "loc:c".into(), peer_is_me: false, held: vec!["loc:shared".into()] };
        assert_eq!(at_b.to_local("loc:kept-for-b", "A").unwrap().key(), "person:loc_kept-for-b");
    }
}

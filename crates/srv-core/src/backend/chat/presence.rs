// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! Presence and typing (docs/specs/SPEC_CHAT_COLLABORATIVE_PANE_2026_12_07.md 4.5): who is here, and who is typing.
//!
//! Nothing here is stored. A person's state is what their window last said (`chat.setpresence`, repeated as a heartbeat),
//! and it lapses to offline when the window goes quiet. An agent's state is the one the Swarm shows. Typing is a hint
//! the home relays and forgets. All of it is told only about the members of one conversation: a caller who is not a
//! member gets nothing (`chat_handlers` checks that before it asks this module anything).

use std::collections::HashMap;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use super::types::{ChatMember, ChatPrincipal, ChatPrincipalKind};
use crate::backend::agent_runtime_state::AgentRuntimeState;

/// A window that has not said anything for this long is gone: its person reads offline.
pub const PERSON_TTL_MS: i64 = 3 * 60_000;
/// A person with no input for this long is away (the window decides, and says so with `chat.setpresence`).
pub const AWAY_AFTER_MS: i64 = 10 * 60_000;
/// A typing hint from the same person in the same conversation closer than this to the last one is dropped.
pub const TYPING_MIN_GAP_MS: i64 = 1_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "lowercase")]
pub enum ChatPresenceState {
    Online,
    Away,
    /// An agent in the middle of a turn: its answer comes when the step ends.
    Working,
    Offline,
}

/// `chat.typing`: the caller is typing in `conversation`. Stores nothing.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandChatTypingData {
    pub conversation: String,
}

/// `chat.presence`: the state of each member of `conversation`.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandChatPresenceData {
    pub conversation: String,
}

/// `chat.setpresence`: the caller's own state, `online` or `away` (the others are not a person's to choose).
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandChatSetPresenceData {
    pub state: ChatPresenceState,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ChatPresenceEntry {
    pub principal: ChatPrincipal,
    pub state: ChatPresenceState,
}

/// The event (`chat:presence`): a member's state changed in a conversation, or they are typing (`typing` true; a
/// hint that lapses by itself after a few seconds, so there is no event for "stopped").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ChatPresenceEvent {
    pub conversation: String,
    pub principal: ChatPrincipal,
    pub state: ChatPresenceState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub typing: Option<bool>,
}

/// What an agent's runtime state reads as in a conversation.
pub fn presence_of_agent(state: AgentRuntimeState) -> ChatPresenceState {
    match state {
        AgentRuntimeState::Working => ChatPresenceState::Working,
        AgentRuntimeState::Idle | AgentRuntimeState::Starting | AgentRuntimeState::WaitingOnUser => ChatPresenceState::Online,
        AgentRuntimeState::Stopped | AgentRuntimeState::Limited | AgentRuntimeState::SignedOut | AgentRuntimeState::Error => {
            ChatPresenceState::Offline
        }
    }
}

#[derive(Default)]
struct Inner {
    /// Principal key -> what the window said and when.
    people: HashMap<String, (ChatPresenceState, i64)>,
    /// (conversation, principal key) -> when its last typing hint was relayed.
    typing: HashMap<(String, String), i64>,
}

/// The state this process holds about who is here. One per srv.
#[derive(Default)]
pub struct PresenceTracker {
    inner: Mutex<Inner>,
}

impl PresenceTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// The person's window says `state` (`online` or `away`). Returns what the person read as before (offline when
    /// there was nothing or it had lapsed), so the caller can publish only a change. Refuses any other state.
    pub fn set_person(&self, who: &ChatPrincipal, state: ChatPresenceState, now_ms: i64) -> Result<ChatPresenceState, String> {
        if !matches!(state, ChatPresenceState::Online | ChatPresenceState::Away) {
            return Err("a person's state is online or away".to_string());
        }
        let mut inner = self.inner.lock().unwrap();
        let before = person_at(&inner, &who.key(), now_ms);
        inner.people.insert(who.key(), (state, now_ms));
        Ok(before)
    }

    /// How a person reads now: the window's last word, offline once it has been quiet for [`PERSON_TTL_MS`].
    pub fn person(&self, who: &ChatPrincipal, now_ms: i64) -> ChatPresenceState {
        person_at(&self.inner.lock().unwrap(), &who.key(), now_ms)
    }

    /// The state of each of `members`, for the one who asked (`asker`, whose window is open, so who is online whatever
    /// it last said). A person reads as the tracker holds them, an agent as `agents` (route id -> state) shows it, and
    /// an agent the Swarm does not know reads offline. A conversation that lists no members (a system feed) gives none.
    pub fn entries(
        &self,
        members: &[ChatMember],
        asker: &ChatPrincipal,
        agents: &HashMap<String, ChatPresenceState>,
        now_ms: i64,
    ) -> Vec<ChatPresenceEntry> {
        let mut inner = self.inner.lock().unwrap();
        if person_at(&inner, &asker.key(), now_ms) == ChatPresenceState::Offline {
            inner.people.insert(asker.key(), (ChatPresenceState::Online, now_ms));
        }
        members
            .iter()
            .map(|m| {
                let state = match m.principal.kind {
                    ChatPrincipalKind::Person => person_at(&inner, &m.principal.key(), now_ms),
                    ChatPrincipalKind::Agent => agents.get(&m.principal.id).copied().unwrap_or(ChatPresenceState::Offline),
                };
                ChatPresenceEntry { principal: m.principal.clone(), state }
            })
            .collect()
    }

    /// Whether this typing hint is worth relaying: the first one in a conversation from this person, or one at least
    /// [`TYPING_MIN_GAP_MS`] after the last. Forgets the hints that have long lapsed, so the map stays small.
    pub fn typing_due(&self, conversation: &str, who: &ChatPrincipal, now_ms: i64) -> bool {
        let mut inner = self.inner.lock().unwrap();
        inner.typing.retain(|_, at| now_ms - *at < 60_000);
        let slot = (conversation.to_string(), who.key());
        match inner.typing.get(&slot) {
            Some(at) if now_ms - *at < TYPING_MIN_GAP_MS => false,
            _ => {
                inner.typing.insert(slot, now_ms);
                true
            }
        }
    }
}

fn person_at(inner: &Inner, key: &str, now_ms: i64) -> ChatPresenceState {
    match inner.people.get(key) {
        Some((state, at)) if now_ms - *at < PERSON_TTL_MS => *state,
        _ => ChatPresenceState::Offline,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::chat::types::ChatRole;

    fn person() -> ChatPrincipal {
        ChatPrincipal { kind: ChatPrincipalKind::Person, id: "local".into(), name: "You".into() }
    }

    fn agent(id: &str) -> ChatPrincipal {
        ChatPrincipal { kind: ChatPrincipalKind::Agent, id: id.into(), name: id.into() }
    }

    fn member(principal: ChatPrincipal) -> ChatMember {
        ChatMember { principal, role: ChatRole::Member, joined: 0 }
    }

    #[test]
    fn a_conversation_lists_each_member_by_their_own_source_and_the_asker_is_online() {
        let t = PresenceTracker::new();
        let members = vec![member(person()), member(agent("jory")), member(agent("loap")), member(agent("ghost"))];
        let agents = HashMap::from([("jory".to_string(), ChatPresenceState::Working), ("loap".to_string(), ChatPresenceState::Online)]);
        let got = t.entries(&members, &person(), &agents, 5_000);
        let states: Vec<_> = got.iter().map(|e| e.state).collect();
        assert_eq!(
            states,
            vec![ChatPresenceState::Online, ChatPresenceState::Working, ChatPresenceState::Online, ChatPresenceState::Offline],
            "the asker's open window is online, an unknown agent offline"
        );
        assert!(t.entries(&[], &person(), &agents, 5_000).is_empty(), "a system feed lists no one");
    }

    #[test]
    fn asking_does_not_undo_an_away_the_window_set() {
        let t = PresenceTracker::new();
        t.set_person(&person(), ChatPresenceState::Away, 0).unwrap();
        let got = t.entries(&[member(person())], &person(), &HashMap::new(), 1_000);
        assert_eq!(got[0].state, ChatPresenceState::Away);
    }

    #[test]
    fn a_person_reads_as_their_window_said_until_it_goes_quiet() {
        let t = PresenceTracker::new();
        assert_eq!(t.person(&person(), 0), ChatPresenceState::Offline, "nothing said yet");
        assert_eq!(t.set_person(&person(), ChatPresenceState::Online, 1_000), Ok(ChatPresenceState::Offline));
        assert_eq!(t.person(&person(), 1_000 + PERSON_TTL_MS - 1), ChatPresenceState::Online);
        assert_eq!(t.person(&person(), 1_000 + PERSON_TTL_MS), ChatPresenceState::Offline, "a quiet window is gone");
    }

    #[test]
    fn setting_returns_what_it_read_as_before_so_only_a_change_is_published() {
        let t = PresenceTracker::new();
        t.set_person(&person(), ChatPresenceState::Online, 0).unwrap();
        assert_eq!(t.set_person(&person(), ChatPresenceState::Online, 60_000), Ok(ChatPresenceState::Online));
        assert_eq!(t.set_person(&person(), ChatPresenceState::Away, 120_000), Ok(ChatPresenceState::Online));
        assert_eq!(t.person(&person(), 120_001), ChatPresenceState::Away);
    }

    #[test]
    fn a_person_cannot_pick_working_or_offline() {
        let t = PresenceTracker::new();
        assert!(t.set_person(&person(), ChatPresenceState::Working, 0).is_err());
        assert!(t.set_person(&person(), ChatPresenceState::Offline, 0).is_err());
        assert_eq!(t.person(&person(), 1), ChatPresenceState::Offline);
    }

    #[test]
    fn typing_hints_closer_than_the_gap_are_dropped_per_conversation_and_person() {
        let t = PresenceTracker::new();
        assert!(t.typing_due("c1", &person(), 10_000));
        assert!(!t.typing_due("c1", &person(), 10_000 + TYPING_MIN_GAP_MS - 1));
        assert!(t.typing_due("c2", &person(), 10_001), "another conversation has its own gap");
        assert!(t.typing_due("c1", &person(), 10_000 + TYPING_MIN_GAP_MS));
    }

    #[test]
    fn an_agent_reads_as_the_swarm_shows_it() {
        use AgentRuntimeState as S;
        assert_eq!(presence_of_agent(S::Working), ChatPresenceState::Working);
        for s in [S::Idle, S::Starting, S::WaitingOnUser] {
            assert_eq!(presence_of_agent(s), ChatPresenceState::Online, "{s:?}");
        }
        for s in [S::Stopped, S::Limited, S::SignedOut, S::Error] {
            assert_eq!(presence_of_agent(s), ChatPresenceState::Offline, "{s:?}");
        }
    }

    #[test]
    fn the_event_carries_no_typing_field_for_a_plain_state_change() {
        let e = ChatPresenceEvent { conversation: "c".into(), principal: person(), state: ChatPresenceState::Away, typing: None };
        assert!(!serde_json::to_string(&e).unwrap().contains("typing"));
        let t = ChatPresenceEvent { typing: Some(true), ..e };
        assert!(serde_json::to_string(&t).unwrap().contains("\"typing\":true"));
    }
}

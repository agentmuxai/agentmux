// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! Presence and typing (docs/specs/SPEC_CHAT_COLLABORATIVE_PANE_2026_12_07.md 4.5): who is here, and who is typing.
//!
//! Nothing here is stored on disk. A person's state is what their window last said (`chat.setpresence`, repeated as a heartbeat),
//! and it lapses to offline when the window goes quiet. An agent's state is the one the Swarm shows. Typing is a hint
//! the home keeps for a few seconds. All of it is told only about the members of one conversation: `chat.presence` checks
//! membership before it answers. The `chat:presence` event reaches every subscriber, so it names a conversation and nothing
//! else; a window that shows the conversation asks `chat.presence` again.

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
/// A typing hint counts for this long after it was sent.
pub const TYPING_SHOW_MS: i64 = 5_000;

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

/// Someone who is typing in a conversation now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ChatTypingEntry {
    pub principal: ChatPrincipal,
    /// How much longer the hint counts; the window lets it lapse by itself.
    #[ts(type = "number")]
    pub ms_left: i64,
}

/// What `chat.presence` answers: each member's state, and who is typing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ChatPresenceResult {
    pub members: Vec<ChatPresenceEntry>,
    pub typing: Vec<ChatTypingEntry>,
}

/// The event (`chat:presence`): who is here or typing changed in a conversation. It names the conversation and nothing
/// else (a broker event reaches every subscriber, member or not); a window that shows it reads `chat.presence`, which
/// answers only a member.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ChatPresenceEvent {
    pub conversation: String,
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
    /// Agent chat id -> the state last told to the windows, so a Swarm change that reads the same is not told again.
    agents: HashMap<String, ChatPresenceState>,
    /// (conversation, principal key) -> who, and when their last typing hint was taken.
    typing: HashMap<(String, String), (ChatPrincipal, i64)>,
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
                    // A drone has no session to watch: it runs when asked (`@drone run`), so it is always reachable.
                    ChatPrincipalKind::Drone => ChatPresenceState::Online,
                };
                ChatPresenceEntry { principal: m.principal.clone(), state }
            })
            .collect()
    }

    /// Whether this typing hint is worth taking: the first one in a conversation from this person, or one at least
    /// [`TYPING_MIN_GAP_MS`] after the last. Takes it when it is. Forgets the hints that have long lapsed.
    pub fn typing_due(&self, conversation: &str, who: &ChatPrincipal, now_ms: i64) -> bool {
        let mut inner = self.inner.lock().unwrap();
        inner.typing.retain(|_, (_, at)| now_ms - *at < 60_000);
        let slot = (conversation.to_string(), who.key());
        match inner.typing.get(&slot) {
            Some((_, at)) if now_ms - *at < TYPING_MIN_GAP_MS => false,
            _ => {
                inner.typing.insert(slot, (who.clone(), now_ms));
                true
            }
        }
    }

    /// An agent's Swarm state is now `state`: whether that reads differently from what was last told (the first time
    /// counts), and so is worth an event.
    pub fn agent_changed(&self, id: &str, state: ChatPresenceState) -> bool {
        self.inner.lock().unwrap().agents.insert(id.to_string(), state) != Some(state)
    }

    /// Who is typing in `conversation` at `now_ms`, and how much longer each hint counts.
    pub fn typing_now(&self, conversation: &str, now_ms: i64) -> Vec<ChatTypingEntry> {
        let inner = self.inner.lock().unwrap();
        let mut out: Vec<(i64, ChatTypingEntry)> = inner
            .typing
            .iter()
            .filter(|((c, _), (_, at))| c == conversation && now_ms - *at < TYPING_SHOW_MS)
            .map(|(_, (who, at))| (*at, ChatTypingEntry { principal: who.clone(), ms_left: TYPING_SHOW_MS - (now_ms - *at) }))
            .collect();
        out.sort_by_key(|(at, _)| *at); // in the order they started
        out.into_iter().map(|(_, e)| e).collect()
    }

    /// A person who posted is not typing any more.
    pub fn stopped_typing(&self, conversation: &str, who: &ChatPrincipal) -> bool {
        self.inner.lock().unwrap().typing.remove(&(conversation.to_string(), who.key())).is_some()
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
    fn who_is_typing_is_kept_for_five_seconds_in_the_order_they_started_and_a_post_ends_it() {
        let t = PresenceTracker::new();
        let jory = agent("jory");
        assert!(t.typing_due("c", &jory, 1_000));
        assert!(t.typing_due("c", &person(), 2_000));
        assert!(t.typing_due("other", &jory, 2_000));
        let now = t.typing_now("c", 3_000);
        assert_eq!(now.iter().map(|e| e.principal.id.as_str()).collect::<Vec<_>>(), ["jory", "local"]);
        assert_eq!(now[0].ms_left, TYPING_SHOW_MS - 2_000);
        let later = t.typing_now("c", 1_000 + TYPING_SHOW_MS);
        assert_eq!(later.iter().map(|e| e.principal.id.as_str()).collect::<Vec<_>>(), ["local"], "jory's lapsed, the person's has not");
        assert!(t.stopped_typing("c", &person()));
        assert!(!t.stopped_typing("c", &person()));
        assert!(t.typing_now("c", 1_500).iter().all(|e| e.principal.id != "local"));
    }

    #[test]
    fn an_agent_state_that_reads_the_same_is_not_told_again() {
        let t = PresenceTracker::new();
        assert!(t.agent_changed("jory", ChatPresenceState::Online), "the first time");
        assert!(!t.agent_changed("jory", ChatPresenceState::Online));
        assert!(t.agent_changed("jory", ChatPresenceState::Working));
        assert!(t.agent_changed("loap", ChatPresenceState::Working), "each agent has its own");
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
    fn the_event_names_the_conversation_and_nothing_about_its_members() {
        let json = serde_json::to_string(&ChatPresenceEvent { conversation: "c".into() }).unwrap();
        assert_eq!(json, r#"{"conversation":"c"}"#, "a broker event reaches every subscriber");
    }
}

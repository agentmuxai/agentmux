// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! Drones as channel members (docs/specs/SPEC_CHAT_COLLABORATIVE_PANE_2026_12_07.md 3.6, mode 3).
//!
//! A drone that a person added to a conversation posts there when one of its runs ends: the run's id, how it ended, and (for
//! a drone that reads no Vault credential) a clipped result. And the person can start a run of it from that conversation by
//! typing `@drone run <name>`.
//!
//! - Only the local person's own post starts a run, as the Drone pane's Run button does (recorded as the window, never as an
//!   agent). A post that came by another route (an agent, a peer) is never parsed here, so an agent's mention starts nothing.
//!   There is no way yet for another person to be granted a drone, so no one else's mention starts one either.
//! - The drone must be a member of the conversation the command is typed in: a drone is run from where it was put.
//! - The run is the drone's own: its graph is not changed, and what a run is allowed to do is decided by the drone engine.
//! - A run's output can be what a Vault-authenticated call fetched, so a result is posted only for a drone whose graph (and
//!   the drones it calls) reads no Vault entry (`drone_agent::tree_entries`), and only after the text guard of every chat
//!   message; otherwise the post says how the run ended and nothing else.

use serde_json::json;

use crate::backend::chat::{local_person, ChatPrincipal, ChatPrincipalKind};
use crate::backend::storage::chat::NewMessage;
use crate::backend::storage::drone_store::DroneStore;
use crate::drone::types::{DroneDefinition, RunStatus};
use crate::server::chat_handlers::ChatHandle;
use crate::server::drone_handlers::{list_drones, start_drone_run_as, RunDroneReq};

use super::AppState;

/// The longest result or error text a status post carries, in characters.
const CLIP_CHARS: usize = 300;

/// A drone as a member of a conversation: its id, shown by its name.
pub(crate) fn principal_of(drone: &DroneDefinition) -> ChatPrincipal {
    ChatPrincipal { kind: ChatPrincipalKind::Drone, id: drone.id.clone(), name: drone.name.clone() }
}

/// The drone a message asks to run: the name after `@drone run` on its first line, trimmed. None for any other text.
pub(crate) fn parse_run_command(body: &str) -> Option<String> {
    let first = body.trim_start().lines().next()?;
    let mut words = first.split_whitespace();
    if !words.next()?.eq_ignore_ascii_case("@drone") || !words.next()?.eq_ignore_ascii_case("run") {
        return None;
    }
    let name = words.collect::<Vec<_>>().join(" ");
    (!name.is_empty()).then_some(name)
}

/// What a person's `@drone run <name>` in `conversation` would start, or why it cannot: no drone has that name, or it is not a
/// member of this conversation. Checked before the message is stored, so a refused command leaves nothing behind.
pub(crate) fn resolve_run(state: &AppState, conversation: &str, name: &str) -> Result<DroneDefinition, String> {
    let all = list_drones(state)?;
    let mut named = all.into_iter().filter(|d| d.name.eq_ignore_ascii_case(name));
    let drone = match (named.next(), named.next()) {
        (Some(d), None) => d,
        (Some(_), Some(_)) => return Err(format!("more than one drone is named {name:?}; rename one")),
        _ => return Err(format!("there is no drone named {name:?}")),
    };
    let there = state.mstore.chat_member_conversations(&principal_of(&drone)).map_err(|e| e.to_string())?;
    if !there.iter().any(|c| c == conversation) {
        return Err(format!("{:?} is not a member of this conversation: add it first", drone.name));
    }
    Ok(drone)
}

/// A member being added, checked against what it names: a drone must exist, and is then known by its own name. Any other
/// principal is returned as it is.
pub(crate) fn checked_member(state: &AppState, member: ChatPrincipal) -> Result<ChatPrincipal, String> {
    if member.kind != ChatPrincipalKind::Drone {
        return Ok(member);
    }
    match state.id_store.drone_get(&member.id) {
        Ok(Some(drone)) => Ok(principal_of(&drone)),
        Ok(None) => Err(format!("there is no drone {:?}", member.id)),
        Err(e) => Err(format!("drone: {e}")),
    }
}

/// Before the person's post is stored: the drone it asks to run, if it is a run command (refused here when it cannot be, so
/// nothing is stored for a command that does nothing); None for any other text.
pub(crate) fn before_post(state: &AppState, conversation: &str, body: &str) -> Result<Option<DroneDefinition>, String> {
    match parse_run_command(body) {
        Some(name) => resolve_run(state, conversation, &name).map(Some),
        None => Ok(None),
    }
}

/// The short form of a run id the posts use.
fn short(run_id: &str) -> &str {
    run_id.get(..8).unwrap_or(run_id)
}

/// One line of text, clipped: a run's result or error as it goes into a post.
fn clipped(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= CLIP_CHARS {
        return line;
    }
    let cut: String = line.chars().take(CLIP_CHARS).collect();
    format!("{cut}…")
}

/// The text of the post for a run that ended. `detail` is the result or error, passed only for a drone that reads no Vault entry.
pub(crate) fn ended_text(name: &str, run_id: &str, status: RunStatus, detail: Option<&str>) -> String {
    let head = match status {
        RunStatus::Done => format!("Run {} of {name} finished.", short(run_id)),
        RunStatus::Failed => format!("Run {} of {name} failed.", short(run_id)),
        RunStatus::Cancelled => format!("Run {} of {name} was cancelled.", short(run_id)),
        other => format!("Run {} of {name} ended ({}).", short(run_id), other.as_str()),
    };
    match detail.map(clipped).filter(|d| !d.is_empty()) {
        Some(d) if status == RunStatus::Done => format!("{head}\nResult: {d}"),
        Some(d) => format!("{head}\n{d}"),
        None => head,
    }
}

/// Post `text` as `drone` in each conversation it is a member of (or only `only`), telling the windows. A post the chat text
/// guard refuses is retried without its detail, which is the head line alone.
fn post_as(state: &AppState, drone: &DroneDefinition, run_id: &str, only: Option<&str>, text: &str, fallback: &str) {
    let who = principal_of(drone);
    let Ok(conversations) = state.mstore.chat_member_conversations(&who) else { return };
    let handle = ChatHandle::new(state);
    for conversation in conversations.iter().filter(|c| only.is_none_or(|o| o == c.as_str())) {
        let via = Some(format!("drone:{run_id}"));
        let new = NewMessage { body: text.to_string(), via: via.clone(), ..Default::default() };
        let stored = match state.mstore.chat_post(conversation, &who, &new, agentmux_common::time::now_ms()) {
            Ok(done) => done,
            // The result held something the guard refuses (a credential-looking text): say how it ended and no more.
            Err(crate::backend::chat::ChatError::Sensitive) => {
                let plain = NewMessage { body: fallback.to_string(), via, ..Default::default() };
                match state.mstore.chat_post(conversation, &who, &plain, agentmux_common::time::now_ms()) {
                    Ok(done) => done,
                    Err(_) => continue,
                }
            }
            Err(e) => {
                tracing::debug!(error = %e, "[chat] a drone's post was not stored");
                continue;
            }
        };
        handle.changed(&local_person(), conversation, Some(&stored.0.id), false);
    }
}

/// Whether the drone as it is saved reads a Vault entry (here or in a drone it calls); true when it cannot be told, so a run
/// that is replayed or taken up again after a restart errs on the side of posting no result.
pub(crate) fn saved_reads_vault(state: &AppState, drone_id: &str) -> bool {
    match state.id_store.drone_get(drone_id) {
        Ok(Some(drone)) => !crate::server::drone_agent::tree_entries(state, &drone.graph).is_empty(),
        _ => true,
    }
}

/// A run of `drone_id` ended: post how, in every conversation the drone is a member of. Called once, from the run's drain.
/// `vaulted`: the graph the run started on read a Vault entry (known at launch); the drone as it is saved now is checked too,
/// so a graph edited while the run went on cannot let a fetched value out either way.
pub(crate) fn run_ended(state: &AppState, drone_id: &str, run_id: &str, status: RunStatus, output: &str, error: &str, vaulted: bool) {
    let Ok(Some(drone)) = state.id_store.drone_get(drone_id) else { return };
    // A run's text can be what a credential-authenticated call fetched: leave it out for any drone that reads one.
    let reads_vault = vaulted || !crate::server::drone_agent::tree_entries(state, &drone.graph).is_empty();
    let detail = if reads_vault { None } else { Some(if status == RunStatus::Done { output } else { error }) };
    let full = ended_text(&drone.name, run_id, status, detail);
    let plain = ended_text(&drone.name, run_id, status, None);
    post_as(state, &drone, run_id, None, &full, &plain);
}

/// Start the run the person asked for in `conversation`, after their message `message_id` was stored: the run is the person's
/// own (the window starts it), reads `{{trigger.chat.*}}` for where it was asked, and the drone says so in the conversation.
pub(crate) async fn start_run(state: &AppState, drone: &DroneDefinition, conversation: &str, message_id: &str) {
    let input = json!({ "chat": { "conversation": conversation, "message": message_id } });
    match start_drone_run_as(state, RunDroneReq { drone_id: drone.id.clone(), input: Some(input) }, None).await {
        Ok(started) => {
            let text = format!("Started run {} of {}.", short(&started.run_id), drone.name);
            post_as(state, drone, &started.run_id, Some(conversation), &text, &text);
        }
        Err(e) => {
            let text = format!("{} could not start a run: {}", drone.name, clipped(&e));
            post_as(state, drone, "none", Some(conversation), &text, &format!("{} could not start a run.", drone.name));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::chat::{ChatConversationKind, ChatPrincipal};
    use crate::backend::storage::chat::NewConversation;
    use crate::server::drone_handlers::upsert_drone;

    fn saved(state: &AppState, name: &str, nodes: serde_json::Value) -> DroneDefinition {
        let def: DroneDefinition = serde_json::from_value(json!({
            "id": "", "name": name, "created_at": 0, "updated_at": 0,
            "graph": { "nodes": nodes, "edges": [] },
        }))
        .unwrap();
        upsert_drone(state, def).unwrap()
    }

    fn harmless() -> serde_json::Value {
        json!([{ "id": "v", "position": { "x": 0, "y": 0 }, "data": { "kind": "variables" } }])
    }

    /// A channel of the local person with the drone in it.
    fn channel_with(state: &AppState, drone: &DroneDefinition) -> String {
        let me = local_person();
        let new = NewConversation { kind: ChatConversationKind::Channel, name: Some("ops".into()), topic: None, members: vec![] };
        let id = state.mstore.chat_conversation_create(&new, &me, 1_000).unwrap().id;
        state.mstore.chat_add_member(&id, &me, &principal_of(drone), 1_001).unwrap();
        id
    }

    fn bodies(state: &AppState, conversation: &str) -> Vec<String> {
        let page = state.mstore.chat_read(conversation, &local_person(), None, None, None).unwrap();
        page.messages.into_iter().map(|m| m.body).collect()
    }

    #[test]
    fn only_the_run_command_on_the_first_line_is_parsed() {
        assert_eq!(parse_run_command("@drone run Nightly build"), Some("Nightly build".into()));
        assert_eq!(parse_run_command("  @Drone  RUN  nightly \nthanks"), Some("nightly".into()));
        for no in ["@drone run", "@drone running fast", "please @drone run x", "@drone", "run x", "hello\n@drone run x", ""] {
            assert_eq!(parse_run_command(no), None, "{no:?}");
        }
    }

    #[tokio::test]
    async fn a_run_is_resolved_only_for_a_drone_that_is_in_the_conversation() {
        let state = crate::server::tests::test_state();
        let drone = saved(&state, "Nightly", harmless());
        let other = saved(&state, "Elsewhere", harmless());
        let channel = channel_with(&state, &drone);
        assert_eq!(resolve_run(&state, &channel, "nightly").unwrap().id, drone.id);
        assert!(resolve_run(&state, &channel, "Elsewhere").unwrap_err().contains("not a member"));
        assert!(resolve_run(&state, &channel, "Nope").unwrap_err().contains("no drone named"));
        let _ = other;
    }

    #[test]
    fn the_text_of_an_ended_run_is_short_and_says_how_it_ended() {
        assert_eq!(ended_text("Nightly", "0123456789abcdef", RunStatus::Done, None), "Run 01234567 of Nightly finished.");
        assert_eq!(
            ended_text("Nightly", "0123456789abcdef", RunStatus::Done, Some("all\n green")),
            "Run 01234567 of Nightly finished.\nResult: all green"
        );
        assert_eq!(ended_text("N", "r1", RunStatus::Failed, Some("boom")), "Run r1 of N failed.\nboom");
        assert_eq!(ended_text("N", "r1", RunStatus::Cancelled, None), "Run r1 of N was cancelled.");
        let long = ended_text("N", "r1", RunStatus::Done, Some(&"x".repeat(1000)));
        assert!(long.chars().count() < 340, "{}", long.chars().count());
    }

    #[tokio::test]
    async fn a_run_that_ends_is_posted_by_the_drone_in_each_conversation_it_belongs_to() {
        let state = crate::server::tests::test_state();
        let drone = saved(&state, "Nightly", harmless());
        let member = channel_with(&state, &drone);
        // A second conversation the drone is not in.
        let new = NewConversation { kind: ChatConversationKind::Channel, name: Some("quiet".into()), topic: None, members: vec![] };
        let quiet = state.mstore.chat_conversation_create(&new, &local_person(), 2_000).unwrap().id;
        run_ended(&state, &drone.id, "0123456789abcdef", RunStatus::Done, "42", "", false);
        assert_eq!(bodies(&state, &member), vec!["Run 01234567 of Nightly finished.\nResult: 42".to_string()]);
        assert!(bodies(&state, &quiet).is_empty());
        let page = state.mstore.chat_read(&member, &local_person(), None, None, None).unwrap();
        let post = &page.messages[0];
        assert_eq!((post.author.kind, post.via.as_deref()), (ChatPrincipalKind::Drone, Some("drone:0123456789abcdef")));
    }

    #[tokio::test]
    async fn a_result_with_a_credential_in_it_is_not_posted_only_how_the_run_ended() {
        let state = crate::server::tests::test_state();
        let drone = saved(&state, "Nightly", harmless());
        let channel = channel_with(&state, &drone);
        run_ended(&state, &drone.id, "r00000001", RunStatus::Done, "the password is hunter2", "", false);
        assert_eq!(bodies(&state, &channel), vec!["Run r0000000 of Nightly finished.".to_string()]);
    }

    #[tokio::test]
    async fn a_drone_that_reads_a_vault_entry_posts_no_result() {
        let state = crate::server::tests::test_state();
        let nodes = json!([{ "id": "a", "position": { "x": 0, "y": 0 }, "data": { "kind": "api", "auth": { "vault": "Vault: key" } } }]);
        let drone = saved(&state, "Fetcher", nodes);
        let channel = channel_with(&state, &drone);
        // Whether this graph counts as reading a Vault entry is the drone code's call; the post must follow it.
        let reads = !crate::server::drone_agent::tree_entries(&state, &drone.graph).is_empty();
        run_ended(&state, &drone.id, "r00000002", RunStatus::Done, "fetched 3 rows", "", false);
        let text = bodies(&state, &channel).remove(0);
        assert_eq!(text.contains("Result:"), !reads, "{text}");
    }

    #[tokio::test]
    async fn the_persons_command_starts_the_run_and_the_drone_says_so() {
        let state = crate::server::tests::test_state();
        let drone = saved(&state, "Nightly", harmless());
        let channel = channel_with(&state, &drone);
        start_run(&state, &drone, &channel, "01JMESSAGE").await;
        let said = bodies(&state, &channel);
        assert_eq!(said.len(), 1);
        assert!(said[0].starts_with("Started run ") && said[0].ends_with(" of Nightly."), "{said:?}");
        let runs = state.mstore.drone_runs_for(&drone.id, 10).unwrap();
        assert_eq!(runs.len(), 1, "one run was started");
    }

    #[tokio::test]
    async fn a_run_that_started_on_a_graph_that_read_the_vault_posts_no_result_even_if_the_drone_was_edited_since() {
        let state = crate::server::tests::test_state();
        let drone = saved(&state, "Nightly", harmless());
        let channel = channel_with(&state, &drone);
        // The drone as saved now reads nothing, but the run started on a graph that did.
        run_ended(&state, &drone.id, "r00000003", RunStatus::Done, "fetched 3 rows", "", true);
        assert_eq!(bodies(&state, &channel), vec!["Run r0000000 of Nightly finished.".to_string()]);
    }

    #[tokio::test]
    async fn a_member_that_names_a_drone_must_be_one_and_takes_its_name() {
        let state = crate::server::tests::test_state();
        let drone = saved(&state, "Nightly", harmless());
        let named = ChatPrincipal { kind: ChatPrincipalKind::Drone, id: drone.id.clone(), name: "spoof".into() };
        assert_eq!(checked_member(&state, named).unwrap().name, "Nightly");
        let missing = ChatPrincipal { kind: ChatPrincipalKind::Drone, id: "nope".into(), name: "x".into() };
        assert!(checked_member(&state, missing).is_err());
        let agent = ChatPrincipal { kind: ChatPrincipalKind::Agent, id: "jory".into(), name: "Jory".into() };
        assert_eq!(checked_member(&state, agent.clone()).unwrap(), agent);
    }

    #[tokio::test]
    async fn a_run_command_is_checked_before_the_post_and_other_text_is_left_alone() {
        let state = crate::server::tests::test_state();
        let drone = saved(&state, "Nightly", harmless());
        let channel = channel_with(&state, &drone);
        assert_eq!(before_post(&state, &channel, "hello there").unwrap().map(|d| d.id), None);
        assert_eq!(before_post(&state, &channel, "@drone run nightly").unwrap().map(|d| d.id), Some(drone.id.clone()));
        assert!(before_post(&state, &channel, "@drone run nobody").is_err());
    }

    #[tokio::test]
    async fn a_drone_is_a_principal_keyed_by_its_id() {
        let state = crate::server::tests::test_state();
        let drone = saved(&state, "Nightly", harmless());
        let p: ChatPrincipal = principal_of(&drone);
        assert_eq!(p.key(), format!("drone:{}", drone.id));
        assert_eq!(p.name, "Nightly");
    }
}

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//! The sender-side check that stops two agents from messaging each other without end (`backend::exchange_limit`).

use super::AppState;
use crate::backend::ack_policy::canon;
use crate::backend::exchange_limit::{self, Verdict};
use crate::backend::reactive::types::InjectionRequest;

/// The key a pair's note to a leader is held under: a second note about the same pair replaces the first.
const NOTE_KEY: &str = "exchange-limit";

/// The words the sender is refused with.
pub(crate) fn refusal(other: &str, count: usize, window_minutes: i64) -> String {
    format!("exchange limit with {other}: {count} messages in {window_minutes} min with nobody else in between; your leader was told; a task or your leader can resume it")
}

/// The agent's display name, for what is said about it.
fn name_of(state: &AppState, id: &str) -> String {
    state.mstore.agent_def_get(id).ok().flatten().map(|d| d.name).filter(|n| !n.is_empty()).unwrap_or_else(|| id.to_string())
}

/// The panes `agent` has open here, which a person may have spoken in.
fn panes_of(state: &AppState, agent: &str) -> Vec<String> {
    state.reactive_handler.list_agents().into_iter().filter(|r| canon(&state.mstore, &r.agent_id) == agent).map(|r| r.block_id).collect()
}

/// Whether `lead` (a seat's lead, as written) is the agent `agent`.
fn is_lead(state: &AppState, lead: &str, agent: &str) -> bool {
    canon(&state.mstore, lead) == agent
}

/// Whether `sender` is the seat lead of `target`.
fn leads(state: &AppState, sender: &str, target: &str) -> bool {
    crate::backend::agent_seat::effective_seat_by_id(&state.mstore, target).and_then(|s| s.lead).is_some_and(|lead| is_lead(state, &lead, sender))
}

/// Tells each of the pair's leaders, once, that the pair's exchange was stopped. Nobody on this machine to tell (an agent that
/// reports to the person, or whose lead is elsewhere) is left to the audit row and the log.
fn tell_leaders(state: &AppState, (a, b): (&str, &str), count: usize, window_minutes: i64, last_ids: &[String]) {
    let (name_a, name_b) = (name_of(state, a), name_of(state, b));
    let body = format!(
        "{name_a} and {name_b} have exchanged {count} messages in {window_minutes} min with nobody else in between, so their next message to each other is refused. The last message ids: {}. A message from you to either, a Kanban action by either or a message from the person starts their count again.",
        last_ids.join(", ")
    );
    for id in [a, b] {
        if !crate::backend::worker_notes::tell_leader_held(&state.mstore, id, &body, NOTE_KEY) {
            tracing::warn!(agent = id, "exchange limit: nobody here to tell about the stopped exchange");
        }
    }
}

/// Refuse a message that would be one too many in a pair's exchange (`backend::exchange_limit`); otherwise count it. Only the
/// sender's own srv refuses (a full-key, first-hop, host-tier request), whatever the recipient's host: a message arriving from
/// another host is not counted again. A message that asks for no reply starts nothing and is not counted, and a message from an
/// agent's leader starts the pair's count again instead of being counted.
pub(super) fn refuse_runaway_exchange(state: &AppState, auth_via: super::auth::ReactiveAuthVia, req: &InjectionRequest) -> Option<serde_json::Value> {
    let source = req.source_agent.as_deref().filter(|s| !s.is_empty() && *s != "cron")?;
    let from_here = auth_via == super::auth::ReactiveAuthVia::FullAuthKey && req.forward_hops == 0 && req.delivery_tier.as_deref() == Some("host");
    if !from_here || req.reply.as_deref() == Some("none") {
        return None;
    }
    let extra = state.config_watcher.get_full_config().settings.extra.clone();
    let limits = exchange_limit::limits(&extra);
    let (from, to) = (canon(&state.mstore, source), canon(&state.mstore, &req.target_agent));
    if from == to || from.is_empty() || to.is_empty() {
        return None;
    }
    if leads(state, &from, &to) {
        exchange_limit::reset(&to);
        return None;
    }
    let spoke = exchange_limit::last_spoke_in(&[panes_of(state, &from), panes_of(state, &to)].concat());
    let id = req.request_id.as_deref().unwrap_or_default();
    let Verdict::Tripped { count, last_ids, first } = exchange_limit::admit(&from, &to, id, limits, spoke) else { return None };
    let minutes = limits.window_ms / 60_000;
    let why = refusal(&name_of(state, &to), count, minutes);
    tracing::info!(source, target = %req.target_agent, count, first, "reactive inject: refusing a message past the pair's exchange limit");
    state.reactive_handler.log_exchange_limit(source, &req.target_agent, id, &format!("exchange limit: {count} messages in {minutes} min"));
    if first {
        tell_leaders(state, (&from, &to), count, minutes, &last_ids);
    }
    Some(serde_json::json!({
        "success": false,
        "refused": true,
        "error": format!("Not sent: {why}."),
        "request_id": req.request_id.clone().unwrap_or_default(),
    }))
}

/// A Kanban action by `agent` (a claim, an update, a hand-in) starts the counts of its pairs again.
pub(crate) fn task_action(state: &AppState, agent: &str) {
    if !agent.trim().is_empty() {
        exchange_limit::reset(&canon(&state.mstore, agent));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(from: &str, to: &str, n: usize, reply: Option<&str>) -> InjectionRequest {
        InjectionRequest {
            source_agent: Some(from.into()),
            target_agent: to.into(),
            request_id: Some(format!("{from}-{to}-{n}")),
            reply: reply.map(str::to_string),
            delivery_tier: Some("host".into()),
            ..Default::default()
        }
    }

    fn send(state: &AppState, from: &str, to: &str, n: usize, reply: Option<&str>) -> Option<serde_json::Value> {
        refuse_runaway_exchange(state, super::super::auth::ReactiveAuthVia::FullAuthKey, &message(from, to, n, reply))
    }

    #[tokio::test]
    async fn the_thirteenth_message_is_refused_with_the_words_the_sender_reads_and_no_reply_messages_are_not_counted() {
        let state = crate::server::tests::test_state();
        for n in 0..40 {
            assert!(send(&state, "exj-a", "exj-b", n, Some("none")).is_none(), "reply none starts nothing: {n}");
        }
        for n in 0..exchange_limit::DEFAULT_MAX {
            assert!(send(&state, if n % 2 == 0 { "exj-a" } else { "exj-b" }, if n % 2 == 0 { "exj-b" } else { "exj-a" }, n, None).is_none(), "message {n}");
        }
        let refused = send(&state, "exj-a", "exj-b", 99, None).expect("the thirteenth is refused");
        assert_eq!(refused["refused"], true);
        let error = refused["error"].as_str().unwrap_or_default();
        assert!(error.starts_with("Not sent: exchange limit with exj-b: 12 messages in 15 min"), "{error}");
        assert_eq!(refused["request_id"], "exj-a-exj-b-99");
        assert!(send(&state, "exj-a", "exj-c", 1, None).is_none(), "another pair is counted apart");
    }

    #[tokio::test]
    async fn a_task_action_by_either_agent_starts_the_count_again_and_only_a_host_sender_is_counted() {
        let state = crate::server::tests::test_state();
        for n in 0..exchange_limit::DEFAULT_MAX {
            assert!(send(&state, "exj-d", "exj-e", n, None).is_none());
        }
        assert!(send(&state, "exj-d", "exj-e", 50, None).is_some());
        std::thread::sleep(std::time::Duration::from_millis(5));
        task_action(&state, "exj-e");
        assert!(send(&state, "exj-d", "exj-e", 51, None).is_none(), "a Kanban action by either starts it again");
        for n in 0..30 {
            let from_elsewhere = refuse_runaway_exchange(&state, super::super::auth::ReactiveAuthVia::FullAuthKey, &InjectionRequest { forward_hops: 1, ..message("exj-f", "exj-g", n, None) });
            assert!(from_elsewhere.is_none(), "a message another srv forwarded is that srv's to count");
        }
    }

    #[test]
    fn the_refusal_names_the_other_agent_the_numbers_and_who_can_resume_it() {
        let why = refusal("AgentX", 12, 15);
        assert!(why.starts_with("exchange limit with AgentX: 12 messages in 15 min"), "{why}");
        assert!(why.contains("your leader was told") && why.contains("a task or your leader can resume it"), "{why}");
    }
}

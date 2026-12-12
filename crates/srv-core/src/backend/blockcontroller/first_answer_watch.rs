// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A prompt an ACP harness answers with nothing: the pane says "No answer yet", not "Working…" for good.
//!
//! A harness can take a prompt and never answer it. OpenCode's free models do, once their free usage limit is reached: it
//! logs the refusal to itself and sends no reply, no error and no end of turn, so the turn stays open, the pane stays on
//! "Working…", and the person's next message waits behind it. Nothing in the protocol says so, so this watches the clock:
//! when a turn has run [`SILENT_AFTER_MS`] and the harness has produced no answer in it (a reply, a thought, a tool call or
//! the prompt's own result: not the commands and options it announces), the pane stores a "No answer yet" failure with a
//! retry. The turn is left running (it may be a model that thinks for minutes), and the pane shows the row without ending
//! it; the first answer, or the end of the turn, takes the row off. The next message, the row's Retry or one the person types, replaces the unanswered prompt
//! (`AcpController::replace_unanswered`: `session/cancel`, then the new prompt) rather than queueing behind it.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;

use super::get_all_controllers;
use super::acp::AcpController;
use crate::backend::eventbus::EventBus;
use crate::backend::storage::store::Store;

/// How long a turn may run with no answer before the pane says so.
pub(crate) const SILENT_AFTER_MS: i64 = 120_000;

/// How often the controllers are looked at.
const SCAN_SECS: u64 = 15;

/// The title of the row (`agents::failure::no_answer_yet`), which says whose row it is.
const NO_ANSWER_TITLE: &str = "No answer yet";

/// The `session/update` kinds that are an answer to a prompt. The commands, modes and options a harness announces are not.
const ANSWER_UPDATES: [&str; 5] = ["agent_message_chunk", "agent_thought_chunk", "tool_call", "tool_call_update", "plan"];

/// Whether a line from the harness is an answer to a prompt: one of [`ANSWER_UPDATES`], or the end of a prompt (a result with a
/// `stopReason`, which no other request's answer has). An error reply is not counted: it may answer a request that is no prompt
/// (`session/set_mode`), and one that ends a prompt ends the turn, which takes the row off anyway.
pub(crate) fn is_answer(line: &Value) -> bool {
    if line.get("id").is_some() && line.pointer("/result/stopReason").is_some() {
        return true;
    }
    line.pointer("/params/update/sessionUpdate").and_then(Value::as_str).is_some_and(|kind| ANSWER_UPDATES.contains(&kind))
}

/// What the watch knows about one running ACP pane (times in unix ms).
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Pane {
    pub turn_active: bool,
    pub awaiting_user: bool,
    /// When the pass in flight started, if one is.
    pub pass_started_ms: Option<i64>,
    /// When the harness last answered a prompt.
    pub last_answer_ms: Option<i64>,
}

/// How long the turn in flight has gone without an answer, once that is `after_ms` or more.
pub(crate) fn silent_for(now_ms: i64, pane: &Pane, after_ms: i64) -> Option<i64> {
    if !pane.turn_active || pane.awaiting_user {
        return None;
    }
    let since = pane.pass_started_ms?;
    if pane.last_answer_ms.is_some_and(|answered| answered >= since) {
        return None;
    }
    let silent = (now_ms - since).max(0);
    (silent >= after_ms).then_some(silent)
}

/// The watch's step for one pane: what to do about `flagged` (the pass this pane was last flagged for, if it was).
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Step {
    /// Store the failure, for the pass that started at this time.
    Flag(i64),
    /// The pane was flagged and has answered, or the turn is over: take the row off.
    Clear,
    Nothing,
}

pub(crate) fn step(now_ms: i64, pane: &Pane, flagged: Option<i64>, after_ms: i64) -> Step {
    match (silent_for(now_ms, pane, after_ms), flagged, pane.pass_started_ms) {
        (Some(_), None, Some(since)) => Step::Flag(since),
        (Some(_), Some(was), Some(since)) if was != since => Step::Flag(since),
        (None, Some(_), _) => Step::Clear,
        _ => Step::Nothing,
    }
}

/// Whether the block's stored failure is the "No answer yet" row.
fn is_our_row(block: &crate::backend::obj::Block) -> bool {
    crate::backend::agent_state::failure_of_block(block)
        .is_some_and(|f| f.code == crate::agents::failure::FailureClass::NoOutput && f.title == NO_ANSWER_TITLE)
}

/// Run the watch. Never returns. The row is stored in the block's meta only (`agent:last_failure`), not published as a
/// failure event: an event ends the pane's turn as failed, and this turn is still running. The pane watches that meta key
/// (`failure/no-answer-row.ts`), shows the row without ending the turn, and takes it off when the key is cleared.
pub async fn run(store: Arc<Store>, event_bus: Arc<EventBus>) {
    let mut ticker = tokio::time::interval(Duration::from_secs(SCAN_SECS));
    // block_id -> the start of the pass it was flagged for.
    let mut flagged: HashMap<String, i64> = HashMap::new();
    let (mstore, bus) = (Some(Arc::clone(&store)), Some(event_bus));
    loop {
        ticker.tick().await;
        let now_ms = agentmux_common::time::now_ms();
        let controllers = get_all_controllers();
        flagged.retain(|id, _| controllers.contains_key(id));
        for (block_id, ctrl) in controllers {
            if !ctrl.as_any().is::<AcpController>() {
                continue;
            }
            let Some(tracker) = ctrl.turn_tracker() else { continue };
            let pane = Pane {
                turn_active: ctrl.get_runtime_status().turn_active,
                awaiting_user: ctrl.awaiting_user_reply(),
                pass_started_ms: tracker.pass_started_ms(),
                last_answer_ms: tracker.last_answer_ms(),
            };
            match step(now_ms, &pane, flagged.get(&block_id).copied(), SILENT_AFTER_MS) {
                Step::Flag(since) => {
                    let provider = store
                        .get::<crate::backend::obj::Block>(&block_id)
                        .ok()
                        .flatten()
                        .map(|b| crate::backend::obj::meta_get_string(&b.meta, "agentProvider", ""))
                        .unwrap_or_default();
                    let failure = crate::agents::failure::no_answer_yet(&provider, ((now_ms - since).max(0) / 1000) as u64);
                    tracing::info!(block_id = %block_id, provider = %provider, silent_secs = (now_ms - since) / 1000, "ACP: the prompt has had no answer; the pane says so");
                    super::core::persist_last_failure(&block_id, Some(&failure), &mstore, &bus);
                    flagged.insert(block_id, since);
                }
                Step::Clear => {
                    // Only the row this watch put there: a quota or other failure stored since is the real one.
                    if store.get::<crate::backend::obj::Block>(&block_id).ok().flatten().as_ref().is_some_and(is_our_row) {
                        super::core::persist_last_failure(&block_id, None, &mstore, &bus);
                    }
                    flagged.remove(&block_id);
                }
                Step::Nothing => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const NOW: i64 = 1_800_000_000_000;
    const SEC: i64 = 1_000;

    fn pane(silent_secs: i64) -> Pane {
        Pane { turn_active: true, awaiting_user: false, pass_started_ms: Some(NOW - silent_secs * SEC), last_answer_ms: None }
    }

    fn update(kind: &str) -> Value {
        json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "update": { "sessionUpdate": kind } } })
    }

    #[test]
    fn a_reply_a_thought_a_tool_call_or_the_end_of_a_prompt_is_an_answer() {
        for kind in ["agent_message_chunk", "agent_thought_chunk", "tool_call", "tool_call_update", "plan"] {
            assert!(is_answer(&update(kind)), "{kind}");
        }
        assert!(is_answer(&json!({ "jsonrpc": "2.0", "id": 3, "result": { "stopReason": "end_turn" } })));
        assert!(!is_answer(&json!({ "jsonrpc": "2.0", "id": 3, "error": { "code": -32603, "message": "x" } })), "an error may answer a request that is no prompt");
    }

    #[test]
    fn what_a_harness_announces_is_not_an_answer() {
        for kind in ["available_commands_update", "config_option_update", "current_mode_update", "session_info_update"] {
            assert!(!is_answer(&update(kind)), "{kind}");
        }
        // The reply to initialize or session/new carries an id and a result, but no stopReason.
        assert!(!is_answer(&json!({ "jsonrpc": "2.0", "id": 2, "result": { "sessionId": "s" } })));
    }

    #[test]
    fn a_turn_with_no_answer_is_silent_once_it_has_run_long_enough() {
        assert_eq!(silent_for(NOW, &pane(119), SILENT_AFTER_MS), None);
        assert_eq!(silent_for(NOW, &pane(120), SILENT_AFTER_MS), Some(120 * SEC));
        assert_eq!(silent_for(NOW, &pane(600), SILENT_AFTER_MS), Some(600 * SEC));
    }

    #[test]
    fn an_answer_in_the_turn_ends_the_silence_and_one_before_it_does_not() {
        let answered = Pane { last_answer_ms: Some(NOW - 30 * SEC), ..pane(600) };
        assert_eq!(silent_for(NOW, &answered, SILENT_AFTER_MS), None);
        let last_turns = Pane { last_answer_ms: Some(NOW - 700 * SEC), ..pane(600) };
        assert_eq!(silent_for(NOW, &last_turns, SILENT_AFTER_MS), Some(600 * SEC));
    }

    #[test]
    fn a_pane_between_turns_or_waiting_for_the_person_is_not_silent() {
        assert_eq!(silent_for(NOW, &Pane { turn_active: false, ..pane(600) }, SILENT_AFTER_MS), None);
        assert_eq!(silent_for(NOW, &Pane { awaiting_user: true, ..pane(600) }, SILENT_AFTER_MS), None);
        assert_eq!(silent_for(NOW, &Pane { pass_started_ms: None, ..pane(600) }, SILENT_AFTER_MS), None);
    }

    #[test]
    fn a_pane_is_flagged_once_per_pass_and_cleared_when_it_answers_or_the_turn_ends() {
        let since = NOW - 600 * SEC;
        assert_eq!(step(NOW, &pane(600), None, SILENT_AFTER_MS), Step::Flag(since));
        assert_eq!(step(NOW, &pane(600), Some(since), SILENT_AFTER_MS), Step::Nothing, "already flagged for this pass");
        assert_eq!(step(NOW, &pane(300), Some(since), SILENT_AFTER_MS), Step::Flag(NOW - 300 * SEC), "a new pass flags again");
        let answered = Pane { last_answer_ms: Some(NOW - SEC), ..pane(600) };
        assert_eq!(step(NOW, &answered, Some(since), SILENT_AFTER_MS), Step::Clear);
        assert_eq!(step(NOW, &Pane { turn_active: false, ..pane(600) }, Some(since), SILENT_AFTER_MS), Step::Clear);
        assert_eq!(step(NOW, &pane(10), None, SILENT_AFTER_MS), Step::Nothing);
    }

    #[test]
    fn the_row_says_what_opencode_does_and_what_to_do() {
        let f = crate::agents::failure::no_answer_yet("opencode", 130);
        assert_eq!((f.code, f.title.as_str(), f.retryable), (crate::agents::failure::FailureClass::NoOutput, "No answer yet", true));
        assert!(f.detail.contains("2 min") && f.detail.contains("free usage limit") && f.detail.contains("OpenRouter"), "{}", f.detail);
        let other = crate::agents::failure::no_answer_yet("pi", 45);
        assert!(other.detail.contains("45 s") && !other.detail.contains("OpenCode"), "{}", other.detail);
    }
}

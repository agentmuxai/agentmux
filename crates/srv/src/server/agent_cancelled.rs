// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A harness turn that ends `cancelled` mid-task (a mid-turn abort, e.g. while the harness compacted)
//! leaves the agent idle with its claimed task still open: nothing asked it to carry on, and a nudge
//! did not restart the work (wish 86; #49469).
//!
//! An ACP turn that ends with `stopReason: "cancelled"` is recorded as **cancelled** in the turn ledger
//! (`blockcontroller::health`), so the quiet watch's note says the turn was cancelled rather than that
//! the agent is idle. This module resumes it once: on that turn's end event, when the agent still holds
//! a claimed task, is wanted running (a person's or a leader's stop is not resumed), and has no turn in
//! flight, it sends "your turn was cancelled; continue #N". One resume per cancelled turn, and at most
//! one per block per [`RESUME_COOLDOWN_MS`], so a harness that keeps cancelling cannot make it loop.

use std::collections::HashMap;
use std::sync::Arc;

use serde_json::Value;

use crate::backend::mps::{Broker, MuxEvent, EVENT_AGENT_TURN};
use crate::backend::obj::{self, Block};

use super::app_api::agent_attach::{desired_of, DESIRED_STOPPED};

/// How soon after a resume another cancelled turn of the same agent may be resumed again: a harness
/// that cancels every turn must not be resumed in a loop.
const RESUME_COOLDOWN_MS: u64 = 15 * 60_000;

/// A cancelled turn: its block and its turn id.
type Cancelled = (String, u64);

/// The turn of an `agentturn` event that the harness cancelled (`end: "cancelled"`).
fn cancelled_turn(event: &str, data: Option<&Value>) -> Option<Cancelled> {
    if event != EVENT_AGENT_TURN {
        return None;
    }
    let d = data?;
    if d.get("end").and_then(Value::as_str) != Some("cancelled") {
        return None;
    }
    Some((d.get("block_id")?.as_str()?.to_string(), d.get("turn_id")?.as_u64()?))
}

/// One resume per cancelled turn, and none for the same block within [`RESUME_COOLDOWN_MS`].
#[derive(Debug, Default)]
struct Resumes {
    /// The newest cancelled turn seen for a block: an older one arriving late is not resumed.
    seen_turn: HashMap<String, u64>,
    /// When a resume was last sent for a block.
    resumed_at: HashMap<String, u64>,
}

impl Resumes {
    /// Whether the cancelled turn should be resumed at `now_ms`; records that it was seen.
    fn should_resume(&mut self, block_id: &str, turn_id: u64, now_ms: u64) -> bool {
        if self.seen_turn.get(block_id).is_some_and(|seen| *seen >= turn_id) {
            return false;
        }
        self.seen_turn.insert(block_id.to_string(), turn_id);
        !self.resumed_at.get(block_id).is_some_and(|at| now_ms.saturating_sub(*at) < RESUME_COOLDOWN_MS)
    }

    /// The resume went out: the cooldown starts now.
    fn resumed(&mut self, block_id: &str, now_ms: u64) {
        self.resumed_at.insert(block_id.to_string(), now_ms);
    }
}

/// What the agent is told, in the resume: the task it was on, still open.
fn continue_text(nums: &[i64]) -> String {
    let list: Vec<String> = nums.iter().map(|n| format!("#{n}")).collect();
    let list = list.join(", ");
    format!("Your turn was cancelled mid-task; {list} still open. Continue {list}, or say what you are waiting on.")
}

/// What the resume needs from the stores, or why it does not apply: the agent's name (to address
/// it), and the claimed tasks it still holds. `None` when it was stopped on purpose (a person's or a
/// leader's stop), or it holds no claimed task (there is nothing to continue).
fn resume_plan(block: &Block, def: &crate::backend::storage::agents::AgentDefinition, claimed: &HashMap<String, Vec<crate::backend::quiet_watch::OwedTask>>) -> Option<(String, Vec<i64>)> {
    if desired_of(block).as_deref() == Some(DESIRED_STOPPED) {
        return None;
    }
    let mut nums: Vec<i64> = crate::backend::quiet_watch::owed_by(claimed, def).iter().map(|t| t.num).collect();
    nums.sort_unstable();
    nums.dedup();
    if nums.is_empty() {
        return None;
    }
    let name = if def.slug.trim().is_empty() { def.name.clone() } else { def.slug.clone() };
    Some((name, nums))
}

/// [`resume_plan`] for the agent stored on `block_id`, or `None` when the stores say it does not apply.
fn resume_plan_for(state: &super::AppState, block_id: &str, now_ms: u64) -> Option<(String, Vec<i64>)> {
    let block = state.mstore.get::<Block>(block_id).ok().flatten()?;
    let def_id = obj::meta_get_string(&block.meta, "agentId", "");
    let def = state.mstore.agent_def_get(&def_id).ok().flatten()?;
    let claimed = crate::backend::quiet_watch::claimed_by_holder(&crate::backend::quiet_watch::read_claimed(&state.work_store, now_ms as i64));
    resume_plan(&block, &def, &claimed)
}

/// The pane target the resume goes to: the agent's live registration for this block.
pub(super) fn note_target(state: &super::AppState, block_id: &str) -> Option<String> {
    state
        .reactive_handler
        .list_agents()
        .into_iter()
        .find(|r| r.block_id == block_id)
        .map(|r| r.uid.filter(|u| !u.is_empty()).unwrap_or(r.agent_id))
}

/// One cancelled turn: resume it when the agent still holds a claimed task.
fn resume(state: &super::AppState, block_id: &str, now_ms: u64) -> bool {
    // A turn already running (a queued message started one) is not resumed: nothing is idle.
    if crate::backend::blockcontroller::get_controller(block_id).and_then(|c| c.turn_tracker()).is_some_and(|t| t.is_active_turn()) {
        return false;
    }
    let Some((name, nums)) = resume_plan_for(state, block_id, now_ms) else { return false };
    let Some(target) = note_target(state, block_id) else { return false };
    let text = format!("[AgentMux] {}", crate::backend::reactive::sanitize::quote_in_system_note(&continue_text(&nums)));
    match state.reactive_handler.deliver_system_note(&target, &text) {
        Ok(()) => {
            tracing::info!(block_id, agent = %name, tasks = ?nums, "cancelled turn: resumed the agent once");
            true
        }
        Err(e) => {
            tracing::warn!(block_id, "cancelled turn: could not resume the agent: {e}");
            false
        }
    }
}

/// Start listening. Called once, from `agent_lifecycle::install`. Observers run inside
/// `Broker::publish`, under its locks: parse and hand off only.
pub(crate) fn install(broker: Arc<Broker>, state: super::AppState) {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Cancelled>();
    broker.add_observer(Arc::new(move |ev: &MuxEvent| {
        if let Some(turn) = cancelled_turn(&ev.event, ev.data.as_ref()) {
            let _ = tx.send(turn);
        }
    }));
    tokio::spawn(async move {
        let mut resumes = Resumes::default();
        while let Some((block_id, turn_id)) = rx.recv().await {
            let now_ms = agentmux_common::time::now_ms_u64();
            if !resumes.should_resume(&block_id, turn_id, now_ms) {
                continue;
            }
            let state = state.clone();
            let (for_resume, for_book) = (block_id.clone(), block_id);
            let resumed = tokio::task::spawn_blocking(move || resume(&state, &for_resume, now_ms)).await.unwrap_or(false);
            if resumed {
                resumes.resumed(&for_book, now_ms);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turn(end: &str, turn_id: u64) -> Value {
        serde_json::json!({ "block_id": "b1", "turn_id": turn_id, "started_at_ms": 100, "active": false, "end": end })
    }

    #[test]
    fn only_a_cancelled_turn_of_the_turn_event_counts() {
        assert_eq!(cancelled_turn("agentturn", Some(&turn("cancelled", 7))), Some(("b1".into(), 7)));
        assert_eq!(cancelled_turn("agentturn", Some(&turn("completed", 7))), None, "a finished turn is not resumed");
        assert_eq!(cancelled_turn("agentturn", Some(&turn("exited", 7))), None);
        assert_eq!(cancelled_turn("agentstatus", Some(&turn("cancelled", 7))), None, "another event");
        assert_eq!(cancelled_turn("agentturn", Some(&serde_json::json!({ "block_id": "b1" }))), None, "no turn");
    }

    /// One resume per cancelled turn: the same turn published again is not resumed twice, and an older
    /// turn arriving late is not resumed.
    #[test]
    fn a_resume_goes_out_once_per_cancelled_turn() {
        let mut r = Resumes::default();
        assert!(r.should_resume("b1", 7, 1_000));
        r.resumed("b1", 1_000);
        assert!(!r.should_resume("b1", 7, 1_100), "the same turn again");
        assert!(!r.should_resume("b1", 6, 1_200), "an older turn arriving late");
        assert!(r.should_resume("other", 3, 1_200), "each block has its own");
    }

    /// A harness that cancels every turn is not resumed in a loop: the next cancelled turn of the same
    /// agent waits out the cooldown.
    #[test]
    fn a_second_cancelled_turn_waits_out_the_cooldown() {
        let mut r = Resumes::default();
        assert!(r.should_resume("b1", 7, 1_000));
        r.resumed("b1", 1_000);
        assert!(!r.should_resume("b1", 8, 1_000 + RESUME_COOLDOWN_MS - 1), "inside the cooldown");
        assert!(r.should_resume("b1", 9, 1_000 + RESUME_COOLDOWN_MS), "after it");
    }

    #[test]
    fn the_resume_names_the_tasks_still_open() {
        assert_eq!(
            continue_text(&[49419]),
            "Your turn was cancelled mid-task; #49419 still open. Continue #49419, or say what you are waiting on."
        );
        assert!(continue_text(&[7, 8]).contains("Continue #7, #8"));
    }

    /// The decision on the stores: a held claimed task is resumed, no held task is not, and a stop on
    /// purpose (a person's or a leader's) is never resumed.
    #[test]
    fn a_cancelled_turn_is_resumed_only_with_a_claimed_task_and_not_after_a_stop() {
        use crate::backend::storage::agents::test_agent_def;
        use crate::backend::storage::work_queue::{work_state, ClaimFilter, WorkItem};
        use serde_json::json;

        let dir = tempfile::tempdir().unwrap();
        let work = crate::backend::storage::store::Store::open_identity_store(&dir.path().join("work.db")).unwrap();
        let now = 2_000_000_000_000i64;
        work.work_queue_enqueue(&WorkItem {
            id: "t1".into(),
            title: "task".into(),
            payload: "do it".into(),
            kind: String::new(),
            target_agent: String::new(),
            target_group: String::new(),
            priority: 0,
            state: work_state::OPEN.into(),
            claimed_by: String::new(),
            target_agent_uid: String::new(),
            claimed_by_uid: String::new(),
            claim_expires: None,
            attempts: 0,
            max_attempts: 3,
            created_by: "someone".into(),
            created_by_uid: "uid-filer".into(),
            created_at: 1,
            updated_at: 1,
            not_before: None,
            result: String::new(),
        })
        .unwrap();
        let holder = ClaimFilter { agent_id: "helper".into(), agent_uid: "uid-helper".into(), ..ClaimFilter::default() };
        work.work_queue_claim(&holder, now, 120_000).unwrap().expect("claimed");
        let claimed = crate::backend::quiet_watch::claimed_by_holder(&crate::backend::quiet_watch::read_claimed(&work, now));

        let mut def = test_agent_def("uid-helper", "Helper", "claude", "host", 1, "");
        def.slug = "helper".into();
        let mut block = Block { oid: "blk-cancelled".into(), ..Default::default() };
        block.meta.insert("agentId".into(), json!("uid-helper"));
        let (name, nums) = resume_plan(&block, &def, &claimed).expect("it holds a claimed task");
        assert_eq!(name, "helper");
        assert_eq!(nums.len(), 1, "{nums:?}");

        block.meta.insert("agent:desired".into(), json!("stopped"));
        assert!(resume_plan(&block, &def, &claimed).is_none(), "a stop on purpose is not resumed");
        block.meta.insert("agent:desired".into(), json!("running"));

        let other = test_agent_def("uid-other", "Other", "claude", "host", 1, "");
        assert!(resume_plan(&block, &other, &claimed).is_none(), "no claimed task, nothing to continue");
    }
}

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The walk's side of a memory pass an assistant takes (SPEC_CONNECT_AN_ASSISTANT_REMOTE_MCP §6): whether a connection may be
//! offered the pass, the task the pass is on its board, waiting for the assistant to claim it, and ending the pass.
//!
//! What a pass may be shown to an assistant is decided by the walk before this is reached (the floor, the personal notes of one
//! agent only); this file keeps the connection side: the right the person gave, the vendor, a live connection. Nothing of the
//! pass's text is in the task: the text is only handed out by `Dreams next`, once, to the connection that holds the task.
//!
//! A connection is offered every pass of its groups unless the person sets `dreams:assistantmaxpasses`: then no more than that
//! in 24 hours, and a pass past it goes on to the group's next runner. A connection that holds as many tasks as it may is
//! not passed over: the pass files its task and waits until the assistant has room to claim it.

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use super::dream_ask::{ask_assistant, fits, AssistantCall};
use super::dream_exchange::exchange;
use super::dreams::DREAM_KIND;
use super::entry::Entry;
use super::gate::ensure_board;
use super::roster;
use crate::backend::memory::dream_runner::{CallFailed, ModelAnswer};
use crate::backend::storage::work_queue::work_state;
use crate::server::AppState;

/// How long a pass waits for the assistant to claim its task before it moves to the next runner of the group. A connected
/// assistant claims when someone or something runs it, which can be hours after the task is filed; the pass waits on a task
/// of its own (the loop runs each round of passes on one), so the loop and the other agents' dreams go on meanwhile.
pub(crate) const CLAIM_WAIT: Duration = Duration::from_secs(6 * 60 * 60);
/// The wait when the assistant is the group's first proposer: an assistant that runs once a day still gets the pass before
/// a runner after it does.
pub(crate) const CLAIM_WAIT_FIRST: Duration = Duration::from_secs(24 * 60 * 60);
/// How often the task is looked at while it waits for a claim.
const CLAIM_POLL: Duration = Duration::from_secs(15);

/// The most memory passes one connection is offered in 24 hours; 0 offers none. Unset: no limit.
pub(crate) const SETTING_MAX_PASSES: &str = "dreams:assistantmaxpasses";
/// The span the cap counts over: the last 24 hours, so a restart or a change of time zone does not change the count.
const NIGHT_MS: i64 = 24 * 60 * 60 * 1000;
/// The most board tasks read to count the passes.
const BOARD_LOOK: usize = 5000;

/// The connection a runner names, when it may be offered a pass: the reason code when it may not.
pub(crate) fn offer(connection_id: &str) -> Result<Entry, &'static str> {
    let entry = offer_entry(roster::known(connection_id))?;
    // A task filed here would be on a board the assistant never sees.
    if entry.answered_elsewhere(crate::backend::fleet_source::install_id().as_deref()) {
        return Err("assistant_elsewhere");
    }
    Ok(entry)
}

fn offer_entry(known: Option<Entry>) -> Result<Entry, &'static str> {
    let entry = known.ok_or("assistant_not_connected")?;
    if !entry.active() {
        return Err("assistant_not_active");
    }
    if !entry.holds("dreams:propose") {
        return Err("assistant_no_right");
    }
    if !super::dreams::vendor_may_dream(&entry) {
        return Err("assistant_not_allowed");
    }
    Ok(entry)
}

/// Put the pass on the connection's board as a task of kind `dream`. It says nothing of the memory: only the assistant that
/// claims it is handed the text.
pub(crate) fn make_task(state: &AppState, entry: &Entry) -> Result<String, String> {
    ensure_board(state, entry)?;
    let now = agentmux_common::time::now_ms();
    let board = state.work_store.work_board_resolve(Some(&entry.board_slug()), now).map_err(|e| format!("could not read the board: {e}"))?;
    let payload = "A memory pass is waiting. Claim this task, then call Dreams next to read it and Dreams submit to hand in your proposal.";
    let (work_id, _) = crate::server::work_queue::enqueue_pass_card(state, &board, "A memory pass is waiting", payload, DREAM_KIND, now)?;
    // The pass looks for the claim only now and then: until its first round is there, `next` answers that it is starting.
    exchange().expect(&work_id);
    crate::server::work_queue::publish_changed(state);
    Ok(work_id)
}

/// The cap as set, if the person set one.
pub(crate) fn max_passes(state: &AppState) -> Option<u64> {
    state.config_watcher.get_settings().extra.get(SETTING_MAX_PASSES).and_then(|v| v.as_u64())
}

/// The memory passes filed on the connection's board in the last 24 hours, whatever became of them.
fn filed_passes(state: &AppState, entry: &Entry) -> Result<u64, String> {
    let now = agentmux_common::time::now_ms();
    let since = now - NIGHT_MS;
    let unread = |e: String| format!("could not read the board: {e}");
    let board = state.work_store.work_board_resolve(Some(&entry.board_slug()), now).map_err(|e| unread(e.to_string()))?;
    let tasks = state.work_store.work_board_list_in(Some(&board.id), since, BOARD_LOOK, now).map_err(|e| unread(e.to_string()))?;
    Ok(tasks.iter().filter(|t| t.item.kind == DREAM_KIND && t.item.created_at >= since).count() as u64)
}

/// How many more passes the connection may be offered now under a cap of `max`.
pub(crate) fn passes_left(state: &AppState, entry: &Entry, max: u64) -> Result<u64, String> {
    ensure_board(state, entry)?;
    Ok(max.saturating_sub(filed_passes(state, entry)?))
}

/// Put a pass on the board, unless the person set a cap and the connection has been offered that many in the last 24 hours.
/// Counted and filed under one lock, so passes of several agents filed at once cannot go past the cap together.
fn file_pass(state: &AppState, entry: &Entry, max: Option<u64>) -> Result<String, String> {
    static FILING: Mutex<()> = Mutex::new(());
    let _one_at_a_time = FILING.lock().unwrap_or_else(PoisonError::into_inner);
    ensure_board(state, entry)?;
    if let Some(max) = max {
        if filed_passes(state, entry)? >= max {
            return Err(format!("{} has had its {max} memory passes for the last 24 hours", entry.label()));
        }
    }
    make_task(state, entry)
}

/// Why a pass the person stopped while it waited ended.
pub(crate) const STOPPED: &str = "stopped";

/// Ends once the person asks to stop this dream's pass.
async fn stopped(dream_id: &str) {
    while !super::dream_inflight::stop_requested(dream_id) {
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

/// A wait in words: whole hours from an hour on, else minutes.
fn span_words(d: Duration) -> String {
    let secs = d.as_secs();
    if secs >= 3600 {
        format!("{} hours", secs.div_ceil(3600))
    } else {
        format!("{} minutes", secs.div_ceil(60))
    }
}

/// The task of a pass on a connection's board, from the pass's own list of them (by connection id): made with the first round that
/// connection takes, the same one after. Each assistant runner of the group has its own, on its own board.
pub(crate) async fn task_in(state: &AppState, made: &tokio::sync::Mutex<HashMap<String, String>>, entry: &Entry) -> Result<String, CallFailed> {
    let mut made = made.lock().await;
    if let Some(id) = made.get(&entry.id) {
        return Ok(id.clone());
    }
    let id = file_pass(state, entry, max_passes(state)).map_err(CallFailed::from)?;
    made.insert(entry.id.clone(), id.clone());
    Ok(id)
}

/// Wait until the connection holds the task. A task that was closed meanwhile holds the pass for a later night; one nobody claims
/// within `limit` is cancelled, and the walk goes on to the next runner.
pub(crate) async fn wait_claimed(state: &AppState, entry: &Entry, work_id: &str, (limit, every): (Duration, Duration)) -> Result<(), CallFailed> {
    let started = Instant::now();
    loop {
        match state.work_store.work_queue_get(work_id) {
            Ok(Some(item)) if item.state == work_state::CLAIMED && item.claimed_by == entry.holder() => return Ok(()),
            Ok(Some(item)) if item.state == work_state::OPEN || item.state == work_state::HELD || item.state == work_state::CLAIMED => {}
            _ => {
                exchange().forget(work_id);
                return Err(CallFailed { reason: format!("the task of this pass on {} was closed", entry.label()), spent: None, skip: true });
            }
        }
        if started.elapsed() >= limit {
            let _ = state.work_store.work_queue_cancel(work_id, "Nobody took this memory pass in time.", agentmux_common::time::now_ms());
            exchange().forget(work_id);
            crate::server::work_queue::publish_changed(state);
            return Err(CallFailed::from(format!("{} did not claim the pass within {}", entry.label(), span_words(limit))));
        }
        tokio::time::sleep(every).await;
    }
}

/// Ask the assistant for one round of the pass: its prompt is handed out by `Dreams next`, its proposal is the answer.
pub(crate) async fn ask(
    state: &AppState,
    entry: &Entry,
    work_id: &str,
    dream_id: &str,
    prompt: String,
    claim_wait: Duration,
) -> Result<ModelAnswer, CallFailed> {
    fits(&prompt)?;
    {
        // While the task waits for its claim the pass is not busy: the loop's one-pass rule does not count it.
        let _waiting = super::dream_inflight::wait_for_claim(dream_id);
        tokio::select! {
            claimed = wait_claimed(state, entry, work_id, (claim_wait, CLAIM_POLL)) => claimed?,
            () = stopped(dream_id) => {
                // A claim not seen yet: the assistant is working on the pass, and one being worked on finishes.
                let taken = matches!(state.work_store.work_queue_get(work_id), Ok(Some(item)) if item.state == work_state::CLAIMED && item.claimed_by == entry.holder());
                if !taken {
                    let _ = state.work_store.work_queue_cancel(work_id, "This memory pass was stopped.", agentmux_common::time::now_ms());
                    exchange().forget(work_id);
                    crate::server::work_queue::publish_changed(state);
                    return Err(CallFailed { reason: STOPPED.to_string(), spent: None, skip: true });
                }
                super::dream_inflight::withdraw_stop(dream_id);
            }
        }
    }
    ask_assistant(&AssistantCall { task: work_id, connection: &entry.id, label: &entry.label() }, prompt).await
}

/// How long a closed pass keeps its task and its slot so the assistant can read the verdict with `Dreams next` (which needs the
/// task still claimed by it).
const VERDICT_GRACE: Duration = Duration::from_secs(10 * 60);

/// The pass is over: close the exchange so a waiting round ends, and tell the assistant the verdict (rule names only) on its next
/// `next`. The task and the slot stay for a grace period so the verdict can be read, then both are closed.
pub(crate) fn finish(state: &AppState, work_id: &str, verdict: &str) {
    finish_after(state, work_id, verdict, VERDICT_GRACE);
}

fn finish_after(state: &AppState, work_id: &str, verdict: &str, grace: Duration) {
    let ex = exchange();
    if !verdict.is_empty() {
        ex.set_verdict(work_id, verdict);
    }
    ex.close(work_id);
    if verdict.is_empty() {
        return close_task(state, work_id);
    }
    let (state, work_id) = (state.clone(), work_id.to_string());
    tokio::spawn(async move {
        tokio::time::sleep(grace).await;
        close_task(&state, &work_id);
    });
}

/// Drop the pass's slot and close its task: done when the assistant still holds it, else cancelled.
fn close_task(state: &AppState, work_id: &str) {
    exchange().forget(work_id);
    let now = agentmux_common::time::now_ms();
    match state.work_store.work_queue_get(work_id) {
        Ok(Some(item)) if item.state == work_state::CLAIMED => {
            let done = state.work_store.work_queue_complete(work_id, &item.claimed_by, &item.claimed_by_uid, item.attempts, "The pass has ended.", now);
            if !matches!(done, Ok(Some(_))) {
                let _ = state.work_store.work_queue_cancel(work_id, "The pass has ended.", now);
            }
        }
        Ok(Some(_)) => {
            let _ = state.work_store.work_queue_cancel(work_id, "The pass has ended.", now);
        }
        _ => {}
    }
    crate::server::work_queue::publish_changed(state);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(scopes: &[&str]) -> Entry {
        Entry {
            id: "conn_abcd1234".into(),
            name: "Claude".into(),
            vendor: "claude".into(),
            scopes: scopes.iter().map(|s| s.to_string()).collect(),
            status: "active".into(),
            created_at: 0,
            last_used_at: None,
            paused_for: None,
            paused_until: None,
            expires_at: None,
            home: None,
        }
    }

    #[test]
    fn a_connection_is_offered_a_pass_only_when_it_is_live_and_holds_the_right() {
        assert_eq!(offer_entry(None), Err("assistant_not_connected"));
        let mut e = entry(&["tasks"]);
        assert_eq!(offer_entry(Some(e.clone())), Err("assistant_no_right"));
        e.scopes.push("dreams:propose".into());
        assert!(offer_entry(Some(e.clone())).is_ok());
        e.vendor = "grok".into();
        assert_eq!(offer_entry(Some(e.clone())), Err("assistant_not_allowed"), "a vendor held to public work takes no pass");
        e.vendor = "claude".into();
        e.status = "paused".into();
        assert_eq!(offer_entry(Some(e)), Err("assistant_not_active"));
    }

    #[tokio::test]
    async fn stop_leaves_a_pass_the_assistant_has_already_taken() {
        use crate::backend::storage::work_queue::ClaimFilter;
        let state = crate::server::tests::test_state();
        let e = entry(&["dreams:propose"]);
        let work_id = make_task(&state, &e).unwrap();
        let dream_id = format!("stop-after-claim-{work_id}");
        let claim_then_stop = async {
            tokio::time::sleep(Duration::from_millis(100)).await;
            let filter = ClaimFilter { agent_id: e.holder(), ..Default::default() };
            state.work_store.work_claim_one(&work_id, &filter, agentmux_common::time::now_ms(), 60_000).unwrap().unwrap();
            super::super::dream_inflight::request_stop(&dream_id);
        };
        // The claim is between two looks of the wait, so the stop is what is seen first.
        let pass = tokio::time::timeout(Duration::from_secs(4), ask(&state, &e, &work_id, &dream_id, "p".into(), Duration::from_secs(60)));
        let _ = tokio::join!(claim_then_stop, pass);
        assert_eq!(state.work_store.work_queue_get(&work_id).unwrap().unwrap().state, work_state::CLAIMED);
        assert!(!super::super::dream_inflight::stop_requested(&dream_id), "nothing after it is skipped as stopped");
        super::super::dream_inflight::end_pass(&dream_id);
    }

    #[tokio::test]
    async fn a_prompt_too_long_to_be_shown_does_not_wait_for_a_claim() {
        let state = crate::server::tests::test_state();
        let e = entry(&["dreams:propose"]);
        let work_id = make_task(&state, &e).unwrap();
        let prompt = "x".repeat(super::super::dream_ask::MAX_PROMPT + 1);
        let asked = ask(&state, &e, &work_id, "d-too-long", prompt, Duration::from_secs(60));
        let err = tokio::time::timeout(Duration::from_secs(5), asked).await.expect("it is refused at once").unwrap_err();
        assert!(!err.skip, "the next runner is tried: {}", err.reason);
    }

    #[tokio::test]
    async fn the_pass_is_a_task_with_no_memory_in_it_and_an_unclaimed_one_is_cancelled_at_the_limit() {
        let state = crate::server::tests::test_state();
        let e = entry(&["dreams:propose"]);
        let work_id = make_task(&state, &e).unwrap();
        let item = state.work_store.work_queue_get(&work_id).unwrap().unwrap();
        assert_eq!(item.kind, DREAM_KIND);
        assert_eq!(item.state, work_state::OPEN);
        assert!(!item.payload.contains("MEMORY"), "the task holds no text of the pass");
        let err = wait_claimed(&state, &e, &work_id, (Duration::from_millis(30), Duration::from_millis(5))).await.unwrap_err();
        assert!(!err.skip, "an unclaimed pass moves on to the next runner: {}", err.reason);
        assert_eq!(state.work_store.work_queue_get(&work_id).unwrap().unwrap().state, work_state::CANCELLED);
    }

    #[tokio::test]
    async fn no_more_passes_are_filed_than_the_cap_and_a_pass_that_nobody_took_still_counts() {
        let state = crate::server::tests::test_state();
        let e = entry(&["dreams:propose"]);
        let first = file_pass(&state, &e, Some(2)).unwrap();
        let item = state.work_store.work_queue_get(&first).unwrap().unwrap();
        assert_eq!((item.created_by.as_str(), item.priority), ("AgentMux", -1), "filed as AgentMux, below real work");
        state.work_store.work_queue_cancel(&first, "Nobody took it.", agentmux_common::time::now_ms()).unwrap();
        file_pass(&state, &e, Some(2)).unwrap();
        let refused = file_pass(&state, &e, Some(2)).unwrap_err();
        assert!(refused.contains("2 memory passes"), "{refused}");
        assert!(file_pass(&state, &e, Some(0)).is_err(), "0 offers none");
        assert_eq!(passes_left(&state, &e, 5).unwrap(), 3);
        file_pass(&state, &e, None).expect("with no cap set, none is refused");
    }

    #[tokio::test]
    async fn a_connection_holding_as_many_tasks_as_it_may_still_gets_the_pass_to_wait_for() {
        use super::super::write::{claim, held_count, MAX_HELD};
        let state = crate::server::tests::test_state();
        let e = entry(&["tasks", "dreams:propose"]);
        for _ in 0..MAX_HELD {
            let work_id = file_pass(&state, &e, None).unwrap();
            claim(&state, &e, &work_id);
        }
        let third = file_pass(&state, &e, None).unwrap();
        claim(&state, &e, &third);
        assert_eq!(held_count(&state, &e), MAX_HELD, "it is claimed only once there is room");
        assert_eq!(state.work_store.work_queue_get(&third).unwrap().unwrap().state, work_state::OPEN);
    }

    #[tokio::test]
    async fn the_verdict_can_be_read_after_the_pass_is_finished_and_then_the_task_and_slot_are_closed() {
        use crate::server::assistant::dream_exchange::Next;
        let state = crate::server::tests::test_state();
        let e = entry(&["dreams:propose"]);
        let work_id = make_task(&state, &e).unwrap();
        // A round is parked, then the pass ends with a verdict.
        let id = work_id.clone();
        let asker = tokio::spawn(async move { exchange().ask(&id, "prompt".into(), Duration::from_secs(5)).await });
        tokio::time::sleep(Duration::from_millis(20)).await;
        finish_after(&state, &work_id, "operation 1: approved (checker)", Duration::from_millis(150));
        assert_eq!(asker.await.unwrap(), crate::server::assistant::dream_exchange::Asked::Closed, "the waiting round ends when the pass does");
        assert!(matches!(exchange().next(&work_id), Next::Got { verdict: Some(v), .. } if v.contains("operation 1")), "the verdict is told after the pass ended");
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert_eq!(exchange().next(&work_id), Next::NoPass, "the slot is dropped after the grace");
        assert_eq!(state.work_store.work_queue_get(&work_id).unwrap().unwrap().state, work_state::CANCELLED);
    }

    #[test]
    fn a_wait_is_said_in_hours_from_an_hour_on_and_in_minutes_below() {
        assert_eq!(span_words(Duration::from_secs(6 * 3600)), "6 hours");
        assert_eq!(span_words(Duration::from_secs(10 * 60)), "10 minutes");
    }

    #[tokio::test]
    async fn each_assistant_runner_of_a_pass_has_its_own_task_by_connection() {
        let state = crate::server::tests::test_state();
        let made = tokio::sync::Mutex::new(HashMap::new());
        let (mut a, mut b) = (entry(&["dreams:propose"]), entry(&["dreams:propose"]));
        (a.id, b.id) = ("conn_aaaa1111".into(), "conn_bbbb2222".into());
        let first = task_in(&state, &made, &a).await.unwrap();
        let second = task_in(&state, &made, &b).await.unwrap();
        assert_ne!(first, second, "a second connection is not handed the task made on the first one's board");
        assert_eq!(task_in(&state, &made, &a).await.unwrap(), first, "later rounds of one connection use its task");
        assert_eq!(made.lock().await.len(), 2);
    }

    #[tokio::test]
    async fn a_pass_with_nothing_to_tell_closes_its_task_at_once() {
        let state = crate::server::tests::test_state();
        let work_id = make_task(&state, &entry(&["dreams:propose"])).unwrap();
        finish(&state, &work_id, "");
        assert_eq!(state.work_store.work_queue_get(&work_id).unwrap().unwrap().state, work_state::CANCELLED);
    }
}

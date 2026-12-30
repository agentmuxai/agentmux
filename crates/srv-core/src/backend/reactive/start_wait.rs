// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! An agent whose held message did not get through waits before the replay's sweep tries it again, so a program that
//! can't start is not started at every sweep. Only the sweep's own tries wait: anything that shows the agent can work
//! again ends the wait ([`end`], [`end_for_agent`]), and so does a turn or output seen since it began ([`waiting`]).
//! A new message meanwhile is kept behind what waits, and it may have the row tried once ([`let_a_send_try`]).
//! Kept in memory: after a restart the first pass tries at once.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// As long as a claim on a held row lasts.
pub const WAIT: Duration = Duration::from_millis(crate::backend::storage::jekt_held::CLAIM_TTL_MS as u64);

#[derive(Debug)]
struct Wait {
    block_id: String,
    until: Instant,
    began_ms: i64,
}

/// By the agent's UID.
fn waits() -> MutexGuard<'static, HashMap<String, Wait>> {
    static WAITS: LazyLock<Mutex<HashMap<String, Wait>>> = LazyLock::new(Default::default);
    WAITS.lock().unwrap_or_else(|e| e.into_inner())
}

/// When a new message last had each agent's row tried. Apart from the waits, which a try ends and begins again: however
/// those come and go, messages have a row tried at most once in each [`WAIT`].
fn send_tries() -> MutexGuard<'static, HashMap<String, Instant>> {
    static TRIES: LazyLock<Mutex<HashMap<String, Instant>>> = LazyLock::new(Default::default);
    TRIES.lock().unwrap_or_else(|e| e.into_inner())
}

/// A try to deliver to `agent`, on `block_id`, failed.
pub fn begin(agent: &str, block_id: &str) {
    let wait = Wait { block_id: block_id.to_string(), until: Instant::now() + WAIT, began_ms: agentmux_common::time::now_ms() };
    waits().insert(agent.to_string(), wait);
}

/// Whether the sweep leaves `agent` alone now. `activity` is its session's (`cold_hold::session_activity`): a turn in
/// flight, or output written since the wait began, shows it at work, as does a move to another pane.
pub fn waiting(agent: &str, block_id: &str, activity: Option<(bool, Option<i64>)>) -> bool {
    let mut waits = waits();
    let Some(wait) = waits.get(agent) else { return false };
    let at_work = activity.is_some_and(|(turn, output)| turn || output.is_some_and(|at| at > wait.began_ms));
    if at_work || wait.block_id != block_id {
        waits.remove(agent);
        return false;
    }
    Instant::now() < wait.until
}

/// A new message for an agent that waits: the row is tried now, once in each [`WAIT`] however many messages arrive.
pub fn let_a_send_try(agent: &str) -> bool {
    {
        let mut waits = waits();
        let Some(wait) = waits.get_mut(agent) else { return false };
        let mut tries = send_tries();
        if tries.get(agent).is_some_and(|at| at.elapsed() < WAIT) {
            return false;
        }
        tries.insert(agent.to_string(), Instant::now());
        wait.until = Instant::now();
    }
    super::held_jekt_wake().notify_one();
    true
}

/// The agent in `block_id` can work again, or may: the next pass tries. No I/O.
pub fn end(block_id: &str) {
    let ended = {
        let mut waits = waits();
        let before = waits.len();
        waits.retain(|_, wait| wait.block_id != block_id);
        waits.len() != before
    };
    if ended {
        super::held_jekt_wake().notify_one();
    }
}

/// [`end`], by the agent's UID.
pub fn end_for_agent(agent: &str) {
    let ended = waits().remove(agent).is_some();
    if ended {
        super::held_jekt_wake().notify_one();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wait_ends_when_the_agent_shows_it_can_work_and_one_new_message_tries_it() {
        let (agent, block) = ("uid-start-wait", "block-start-wait");
        begin(agent, block);
        assert!(waiting(agent, block, Some((false, None))));
        assert!(!waiting("uid-start-wait-other", block, None), "one agent's failure delays nobody else");
        assert!(let_a_send_try(agent));
        assert!(!waiting(agent, block, None), "tried now");
        begin(agent, block);
        assert!(!let_a_send_try(agent), "the next messages start nothing");
        assert!(waiting(agent, block, None));
        end(block);
        assert!(!waiting(agent, block, None));
        begin(agent, block);
        assert!(!let_a_send_try(agent), "nor after a start that ended the wait and then failed");
        assert!(!waiting(agent, block, Some((true, None))), "a turn is running");
        begin(agent, block);
        assert!(!waiting(agent, "block-start-wait-moved", None), "it moved to another pane");
    }
}

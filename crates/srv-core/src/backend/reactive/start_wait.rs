// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! An agent whose held message did not get through waits before the replay's sweep tries it again, so a program that
//! can't start is not started at every sweep. Only the sweep's own tries wait: anything that shows the agent can work
//! again ends the wait ([`end`], [`end_for_agent`]), words written to it above all. A turn that only starts does not:
//! it may be about to fail. A new message meanwhile is kept behind what waits ([`holds_back`]), and it may have the
//! row tried once ([`let_a_send_try`]).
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
    let wait = Wait { block_id: block_id.to_string(), until: Instant::now() + WAIT };
    waits().insert(agent.to_string(), wait);
}

/// Whether the sweep leaves `agent`, on `block_id`, alone now. A move to another pane ends the wait.
pub fn waiting(agent: &str, block_id: &str) -> bool {
    let mut waits = waits();
    let Some(wait) = waits.get(agent) else { return false };
    if wait.block_id != block_id {
        waits.remove(agent);
        return false;
    }
    Instant::now() < wait.until
}

/// Whether a try to `agent`, on `block_id`, failed and nothing has shown it at work since, the wait's time over or not:
/// a new message does not pass what waits for it meanwhile.
pub fn holds_back(agent: &str, block_id: &str) -> bool {
    waits().get(agent).is_some_and(|wait| wait.block_id == block_id)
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
        assert!(waiting(agent, block) && holds_back(agent, block));
        assert!(!waiting("uid-start-wait-other", block), "one agent's failure delays nobody else");
        assert!(let_a_send_try(agent));
        assert!(!waiting(agent, block), "tried now");
        assert!(holds_back(agent, block), "and the next message stays behind while it is tried");
        begin(agent, block);
        assert!(!let_a_send_try(agent), "the next messages start nothing");
        assert!(waiting(agent, block));
        end(block);
        assert!(!waiting(agent, block) && !holds_back(agent, block));
        begin(agent, block);
        assert!(!let_a_send_try(agent), "nor after a start that ended the wait and then failed");
        assert!(!waiting(agent, "block-start-wait-moved"), "it moved to another pane");
    }
}

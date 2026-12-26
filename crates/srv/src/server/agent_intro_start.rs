// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The first turn of a new agent's first session, when nothing else starts one
//! (`docs/specs/SPEC_AGENT_FIRST_REPLY_INTRODUCTION_2026_12_09.md`, section 11.2).
//!
//! The introduction rides the first turn of any kind (`backend::agent_intro::hold_for_first_message`): the person's message,
//! a leader's brief, or the context AgentMux hands a new session on its own. Some sessions get none of those, so a pane
//! that has registered its agent while the agent is still on the list of agents not yet introduced is watched here: after a
//! short grace (the turns above start within a second or two), if nothing has started a turn, AgentMux starts one itself.
//! The turn is one short line; the held introduction goes with it, so the agent speaks first with no typing from the person.
//! A refused start is tried again only where waiting can help, so one refusal is not written into the pane over and over.
//! The watch ends when its agent is stopped or gone from the pane; while no container runtime answers it waits for one,
//! and asks for no turn: not the first one either.

use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use super::agent_handlers::{run_agent_turn, AgentTurnDeps, TurnRegistration};
use super::app_api::agent_attach::{desired_of, DESIRED_STOPPED};
use super::AppState;
use crate::backend::blockcontroller::acp::{SESSION_NOT_OPEN, TURN_RUNNING};
use crate::backend::obj::Block;
use crate::backend::runtime_adapter::RuntimeKind;

/// What the turn says. The introduction note is attached after it.
const START_MESSAGE: &str = "Your first session has started. Nothing has been asked yet.";

/// Wait this long before starting the turn: a person's message, a brief or AgentMux's own context turn usually starts the first
/// turn within this time, and then there is nothing to do.
const GRACE: Duration = Duration::from_secs(8);
const POLL: Duration = Duration::from_secs(3);
/// Give up after this many looks: the agent is introduced with the first turn that does come. A look at which no container
/// runtime answers is not one of them (`looks_left_after`).
const LOOKS: u32 = 60;

/// What to do at one look.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Step {
    /// The agent has been introduced (or is not on the list, and nothing is held for it): nothing more to do.
    Done,
    /// A turn is running, or the grace has not passed: look again later.
    Wait,
    /// Nothing has started a turn: start one.
    Start,
}

/// The decision at one look: `owed` the agent has not been introduced (it is still on the list, or its introduction is held
/// after a turn that did not go), `turn_active` a turn is running, `waited` the time since the pane registered the agent.
pub(super) fn step(owed: bool, turn_active: bool, waited: Duration) -> Step {
    if !owed {
        Step::Done
    } else if turn_active || waited < GRACE {
        Step::Wait
    } else {
        Step::Start
    }
}

/// Whether there is still an agent to start: its pane is there and still on it, it is registered (a stop, and closing the
/// pane, take the registration down) and it is not recorded as stopped.
pub(super) fn still_wanted(block: Option<&Block>, agent_id: &str, registered: bool) -> bool {
    registered
        && block.is_some_and(|b| {
            crate::backend::obj::meta_get_string(&b.meta, "agentId", "") == agent_id && desired_of(b).as_deref() != Some(DESIRED_STOPPED)
        })
}

/// The looks left after one. `blocked`: no runtime answered, so nothing could have been started and the look is free:
/// Docker may stay down far longer than the looks last.
pub(super) fn looks_left_after(left: u32, blocked: bool) -> u32 {
    if blocked {
        left
    } else {
        left.saturating_sub(1)
    }
}

/// Whether this look leaves the start alone: with no container runtime the turn would only be refused, and the refusal
/// drawn in a pane nobody has typed in (with no account too, as "signed out" and a finished turn). Asked only when a
/// start is due.
async fn start_blocked(state: &AppState, block_id: &str, next: &Step) -> bool {
    *next == Step::Start && runtime_missing(state, block_id).await
}

/// What a refused start leaves the watcher to do.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum AfterRefusal {
    /// A short wait cures it: look again.
    LookAgain,
    /// No container runtime answers: look again, and ask for no turn until one does.
    AwaitRuntime,
    /// Another try would only be refused the same way: the introduction goes with the next turn.
    Stop,
}

/// `runtime_missing`: the agent runs in a container and no container runtime answers.
pub(super) fn after_refusal(refusal: &str, runtime_missing: bool) -> AfterRefusal {
    // What a controller says while it is not ready yet.
    let not_ready = [TURN_RUNNING, SESSION_NOT_OPEN, "try again shortly", "no controller for block"];
    if runtime_missing {
        AfterRefusal::AwaitRuntime
    } else if not_ready.iter().any(|said| refusal.contains(said)) {
        AfterRefusal::LookAgain
    } else {
        AfterRefusal::Stop
    }
}

async fn runtime_missing(state: &AppState, block_id: &str) -> bool {
    let container = state
        .mstore
        .get::<crate::backend::obj::Block>(block_id)
        .ok()
        .flatten()
        .is_some_and(|b| RuntimeKind::of_block_meta(&b.meta).is_container());
    container && state.container_manager.get_or_explain().await.is_err()
}

fn watching() -> &'static Mutex<HashSet<String>> {
    static WATCHING: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    WATCHING.get_or_init(Default::default)
}

/// Takes `block_id` off the set of watched panes when dropped, so a pane is watched once at a time.
struct Watch(String);

impl Drop for Watch {
    fn drop(&mut self) {
        if let Ok(mut set) = watching().lock() {
            set.remove(&self.0);
        }
    }
}

/// A pane has registered its agent: watch it for a first turn when the agent has not been introduced. A no-op for every other
/// agent, and for a pane already watched.
pub(in crate::server) fn watch(state: &AppState, block_id: &str) {
    let agent_id = state
        .mstore
        .get::<crate::backend::obj::Block>(block_id)
        .ok()
        .flatten()
        .map(|b| crate::backend::obj::meta_get_string(&b.meta, "agentId", ""))
        .unwrap_or_default();
    if agent_id.is_empty() || !state.mstore.agent_intro_is_pending(&agent_id).unwrap_or(false) {
        return;
    }
    let first = watching().lock().map(|mut set| set.insert(block_id.to_string())).unwrap_or(false);
    if !first {
        return;
    }
    let guard = Watch(block_id.to_string());
    let state = state.clone();
    let block_id = block_id.to_string();
    tokio::spawn(async move {
        let _guard = guard;
        run(&state, &block_id, &agent_id).await;
    });
}

async fn run(state: &AppState, block_id: &str, agent_id: &str) {
    let deps = AgentTurnDeps::from_state(state);
    let started = tokio::time::Instant::now();
    let mut looks_left = LOOKS;
    while looks_left > 0 {
        let block = state.mstore.get::<Block>(block_id).ok().flatten();
        let registered = !state.reactive_handler.names_for_block(block_id).is_empty();
        // Docker coming back must not start a turn, and a container, for an agent that was stopped meanwhile.
        if !still_wanted(block.as_ref(), agent_id, registered) {
            return;
        }
        // Owed: still on the list, or taken off it by a turn that did not go (its introduction is held again).
        let owed = state.mstore.agent_intro_is_pending(agent_id).unwrap_or(false)
            || crate::backend::reactive::held_notes::holds(block_id, crate::backend::agent_intro::NOTE_KEY);
        let turn_active = crate::backend::blockcontroller::get_block_controller_status(block_id).is_some_and(|s| s.turn_active);
        let next = step(owed, turn_active, started.elapsed());
        // Asked without a turn: while no runtime answers, a start would only be refused in the pane.
        let blocked = start_blocked(state, block_id, &next).await;
        match next {
            Step::Done => return,
            Step::Wait => {}
            Step::Start if blocked => {}
            Step::Start => {
                let outcome = run_agent_turn(
                    &deps,
                    block_id.to_string(),
                    START_MESSAGE.to_string(),
                    None,
                    TurnRegistration::Register,
                    crate::backend::message_origin::MessageOrigin::system(),
                    Vec::new(),
                )
                .await;
                match outcome {
                    Ok(()) => {
                        tracing::info!(block_id, "agent intro: the first turn was started by AgentMux");
                        return;
                    }
                    // The introduction stays held for the turn that does start.
                    Err(e) => {
                        tracing::info!(block_id, error = %e, "agent intro: the first turn could not be started");
                        match after_refusal(&e, runtime_missing(state, block_id).await) {
                            // The runtime went away under the start: the next look asks for it before another turn.
                            AfterRefusal::LookAgain | AfterRefusal::AwaitRuntime => {}
                            AfterRefusal::Stop => return,
                        }
                    }
                }
            }
        }
        looks_left = looks_left_after(looks_left, blocked);
        tokio::time::sleep(POLL).await;
    }
    tracing::info!(block_id, "agent intro: no first turn was started; the introduction goes with the next one");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_agent_already_introduced_is_left_alone() {
        assert_eq!(step(false, false, Duration::from_secs(60)), Step::Done);
        assert_eq!(step(false, true, Duration::ZERO), Step::Done);
    }

    #[test]
    fn it_waits_for_the_turns_that_start_on_their_own_and_for_a_turn_in_progress() {
        assert_eq!(step(true, false, Duration::from_secs(2)), Step::Wait);
        assert_eq!(step(true, true, Duration::from_secs(60)), Step::Wait);
    }

    #[test]
    fn it_starts_the_turn_when_nothing_has_after_the_grace() {
        assert_eq!(step(true, false, GRACE), Step::Start);
        assert_eq!(step(true, false, Duration::from_secs(60)), Step::Start);
    }

    #[test]
    fn a_refusal_that_would_only_repeat_ends_the_watch() {
        assert_eq!(after_refusal("identity spawn gate: sign in first", false), AfterRefusal::Stop);
    }

    #[test]
    fn a_controller_that_is_not_ready_yet_is_asked_again() {
        let said = [TURN_RUNNING, SESSION_NOT_OPEN, "persistent process is stopping — try again shortly", "no controller for block b1"];
        for refusal in said {
            assert_eq!(after_refusal(refusal, false), AfterRefusal::LookAgain, "{refusal}");
        }
    }

    #[test]
    fn a_stopped_container_runtime_is_waited_for() {
        assert_eq!(after_refusal("Container agents need Docker or Podman, and none answered.", true), AfterRefusal::AwaitRuntime);
    }

    fn block(meta: &[(&str, &str)]) -> Block {
        let mut block = Block::default();
        for (key, value) in meta {
            block.meta.insert(key.to_string(), serde_json::json!(value));
        }
        block
    }

    #[test]
    fn an_agent_stopped_or_gone_from_its_pane_is_not_started() {
        let running = block(&[("agentId", "a1")]);
        assert!(still_wanted(Some(&running), "a1", true));
        // The pane's Stop takes the registration down; `Agents stop` also records the agent as stopped.
        assert!(!still_wanted(Some(&running), "a1", false));
        assert!(!still_wanted(Some(&block(&[("agentId", "a1"), ("agent:desired", DESIRED_STOPPED)])), "a1", true));
        // Back to the picker, another agent in the pane, or the pane closed.
        assert!(!still_wanted(Some(&block(&[])), "a1", true));
        assert!(!still_wanted(Some(&block(&[("agentId", "a2")])), "a1", true));
        assert!(!still_wanted(None, "a1", true));
    }

    #[test]
    fn waiting_for_the_runtime_uses_up_no_looks() {
        let after_an_hour_without_it = (0..1200).fold(LOOKS, |left, _| looks_left_after(left, true));
        assert_eq!(after_an_hour_without_it, LOOKS);
        assert_eq!((0..LOOKS + 1).fold(LOOKS, |left, _| looks_left_after(left, false)), 0);
    }

    #[tokio::test]
    async fn no_turn_is_asked_for_while_no_runtime_answers_not_even_the_first() {
        // The test state's container runtime is disabled: none answers.
        let state = crate::server::tests::test_state();
        for (id, mode) in [("block-intro-container", "container"), ("block-intro-host", "host")] {
            let mut block = block(&[("agentMode", mode)]);
            block.oid = id.to_string();
            state.mstore.insert(&mut block).unwrap();
        }
        assert!(start_blocked(&state, "block-intro-container", &Step::Start).await);
        assert!(!start_blocked(&state, "block-intro-container", &Step::Wait).await);
        assert!(!start_blocked(&state, "block-intro-host", &Step::Start).await, "a host agent needs no runtime");
    }

    #[test]
    fn a_pane_is_watched_once_at_a_time() {
        let id = "block-watch-once";
        assert!(watching().lock().unwrap().insert(id.to_string()));
        assert!(!watching().lock().unwrap().insert(id.to_string()), "a second registration adds no second watcher");
        drop(Watch(id.to_string()));
        assert!(watching().lock().unwrap().insert(id.to_string()), "the watch ending frees the pane");
        drop(Watch(id.to_string()));
    }
}

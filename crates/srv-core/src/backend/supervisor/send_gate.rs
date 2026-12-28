// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Whether the Supervisor may send a continuation now, and how it reaches an agent whose controller starts a turn per
//! message (`SPEC_SWARM_SUPERVISOR_EVERY_HARNESS_AND_MUXAPI_2026_12_13.md` sections 3.2 and 8).
//!
//! A continuation is never sent into a prompt the agent is waiting on (the Supervisor approves nothing), while a message
//! is queued for the agent (the queued message is the turn that comes next), or just after the person typed to it.
//! Those three are about the agent's own surroundings and are read here, not decided by the judge.

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, OnceLock};

use crate::backend::agent_state::{self, AgentState};
use crate::backend::blockcontroller;
use crate::backend::obj::{self, Block};
use crate::backend::storage::store::Store;

/// How long after the person typed to an agent the Supervisor sends it nothing.
pub const TYPING_QUIET_MS: u64 = 2 * 60 * 1000;

/// What is true of an agent around the moment a continuation would go.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SendFacts {
    /// Somebody stopped the agent (its lead, or the person from outside the window) and nothing has started it since.
    pub stopped: bool,
    /// A permission, question or decision waits for the person's answer.
    pub waiting_on_person: bool,
    /// Messages queued to reach the agent.
    pub queued: usize,
    /// When the person last typed to the agent or edited its draft (unix ms).
    pub person_active_ms: Option<u64>,
}

/// What the pane says of an agent that was stopped: a stop is undone by a start or a message, never by the Supervisor.
pub const STOPPED: &str = "it was stopped, and waits to be started or for a message";

/// Why a continuation is not sent now, in a sentence the pane shows after "Not continued:"; `None` when it may go.
pub fn blocker(facts: &SendFacts, now_ms: u64) -> Option<String> {
    if facts.stopped {
        return Some(STOPPED.to_string());
    }
    if facts.waiting_on_person {
        return Some("it is waiting on your answer, which the Supervisor never gives".to_string());
    }
    if facts.queued > 0 {
        return Some("a message is queued for it and comes first".to_string());
    }
    match facts.person_active_ms {
        Some(at) if now_ms.saturating_sub(at) < TYPING_QUIET_MS => Some("you wrote to it a moment ago".to_string()),
        _ => None,
    }
}

/// When the person's typing is what stands in the way, the time it no longer does; `None` when something else does, or
/// nothing.
pub fn typing_ends_ms(facts: &SendFacts, now_ms: u64) -> Option<u64> {
    if facts.waiting_on_person || facts.queued > 0 {
        return None;
    }
    facts.person_active_ms.map(|at| at.saturating_add(TYPING_QUIET_MS)).filter(|end| *end > now_ms)
}

/// [`SendFacts`] for the agent in `block`, as the app reads them now.
pub fn facts_of(mstore: &Store, block: &Block, now_ms: u64) -> SendFacts {
    let controller = blockcontroller::get_controller(&block.oid);
    let pending = controller.as_ref().map(|c| c.pending_for_devices()).unwrap_or_default();
    let subprocess_queue = controller
        .as_ref()
        .and_then(|c| c.as_any().downcast_ref::<blockcontroller::subprocess::SubprocessController>())
        .map_or(0, |c| c.queued_len());
    let waiting_state = agent_state::current_state_at(mstore, &block.oid, now_ms) == Some(AgentState::Waiting);
    let agent_id = obj::meta_get_string(&block.meta, "agentId", "");
    let person_active_ms = if agent_id.is_empty() { None } else { mstore.input_last_activity_ms(&agent_id).ok().flatten().map(|ms| ms.max(0) as u64) };
    let stopped = agent_state::wanted_stopped(block);
    SendFacts { stopped, waiting_on_person: waiting_state || pending.open.is_some(), queued: pending.queued.max(subprocess_queue), person_active_ms }
}

/// How a controller's routing answer leads to the continuation going.
#[derive(Debug, PartialEq, Eq)]
pub enum Step {
    /// Taken on the controller's own channel, now or queued.
    Sent,
    /// The controller takes a turn per message and none is running: start one (`start_turn`).
    StartTurn,
    Fail(String),
}

/// Map a routing answer to what the Supervisor does. A persistent agent that is registered but not spawned has stopped, and
/// stopping is the person's or the lead's to undo, so it is not started here.
pub fn step_of(route: Result<crate::backend::agent_route::AgentRoute, String>) -> Step {
    use crate::backend::agent_route::AgentRoute;
    use crate::backend::reactive::SenderDelivery;
    match route {
        Ok(AgentRoute::Sent(SenderDelivery::Delivered | SenderDelivery::Deferred)) => Step::Sent,
        Ok(AgentRoute::Sent(SenderDelivery::Pty)) => Step::Fail("the pane is not an agent session".to_string()),
        Ok(AgentRoute::StartTurn { subprocess: true }) => Step::StartTurn,
        Ok(AgentRoute::StartTurn { subprocess: false }) => Step::Fail("the agent isn't running".to_string()),
        Err(e) => Step::Fail(e),
    }
}

/// Starts a turn of `text` in a pane: registered by the server layer, which owns what a turn needs (stores, identity, the
/// container manager). The Supervisor in the core cannot name it.
pub type TurnStarter = Arc<dyn Fn(String, String) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send>> + Send + Sync>;

static STARTER: OnceLock<TurnStarter> = OnceLock::new();

/// Register the starter. Later calls change nothing.
pub fn set_turn_starter(starter: TurnStarter) {
    let _ = STARTER.set(starter);
}

static LEAVING: OnceLock<fn(&str) -> bool> = OnceLock::new();

/// Register what says whether an agent is on its way out of a pane (Move here). Later calls change nothing.
pub fn set_leaving(leaving: fn(&str) -> bool) {
    let _ = LEAVING.set(leaving);
}

/// Whether the agent of `block_id` is on its way to another pane. A continuation sent now would start it again in the pane it
/// leaves, and the run it was decided in ends with the move, so it is dropped ([`NO_LONGER_WANTED`]) and does not go along.
pub fn is_leaving(block_id: &str) -> bool {
    LEAVING.get().is_some_and(|leaving| leaving(block_id))
}

/// What the server layer answers when it drops a continuation just before dispatching it, because the Supervisor no longer
/// wants it sent (`Supervisor::delivery_wanted`): the pane was turned off, or taken over, or its agent went to another
/// pane, while the turn was being prepared.
pub const NO_LONGER_WANTED: &str = "the Supervisor no longer wants this continuation sent";

/// Start a turn of `text` in `block_id`, as the Supervisor's own input.
pub async fn start_turn(block_id: &str, text: &str) -> Result<(), String> {
    match STARTER.get() {
        Some(start) => start(block_id.to_string(), text.to_string()).await,
        None => Err("the agent isn't running".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::agent_route::AgentRoute;
    use crate::backend::reactive::SenderDelivery;

    const NOW: u64 = 10_000_000;

    #[test]
    fn a_continuation_waits_for_an_answer_a_queued_message_and_the_person_s_typing() {
        let idle = SendFacts::default();
        assert_eq!(blocker(&idle, NOW), None);
        assert!(blocker(&SendFacts { waiting_on_person: true, ..idle }, NOW).unwrap().contains("never gives"));
        assert!(blocker(&SendFacts { queued: 1, ..idle }, NOW).unwrap().contains("queued"));
        let typed = |ago: u64| SendFacts { person_active_ms: Some(NOW - ago), ..idle };
        assert!(blocker(&typed(30_000), NOW).is_some(), "30 s ago");
        assert!(blocker(&typed(TYPING_QUIET_MS - 1), NOW).is_some());
        assert_eq!(blocker(&typed(TYPING_QUIET_MS), NOW), None, "two minutes have passed");
        assert!(blocker(&SendFacts { person_active_ms: Some(NOW + 5), ..idle }, NOW).is_some(), "a clock a little ahead is still recent");
    }

    #[test]
    fn typing_alone_says_when_it_stops_standing_in_the_way() {
        let typed = SendFacts { person_active_ms: Some(NOW - 30_000), ..Default::default() };
        assert_eq!(typing_ends_ms(&typed, NOW), Some(NOW - 30_000 + TYPING_QUIET_MS));
        assert_eq!(typing_ends_ms(&SendFacts { queued: 1, ..typed }, NOW), None);
        assert_eq!(typing_ends_ms(&SendFacts { waiting_on_person: true, ..typed }, NOW), None);
        assert_eq!(typing_ends_ms(&typed, NOW + TYPING_QUIET_MS), None, "passed");
    }

    #[test]
    fn a_question_the_agent_waits_on_outranks_everything_else() {
        let facts = SendFacts { stopped: false, waiting_on_person: true, queued: 2, person_active_ms: Some(NOW) };
        assert!(blocker(&facts, NOW).unwrap().contains("waiting on your answer"));
    }

    /// A lead's stop is no turn of the window, so only the pane's own record says it (#51418).
    #[test]
    fn a_stopped_agent_is_sent_nothing_until_it_is_started() {
        let store = Store::open_in_memory().unwrap();
        let mut pane = Block { oid: "stopped-pane".into(), ..Default::default() };
        pane.meta.insert(agent_state::META_DESIRED.into(), serde_json::json!(agent_state::DESIRED_STOPPED));
        assert_eq!(blocker(&facts_of(&store, &pane, NOW), NOW).as_deref(), Some(STOPPED));
        pane.meta.insert(agent_state::META_DESIRED.into(), serde_json::json!("running"));
        assert_eq!(blocker(&facts_of(&store, &pane, NOW), NOW), None);
    }

    #[test]
    fn a_turn_per_message_controller_is_started_and_a_stopped_persistent_one_is_not() {
        assert_eq!(step_of(Ok(AgentRoute::Sent(SenderDelivery::Delivered))), Step::Sent);
        assert_eq!(step_of(Ok(AgentRoute::Sent(SenderDelivery::Deferred))), Step::Sent);
        assert_eq!(step_of(Ok(AgentRoute::StartTurn { subprocess: true })), Step::StartTurn);
        assert_eq!(step_of(Ok(AgentRoute::StartTurn { subprocess: false })), Step::Fail("the agent isn't running".to_string()));
        assert!(matches!(step_of(Ok(AgentRoute::Sent(SenderDelivery::Pty))), Step::Fail(_)));
        assert_eq!(step_of(Err("persistent process not running".to_string())), Step::Fail("persistent process not running".to_string()));
    }

    #[tokio::test]
    async fn with_no_starter_registered_the_agent_is_not_started() {
        assert_eq!(start_turn("block", "go on").await, Err("the agent isn't running".to_string()));
    }
}

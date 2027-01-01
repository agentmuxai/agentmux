// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Who signs the steps of a move. The other computer looks the signer's key up again and again while the move runs, and a move can take
//! as long as a person takes to decide.
//!
//! - An agent that moves another (its leader) signs with its own key.
//! - A move that has no such agent is signed by **this computer**, with the key it already signs its own messages with. The agent that
//!   moves signs nothing: once it is handed over, its key is not shown any more.
//!
//! The computer's key signs a step only for a [`ThisComputer`], and only this module makes one, for a move that this code runs. What it
//! can sign is the closed list [`MoveStep`]. Who asked for the move is said in the offer and is never the computer.
//!
//! The one that offered a move is the one the other computer goes on with, so the journal keeps it ([`Signed`]).

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{Actor, Journal};
use crate::backend::storage::AgentDefinition;
use crate::server::remote_ops::op::RemoteOpResult;
use crate::server::remote_ops::send;
use crate::server::state::AppState;

/// The steps of a move, all of them: what the computer's key can sign.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MoveStep {
    Preflight,
    Offer,
    Status,
    Chunk,
    Commit,
    Abort,
    /// The other computers are told that the agent's name moved.
    Moved,
}

impl MoveStep {
    pub(crate) fn op(self) -> &'static str {
        match self {
            MoveStep::Preflight => "agent.move.preflight",
            MoveStep::Offer => "agent.move.offer",
            MoveStep::Status => "agent.move.status",
            MoveStep::Chunk => "agent.move.chunk",
            MoveStep::Commit => "agent.move.commit",
            MoveStep::Abort => "agent.move.abort",
            MoveStep::Moved => "agent.moved",
        }
    }
}

/// A move that this computer signs for: the agent that moves and who asked. Made only here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ThisComputer {
    agent: String,
    asked_by: String,
    source: String,
}

impl ThisComputer {
    /// Who the rows here name for a step: who asked.
    pub(crate) fn source(&self) -> &str {
        &self.source
    }

    /// The reason that goes with a step, which the other computer's records keep: the agent that moves and who asked are in it.
    pub(crate) fn reason(&self, why: &str) -> String {
        format!("{why}: {}, asked by {}", self.agent, self.asked_by)
    }
}

/// Who signs the steps of one move.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum MoveSigner {
    /// The agent that moves another.
    Agent(String),
    Computer(ThisComputer),
}

/// Who signed the offer of a move, as the journal and the list of the moves that were given up keep it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Signed {
    Agent(String),
    Computer,
}

/// Why a move that was kept cannot be gone on with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum NotTheirs {
    /// It was offered by an AgentMux before this one, with the key of the agent that moves.
    BeforeAnUpdate,
    /// It was offered by this agent, which is not the one that leads the agent now, or is not here.
    AnotherLead(String),
}

impl MoveSigner {
    pub(super) async fn call(&self, state: &AppState, host: &str, step: MoveStep, params: Value, reason: &str) -> RemoteOpResult {
        match self {
            MoveSigner::Agent(slug) => send::call(state, slug, host, step.op(), params, reason).await,
            MoveSigner::Computer(this) => send::call_as_this_computer(state, this, host, step, params, reason).await,
        }
    }

    /// The name the other computer knows the signer by: it goes into the offer, which only this signer can go on with.
    pub(super) fn name(&self, state: &AppState) -> String {
        match self {
            MoveSigner::Agent(slug) => slug.clone(),
            MoveSigner::Computer(_) => crate::backend::lan::swarm_broadcast::this_sender_id(&state.hostname),
        }
    }

    pub(super) fn signed(&self) -> Signed {
        match self {
            MoveSigner::Agent(slug) => Signed::Agent(slug.clone()),
            MoveSigner::Computer(_) => Signed::Computer,
        }
    }

    /// The signer of a move that was given up, by the one that offered it. `agent` is the agent that was to move.
    pub(super) fn of_given_up(signed: &Signed, agent: &str) -> Self {
        match signed {
            Signed::Agent(slug) => MoveSigner::Agent(slug.clone()),
            Signed::Computer => MoveSigner::Computer(ThisComputer { agent: agent.to_string(), asked_by: "AgentMux, to end a move that was given up".to_string(), source: "agentmux".to_string() }),
        }
    }
}

/// How the one who asks for a move is named to the other computer: a person here, or the agent.
pub(super) fn asker(actor: &Actor) -> (String, &'static str) {
    if actor.is_person() {
        ("a person at the source computer".to_string(), "person")
    } else {
        (actor.slug().to_string(), "agent")
    }
}

/// Whether `uid` is on its way to another computer, or lives there: its key is not shown here then. A mark that cannot be read counts as one.
fn is_away(state: &AppState, uid: &str) -> bool {
    !matches!(state.mstore.agent_handover_get(uid), Ok(None))
}

/// Who signs for `actor` moving `target`: the agent that asks, or that a person asks through, and this computer where that is the agent that
/// moves itself or one that has left.
pub(super) fn signer(state: &AppState, actor: &Actor, target: &AgentDefinition) -> MoveSigner {
    if signs_itself(state, actor, target) {
        MoveSigner::Agent(actor.slug().to_string())
    } else {
        computer(actor, target)
    }
}

fn signs_itself(state: &AppState, actor: &Actor, target: &AgentDefinition) -> bool {
    actor.uid() != target.id && !(actor.is_person() && is_away(state, actor.uid()))
}

fn computer(actor: &Actor, target: &AgentDefinition) -> MoveSigner {
    let asked_by = if actor.is_person() { "the person at the computer it comes from".to_string() } else { format!("the agent {}", actor.slug()) };
    MoveSigner::Computer(ThisComputer { agent: target.name.clone(), asked_by, source: actor.audit_source().to_string() })
}

/// Who goes on with the move that was kept: the one that offered it, as the other computer takes the next step from no other.
pub(super) fn signer_of_kept(state: &AppState, actor: &Actor, target: &AgentDefinition, kept: &Journal) -> Result<MoveSigner, NotTheirs> {
    let itself = signs_itself(state, actor, target);
    match &kept.signed {
        Some(Signed::Computer) => Ok(computer(actor, target)),
        Some(Signed::Agent(slug)) if itself && slug.eq_ignore_ascii_case(actor.slug()) => Ok(MoveSigner::Agent(slug.clone())),
        Some(Signed::Agent(slug)) => Err(NotTheirs::AnotherLead(slug.clone())),
        None if itself => Ok(MoveSigner::Agent(actor.slug().to_string())),
        None => Err(NotTheirs::BeforeAnUpdate),
    }
}

impl NotTheirs {
    /// Why `resume` cannot go on with the move, and what to do instead.
    pub(super) fn why_no_resume(&self, agent: &str) -> String {
        match self {
            NotTheirs::BeforeAnUpdate => format!("this move was started before AgentMux was updated here, so it cannot be continued: bring {agent} back, then move it again."),
            NotTheirs::AnotherLead(slug) => format!("this move was started through {slug}, which does not lead {agent} here any more, so it cannot be continued: bring {agent} back, then move it again."),
        }
    }

    /// Why a plain `bring_back` cannot ask the other computer to end the move.
    pub(super) fn why_not_asked(&self, agent: &str, host: &str) -> String {
        let why = match self {
            NotTheirs::BeforeAnUpdate => "that move was started before AgentMux was updated here".to_string(),
            NotTheirs::AnotherLead(slug) => format!("that move was started through {slug}, which does not lead {agent} here any more"),
        };
        format!("{agent} was being moved to {host}, and {host} cannot be asked to end that move: {why}. Look there first: bring_back with force: true only if {agent} is not there.")
    }
}

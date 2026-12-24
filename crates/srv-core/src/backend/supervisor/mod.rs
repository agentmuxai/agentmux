// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The Swarm Supervisor: when a supervised agent ends a turn, a cheap judge
//! model reads its recent conversation and either sends it a continuation or
//! stops and tells the user why.
//!
//! - `policy`: the rules, pure: when a turn is judged, the limits, and what a
//!   verdict leads to.
//! - `judge`: the prompt and the one reader of its reply.
//! - `initiative`: an agent's lasting aims: what one is, who may change it, when a look or a reminder is due.
//! - `initiative_judge`: what the judge is asked about them.
//! - `runner`: who runs the judge, and on whose sign-in.
//! - `send_gate`: whether a continuation may go now, and how it reaches a controller that starts a turn per message.
//! - `message`: the continuation the agent receives.
//! - `stuck`: a turn that is running but going nowhere: the evidence, the ladder and what the look at it leads to.
//! - `task_facts`: what the Kanban says about the agent: the tasks it holds, and the default mode of a worker that holds one.
//! - `watcher`: listens for completed turns and carries a decision out.
//!
//! docs/specs/SPEC_SWARM_SUPERVISOR_2026_10_16.md.

pub mod caps;
pub mod control;
pub mod initiative;
pub mod initiative_judge;
pub mod judge;
pub mod judge_rules;
mod lead_note;
pub mod message;
pub mod pacing;
pub mod policy;
pub mod remote;
pub mod runner;
pub mod send_gate;
pub mod settings;
pub mod stuck;
pub mod task_facts;
pub mod watcher;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod followup_tests;

use serde::{Deserialize, Serialize};

use crate::backend::obj::{self, MetaMapType};

/// Block meta: the pane's mode, `"steady"` or `"drive"`; absent is Off.
pub const META_MODE: &str = "supervisor:mode";
/// Block meta: the run state and recent decisions (`SupervisorState`), written
/// by srv only, read by Swarm.
pub const META_STATE: &str = "supervisor:state";
/// Block meta: a summary of the agent's initiatives (how many, whether one has slipped), written by srv, read by Swarm.
pub const META_INITIATIVES: &str = "supervisor:aims";

/// How far the Supervisor keeps an agent going (spec §2).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "snake_case")]
pub enum SupervisorMode {
    #[default]
    Off,
    /// Continue an agent that stopped only to check in; stop on real questions.
    Steady,
    /// Also continue through open questions the agent can research and decide.
    Drive,
}

impl SupervisorMode {
    pub fn as_str(self) -> &'static str {
        match self {
            SupervisorMode::Off => "off",
            SupervisorMode::Steady => "steady",
            SupervisorMode::Drive => "drive",
        }
    }

    /// The mode a wire or meta value names; anything else is Off.
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "steady" => SupervisorMode::Steady,
            "drive" => SupervisorMode::Drive,
            _ => SupervisorMode::Off,
        }
    }

    pub fn from_meta(meta: &MetaMapType) -> Self {
        Self::parse(&obj::meta_get_string(meta, META_MODE, ""))
    }

    /// This mode's limits under the settings as they are now.
    pub fn limits(self) -> Limits {
        settings::SupervisorSettings::current().limits(self)
    }
}

/// When a run stops for the user (spec §3.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Continuations in a row since the user last spoke.
    pub continuations: u32,
    /// Time since the run's first continuation.
    pub run_ms: Option<u64>,
    /// Continued turns in a row with no tool use.
    pub no_progress: u32,
}

/// What the judge said about a turn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/", rename = "SupervisorVerdict")]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Continue,
    Done,
    NeedsUser,
    Blocked,
    Waiting,
}

impl Verdict {
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().replace([' ', '-'], "_").as_str() {
            "continue" => Some(Verdict::Continue),
            "done" => Some(Verdict::Done),
            "needs_user" | "needs_you" => Some(Verdict::NeedsUser),
            "blocked" => Some(Verdict::Blocked),
            "waiting" | "wait" => Some(Verdict::Waiting),
            _ => None,
        }
    }
}

/// Where a supervised pane stands, as Swarm shows it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "snake_case")]
pub enum SupervisorStatus {
    /// Supervising; nothing to say yet.
    #[default]
    Watching,
    /// Asking the judge about the turn that just ended.
    Judging,
    /// Background work is running; the turn it wakes is judged instead.
    Waiting,
    /// Sent a continuation.
    Continued,
    /// Stopped: the user is needed (`reason` says why).
    Paused,
    /// The judge found the work done.
    Done,
    /// The turn in flight is going nowhere (`stuck`); `reason` says how.
    Stuck,
}

/// What the Supervisor did after a turn, for the history.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "snake_case")]
pub enum SupervisorAction {
    Continued,
    Paused,
    Done,
    Waited,
    /// No verdict (the judge failed, timed out or answered out of format):
    /// nothing was sent, and the user got the ordinary "finished" notice.
    NoVerdict,
    /// The mode was set (a new run).
    ModeSet,
    /// The user's Stop ended the turn: nothing was judged or sent.
    Stopped,
    /// A turn in flight was flagged as stuck.
    Stuck,
    /// A stuck turn was cancelled, to be continued.
    Cancelled,
}

/// One decision, newest last in `SupervisorState::history`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct SupervisorDecision {
    #[ts(type = "number")]
    pub at_ms: u64,
    pub action: SupervisorAction,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub verdict: Option<Verdict>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    #[ts(optional, as = "Option<String>")]
    pub reason: String,
}

/// How many decisions the history keeps.
pub const HISTORY_MAX: usize = 10;

/// A supervised pane's run state, mirrored to block meta `supervisor:state`
/// after every decision (spec §3.6).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct SupervisorState {
    pub mode: SupervisorMode,
    pub status: SupervisorStatus,
    /// Why it stopped, or what it last decided, in a sentence.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    #[ts(optional, as = "Option<String>")]
    pub reason: String,
    /// Continuations in a row since the user last spoke.
    #[serde(default)]
    pub continuations: u32,
    /// The mode's continuation limit, for "3 of 15".
    #[serde(default)]
    pub limit: u32,
    /// When this run's first continuation was sent; 0 before one.
    #[serde(default)]
    #[ts(type = "number")]
    pub run_started_at_ms: u64,
    /// Continued turns in a row with no tool use.
    #[serde(default)]
    pub no_progress: u32,
    /// A fingerprint of the agent's last final message, to see it repeat.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    #[ts(optional, as = "Option<String>")]
    pub last_reply: String,
    #[serde(default)]
    #[ts(type = "number")]
    pub updated_at_ms: u64,
    #[serde(default)]
    pub history: Vec<SupervisorDecision>,
    /// Who judged the latest turn: the model and, for a Claude judge, whose sign-in. Empty when nothing judged it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    #[ts(optional, as = "Option<String>")]
    pub judge: String,
    /// The Connectors account of the sign-in that judged, or that would read the conversation when the switch keeps it from
    /// doing so. Its id alone: the screen names it, so the account's label is in nothing that leaves this computer.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    #[ts(optional, as = "Option<String>")]
    pub judge_account: String,
    /// When the pane is looked at next, if its agent stays quiet until then; 0 when no look is to come.
    #[serde(default, skip_serializing_if = "is_zero")]
    #[ts(optional = nullable, type = "number")]
    pub look_at_ms: u64,
    /// The ask the person was last alerted to and has not answered; the same ask again raises no new alert.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    #[ts(skip)]
    pub asked: String,
    // Nobody set the mode: the agent is a worker holding a Kanban task, which `supervisor:autoworkers` puts in Steady.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(optional, as = "Option<bool>")]
    pub auto: bool,
    /// Continuations sent in this run: each doubles the wait before the next (`pacing::backed_off`). Reset when a person
    /// or another agent starts a turn.
    #[serde(default)]
    #[ts(skip)]
    pub backoff: u32,
    /// Decisions recorded over the pane's life, never reset: the decision log writes the ones past what it has.
    #[serde(default)]
    #[ts(skip)]
    pub decisions: u64,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

impl SupervisorState {
    /// A fresh run in `mode`.
    pub fn new(mode: SupervisorMode, now_ms: u64) -> Self {
        SupervisorState { mode, limit: mode.limits().continuations, updated_at_ms: now_ms, ..Default::default() }
    }

    /// The state stored in `meta`, if any and readable.
    pub fn from_meta(meta: &MetaMapType) -> Option<Self> {
        serde_json::from_value(meta.get(META_STATE)?.clone()).ok()
    }

    /// Start a new run: the user spoke, or the mode changed. History is kept.
    pub fn reset_run(&mut self) {
        self.continuations = 0;
        self.run_started_at_ms = 0;
        self.no_progress = 0;
        self.backoff = 0;
        self.last_reply.clear();
        self.asked.clear();
    }

    pub fn record(&mut self, decision: SupervisorDecision) {
        self.decisions += 1;
        self.updated_at_ms = decision.at_ms;
        self.history.push(decision);
        if self.history.len() > HISTORY_MAX {
            let excess = self.history.len() - HISTORY_MAX;
            self.history.drain(..excess);
        }
    }
}

/// Whether the user stopped this pane's turn within the grace window
/// (`backend::user_stop`). The turn end it causes is never judged or
/// continued: the user's override wins (spec §3.4).
pub fn stopped_by_user(block_id: &str) -> bool {
    crate::backend::user_stop::stopped_recently(block_id)
}

/// Whether the user stopped the pane at or after `since_ms`: what a continuation
/// that waited checks, since the grace window is shorter than the wait.
pub fn stopped_since(block_id: &str, since_ms: u64) -> bool {
    crate::backend::user_stop::stopped_since(block_id, since_ms as i64)
}

/// Whether the Supervisor can work on this pane at all: an agent whose conversation srv can read, in Claude's stream or
/// in the shape of another harness's record (`ambient::digest_neutral`). A pane with no agent provider (a terminal)
/// publishes no turns and is not one. Who runs the judge is `runner`'s question, not the agent's harness's.
pub fn supports(meta: &MetaMapType) -> bool {
    let format = obj::meta_get_string(meta, "agentOutputFormat", "");
    match obj::meta_get_string(meta, "agentProvider", "").as_str() {
        "" => false,
        "claude" => crate::ambient::digest::reads_output_format(&format),
        _ => crate::ambient::digest_neutral::neutral_format(&format),
    }
}

/// Whether a pane is supervised now: a mode is set and the pane supports it.
/// The notification router skips its generic "finished" notice for these, as
/// the Supervisor sends its own (spec §3.7). Never while the master switch is
/// off: a stored mode is not read then.
pub fn is_supervised(meta: &MetaMapType) -> bool {
    settings::enabled() && SupervisorMode::from_meta(meta) != SupervisorMode::Off && supports(meta)
}

/// [`is_supervised`] for a pane read from the store: a worker holding a Kanban task is supervised too
/// (`supervisor:autoworkers`). Blocking reads.
pub fn is_supervised_in(mstore: &crate::backend::storage::store::Store, block: &obj::Block) -> bool {
    settings::enabled() && supports(&block.meta) && task_facts::mode_in_force(mstore, block).0 != SupervisorMode::Off
}

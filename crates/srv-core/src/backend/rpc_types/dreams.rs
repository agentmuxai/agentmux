// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The Dreams record as the Memory pane reads it: `agent:memory:dreams_list` and `agent:memory:dream_get`
//! (docs/specs/SPEC_DREAMS_BACKGROUND_MEMORY_ORGANIZING_2026_11_27.md §9, build step 1).
//!
//! The record is the person's: both commands are taken from the AgentMux window only, because an opened dream holds
//! quotes from the agent's sessions as evidence and the text of memory files.

use serde::{Deserialize, Serialize};

use crate::backend::storage::dreams::{Dream, DreamOp, OpCheck};

/// `agent:memory:dreams_list`: newest first. `memory_kind` (`personal` or `global`) and `agent_id` narrow the list;
/// `before_ms` and `before_id` are the last dream of the previous page (its `created_at_ms` and `id`), to continue it.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandDreamsListData {
    #[serde(default)]
    #[ts(optional)]
    pub memory_kind: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub agent_id: Option<String>,
    #[serde(default)]
    #[ts(optional, type = "number")]
    pub before_ms: Option<i64>,
    #[serde(default)]
    #[ts(optional)]
    pub before_id: Option<String>,
    #[serde(default)]
    #[ts(optional, type = "number")]
    pub limit: Option<u32>,
}

/// One dream, as the list and the opened dream show it. `read_set` and `caps_hit` are JSON the runner wrote.
#[derive(Debug, Clone, PartialEq, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct DreamView {
    pub id: String,
    pub memory_kind: String,
    pub agent_id: String,
    pub trigger_kind: String,
    pub state: String,
    pub hold_reason: String,
    pub error: String,
    pub model: String,
    pub account_id: String,
    pub requested_by: String,
    pub read_set: String,
    pub caps_hit: String,
    #[ts(type = "number")]
    pub input_tokens: i64,
    #[ts(type = "number")]
    pub output_tokens: i64,
    pub cost_usd: f64,
    pub cost_known: bool,
    #[ts(type = "number")]
    pub created_at_ms: i64,
    #[ts(type = "number | null")]
    pub started_at_ms: Option<i64>,
    #[ts(type = "number | null")]
    pub ended_at_ms: Option<i64>,
    #[ts(type = "number | null")]
    pub decided_at_ms: Option<i64>,
    pub decided_by: String,
}

impl From<Dream> for DreamView {
    fn from(d: Dream) -> Self {
        Self {
            id: d.id,
            memory_kind: d.memory_kind,
            agent_id: d.agent_id,
            trigger_kind: d.trigger_kind,
            state: d.state,
            hold_reason: d.hold_reason,
            error: d.error,
            model: d.model,
            account_id: d.account_id,
            requested_by: d.requested_by,
            read_set: d.read_set,
            caps_hit: d.caps_hit,
            input_tokens: d.input_tokens,
            output_tokens: d.output_tokens,
            cost_usd: d.cost_usd,
            cost_known: d.cost_known,
            created_at_ms: d.created_at_ms,
            started_at_ms: d.started_at_ms,
            ended_at_ms: d.ended_at_ms,
            decided_at_ms: d.decided_at_ms,
            decided_by: d.decided_by,
        }
    }
}

/// `agent:memory:history_layer`: an agent's history layer, read only. `topic` limits the entries to one topic's. The answer is
/// `AgentMoveAnswer`'s object: `{ agent: { id, name }, history_on, lessons_on, dreams_on, route_ready, topics: [...], entries: [...],
/// entries_total, passes: [...] }`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandHistoryLayerData {
    pub agent_id: String,
    #[serde(default)]
    #[ts(optional)]
    pub topic: Option<String>,
}

/// `agent:memory:history_undo_pass`: undo one pass of an agent's history as a whole (SPEC_DREAMS_V2 §5.7). Window only.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandHistoryUndoPassData {
    pub agent_id: String,
    pub pass_id: String,
}

/// What `agent:memory:history_undo_pass` changed.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct HistoryUndoPassResult {
    /// How many entry versions this pass wrote were marked undone.
    pub undone: usize,
}

/// `agent:memory:dreams_metrics`: the snapshots of the last `days` days (7, 30 or 90; anything else is 30). `refresh` takes them
/// again first. The answer is `AgentMoveAnswer`'s object: `{ today, days, taken_at_ms, agents: [{ id, name }], snapshots: [...] }`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandDreamsMetricsData {
    #[serde(default)]
    #[ts(optional, type = "number")]
    pub days: Option<u32>,
    #[serde(default)]
    #[ts(optional)]
    pub refresh: Option<bool>,
}

/// `agent:memory:pollination`: the offers between agents, newest first, at most `limit` (50 at most). The answer is
/// `AgentMoveAnswer`'s object: `{ offers: [{ id, source_agent, source_name, receiver_agent, receiver_name, source_note, kind,
/// intent, reason, text, state, outcome_reason, receipt, receiver_dream_id, receiver_op_id, pointer_dream_id, pointer_op_id,
/// created_at_ms, decided_at_ms, expires_at_ms }] }`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandPollinationData {
    #[serde(default)]
    #[ts(optional, type = "number")]
    pub limit: Option<u32>,
}

/// `agent:memory:dream_groups`: the dream groups, in the order that ranks them. The answer is `AgentMoveAnswer`'s object:
/// `{ groups: [{ id, name, selector, mode, order, proposers, checkers, preview }], never, error, draft }`; `preview` is the
/// selector's answer (`count`, `agents`, `excluded`) plus `dreams_here`, the agents that dream under the group. With `draft`
/// (a `dreams:groups` value not yet saved) it answers for that, so a panel previews an edit; a draft that cannot be read gives
/// `error` and no groups.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandDreamGroupsData {
    #[serde(default)]
    #[ts(optional, type = "any")]
    pub draft: Option<serde_json::Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct DreamsListResult {
    pub dreams: Vec<DreamView>,
    /// A second model can check a pass: the mode a person has not chosen means "apply on their own" when this is true, and
    /// "wait for me" when it is false.
    pub second_model: bool,
}

/// `agent:memory:dream_get`: one dream with its proposed operations.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandDreamGetData {
    pub id: String,
}

/// One proposed operation of a dream: what it does to which file, with the text it started from and the text it
/// proposes (the pane draws the diff). `evidence` and `flags` are JSON.
#[derive(Debug, Clone, PartialEq, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct DreamOpView {
    pub id: String,
    #[ts(type = "number")]
    pub seq: i64,
    pub op: String,
    pub filename: String,
    pub merged_from: String,
    pub base_hash: String,
    pub base_text: String,
    pub new_text: String,
    pub reason: String,
    pub evidence: String,
    pub flags: String,
    pub applied_version_id: String,
    /// What the checks decided: `approved`, `refused`, `unchecked`, or empty for a dream no check read (v1's).
    pub check: String,
    /// What refused it, when refused: `flag`, `checker` or `rule`.
    pub check_by: String,
    pub check_why: String,
    /// The checker's own list of problems with this operation, JSON `[{"kind","quote","checked","note"}]`.
    pub check_problems: String,
    /// The model that read the operation, empty when none did.
    pub checker_model: String,
    /// The operation was applied and has been undone since.
    pub undone: bool,
}

impl DreamOpView {
    /// The operation with what the checks decided about it and whether it was undone since.
    pub fn with_decision(mut self, check: Option<&OpCheck>, undone: bool) -> Self {
        // A line srv wrote itself was not checked: it shows no verdict.
        if let Some(c) = check.filter(|c| !c.srv_wrote()) {
            self.check = c.outcome.clone();
            self.check_by = c.by.clone();
            self.check_why = c.why.clone();
            self.check_problems = c.problems.clone();
            self.checker_model = c.checker_model.clone();
        }
        self.undone = undone;
        self
    }
}

impl From<DreamOp> for DreamOpView {
    fn from(o: DreamOp) -> Self {
        Self {
            id: o.id,
            seq: o.seq,
            op: o.op,
            filename: o.filename,
            merged_from: o.merged_from,
            base_hash: o.base_hash,
            base_text: o.base_text,
            new_text: o.new_text,
            reason: o.reason,
            evidence: o.evidence,
            flags: o.flags,
            applied_version_id: o.applied_version_id,
            check: String::new(),
            check_by: String::new(),
            check_why: String::new(),
            check_problems: "[]".to_string(),
            checker_model: String::new(),
            undone: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct DreamGetResult {
    pub dream: DreamView,
    pub ops: Vec<DreamOpView>,
}

/// `agent:memory:dream_apply`, `agent:memory:dream_reject` and `agent:memory:dream_revert`: what the person decides
/// about a dream in the Memory pane (SPEC_DREAMS_BACKGROUND_MEMORY_ORGANIZING_2026_11_27.md §9, build step 3).
#[derive(Debug, Clone, Default, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandDreamApplyData {
    pub id: String,
    /// With an operation's id: apply that one operation although a check refused it (recorded as the person).
    #[serde(default)]
    #[ts(optional)]
    pub op_id: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandDreamRejectData {
    pub id: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandDreamRevertData {
    pub id: String,
    /// With an operation's id: undo only that operation.
    #[serde(default)]
    #[ts(optional)]
    pub op_id: Option<String>,
    /// With `op_id`: write the operation's earlier text as the newest version although the file was edited since.
    #[serde(default)]
    #[ts(optional)]
    pub restore: Option<bool>,
}

/// How a decision ended. `stale` names the files that are not as the plan needs them (changed since the pass read
/// them, or since the dream wrote them): when it is not empty nothing was changed and `state` is the dream's state as
/// it was. Otherwise the dream is now in `state` after `steps` file writes or removals (0 for a reject).
#[derive(Debug, Clone, PartialEq, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct DreamDecisionResult {
    pub state: String,
    #[ts(type = "number")]
    pub steps: u32,
    pub stale: Vec<String>,
    pub restore_plan: Vec<DreamRestoreFile>,
}

/// One file a restore would change: what it holds now and what the restore would write. `current` is null for a file that is
/// not there, `restored` for one the restore removes.
#[derive(Debug, Clone, PartialEq, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct DreamRestoreFile {
    pub file: String,
    pub current: Option<String>,
    pub restored: Option<String>,
}

/// `agent:memory:dream_now`: queue a dream of one agent's personal memory, which the loop runs at its next round when
/// Dreams are on and nothing holds it back. The answer is the new dream's id.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandDreamNowData {
    pub agent_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct DreamNowResult {
    pub id: String,
}

/// `agent:memory:dream_all_plan`: what "All agents" would do now, and how far the last one got.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandDreamAllPlanData {}

/// `agent:memory:dream_all`: queue a pass for every agent the plan covers.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandDreamAllData {}

/// `agent:memory:dream_all_stop`: stop the passes of the last "All agents" that have not started.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandDreamAllStopData {}

/// Why "All agents" leaves an agent out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "lowercase")]
pub enum DreamLeftOutReason {
    Unchanged,
    Empty,
    Waiting,
    Open,
    Never,
}

/// How many agents are left out for one reason.
#[derive(Debug, Clone, PartialEq, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct DreamLeftOut {
    pub reason: DreamLeftOutReason,
    pub count: u32,
}

/// The passes of the last "All agents": `open` are queued or running, `queued` of them have not started (those
/// `waiting_for_assistant` among them), `waiting_for_limit` are queued until a day's limit frees, `ready` wait for the
/// person, `stopped` were ended by Stop and `left_at_limit` by a money or pass limit.
#[derive(Debug, Clone, Default, PartialEq, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct DreamBatch {
    pub total: u32,
    pub open: u32,
    pub queued: u32,
    pub waiting_for_assistant: u32,
    pub waiting_for_limit: u32,
    pub ready: u32,
    pub stopped: u32,
    pub left_at_limit: u32,
}

/// What "All agents" would do now. `likely_reach` is how many of them today's limits are likely to reach, when that is
/// fewer than all. `no_assistant` counts those only an assistant may run, with none available. `assistant_takes` says a
/// connected assistant is offered every one of the passes first, and `assistant_passes_max` is the cap the person set on its
/// passes, `null` for none. `paid_proposals` says a paid model may propose a pass, not only check one. `max_cost_usd` is about
/// the most the paid calls can cost, `null` when none is paid.
#[derive(Debug, Clone, PartialEq, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct DreamAllPlan {
    pub will_dream: u32,
    pub left_out: Vec<DreamLeftOut>,
    pub likely_reach: Option<u32>,
    pub no_assistant: u32,
    pub assistant_takes: bool,
    pub assistant_passes_left: Option<u32>,
    pub assistant_passes_max: Option<u32>,
    pub paid_proposals: bool,
    pub max_cost_usd: Option<f64>,
    pub dreams_on: bool,
    pub batch: Option<DreamBatch>,
}

/// How many passes were queued, or ended by Stop.
#[derive(Debug, Clone, PartialEq, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct DreamAllResult {
    pub count: u32,
}

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What the Supervisor writes to its decision log (`storage::supervisor_log`): every decision, the continuations it did not
//! send after all, and what followed the ones it did (`SPEC_SWARM_SUPERVISOR_REFINED_2026_12_22.md` D1).

use crate::backend::blockcontroller::health::TriggerKind;
use crate::backend::obj::{self, Block};
use crate::backend::storage::supervisor_log::SupervisorLogRow;

use super::super::{task_facts, SupervisorAction, SupervisorDecision, SupervisorState, Verdict};
use super::Supervisor;

/// What the last judgement of a pane was run on and used, kept for the decision log.
#[derive(Clone, Debug, Default)]
pub(super) struct JudgeNote {
    pub runner: String,
    pub model: String,
    pub next: String,
    pub tokens_in: u64,
    pub tokens_out: u64,
    /// Whose sign-in ran a CLI judge (`JudgeTarget::account`), and how long the judgement took, for the srv log.
    pub account: String,
    /// That sign-in's Connectors account (`JudgeTarget::account_id`).
    pub account_id: String,
    pub ms: u64,
}

/// The pane's latest completed turn: its number and what started it.
#[derive(Clone, Debug, Default)]
pub(super) struct LastTurn {
    pub id: u64,
    pub started_by: String,
}

impl LastTurn {
    pub fn new(id: u64, trigger: Option<TriggerKind>) -> Self {
        let started_by = trigger.and_then(|t| serde_json::to_value(t).ok()).and_then(|v| v.as_str().map(str::to_string));
        LastTurn { id, started_by: started_by.unwrap_or_default() }
    }
}

/// A decision's outcome as the decision log words it.
fn outcome_of(action: SupervisorAction) -> &'static str {
    match action {
        SupervisorAction::Continued => "sent",
        SupervisorAction::Paused => "blocked",
        SupervisorAction::Done => "done",
        SupervisorAction::Waited => "waited",
        SupervisorAction::NoVerdict => "no_verdict",
        SupervisorAction::ModeSet => "mode_set",
        SupervisorAction::Stopped => "stopped",
        SupervisorAction::Stuck => "stuck",
        SupervisorAction::Cancelled => "cancelled",
    }
}

fn verdict_word(v: Verdict) -> &'static str {
    match v {
        Verdict::Continue => "continue",
        Verdict::Done => "done",
        Verdict::NeedsUser => "needs_user",
        Verdict::Blocked => "blocked",
        Verdict::Waiting => "waiting",
    }
}

/// The log's account: what Connectors calls it, beside whose sign-in it was. With no name, whose sign-in alone.
fn account_for_log(label: Option<String>, account: &str) -> String {
    match label {
        Some(label) if !account.is_empty() => format!("{label} ({})", super::super::runner::sign_in_of(account)),
        _ => account.to_string(),
    }
}

/// Tools that only report or talk: a turn of nothing else did no work on what it was continued for.
const NOT_WORK: &[&str] = &["Presence", "Tasks", "Message", "SendMessage", "TodoWrite", "TaskCreate", "TaskUpdate", "TaskList", "TaskGet", "ToolSearch"];

/// The tool calls of the newest turn in `digest` that were work, not status, board or messages.
pub(super) fn work_calls(digest: &str) -> i64 {
    let from = digest.rfind("\n[user] ").map(|i| i + 1).unwrap_or(0);
    digest[from..]
        .lines()
        .filter_map(|line| line.strip_prefix("[tool] "))
        .filter(|call| {
            let name = call.split_whitespace().next().unwrap_or("");
            // `mcp__agentmux__Tasks`, `agentmux.Tasks` and `Tasks` are the same tool.
            let name = name.rsplit(['_', '.', '/', ':']).next().unwrap_or(name);
            !NOT_WORK.contains(&name)
        })
        .count() as i64
}

impl Supervisor {
    /// Write the decisions `state` has recorded since the last save to the durable decision log, each once.
    pub(super) fn log_decision(&self, block_id: &str, state: &SupervisorState) {
        let new = {
            let mut logged = self.logged.lock().unwrap_or_else(|e| e.into_inner());
            let seen = logged.entry(block_id.to_string()).or_insert(state.decisions);
            let new = state.decisions.saturating_sub(*seen) as usize;
            *seen = state.decisions;
            new.min(state.history.len())
        };
        let Some(block) = self.block(block_id) else { return };
        for d in &state.history[state.history.len() - new..] {
            self.log_one(block_id, &block, state, d);
        }
    }

    fn log_one(&self, block_id: &str, block: &Block, state: &SupervisorState, d: &SupervisorDecision) {
        let judged = d.verdict.is_some() || d.action == SupervisorAction::NoVerdict;
        // A continue that left the pane waiting was held back at the tripwire.
        let held = d.verdict == Some(Verdict::Continue) && d.action == SupervisorAction::Waited;
        let outcome = if held {
            "held"
        } else if d.reason.starts_with(super::super::runner::NOT_JUDGED) {
            "not_judged"
        } else {
            outcome_of(d.action)
        };
        let row = self.row(block_id, block, state, d, judged, outcome);
        self.write_row(block_id, row, judged);
    }

    /// A continuation that was decided and then not sent: a row of its own, which the pane's history has no entry for.
    pub(super) fn log_not_sent(&self, block_id: &str, state: &SupervisorState, verdict: Option<Verdict>) {
        let Some(block) = self.block(block_id) else { return };
        let d = SupervisorDecision {
            at_ms: agentmux_common::time::now_ms_u64(),
            action: SupervisorAction::Waited,
            verdict,
            reason: state.reason.clone(),
        };
        let row = self.row(block_id, &block, state, &d, verdict.is_some(), "not_sent");
        self.write_row(block_id, row, verdict.is_some());
    }

    pub(super) fn row(&self, block_id: &str, block: &Block, state: &SupervisorState, d: &SupervisorDecision, judged: bool, outcome: &str) -> SupervisorLogRow {
        let note = if judged {
            self.judged_by.lock().unwrap_or_else(|e| e.into_inner()).get(block_id).cloned().unwrap_or_default()
        } else {
            JudgeNote::default()
        };
        let turn = if d.action == SupervisorAction::ModeSet {
            LastTurn::default()
        } else {
            self.last_turn.lock().unwrap_or_else(|e| e.into_inner()).get(block_id).cloned().unwrap_or_default()
        };
        SupervisorLogRow {
            id: 0,
            at_ms: d.at_ms as i64,
            agent_id: obj::meta_get_string(&block.meta, "agentId", ""),
            block_id: block_id.to_string(),
            turn_id: turn.id as i64,
            mode: state.mode.as_str().to_string(),
            outcome: outcome.to_string(),
            verdict: d.verdict.map(|v| verdict_word(v).to_string()).unwrap_or_default(),
            reason: d.reason.clone(),
            next_step: note.next,
            runner: note.runner,
            model: note.model,
            tokens_in: note.tokens_in as i64,
            tokens_out: note.tokens_out as i64,
            account: note.account,
            started_by: turn.started_by,
            held_task: Some(!task_facts::held_tasks(block).is_empty()),
            followed: None,
        }
    }

    /// One line a decision, so a read of the log answers "is the Supervisor working" without the database.
    pub(super) fn write_row(&self, block_id: &str, mut row: SupervisorLogRow, judged: bool) {
        let (ms, account_id) = if judged {
            self.judged_by.lock().unwrap_or_else(|e| e.into_inner()).get(block_id).map_or_else(Default::default, |n| (n.ms, n.account_id.clone()))
        } else {
            (0, String::new())
        };
        tracing::info!(
            target: "supervisor",
            agent = %row.agent_id,
            outcome = %row.outcome,
            verdict = %row.verdict,
            reason = %row.reason,
            runner = %row.runner,
            model = %row.model,
            account = %row.account,
            ms,
            "supervisor: decided"
        );
        // The account's name is for the database on this computer alone, not for a log someone may send on.
        row.account = account_for_log(super::super::runner::account_name(&account_id), &row.account);
        if let Err(e) = self.mstore.supervisor_log_add(&row) {
            tracing::warn!(block_id = %block_id, error = %e, "supervisor: could not write its decision log");
        }
    }

    /// The turn a continuation started has ended: record how much work it did, on the row that says it was sent.
    pub(super) fn note_followed(&self, block_id: &str, digest: &str) {
        if let Err(e) = self.mstore.supervisor_log_followed(block_id, work_calls(digest)) {
            tracing::warn!(block_id = %block_id, error = %e, "supervisor: could not record what followed a continuation");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_work_counts_after_a_continuation() {
        let digest = "[tool] Bash\n[user] continue\n[tool] mcp__agentmux__Tasks\n[tool] Edit\n[tool] agentmux.Presence\n[tool] Bash\n[assistant] done";
        assert_eq!(work_calls(digest), 2);
        assert_eq!(work_calls("[user] go on\n[tool] mcp__agentmux__Message\n[assistant] waiting"), 0);
    }

    #[test]
    fn the_log_names_the_account_beside_whose_sign_in_it_was() {
        let label = || Some("a@example.invalid".to_string());
        assert_eq!(account_for_log(label(), "loap-3"), "a@example.invalid (loap-3's sign-in)");
        assert_eq!(account_for_log(label(), crate::backend::supervisor::runner::OWN_SIGN_IN), "a@example.invalid (its own sign-in)");
        assert_eq!(account_for_log(None, "loap-3"), "loap-3");
        assert_eq!(account_for_log(label(), ""), "", "no account judged");
    }

    #[test]
    fn a_turn_is_logged_with_what_started_it() {
        assert_eq!(LastTurn::new(3, Some(TriggerKind::Agent)).started_by, "agent");
        assert_eq!(LastTurn::new(3, None).started_by, "");
    }
}

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What the trust ladder says about the models of a walked pass (SPEC_DREAMS_ANY_RUNNER §6): which proposer models may apply on
//! their own, which checker models passed the lab, and what a finished pass adds to a proposer's record. The rules are
//! `memory::dream_trust`; the counts are kept by `storage::dream_trust_rows`.

use super::dream_run::BEDROCK_PROPOSER;
use super::dream_walk::Ctx;
use crate::backend::memory::dream_model::DEFAULT_MODEL;
use crate::backend::memory::dream_runners::{Kind, RunnerConfig};
use crate::backend::memory::dream_trust::{Bar, Event, Trust};
use crate::backend::storage::dream_runs::{kind as run_kind, outcome as run_outcome, role as run_role};
use crate::backend::storage::dreams::{verdict, OpCheck};
use crate::backend::storage::store::Store;

/// The checker model the five-proposal lab measured: it counts as having passed until a result says otherwise.
const MEASURED_CHECKER: &str = super::dream_run::BEDROCK_CHECKER;

/// The key a model's trust is kept under: (`harness` or `route`, the harness or route, the model).
pub(crate) type Key = (&'static str, String, String);

pub(crate) fn key_of(cfg: &RunnerConfig) -> Key {
    match cfg.kind {
        Kind::Harness => ("harness", cfg.harness.clone(), cfg.model.trim().to_string()),
        Kind::Route => ("route", cfg.route.clone(), cfg.model.trim().to_string()),
        Kind::Assistant => ("assistant", cfg.connection.clone(), cfg.model.trim().to_string()),
    }
}

/// A model through a route may name a regional profile of the same model (`global.` before the id).
fn bare(model: &str) -> &str {
    model.trim().strip_prefix("global.").unwrap_or(model.trim())
}

/// The state a model starts in when it has no row: the two models the lab measured start trusted, every other one new.
fn shipped((kind, runner, model): (&str, &str, &str)) -> Trust {
    let measured = (kind == "harness" && runner == "claude" && model == DEFAULT_MODEL) || (kind == "route" && runner == "bedrock" && bare(model) == BEDROCK_PROPOSER);
    if measured {
        Trust::trusted()
    } else {
        Trust::new()
    }
}

/// A proposer model's trust as kept, or its shipped starting state.
pub(crate) fn trust_of(store: &Store, key: &Key) -> Trust {
    let (kind, runner, model) = (key.0, key.1.as_str(), key.2.as_str());
    match store.dream_trust_get(kind, runner, model) {
        Ok(Some(row)) => row.trust,
        Ok(None) => shipped((kind, runner, model)),
        // A row that cannot be read is no reason to trust a model: it waits for a person.
        Err(e) => {
            tracing::warn!("dream trust: {kind} {runner} {model}: {e}");
            Trust::new()
        }
    }
}

/// Whether a checker model passed the five-proposal lab: the kept result, else whether it is the model the lab measured.
pub(crate) fn checker_lab(store: &Store, route: &str, model: &str) -> bool {
    match store.dream_checker_lab_get(route, model) {
        Ok(Some(passed)) => passed,
        Ok(None) => route == "bedrock" && bare(model) == MEASURED_CHECKER,
        Err(e) => {
            tracing::warn!("dream trust: checker lab {route} {model}: {e}");
            false
        }
    }
}

/// Whether the checker (or a rule after it) ruled on an operation. An operation left unchecked, one the proposer flagged itself, and one
/// refused because the check could not be read say nothing about the proposer.
fn ruled_on(c: &OpCheck) -> bool {
    match c.outcome.as_str() {
        verdict::APPROVED => !c.srv_wrote(),
        // A rule's refusal of a line srv wrote itself carries no checker's model, and is not the proposer's doing.
        verdict::REFUSED => (c.by == verdict::BY_RULE && !c.checker_model.is_empty()) || (c.by == verdict::BY_CHECKER && !c.why.starts_with(verdict::CHECK_FAILED)),
        _ => false,
    }
}

/// Whether nothing of the proposer's is among the applied operations asked about (all of the pass's, or the one of `op_id`):
/// none was applied, or srv wrote every one itself. Undoing that says nothing of the proposer.
pub(crate) fn only_srv_wrote(store: &Store, dream_id: &str, op_id: Option<&str>) -> bool {
    let checks = store.dream_checks(dream_id).unwrap_or_default();
    let ops = store.dream_ops(dream_id).unwrap_or_default();
    // What was refused or never applied changed no memory, so a revert takes nothing of it back. Every applied one carries
    // srv's own approval: one with no row (no second check ran) is the model's.
    let mut applied = ops.iter().filter(|o| !o.applied_version_id.is_empty() && op_id.is_none_or(|id| o.id == id));
    applied.all(|o| checks.iter().any(|c| c.op_id == o.id && c.srv_wrote()))
}

/// What the checks of a finished pass say of the model that proposed it: `None` when the checker ruled on no operation (an outage or
/// an unreadable verdict is not a disagreement, so it counts for nothing).
pub(crate) fn event_of(store: &Store, dream_id: &str) -> Option<Event> {
    let checks = store.dream_checks(dream_id).ok()?;
    let ruled: Vec<&OpCheck> = checks.iter().filter(|c| ruled_on(c)).collect();
    if ruled.is_empty() {
        return None;
    }
    let agreed = ruled.iter().filter(|c| c.outcome == verdict::APPROVED).count();
    // An operation the checker agreed that a rule then refused (an index entry removed, a file emptied).
    let refused = ruled.iter().filter(|c| c.outcome == verdict::REFUSED && c.by == verdict::BY_RULE).count();
    let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
    Some(Event::Pass { ops: count(ruled.len()), agreed: count(agreed), refused: count(refused) })
}

/// Move one model's trust on an event, keeping the result; a failure is logged and never stops the pass or the revert that caused it.
fn apply_event(state: &super::AppState, (kind, runner, model): (&str, &str, &str), event: Event, test_ok: bool, now_ms: i64) {
    let model = model.trim();
    let changed = state.id_store.dream_trust_update((kind, runner, model), shipped((kind, runner, model)), now_ms, |t| t.apply(event, test_ok, &Bar::default()));
    if let Err(e) = changed {
        tracing::warn!("dream trust: {kind} {runner} {model}: {e}");
    }
}

/// Add a finished walked pass to the record of the proposer model that answered, when it was checked.
pub(crate) fn record_pass(state: &super::AppState, ctx: &Ctx, now_ms: i64) {
    let (Some(cfg), Some(event)) = (ctx.answered_config(), event_of(&state.id_store, &ctx.dream_id())) else { return };
    let key = key_of(&cfg);
    // A route model needs no runner test; a harness runner's test is not kept yet, so a harness model is not trusted by passes alone,
    // and an assistant never earns autonomy from passes: what it is shown goes to a vendor, so the person reviews what it proposes.
    apply_event(state, (key.0, key.1.as_str(), key.2.as_str()), event, cfg.kind == Kind::Route, now_ms);
}

/// A person reverted a pass (or one operation of it): the proposer model that answered it is demoted, so it asks for review again
/// until it earns autonomy back. A pass with no answering proposer on record (nothing to blame) changes nothing.
pub(crate) fn record_revert(state: &super::AppState, dream_id: &str, now_ms: i64) {
    if only_srv_wrote(&state.id_store, dream_id, None) {
        return;
    }
    let runs = match state.id_store.dream_runs_of(dream_id) {
        Ok(runs) => runs,
        Err(e) => {
            tracing::warn!(dream = %dream_id, "dream trust: a revert could not read the pass's runs: {e}");
            return;
        }
    };
    let Some(run) = runs.iter().rev().find(|r| r.role == run_role::PROPOSER && r.outcome == run_outcome::OK) else { return };
    // The same three kinds as `key_of`: an assistant is kept under its connection, which its row carries as the account.
    let (kind, runner) = match run.kind.as_str() {
        k if k == run_kind::HARNESS => ("harness", run.harness.as_str()),
        k if k == run_kind::ASSISTANT => ("assistant", run.account_stable_id.as_str()),
        _ => ("route", run.route.as_str()),
    };
    // The trust table is keyed by the model the runner was configured to call, as `record_pass` credited it, never by what the
    // provider reported. A row made before that was kept falls back to the reported model.
    let model = if run.asked_model.trim().is_empty() { run.model.as_str() } else { run.asked_model.as_str() };
    // An assistant row written before rows named their connection has none: there is no key to demote.
    if runner.is_empty() || model.trim().is_empty() {
        return;
    }
    apply_event(state, (kind, runner, model), Event::Reverted, kind == "route", now_ms);
}

#[cfg(test)]
#[path = "tests/dream_trust_wire_tests.rs"]
mod tests;

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The record of each runner attempt of a pass (`db_dream_runs`, SPEC_DREAMS_ANY_RUNNER §4.1): what ran, on whose
//! credential, what it cost and how it ended. A credential is named by its kind and a label or id, never by a value.

use std::collections::HashMap;

use serde_json::Value;

use super::dream_run::Via;
use crate::backend::memory::dream_runner::{CallFailed, ModelAnswer};
use crate::backend::storage::dream_runs::{credential, kind, outcome, role, DreamRun};
use crate::backend::storage::dreams::verdict as check_verdict;
use crate::backend::storage::store::Store;
use crate::server::model_oneshot::family_of;
use agentmux_srv_core::privacy::{privacy_of, Subject};

/// The longest failure reason a row keeps.
const REASON_CHARS: usize = 300;

/// What ran an attempt, as configured when it ran.
#[derive(Debug, Clone)]
pub(crate) struct Runner {
    role: &'static str,
    runner_id: &'static str,
    kind: &'static str,
    harness: &'static str,
    route: &'static str,
    model: String,
    maker: String,
    credential_kind: &'static str,
    privacy_level: &'static str,
}

/// The proposer of a pass today: the Claude CLI on the dreamed agent's own account, or the private cloud route on its key.
pub(crate) fn proposer(settings: &HashMap<String, Value>, via: Via, model: &str) -> Runner {
    match via {
        Via::Cli => Runner {
            role: role::PROPOSER,
            runner_id: "claude-own",
            kind: kind::HARNESS,
            harness: "claude",
            route: "",
            model: model.to_string(),
            maker: "anthropic".to_string(),
            credential_kind: credential::OWN,
            privacy_level: privacy_of(settings, Subject::Provider("claude")).as_str(),
        },
        Via::Bedrock => route_runner(settings, role::PROPOSER, "bedrock-route", model),
    }
}

/// The second model of a pass today: a model on the private cloud route.
pub(crate) fn checker(settings: &HashMap<String, Value>, model: &str) -> Runner {
    route_runner(settings, role::CHECKER, "bedrock-check", model)
}

fn route_runner(settings: &HashMap<String, Value>, role: &'static str, runner_id: &'static str, model: &str) -> Runner {
    Runner {
        role,
        runner_id,
        kind: kind::ROUTE,
        harness: "",
        route: "bedrock",
        model: model.to_string(),
        maker: family_of("bedrock", model).unwrap_or_default().to_string(),
        // The route's own key: no entry is named, and none is chosen yet.
        credential_kind: credential::VAULT,
        privacy_level: privacy_of(settings, Subject::Route("bedrock")).as_str(),
    }
}

/// Keep the row of one attempt. A store failure is logged: the record never stops a pass.
pub(crate) fn record(store: &Store, dream_id: &str, attempt: u32, runner: &Runner, started_ms: i64, ended_ms: i64, result: &Result<ModelAnswer, CallFailed>) {
    let (state, reason, used) = match result {
        Ok(answer) => (outcome::OK, String::new(), Some(answer)),
        Err(e) if e.skip => (outcome::SKIPPED, e.reason.clone(), e.spent.as_ref()),
        Err(e) => (outcome::FAILED, e.reason.clone(), e.spent.as_ref()),
    };
    let row = DreamRun {
        id: uuid::Uuid::new_v4().to_string(),
        dream_id: dream_id.to_string(),
        attempt,
        role: runner.role.to_string(),
        runner_id: runner.runner_id.to_string(),
        kind: runner.kind.to_string(),
        harness: runner.harness.to_string(),
        route: runner.route.to_string(),
        model: used.map(|a| a.model.clone()).filter(|m| !m.is_empty()).unwrap_or_else(|| runner.model.clone()),
        maker: runner.maker.clone(),
        credential_kind: runner.credential_kind.to_string(),
        account_stable_id: used.map(|a| a.account_id.clone()).unwrap_or_default(),
        vault_label: String::new(),
        privacy_level: runner.privacy_level.to_string(),
        outcome: state.to_string(),
        reason: reason.chars().take(REASON_CHARS).collect(),
        input_tokens: used.map_or(0, |a| a.input_tokens),
        output_tokens: used.map_or(0, |a| a.output_tokens),
        cost_usd: used.and_then(|a| a.cost_usd).unwrap_or(0.0),
        cost_known: used.is_some_and(|a| a.cost_usd.is_some()),
        quota_before_pct: None,
        quota_after_pct: None,
        started_at_ms: started_ms,
        ended_at_ms: ended_ms.max(started_ms),
        verdict: String::new(),
    };
    if let Err(e) = store.dream_run_insert(&row) {
        tracing::warn!(dream = %dream_id, "dream run record: {e}");
    }
}

/// Set the counts of operations the checker agreed, refused and left unchecked on the pass's checker runs.
pub(crate) fn set_checker_verdict(store: &Store, dream_id: &str) {
    let checks = match store.dream_checks(dream_id) {
        Ok(checks) => checks,
        Err(e) => return tracing::warn!(dream = %dream_id, "dream run record: {e}"),
    };
    let count = |v: &str| checks.iter().filter(|c| c.outcome == v).count();
    let json = serde_json::json!({
        "agreed": count(check_verdict::APPROVED),
        "refused": count(check_verdict::REFUSED),
        "unchecked": count(check_verdict::UNCHECKED),
    });
    if let Err(e) = store.dream_runs_set_verdict(dream_id, &json.to_string()) {
        tracing::warn!(dream = %dream_id, "dream run record: {e}");
    }
}

#[cfg(test)]
#[path = "tests/dream_run_record_tests.rs"]
mod tests;

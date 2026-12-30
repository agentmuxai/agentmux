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
    runner_id: String,
    kind: &'static str,
    harness: &'static str,
    route: String,
    model: String,
    maker: String,
    credential_kind: &'static str,
    /// The label of the Vault entry the key came from: empty for the route's own key. Never a value.
    vault_label: String,
    privacy_level: &'static str,
    /// An assistant runner: the connection's id, kept on every attempt (an answered one also reports it). Empty for the others.
    account_id: String,
}

/// The proposer of a pass today: the Claude CLI on the dreamed agent's own account, or the private cloud route on its key.
pub(crate) fn proposer(settings: &HashMap<String, Value>, via: Via, model: &str) -> Runner {
    match via {
        Via::Cli => Runner {
            role: role::PROPOSER,
            runner_id: "claude-own".to_string(),
            kind: kind::HARNESS,
            harness: "claude",
            route: String::new(),
            model: model.to_string(),
            maker: "anthropic".to_string(),
            credential_kind: credential::OWN,
            vault_label: String::new(),
            privacy_level: privacy_of(settings, Subject::Provider("claude")).as_str(),
            account_id: String::new(),
        },
        Via::Bedrock => route_runner(settings, &RouteRunner { role: role::PROPOSER, id: "bedrock-route", route: "bedrock", model, key_label: None }),
    }
}

/// The second model of a pass today: a model on the private cloud route.
pub(crate) fn checker(settings: &HashMap<String, Value>, model: &str) -> Runner {
    route_runner(settings, &RouteRunner { role: role::CHECKER, id: "bedrock-check", route: "bedrock", model, key_label: None })
}

/// A runner that asks a model of any catalog route, on the route's own key or a named Vault entry's.
pub(crate) struct RouteRunner<'a> {
    pub role: &'static str,
    pub id: &'a str,
    pub route: &'a str,
    pub model: &'a str,
    pub key_label: Option<&'a str>,
}

pub(crate) fn route_runner(settings: &HashMap<String, Value>, r: &RouteRunner<'_>) -> Runner {
    Runner {
        role: r.role,
        runner_id: r.id.to_string(),
        kind: kind::ROUTE,
        harness: "",
        route: r.route.to_string(),
        model: r.model.to_string(),
        maker: family_of(r.route, r.model).unwrap_or_default().to_string(),
        credential_kind: credential::VAULT,
        vault_label: r.key_label.unwrap_or_default().to_string(),
        privacy_level: privacy_of(settings, Subject::Route(r.route)).as_str(),
        account_id: String::new(),
    }
}

/// A harness runner of a group: the harness's own CLI on a login, named by what the group says.
pub(crate) fn harness_runner(settings: &HashMap<String, Value>, role: &'static str, id: &str, harness: &str, model: &str, credential_kind: &'static str) -> Runner {
    Runner {
        role,
        runner_id: id.to_string(),
        kind: kind::HARNESS,
        // The harness id is kept as a name, never a path; one the table does not know is kept as "other".
        harness: ["claude", "muse"].into_iter().find(|h| *h == harness).unwrap_or("other"),
        route: String::new(),
        model: model.to_string(),
        maker: super::dream_walk::harness_maker(harness).to_string(),
        credential_kind,
        vault_label: String::new(),
        privacy_level: privacy_of(settings, Subject::Provider(harness)).as_str(),
        account_id: String::new(),
    }
}

/// An assistant runner of a group: an outside assistant the person connected, which is Claude (the only vendor that takes passes).
pub(crate) fn assistant_runner(settings: &HashMap<String, Value>, role: &'static str, id: &str, connection: &str, model: &str) -> Runner {
    Runner {
        role,
        runner_id: id.to_string(),
        kind: kind::ASSISTANT,
        harness: "",
        route: String::new(),
        model: model.to_string(),
        maker: super::dream_walk::harness_maker("claude").to_string(),
        credential_kind: credential::ACCOUNT,
        vault_label: String::new(),
        privacy_level: privacy_of(settings, Subject::Provider("claude")).as_str(),
        account_id: connection.to_string(),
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
        runner_id: runner.runner_id.clone(),
        kind: runner.kind.to_string(),
        harness: runner.harness.to_string(),
        route: runner.route.clone(),
        model: used.map(|a| a.model.clone()).filter(|m| !m.is_empty()).unwrap_or_else(|| runner.model.clone()),
        asked_model: runner.model.clone(),
        maker: runner.maker.clone(),
        credential_kind: runner.credential_kind.to_string(),
        account_stable_id: used.map(|a| a.account_id.clone()).filter(|id| !id.is_empty()).unwrap_or_else(|| runner.account_id.clone()),
        vault_label: runner.vault_label.clone(),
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

/// What a run counts for a spend cap: the cost it reported, else its tokens at the key route's price for its model (a high one
/// when the model has no published price), so a runner whose calls report no cost still reaches its cap.
pub(crate) fn counted_usd(run: &DreamRun) -> f64 {
    if run.cost_known {
        return run.cost_usd;
    }
    let model = if run.model.trim().is_empty() { run.asked_model.as_str() } else { run.model.as_str() };
    use crate::backend::model_gateway::catalog::{key_route_price, rates_for};
    let price = rates_for(key_route_price(model), run.input_tokens);
    (run.input_tokens as f64 * price.price_in + run.output_tokens as f64 * price.price_out) / 1_000_000.0
}

/// Set the counts of operations the checker agreed, refused and left unchecked on the pass's checker runs.
pub(crate) fn set_checker_verdict(store: &Store, dream_id: &str) {
    let checks = match store.dream_checks(dream_id) {
        Ok(checks) => checks,
        Err(e) => return tracing::warn!(dream = %dream_id, "dream run record: {e}"),
    };
    let count = |v: &str| checks.iter().filter(|c| c.outcome == v && !c.srv_wrote()).count();
    let json = serde_json::json!({
        "agreed": count(check_verdict::APPROVED),
        "refused": count(check_verdict::REFUSED),
        "unchecked": count(check_verdict::UNCHECKED),
    });
    if let Err(e) = store.dream_runs_set_verdict(dream_id, &json.to_string()) {
        tracing::warn!(dream = %dream_id, "dream run record: {e}");
    }
}

/// A walked pass's verdicts carry `placeholder` as their checker until the walk has said which checker answered: put that
/// checker's model in its place. A pass whose checker never answered keeps the placeholder, which is true: nobody read it.
pub(crate) fn name_walked_checker(store: &Store, dream_id: &str, placeholder: &str) {
    let runs = match store.dream_runs_of(dream_id) {
        Ok(runs) => runs,
        Err(e) => return tracing::warn!(dream = %dream_id, "dream run record: {e}"),
    };
    let answered = runs.iter().rev().find(|r| r.role == role::CHECKER && r.outcome == outcome::OK && !r.model.is_empty());
    if let Some(run) = answered {
        if let Err(e) = store.dream_checks_set_model(dream_id, placeholder, &run.model) {
            tracing::warn!(dream = %dream_id, "dream run record: {e}");
        }
    }
}

#[cfg(test)]
#[path = "tests/dream_run_record_tests.rs"]
mod tests;

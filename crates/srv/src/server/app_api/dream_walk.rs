// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A pass over the proposers of its group (SPEC_DREAMS_ANY_RUNNER §5): the runners the person listed are put through the
//! selection rules in order, each one the rules keep out is kept on record with its reason, and the ones that may be called
//! are tried one after another (at most three) until one answers. An agent whose group lists no proposer keeps the pass's
//! own runner, as before.
//!
//! This build calls route runners. A harness runner is selected and recorded like any other, and a call to it is recorded as
//! skipped until the harness walk lands.

use std::collections::HashMap;

use serde_json::Value;

use super::dream_run::{ask_route, Mode, RouteCall, Settings};
use super::dream_run_record as rec;
use super::{dream_scope, AppState};
use crate::backend::memory::dream_groups::{parse_groups, place, Place, SETTING_GROUPS};
use crate::backend::memory::dream_harness::adapter_for;
use crate::backend::memory::dream_runner::{CallFailed, ModelAnswer};
use crate::backend::memory::dream_runners::{Credential, Kind, RunnerConfig};
use crate::backend::memory::dream_select::{plan, Need, Order, PassKind, Quota, Role, Runner};
use crate::backend::storage::dream_runs::{credential, role, RunFilter};
use crate::backend::storage::dreams::{memory_kind, trigger, Dream};
use crate::server::model_oneshot::family_of;
use agentmux_srv_core::privacy::{privacy_of, Privacy, Subject};

/// A day, for the caps counted over a day.
const DAY_MS: i64 = 24 * 3600 * 1000;

/// Why a harness runner's call is only recorded in this build.
const HARNESS_NOT_WALKED: &str = "a harness runner is selected and recorded; calling it comes in a later build";

/// What a walk needs to know about the pass and the agent it dreams.
pub(crate) struct Ctx {
    proposers: Vec<RunnerConfig>,
    extra: HashMap<String, Value>,
    dream_id: String,
    agent_id: String,
    kind: PassKind,
    agent_level: Privacy,
    agent_on_deepseek: bool,
    autonomous: bool,
    now_ms: i64,
}

/// Who makes the models a harness runs. Empty for a harness this build does not know.
pub(crate) fn harness_maker(harness: &str) -> &'static str {
    match harness {
        "claude" => "anthropic",
        "muse" => "meta",
        "dsh" => "deepseek",
        _ => "",
    }
}

/// A walked pass has no second check yet: the same-maker guard of `run_with` knows only the pass's own proposer, so `run_core`
/// drops the check and the pass waits for a person until the checker walk lands.
/// The walk of `dream`, or `None` when the pass keeps its own runner: the agent's group lists no proposer, the agent is in
/// no group, or the pass is one that is not walked yet (a lesson pass, a Global Memory pass).
pub(crate) fn context(state: &AppState, settings: &Settings, dream: &Dream, extra: &HashMap<String, Value>, history: bool, now_ms: i64) -> Option<Ctx> {
    if dream.agent_id.is_empty() || dream.trigger_kind == trigger::LESSONS || dream.memory_kind != memory_kind::PERSONAL {
        return None;
    }
    let def = state.mstore.agent_def_get(&dream.agent_id).ok().flatten()?;
    let groups = parse_groups(extra.get(SETTING_GROUPS)).ok()?;
    let facts = dream_scope::facts_of(state, extra, &def);
    let Place::Group { id, .. } = place(&groups, &facts) else { return None };
    let proposers = groups.into_iter().find(|g| g.id == id)?.proposers;
    if proposers.is_empty() {
        return None;
    }
    Some(Ctx {
        proposers,
        extra: extra.clone(),
        dream_id: dream.id.clone(),
        agent_id: dream.agent_id.clone(),
        kind: if history { PassKind::History } else { PassKind::Personal },
        agent_level: facts.privacy,
        agent_on_deepseek: facts.provider == "dsh" || facts.model.to_ascii_lowercase().contains("deepseek"),
        autonomous: settings.mode == Some(Mode::Autonomous) && !settings.review_first.iter().any(|id| *id == dream.agent_id),
        now_ms,
    })
}

/// A runner as the selection rules read it. `capped` is whether one of its caps is reached by the runs on record.
pub(crate) fn runner_of(extra: &HashMap<String, Value>, cfg: &RunnerConfig, capped: bool) -> Runner {
    let own_account = cfg.credential == Credential::Own;
    match cfg.kind {
        Kind::Route => {
            let maker = family_of(&cfg.route, &cfg.model).unwrap_or_default();
            Runner {
                id: cfg.id.clone(),
                maker: maker.to_string(),
                deepseek: maker == "deepseek" || cfg.route == "deepseek",
                level: privacy_of(extra, Subject::Route(&cfg.route)),
                never_failover: false,
                own_account: false,
                test_fresh: None,
                // A route runner has no tools at all: nothing is called but the model.
                hard_tool_switch: true,
                lab_passed: None,
                quota: Quota::Metered,
                spend_down: cfg.spend_down,
                capped,
            }
        }
        Kind::Harness => Runner {
            id: cfg.id.clone(),
            maker: harness_maker(&cfg.harness).to_string(),
            deepseek: cfg.harness == "dsh",
            level: privacy_of(extra, Subject::Provider(&cfg.harness)),
            never_failover: false,
            own_account,
            // No runner test is kept yet, so none counts as passed: a harness with no hard tool switch is refused.
            test_fresh: None,
            hard_tool_switch: adapter_for(&cfg.harness).is_ok_and(|a| a.hard_tool_switch),
            lab_passed: None,
            quota: Quota::Unknown,
            spend_down: cfg.spend_down,
            capped,
        },
    }
}

/// Whether the runs on record reach one of the runner's day caps: what it cost this agent in a day, or all agents.
fn capped(state: &AppState, cfg: &RunnerConfig, agent_id: &str, now_ms: i64) -> bool {
    let spent = |agent: Option<&str>| -> f64 {
        let filter = RunFilter { agent_id: agent, runner: Some(&cfg.id), outcome: None, since_ms: Some(now_ms - DAY_MS) };
        match state.id_store.dream_runs_list(&filter, 2000) {
            Ok(rows) => rows.iter().filter(|r| r.cost_known).map(|r| r.cost_usd).sum(),
            Err(e) => {
                tracing::warn!("dream walk: spend of {}: {e}", cfg.id);
                0.0
            }
        }
    };
    let reached = |cap: Option<f64>, agent: Option<&str>| cap.is_some_and(|cap| spent(agent) >= cap);
    reached(cfg.caps.agent_day_usd, Some(agent_id)) || reached(cfg.caps.night_usd, None)
}

fn record_runner(extra: &HashMap<String, Value>, cfg: &RunnerConfig) -> rec::Runner {
    match cfg.kind {
        Kind::Route => rec::route_runner(
            extra,
            &rec::RouteRunner { role: role::PROPOSER, id: &cfg.id, route: &cfg.route, model: &cfg.model, key_label: key_label(cfg) },
        ),
        Kind::Harness => {
            let credential_kind = match cfg.credential {
                Credential::Own => credential::OWN,
                Credential::Account { .. } => credential::ACCOUNT,
                Credential::Vault { .. } => credential::VAULT,
            };
            rec::harness_runner(extra, role::PROPOSER, &cfg.id, &cfg.harness, &cfg.model, credential_kind)
        }
    }
}

/// The Vault entry a route runner's key comes from; `None`: the route's own key.
fn key_label(cfg: &RunnerConfig) -> Option<&str> {
    match &cfg.credential {
        Credential::Vault { label } => label.as_deref(),
        _ => None,
    }
}

/// Keep a step that was not called: a skipped attempt with its reason.
fn record_skipped(state: &AppState, ctx: &Ctx, attempt: u32, cfg: &RunnerConfig, reason: &str) {
    let now = agentmux_common::time::now_ms();
    let failed = Err(CallFailed { reason: reason.to_string(), spent: None, skip: true });
    rec::record(&state.id_store, &ctx.dream_id, attempt, &record_runner(&ctx.extra, cfg), now, now, &failed);
}

/// Try the group's proposers in order until one answers. Every step is on record: the ones the rules kept out as skipped with
/// the rule's code, the ones called with how they ended. When none answers, the pass is held with the reason of the last.
pub(crate) async fn walk(state: &AppState, ctx: &Ctx, prompt: String) -> Result<ModelAnswer, CallFailed> {
    let runners: Vec<Runner> = ctx.proposers.iter().map(|c| runner_of(&ctx.extra, c, capped(state, c, &ctx.agent_id, ctx.now_ms))).collect();
    let need = Need {
        kind: ctx.kind,
        agent_level: ctx.agent_level,
        agent_on_deepseek: ctx.agent_on_deepseek,
        proposer_maker: None,
        autonomous: ctx.autonomous,
        max_window_percent: 90,
        now_ms: ctx.now_ms,
    };
    let steps = plan(&runners, Role::Proposer, &need, Order::Fixed).steps;
    let mut last: Option<CallFailed> = None;
    for (n, step) in steps.iter().enumerate() {
        let attempt = n as u32 + 1;
        let Some(cfg) = ctx.proposers.iter().find(|c| c.id == step.runner_id) else { continue };
        if let Some(code) = step.refused {
            record_skipped(state, ctx, attempt, cfg, code);
            last = Some(CallFailed { reason: code.to_string(), spent: None, skip: true });
            continue;
        }
        if cfg.kind == Kind::Harness {
            record_skipped(state, ctx, attempt, cfg, HARNESS_NOT_WALKED);
            last = Some(CallFailed { reason: HARNESS_NOT_WALKED.to_string(), spent: None, skip: true });
            continue;
        }
        let started = agentmux_common::time::now_ms();
        let call = RouteCall { route: &cfg.route, model: &cfg.model, key_label: key_label(cfg), agent: &ctx.agent_id };
        let result = ask_route(state, &call, prompt.clone()).await;
        rec::record(&state.id_store, &ctx.dream_id, attempt, &record_runner(&ctx.extra, cfg), started, agentmux_common::time::now_ms(), &result);
        match result {
            Ok(answer) => return Ok(answer),
            Err(e) => last = Some(e),
        }
    }
    // No step answered: a pass whose every runner was kept out or failed waits for a later trigger rather than failing.
    Err(last.map_or_else(
        || CallFailed { reason: "no proposer of the group could be called".to_string(), spent: None, skip: true },
        |mut e| {
            e.skip = true;
            e
        },
    ))
}

#[cfg(test)]
#[path = "tests/dream_walk_tests.rs"]
mod tests;

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A pass over the proposers of its group (SPEC_DREAMS_ANY_RUNNER §5): the runners the person listed are put through the
//! selection rules in order, each one the rules keep out is kept on record with its reason, and the ones that may be called
//! are tried one after another (at most three) until one answers. An agent whose group lists no proposer keeps the pass's
//! own runner, as before.
//!
//! The checkers are walked the same way once the proposer has answered: the maker that actually answered is known then, and
//! the first checker of another maker that the rules keep in checks the pass. A pass whose proposer or checker cannot be
//! called is never applied: it waits for a person.
//!
//! This build calls route runners, the assistant runner, and, as a proposer, the Claude CLI on the agent's own account
//! (dream_harness_call.rs). Any other harness runner, and a harness as a second check, is selected and recorded like any other,
//! and a call to it is recorded as skipped until the harness walk reaches it.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::Value;

use super::dream_run::{ask_route, Mode, RouteCall, Settings};
use super::dream_run_record as rec;
use super::{dream_scope, AppState};
use crate::backend::memory::dream_groups::{parse_groups, place, Place, SETTING_GROUPS};
use crate::backend::memory::dream_harness::adapter_for;
use crate::backend::memory::dream_runner::{CallFailed, ModelAnswer, Short};
use crate::backend::memory::dream_runners::{Credential, Kind, RunnerConfig};
use crate::backend::memory::dream_prompt::tokens as prompt_tokens;
use crate::backend::memory::dream_select::{plan, reason, Need, Order, PassKind, Quota, Role, Runner};
use crate::backend::storage::dream_runs::{credential, role, RunFilter};
use crate::backend::storage::dreams::{memory_kind, trigger, Dream};
use crate::server::assistant::dream_ask::{fits, too_long};
use crate::server::model_oneshot::family_of;
use agentmux_srv_core::privacy::{privacy_of, Privacy, Subject};

/// A day, for the caps counted over a day.
const DAY_MS: i64 = 24 * 3600 * 1000;

/// Why a harness runner's call as a second check is only recorded in this build.
const HARNESS_NOT_WALKED: &str = "a harness runner is selected and recorded; calling it as a second check comes in a later build";

/// What a walk needs to know about the pass and the agent it dreams.
pub(crate) struct Ctx {
    proposers: Vec<RunnerConfig>,
    checkers: Vec<RunnerConfig>,
    /// What the pass's second check does (the group's mode, else the setting): `None` has no second check.
    mode: Option<Mode>,
    /// The proposer that answered: the checker must be of another maker. `None` until one has.
    answered: Mutex<Option<Answered>>,
    /// Whether that proposer model has earned autonomy; read by the pass's second check once the proposer has answered.
    trusted: Arc<AtomicBool>,
    /// What earlier proposer attempts that failed after being billed cost, kept until the pass's result is recorded, which writes the
    /// totals over whatever was added before it: (input tokens, output tokens, cost).
    held: Mutex<Vec<(i64, i64, Option<f64>)>>,
    /// The task each assistant runner of the group made for this pass on its own connection's board, by connection id, once it
    /// has: later rounds of the pass use the same one.
    assistant: tokio::sync::Mutex<HashMap<String, String>>,
    /// The pass's shorter prompt, for an assistant that can't be shown the whole of its own one.
    short: Option<Arc<Short>>,
    /// The server the pass runs in, so a walk that goes away without finishing can still close its assistant tasks. `None` in tests.
    state: Option<AppState>,
    /// The dreamed agent's own account, which a harness runner on the agent's own credential runs on.
    own: super::dream_harness_call::OwnAccount,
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

/// The proposer that answered a walked pass.
pub(crate) struct Answered {
    maker: String,
    cfg: RunnerConfig,
}

/// The makers `run_with` is given for a walked pass's two models. The real ones are known only once the proposer has answered,
/// so these two only differ from each other and the walk holds the pass itself when no checker of another maker can be called.
pub(crate) const WALKED_PROPOSER: &str = "walked-proposer";
pub(crate) const WALKED_CHECKER: &str = "walked-checker";
/// The checker model a walked pass's verdicts carry until the walk has said which checker read them.
pub(crate) const WALKED_MODEL: &str = "walked";

impl Ctx {
    /// Whether the pass has a second check: the group lists a checker and its mode asks for one.
    pub(crate) fn checks(&self) -> bool {
        !self.checkers.is_empty() && self.mode.is_some()
    }

    /// Whether the group's mode applies a pass that passes both checks on its own, for a proposer that has earned it.
    pub(crate) fn autonomous(&self) -> bool {
        self.autonomous
    }

    /// The flag the pass's second check reads once the proposer has answered.
    pub(crate) fn proposer_trusted(&self) -> Arc<AtomicBool> {
        self.trusted.clone()
    }

    /// The runner that answered as the proposer, once one has.
    pub(crate) fn answered_config(&self) -> Option<RunnerConfig> {
        self.answered.lock().unwrap().as_ref().map(|a| a.cfg.clone())
    }

    pub(crate) fn dream_id(&self) -> String {
        self.dream_id.clone()
    }

    /// The account the pass resolved for the dreamed agent, for a harness runner on the agent's own credential.
    pub(crate) fn with_own_account(mut self, own: super::dream_harness_call::OwnAccount) -> Self {
        self.own = own;
        self
    }

    /// Whether a connected assistant is one of the proposers.
    pub(crate) fn asks_assistant(&self) -> bool {
        self.proposers.iter().any(|r| r.kind == Kind::Assistant)
    }

    pub(crate) fn with_short(mut self, short: Option<Arc<Short>>) -> Self {
        self.short = short;
        self
    }

    /// The shorter prompt, when the proposer `cfg` is an assistant and `prompt` is more than it can be shown. Every other
    /// runner is sent the pass's own prompt.
    fn short_for(&self, cfg: &RunnerConfig, prompt: &str) -> Option<&Short> {
        let short = self.short.as_deref()?;
        (cfg.kind == Kind::Assistant && too_long(prompt)).then_some(short)
    }
}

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
    let group = groups.into_iter().find(|g| g.id == id)?;
    if group.proposers.is_empty() {
        return None;
    }
    let mode = mode_of(group.mode.as_deref(), settings.mode, mode_unset(extra));
    Some(Ctx {
        proposers: group.proposers,
        checkers: group.checkers,
        mode,
        answered: Mutex::new(None),
        trusted: Arc::new(AtomicBool::new(false)),
        held: Mutex::new(Vec::new()),
        assistant: tokio::sync::Mutex::new(HashMap::new()),
        short: None,
        state: Some(state.clone()),
        own: super::dream_harness_call::OwnAccount::unset(),
        extra: extra.clone(),
        dream_id: dream.id.clone(),
        agent_id: dream.agent_id.clone(),
        kind: if history { PassKind::History } else { PassKind::Personal },
        agent_level: facts.privacy,
        agent_on_deepseek: facts.provider == "dsh" || facts.model.to_ascii_lowercase().contains("deepseek"),
        autonomous: mode == Some(Mode::Autonomous) && !settings.review_first.iter().any(|id| *id == dream.agent_id),
        now_ms,
    })
}

/// What a walked pass's second check does: the group's mode, else the setting, and where the person chose neither, review: a pass is
/// applied on its own only when the person asked for that (`dreams:mode` or a group's mode). Even then a model that has not earned
/// autonomy waits for a person: see `Ctx::proposer_trusted`.
fn mode_of(group: Option<&str>, setting: Option<Mode>, unset: bool) -> Option<Mode> {
    match group {
        Some("autonomous") => Some(Mode::Autonomous),
        Some("review") => Some(Mode::Review),
        Some(_) => None,
        // The setting resolves a missing `dreams:mode` to a default of its own: where the person chose nothing, review comes first.
        None if unset => Some(Mode::Review),
        None => setting,
    }
}

/// Whether the person has not chosen a `dreams:mode` (an explicit `off` is a choice).
fn mode_unset(extra: &HashMap<String, Value>) -> bool {
    extra.get(super::dream_run::SETTING_MODE).and_then(|v| v.as_str()).map(str::trim).is_none_or(str::is_empty)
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
        // What it is shown goes to the vendor of the assistant (Claude): its level is that vendor's, and it has no tools, only the text.
        Kind::Assistant => Runner {
            id: cfg.id.clone(),
            maker: harness_maker("claude").to_string(),
            deepseek: false,
            level: privacy_of(extra, Subject::Provider("claude")),
            never_failover: false,
            own_account: false,
            test_fresh: None,
            hard_tool_switch: true,
            lab_passed: None,
            quota: Quota::Unknown,
            spend_down: cfg.spend_down,
            capped,
        },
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

/// Whether the prompt is larger than the runner's own `max_input_tokens`, counted at the measured rate the prompt was built at. The
/// pass's own cap (`dreams:maxtokens`) built the prompt; a runner with a lower cap is not sent it, and the walk goes on to the next.
fn over_input_cap(cfg: &RunnerConfig, prompt: &str) -> bool {
    cfg.caps.max_input_tokens.is_some_and(|cap| prompt_tokens(prompt) > cap)
}

/// Whether the runs on record reach one of the runner's day caps: what it cost this agent in a day, or all agents.
fn capped(state: &AppState, cfg: &RunnerConfig, agent_id: &str, now_ms: i64) -> bool {
    let spent = |agent: Option<&str>| -> f64 {
        let filter = RunFilter { agent_id: agent, runner: Some(&cfg.id), outcome: None, since_ms: Some(now_ms - DAY_MS) };
        match state.id_store.dream_runs_list(&filter, 2000) {
            Ok(rows) => rows.iter().map(rec::counted_usd).sum(),
            Err(e) => {
                tracing::warn!("dream walk: spend of {}: {e}", cfg.id);
                0.0
            }
        }
    };
    let reached = |cap: Option<f64>, agent: Option<&str>| cap.is_some_and(|cap| spent(agent) >= cap);
    reached(cfg.caps.agent_day_usd, Some(agent_id)) || reached(cfg.caps.night_usd, None)
}

fn record_runner(extra: &HashMap<String, Value>, role: &'static str, cfg: &RunnerConfig) -> rec::Runner {
    match cfg.kind {
        Kind::Route => rec::route_runner(
            extra,
            &rec::RouteRunner { role, id: &cfg.id, route: &cfg.route, model: &cfg.model, key_label: key_label(cfg) },
        ),
        Kind::Assistant => rec::assistant_runner(extra, role, &cfg.id, &cfg.connection, &cfg.model),
        Kind::Harness => {
            let credential_kind = match cfg.credential {
                Credential::Own => credential::OWN,
                Credential::Account { .. } => credential::ACCOUNT,
                Credential::Vault { .. } => credential::VAULT,
            };
            rec::harness_runner(extra, role, &cfg.id, &cfg.harness, &cfg.model, credential_kind)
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
fn record_skipped(state: &AppState, ctx: &Ctx, role: &'static str, attempt: u32, cfg: &RunnerConfig, reason: &str) {
    let now = agentmux_common::time::now_ms();
    let failed = Err(CallFailed { reason: reason.to_string(), spent: None, skip: true });
    rec::record(&state.id_store, &ctx.dream_id, attempt, &record_runner(&ctx.extra, role, cfg), now, now, &failed);
}

/// Try the group's proposers in order until one answers, and remember which one did and whether its model has earned autonomy.
/// Every step is on record: the ones the rules kept out as skipped with the rule's code, the ones called with how they ended.
/// When none answers, the pass is held with the reason of the last.
pub(crate) async fn walk(state: &AppState, ctx: &Ctx, prompt: String) -> Result<ModelAnswer, CallFailed> {
    let (answer, answered) = try_runners(state, ctx, (role::PROPOSER, &ctx.proposers), None, prompt).await?;
    let earned = super::dream_trust_wire::trust_of(&state.id_store, &super::dream_trust_wire::key_of(&answered.cfg)).may_apply();
    ctx.trusted.store(earned, Ordering::Relaxed);
    *ctx.answered.lock().unwrap() = Some(answered);
    Ok(answer)
}

/// Check a pass: the first checker of the group whose maker is not the maker of the proposer that answered, and that the rules
/// keep in. A pass whose proposer is not known, or that has no checker to call, fails with `skip`, so no operation is approved.
pub(crate) async fn walk_check(state: &AppState, ctx: &Ctx, prompt: String) -> Result<ModelAnswer, CallFailed> {
    let proposer = ctx.answered.lock().unwrap().as_ref().map(|a| a.maker.clone()).unwrap_or_default();
    try_runners(state, ctx, (role::CHECKER, &ctx.checkers), Some(&proposer), prompt).await.map(|(answer, _)| answer)
}

/// The steps of `cfgs` for one role, tried until one answers; the answer and the runner that gave it. What an attempt that failed
/// had cost is added to the dream's totals here, and taken off the error, so the pass counts each call once.
async fn try_runners(
    state: &AppState,
    ctx: &Ctx,
    (which, cfgs): (&'static str, &[RunnerConfig]),
    proposer_maker: Option<&str>,
    prompt: String,
) -> Result<(ModelAnswer, Answered), CallFailed> {
    let checking = which == role::CHECKER;
    let runners: Vec<Runner> = cfgs
        .iter()
        .map(|c| {
            let mut r = runner_of(&ctx.extra, c, capped(state, c, &ctx.agent_id, ctx.now_ms));
            // A checker has a lab result: the one kept, or the model the lab measured. A proposer has none.
            r.lab_passed = checking.then(|| super::dream_trust_wire::checker_lab(&state.id_store, &c.route, &c.model));
            r
        })
        .collect();
    let need = Need {
        kind: ctx.kind,
        agent_level: ctx.agent_level,
        agent_on_deepseek: ctx.agent_on_deepseek,
        proposer_maker,
        // The checker of a pass applies it on its own only for a proposer that has earned that.
        autonomous: ctx.autonomous && (!checking || ctx.trusted.load(Ordering::Relaxed)),
        max_window_percent: 90,
        now_ms: ctx.now_ms,
    };
    let selecting = if checking { Role::Checker } else { Role::Proposer };
    let steps = plan(&runners, selecting, &need, Order::Fixed).steps;
    let mut last: Option<CallFailed> = None;
    for (n, step) in steps.iter().enumerate() {
        // Stopped while it waited for an assistant: the next runner must not take it up.
        if crate::server::assistant::dream_inflight::stop_requested(&ctx.dream_id) {
            let reason = crate::server::assistant::dream_pass::STOPPED.to_string();
            return Err(CallFailed { reason, spent: None, skip: true });
        }
        let attempt = n as u32 + 1;
        let (Some(cfg), Some(runner)) = (cfgs.iter().find(|c| c.id == step.runner_id), runners.iter().find(|r| r.id == step.runner_id)) else { continue };
        if let Some(code) = step.refused {
            record_skipped(state, ctx, which, attempt, cfg, code);
            replace_last(state, ctx, &mut last, CallFailed { reason: code.to_string(), spent: None, skip: true });
            continue;
        }
        if cfg.kind == Kind::Harness && which != role::PROPOSER {
            record_skipped(state, ctx, which, attempt, cfg, HARNESS_NOT_WALKED);
            replace_last(state, ctx, &mut last, CallFailed { reason: HARNESS_NOT_WALKED.to_string(), spent: None, skip: true });
            continue;
        }
        let short = if checking { None } else { ctx.short_for(cfg, &prompt) };
        let shown = short.map_or(prompt.as_str(), Short::prompt);
        if over_input_cap(cfg, shown) {
            record_skipped(state, ctx, which, attempt, cfg, reason::INPUT_CAP);
            replace_last(state, ctx, &mut last, CallFailed { reason: reason::INPUT_CAP.to_string(), spent: None, skip: true });
            continue;
        }
        // A step before this one may have spent what brings this runner to its cap: read the runs on record again.
        if !runner.capped && capped(state, cfg, &ctx.agent_id, agentmux_common::time::now_ms()) {
            record_skipped(state, ctx, which, attempt, cfg, "cap_reached");
            replace_last(state, ctx, &mut last, CallFailed { reason: "cap_reached".to_string(), spent: None, skip: true });
            continue;
        }
        let started = agentmux_common::time::now_ms();
        let call = RouteCall { route: &cfg.route, model: &cfg.model, key_label: key_label(cfg), agent: &ctx.agent_id };
        let result = match cfg.kind {
            Kind::Assistant => assistant_call(state, ctx, cfg, shown.to_string()).await,
            Kind::Harness => super::dream_harness_call::call(cfg, &ctx.own, &prompt).await,
            _ => ask_route(state, &call, prompt.clone()).await,
        };
        rec::record(&state.id_store, &ctx.dream_id, attempt, &record_runner(&ctx.extra, which, cfg), started, agentmux_common::time::now_ms(), &result);
        match result {
            Ok(answer) => {
                if let Some(short) = short {
                    short.answered();
                }
                if let Some(mut earlier) = last.take() {
                    count_spent(state, ctx, &mut earlier);
                }
                return Ok((answer, Answered { maker: runner.maker.clone(), cfg: cfg.clone() }));
            }
            Err(e) => replace_last(state, ctx, &mut last, e),
        }
    }
    // No step answered: a pass whose every runner was kept out or failed waits for a later trigger rather than failing.
    Err(last.map_or_else(
        || CallFailed { reason: format!("no {which} of the group could be called"), spent: None, skip: true },
        |mut e| {
            e.skip = true;
            e
        },
    ))
}

/// One round of the pass taken by an assistant: the pass is a task on the connection's board, made with the first round, and the
/// assistant's proposal is the answer. What an assistant is shown goes to its vendor, so only one agent's own notes are offered.
async fn assistant_call(state: &AppState, ctx: &Ctx, cfg: &RunnerConfig, prompt: String) -> Result<ModelAnswer, CallFailed> {
    let skip = |code: &str| CallFailed { reason: code.to_string(), spent: None, skip: true };
    if ctx.kind != PassKind::Personal {
        return Err(skip("assistant_personal_notes_only"));
    }
    let entry = crate::server::assistant::dream_pass::offer(&cfg.connection).map_err(skip)?;
    fits(&prompt)?;
    // From here the pass is in an assistant's hands, which the sweep of dead passes leaves alone until it ends.
    crate::server::assistant::dream_inflight::note_pass(&ctx.dream_id);
    let work_id = crate::server::assistant::dream_pass::task_in(state, &ctx.assistant, &entry).await?;
    use crate::server::assistant::dream_pass::{CLAIM_WAIT, CLAIM_WAIT_FIRST};
    let first = ctx.proposers.first().is_some_and(|r| r.kind == Kind::Assistant && r.connection == cfg.connection);
    let wait = if first { CLAIM_WAIT_FIRST } else { CLAIM_WAIT };
    crate::server::assistant::dream_pass::ask(state, &entry, &work_id, &ctx.dream_id, prompt, wait).await
}

/// A pass whose task panics or is aborted never reaches `finish_assistant`: the walk going away finishes it, so the assistant's tasks
/// are closed and the dream is not held back from the sweep until the next restart.
impl Drop for Ctx {
    fn drop(&mut self) {
        match &self.state {
            Some(state) => self.finish_assistant(state),
            None => crate::server::assistant::dream_inflight::end_pass(&self.dream_id),
        }
    }
}

impl Ctx {
    /// The pass is over: the assistant that took it is told what became of each operation (the verdict's words only, never a
    /// checker's reasons, which may quote other memory), and its task is closed.
    pub(crate) fn finish_assistant(&self, state: &AppState) {
        crate::server::assistant::dream_inflight::end_pass(&self.dream_id);
        let Ok(mut made) = self.assistant.try_lock() else { return };
        if made.is_empty() {
            return;
        }
        let verdict = verdict_words(state, &self.dream_id);
        for work_id in made.values() {
            crate::server::assistant::dream_pass::finish(state, work_id, &verdict);
        }
        // Finishing twice (the pass ends, then the walk is dropped) closes each task once.
        made.clear();
    }
}

/// What a pass's checks say, as words an assistant may be told: each operation's number and its outcome and who decided it.
fn verdict_words(state: &AppState, dream_id: &str) -> String {
    let Ok(checks) = state.id_store.dream_checks(dream_id) else { return String::new() };
    checks
        .iter()
        .enumerate()
        .filter(|(_, c)| !c.srv_wrote())
        .map(|(n, c)| if c.by.is_empty() { format!("operation {}: {}", n + 1, c.outcome) } else { format!("operation {}: {} ({})", n + 1, c.outcome, c.by) })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Make `new` the last failure: the one it replaces has cost what it cost, and nobody else will count it.
fn replace_last(state: &AppState, ctx: &Ctx, last: &mut Option<CallFailed>, new: CallFailed) {
    if let Some(mut earlier) = last.take() {
        count_spent(state, ctx, &mut earlier);
    }
    *last = Some(new);
}

/// A call that failed after it was billed (an answer cut off at the token limit) still cost: add it to the dream's totals, which the
/// caps read, and take it off the failure so the pass does not add it a second time. Before a proposer has answered the pass's result
/// is not recorded yet and would write over the totals, so the cost is held for `add_held_spend`.
fn count_spent(state: &AppState, ctx: &Ctx, failed: &mut CallFailed) {
    let Some(spent) = failed.spent.take() else { return };
    let (input, output) = (i64::try_from(spent.input_tokens).unwrap_or(i64::MAX), i64::try_from(spent.output_tokens).unwrap_or(i64::MAX));
    if ctx.answered.lock().unwrap().is_none() {
        ctx.held.lock().unwrap().push((input, output, spent.cost_usd));
        return;
    }
    add_usage(state, ctx, (input, output, spent.cost_usd));
}

fn add_usage(state: &AppState, ctx: &Ctx, (input, output, cost): (i64, i64, Option<f64>)) {
    if let Err(e) = state.id_store.dream_add_usage(&ctx.dream_id, input, output, cost) {
        tracing::warn!(dream = %ctx.dream_id, "dream walk: the cost of a failed attempt was not kept: {e}");
    }
}

impl Ctx {
    /// Add what the failed proposer attempts cost, once the pass has ended and its result is recorded.
    pub(crate) fn add_held_spend(&self, state: &AppState) {
        let held = std::mem::take(&mut *self.held.lock().unwrap());
        for usage in held {
            add_usage(state, self, usage);
        }
    }
}

#[cfg(test)]
#[path = "tests/dream_walk_tests.rs"]
mod tests;

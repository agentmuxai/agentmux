// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Queueing and running a personal-memory dream (docs/specs/SPEC_DREAMS_BACKGROUND_MEMORY_ORGANIZING_2026_11_27.md
//! §3, §5, §10 step 2): `queue_dream` adds one to the record, `run_next` takes the queued dream the schedule says may
//! run now and runs one pass over the agent's memory files, and `start_loop` calls it once a minute.
//!
//! Dreams are **off until the person turns them on** (`dreams:enabled` in settings, default off): while off every queued
//! dream waits and nothing is sent to a model. The model (`dreams:model`) and the most tokens one pass reads
//! (`dreams:maxtokens`) are settings too. The account is the dreamed agent's own (`dream_model`).
//!
//! Not here yet: the triggers that queue a dream by themselves (a compaction, idle, the nightly sweep), the session text
//! a pass reads (`sessions` is empty: a pass reads the memory files only), and Global Memory.

use std::future::Future;
use std::path::Path;
use std::time::UNIX_EPOCH;

use super::{AppState, SelfOwner};
use crate::backend::memory::dream_budget;
use crate::backend::memory::dream_model::{self, Route, DEFAULT_MODEL};
use crate::backend::memory::dream_prompt::Caps;
use crate::backend::memory::dream_proposal::{MemoryFile, Source};
use crate::backend::memory::pollination_receive::Offered;
use crate::backend::model_gateway::bedrock;
use crate::backend::memory::native_files::{agent_dream_account, DreamAccount};
use crate::backend::memory::dream_runner::{run_with, CallFailed, Checker, CheckerPrice, End, ModelAnswer, Pass, Short};
use crate::backend::memory::dream_schedule::{hold, pick, verdict, Candidate, Signals, Verdict};
use crate::backend::move_in::dream as move_in_dream;
use crate::backend::storage::agent_native_memory_versions::content_hash;
use crate::backend::storage::dreams::{memory_kind, state as dstate, trigger, Dream};
use crate::backend::storage::store::Store;
use crate::server::assistant::dream_ask::MAX_PROMPT;
use crate::server::model_oneshot::{ask_once, family_of, Answer, OneShot};

pub(crate) const SETTING_ENABLED: &str = "dreams:enabled";
pub(crate) const SETTING_MODEL: &str = "dreams:model";
pub(crate) const SETTING_MAX_TOKENS: &str = "dreams:maxtokens";
/// `autonomous` or `review`: with either, a pass is checked by a second model (SPEC_DREAMS_V2 §2.4). `off`: a pass is v1's,
/// with no second check, and waits for the person. Empty or unset: `autonomous` wherever a second model can check a pass
/// (`second_model_ready`), and `off` where none can: never a pass applied on its own without a second check.
pub(crate) const SETTING_MODE: &str = "dreams:mode";
/// `cli` (the machine's login to the provider's CLI, v1) or `bedrock` (our private route).
pub(crate) const SETTING_ROUTE: &str = "dreams:route";
/// The memories a person put back on review first (SPEC_DREAMS_V2 §2.4): an agent's id (Global Memory's own id, `global`, is read the same way once it has a pass). A
/// pass of one of them runs both checks and then waits for the person, whatever `dreams:mode` says; it can only make a pass
/// stricter, never apply one that the mode would hold.
pub(crate) const SETTING_REVIEW_FIRST: &str = "dreams:reviewfirst";
/// Whether agents' passes are given the offers other agents made them (Pollination), and may keep, merge or decline them.
pub(crate) const SETTING_POLLINATION: &str = "pollination:enabled";

/// The checker's model: a model of the Bedrock route from another maker than the proposer's.
pub(crate) const SETTING_CHECK_MODEL: &str = "dreams:checkmodel";

/// The proposer on the private route, and the checker (step 0 of the spec measured this pair).
pub(crate) const BEDROCK_PROPOSER: &str = "anthropic.claude-haiku-5-5";
pub(crate) const BEDROCK_CHECKER: &str = "openai.gpt-oss-120b-1:0";
/// The most output a call of a pass may be, its reasoning included (SPEC_DREAMS_V2 §7.2).
pub(super) const MAX_OUTPUT_TOKENS: u32 = 12_000;
/// How many of the newest dreams a round of the loop looks at: the queue and what is running.
const RECENT_DREAMS: usize = 500;
/// How often the loop looks for passes the schedule should queue: the nightly sweep's (once per local day; this only bounds
/// the looking), and those of an idle agent or of a memory that has built up.
const SCHEDULE_SCAN_EVERY_MS: i64 = 10 * 60_000;

/// Whether the agent's memory changed since its last pass. A memory that cannot be told (a store error) counts as changed,
/// so a fault never keeps a pass from running; the error is logged.
fn memory_changed_or_assume(state: &AppState, agent_id: &str) -> bool {
    super::dream_triggers::memory_changed(state, agent_id).unwrap_or_else(|e| {
        tracing::warn!(agent = %agent_id, "dream.run: could not tell whether the memory changed: {e}");
        true
    })
}

/// Whether the agent is in a turn now.
fn agent_mid_turn(state: &AppState, agent_id: &str) -> bool {
    crate::server::availability_view::block_of_uid(state.reactive_handler, agent_id)
        .and_then(|block_id| crate::backend::blockcontroller::get_controller(&block_id))
        .is_some_and(|c| c.get_runtime_status().turn_active)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    /// A pass that passes both checks is applied on its own.
    Autonomous,
    /// A pass waits for a person, with the checker's verdicts shown.
    Review,
}

/// Where the proposer's call goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Via {
    Cli,
    Bedrock,
}

/// What the person set for Dreams.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Settings {
    pub enabled: bool,
    pub model: String,
    /// The most tokens a pass reads, counted at the measured rate: the notes that do not fit are left out and the entry says so.
    pub max_tokens: u64,
    /// `None`: no second check, a pass is v1's (it waits for a person).
    pub mode: Option<Mode>,
    pub via: Via,
    pub check_model: String,
    /// The memories on review first (`SETTING_REVIEW_FIRST`).
    pub review_first: Vec<String>,
    /// Pollination is on (`SETTING_POLLINATION`).
    pub pollination: bool,
    /// What is true of the machine now (set by the loop each round, never a setting): the person using it, the load.
    pub live: Live,
}

/// The facts about the machine a round of the loop reads (SPEC_DREAMS_V2 §7.3): they hold a background pass, never one a
/// person asked for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Live {
    pub person_active: bool,
    pub host_under_load: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: false,
            model: DEFAULT_MODEL.to_string(),
            max_tokens: Caps::default().max_input_tokens,
            mode: None,
            via: Via::Cli,
            check_model: BEDROCK_CHECKER.to_string(),
            review_first: Vec::new(),
            pollination: false,
            live: Live::default(),
        }
    }
}

/// The settings as set, with no second model to fall back on: what an unset mode means where none can check a pass.
pub(crate) fn settings_from_extra(extra: &std::collections::HashMap<String, serde_json::Value>) -> Settings {
    settings_from_extra_with(extra, false)
}

/// The settings, where `second_ready` says whether a second model can check a pass (it decides what an unset mode means).
pub(crate) fn settings_from_extra_with(extra: &std::collections::HashMap<String, serde_json::Value>, second_ready: bool) -> Settings {
    let d = Settings::default();
    let text = |key: &str| extra.get(key).and_then(|v| v.as_str()).map(str::trim).filter(|m| !m.is_empty()).map(str::to_string);
    let via = if text(SETTING_ROUTE).as_deref() == Some("bedrock") { Via::Bedrock } else { Via::Cli };
    let proposer = if via == Via::Bedrock { BEDROCK_PROPOSER.to_string() } else { d.model };
    Settings {
        enabled: extra.get(SETTING_ENABLED).and_then(|v| v.as_bool()).unwrap_or(d.enabled),
        model: text(SETTING_MODEL).unwrap_or(proposer),
        max_tokens: extra.get(SETTING_MAX_TOKENS).and_then(|v| v.as_u64()).filter(|n| *n >= 1_000).unwrap_or(d.max_tokens),
        mode: match text(SETTING_MODE).as_deref() {
            Some("autonomous") => Some(Mode::Autonomous),
            Some("review") => Some(Mode::Review),
            Some("off") => None,
            // Not chosen: applied on its own wherever a second model can check it, waiting for the person where none can.
            _ => second_ready.then_some(Mode::Autonomous),
        },
        via,
        check_model: text(SETTING_CHECK_MODEL).unwrap_or(d.check_model),
        review_first: extra
            .get(SETTING_REVIEW_FIRST)
            .and_then(|v| v.as_array())
            .map(|ids| ids.iter().filter_map(|v| v.as_str()).map(str::trim).filter(|id| !id.is_empty()).map(str::to_string).collect())
            .unwrap_or_default(),
        pollination: extra.get(SETTING_POLLINATION).and_then(|v| v.as_bool()).unwrap_or(d.pollination),
        live: Live::default(),
    }
}

pub(crate) fn settings(state: &AppState) -> Settings {
    settings_from_extra_with(&state.config_watcher.get_settings().extra, second_model_ready(state))
}

/// The proposer route's price per million tokens when it has one: the private route is priced, a person's own CLI
/// login plan has no dollar figure (SPEC_MOVE_IN §12.1).
pub(crate) fn price_for(settings: &Settings) -> Option<move_in_dream::Price> {
    if settings.via != Via::Bedrock {
        return None;
    }
    bedrock_price(&settings.model)
}

/// A model of the private route, by its id or a profile's id that ends with it.
fn bedrock_model(model: &str) -> Option<&'static crate::backend::model_gateway::catalog::Model> {
    let route = crate::backend::model_gateway::catalog::route("bedrock")?;
    let wanted = model.trim();
    route.models.iter().find(|model| model.id == wanted).or_else(|| route.models.iter().find(|model| wanted.ends_with(model.id)))
}

/// The price per million tokens of a model on the private route, as the route lists it.
fn bedrock_price(model: &str) -> Option<move_in_dream::Price> {
    bedrock_model(model).map(|model| move_in_dream::Price { input_per_million: model.price_in, output_per_million: model.price_out })
}

/// What the second model's call may cost, as it will be made: at the price its profile charges, and with no more output
/// than the model can be asked for.
fn checker_price(model: &str, profile: bedrock::Profile) -> Option<CheckerPrice> {
    let model = bedrock_model(model)?;
    let factor = bedrock::price_factor(profile, model);
    let asked = u64::from(MAX_OUTPUT_TOKENS);
    let max_output_tokens = match bedrock::wire_of(model) {
        bedrock::Wire::Chat => asked.min(bedrock::chat_rules(model.id).max_output),
        bedrock::Wire::Messages => asked,
    };
    Some(CheckerPrice { input_per_million: model.price_in * factor, output_per_million: model.price_out * factor, max_output_tokens })
}

/// Whether a second model can check a pass: the private cloud route has its key in the Vault and serves the checker. The key
/// is not opened. A sign-in to another provider does not count here: the check goes through the private route only, because
/// it reads the person's notes and that route is the one AgentMux Corp holds to its privacy terms.
pub(crate) fn second_model_ready(state: &AppState) -> bool {
    let Some(route) = crate::backend::model_gateway::catalog::route("bedrock") else { return false };
    family_of("bedrock", BEDROCK_CHECKER).is_some() && crate::backend::vault::route_key::present(&state.identity_store, route.key_label)
}

/// What the last day cost, on the calls whose price is known: all agents' together, and each queued agent's own. A read that
/// fails ends the round (logged by the caller) rather than guess zero.
pub(super) struct Spend {
    pub(super) fleet: u64,
    by_agent: std::collections::HashMap<String, u64>,
}

impl Spend {
    pub(super) fn read<'a>(state: &AppState, now_ms: i64, agents: impl Iterator<Item = &'a str>) -> Result<Self, crate::backend::storage::StoreError> {
        let since = now_ms - dream_budget::WINDOW_MS;
        // Memory and history share one budget (SPEC_DREAMS_V2 §7.2): a history pass's spend counts here as well.
        let fleet = state.id_store.dream_spent_micro_usd(None, since)? + state.id_store.history_fleet_spent_micro_usd_since(since)?;
        let mut by_agent = std::collections::HashMap::new();
        for agent in agents {
            if !by_agent.contains_key(agent) {
                let spent = state.id_store.dream_spent_micro_usd(Some(agent), since)? + state.id_store.history_spent_micro_usd_since(agent, since)?;
                by_agent.insert(agent.to_string(), spent);
            }
        }
        Ok(Self { fleet, by_agent })
    }

    pub(super) fn of(&self, agent: &str) -> u64 {
        self.by_agent.get(agent).copied().unwrap_or(0)
    }
}

/// Queue a dream of an agent's personal memory. One at a time per agent: an agent that has a dream queued or running
/// gets none more.
pub(crate) fn queue_dream(state: &AppState, agent_id: &str, trigger_kind: &str, now_ms: i64) -> Result<String, String> {
    queue_dream_scoped(state, agent_id, trigger_kind, "", now_ms)
}

/// Queue a dream that reads a Move in scope (the imported sessions of one domain) instead of the agent's own memory
/// files alone. The scope is kept with the dream, so the runner reads the same input the estimate described.
pub(crate) fn queue_dream_scoped(
    state: &AppState,
    agent_id: &str,
    trigger_kind: &str,
    scope: &str,
    now_ms: i64,
) -> Result<String, String> {
    queue_dream_by(state, agent_id, trigger_kind, scope, "", now_ms)
}

/// [`queue_dream_scoped`], recording who asked (`requested_by`; "All agents" marks its passes so they are counted together).
pub(crate) fn queue_dream_by(
    state: &AppState,
    agent_id: &str,
    trigger_kind: &str,
    scope: &str,
    requested_by: &str,
    now_ms: i64,
) -> Result<String, String> {
    const L: &str = "dream.queue";
    let agent = state
        .mstore
        .agent_def_get(agent_id)
        .map_err(|e| format!("{L}: store: {e}"))?
        .ok_or_else(|| format!("{L}: no agent {agent_id}"))?;
    if agent.is_seeded != 0 {
        return Err(format!("{L}: {} is a template, not an agent with a memory", agent.name));
    }
    // A dream the person asked for is theirs to ask; the schedule's own triggers keep to the groups they set.
    if trigger_kind != trigger::PERSON {
        if let Some(why) = super::dream_scope::refusal(state, &agent) {
            return Err(format!("{L}: {why}"));
        }
    }
    let open = state
        .id_store
        .dream_list(Some(memory_kind::PERSONAL), Some(&agent.id), None, 50)
        .map_err(|e| format!("{L}: store: {e}"))?;
    if let Some(d) = open.iter().find(|d| matches!(d.state.as_str(), dstate::QUEUED | dstate::RUNNING | dstate::CHECKING)) {
        return Err(format!("{L}: a dream of this memory is already {}", d.state));
    }
    let id = uuid::Uuid::new_v4().to_string();
    let mut dream = Dream::queued(&id, memory_kind::PERSONAL, &agent.id, trigger_kind, now_ms);
    dream.scope = scope.to_string();
    dream.requested_by = requested_by.to_string();
    state.id_store.dream_insert(&dream).map_err(|e| format!("{L}: store: {e}"))?;
    Ok(id)
}

/// The memory folder's notes, newest change first, each with its hash. Files that are not `.md` notes are not memory.
fn memory_files(dir: &Path) -> Result<Vec<MemoryFile>, String> {
    let mut rows: Vec<(std::time::SystemTime, MemoryFile)> = Vec::new();
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("read_dir: {e}")),
    };
    for entry in entries {
        let entry = entry.map_err(|e| format!("read_dir: {e}"))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let Ok(meta) = entry.metadata() else { continue };
        if !name.ends_with(".md") || !meta.is_file() {
            continue;
        }
        let text = String::from_utf8_lossy(&std::fs::read(entry.path()).map_err(|e| format!("{name}: {e}"))?).into_owned();
        rows.push((meta.modified().unwrap_or(UNIX_EPOCH), MemoryFile { hash: content_hash(&text), name, text }));
    }
    rows.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.cmp(&b.1.name)));
    Ok(rows.into_iter().map(|(_, f)| f).collect())
}

/// What `run_next` hands the model call: the model and the account's config folder (`None`: the default sign-in).
pub(crate) struct Call {
    pub model: String,
    pub config_dir: Option<String>,
    pub via: Via,
    /// The dreamed agent: whose daily cap and spend a call on the private route counts to.
    pub agent_id: String,
}

/// The second model of a pass, as `run_next_with` takes it: `call` gets the dreamed agent's id and the prompt.
#[derive(Clone)]
pub(crate) struct Second<K> {
    pub proposer_family: String,
    pub checker_family: String,
    pub model: String,
    pub autonomous: bool,
    pub call: K,
}

/// The type of "no second model", for the tests that have none.
#[cfg(test)]
type NoSecond = fn(String, String) -> std::future::Ready<Result<ModelAnswer, CallFailed>>;

/// Run the one queued dream the schedule allows now, if any: returns its id and how it ended. `account` says which account
/// an agent's pass runs on; `call` makes the model call for the pass. `call` is not called when a rule holds the pass back,
/// nor when the agent's account cannot be resolved: that pass is held with the reason, and no other account is tried.
#[cfg(test)]
pub(crate) async fn run_next<A, C, Fut>(state: &AppState, settings: &Settings, now_ms: i64, account: A, call: C) -> Result<Option<(String, End)>, String>
where
    A: FnOnce(&str) -> DreamAccount,
    C: FnOnce(Call, String) -> Fut,
    Fut: Future<Output = Result<ModelAnswer, CallFailed>>,
{
    run_next_with(state, settings, now_ms, account, call, None::<Second<NoSecond>>).await
}

/// Hold a queued automatic dream whose agent the person has since marked never to dream, or taken out of the groups.
/// A dream the person asked for is theirs, and an agent that cannot be read is left to the run.
fn held_out_of_scope(state: &AppState, d: &Dream, now_ms: i64) -> bool {
    if d.trigger_kind == trigger::PERSON {
        return false;
    }
    let Ok(Some(agent)) = state.mstore.agent_def_get(&d.agent_id) else { return false };
    let Some(why) = super::dream_scope::refusal(state, &agent) else { return false };
    if let Err(e) = state.id_store.dream_move(&d.id, dstate::QUEUED, dstate::HELD, &why, "", now_ms) {
        tracing::warn!(dream = %d.id, "dream.run: the dream could not be held: {e}");
    }
    true
}

/// `run_next`, with the second check when `second` is given: the pass is checked by a model of another maker, and an
/// autonomous pass that passes is applied here, on its own.
pub(crate) async fn run_next_with<A, C, Fut, K, KFut>(
    state: &AppState,
    settings: &Settings,
    now_ms: i64,
    account: A,
    call: C,
    second: Option<Second<K>>,
) -> Result<Option<(String, End)>, String>
where
    A: FnOnce(&str) -> DreamAccount,
    C: FnOnce(Call, String) -> Fut,
    Fut: Future<Output = Result<ModelAnswer, CallFailed>>,
    K: FnOnce(String, String) -> KFut,
    KFut: Future<Output = Result<ModelAnswer, CallFailed>>,
{
    const L: &str = "dream.run";
    // The newest `RECENT_DREAMS`: a night's sweep queues a dream per agent, more than fifty on a large fleet.
    let all = state.id_store.dream_list(Some(memory_kind::PERSONAL), None, None, RECENT_DREAMS).map_err(|e| format!("{L}: store: {e}"))?;
    // The scope was read when a dream was queued; the person may have changed it since.
    let queued: Vec<&Dream> = all.iter().filter(|d| d.state == dstate::QUEUED && !held_out_of_scope(state, d, now_ms)).collect();
    if queued.is_empty() {
        return Ok(None);
    }
    let spend = Spend::read(state, now_ms, queued.iter().map(|d| d.agent_id.as_str())).map_err(|e| format!("{L}: store: {e}"))?;
    let signals = Signals {
        paused: !settings.enabled,
        pass_running: any_pass_running(state),
        person_active: settings.live.person_active,
        host_under_load: settings.live.host_under_load,
        daily_cap_micro_usd: Some(dream_budget::AGENT_DAY_MICRO_USD),
        fleet_cap_micro_usd: Some(dream_budget::FLEET_DAY_MICRO_USD),
        fleet_spent_micro_usd: spend.fleet,
        ..Default::default()
    };
    // What each candidate's memory holds. A memory that cannot be read is left out of this round and logged.
    let mut facts: Vec<(&Dream, std::path::PathBuf, Vec<MemoryFile>)> = Vec::new();
    for d in queued {
        let read = SelfOwner::Uid(&d.agent_id).dir_for_write(&state.mstore).map_err(|e| e.to_string()).and_then(|dir| memory_files(&dir).map(|f| (dir, f)));
        match read {
            Ok((dir, files)) => facts.push((d, dir, files)),
            Err(e) => tracing::warn!(dream = %d.id, "{L}: the memory could not be read: {e}"),
        }
    }
    let candidates: Vec<Candidate> = facts
        .iter()
        .map(|(d, _, files)| Candidate {
            dream: d,
            // Only an idle agent's pass waits for a turn to end.
            agent_mid_turn: d.trigger_kind == trigger::IDLE && agent_mid_turn(state, &d.agent_id),
            memory_changed: memory_changed_or_assume(state, &d.agent_id),
            // A lessons pass has new text to read whatever the memory did: its sessions are the entries found since.
            new_session_text: d.trigger_kind == trigger::LESSONS,
            conflict_copies: files.iter().filter(|f| f.name.contains("__conflict_")).count(),
            memory_bytes: files.iter().map(|f| f.text.len() as u64).sum(),
            spent_today_micro_usd: spend.of(&d.agent_id),
        })
        .collect();
    // A dream whose memory has not changed since the last pass would stay queued for good, and a queued dream stands in
    // the way of the agent's next one: it is held, with the reason, and a later trigger queues another.
    for c in candidates.iter().filter(|c| verdict(c, &signals) == Verdict::Hold(hold::UNCHANGED)) {
        if let Err(e) = state.id_store.dream_move(&c.dream.id, dstate::QUEUED, dstate::HELD, hold::UNCHANGED, "", now_ms) {
            tracing::warn!(dream = %c.dream.id, "{L}: the dream could not be held: {e}");
        }
    }
    let Some(i) = pick(&candidates, &signals) else { return Ok(None) };
    let (dream, _dir, files) = &facts[i];
    // Lessons read conversations: only the private cloud route may see them (§4.3), so one without its key waits.
    if dream.trigger_kind == trigger::LESSONS && !super::dream_history::private_route_ready(state) {
        let why = super::dream_lessons::HELD_ROUTE.to_string();
        let _ = state.id_store.dream_move(&dream.id, dstate::QUEUED, dstate::HELD, &why, "", now_ms);
        return Ok(Some((dream.id.clone(), End::Held(why))));
    }
    let sessions = match read_scope_sessions(state, dream) {
        ScopedSessions::Sessions(sessions) => sessions,
        ScopedSessions::Held(why) => {
            let _ = state.id_store.dream_move(&dream.id, dstate::QUEUED, dstate::HELD, &why, "", now_ms);
            return Ok(Some((dream.id.clone(), End::Held(why))));
        }
    };
    let end = run_core(state, settings, now_ms, dream, files.to_vec(), sessions, account, call, second).await?;
    Ok(Some((dream.id.clone(), end)))
}

/// What a dream's scope says the pass may read: a Move in domain's trusted session text, or nothing for a dream of
/// the agent's own memory files.
enum ScopedSessions {
    Sessions(Vec<Source>),
    Held(String),
}

/// Why a pass over `scope` may not be sent, as the plan's records are now, if it may not. No session text is read.
fn not_to_be_sent(scope: &move_in_dream::Scope) -> Option<String> {
    if scope.private {
        return Some("this domain is private: its memory runs only on a local model, and this build has none".to_string());
    }
    match move_in_dream::sends_marked_work(&crate::backend::base::get_mux_data_dir(), scope) {
        Ok(false) => None,
        Ok(true) => Some("some of this work was marked private or skipped, so this pass was not sent; run it again once the work is unmarked, or leave it".to_string()),
        Err(e) => Some(format!("whether this work is marked private could not be read: {e}")),
    }
}

/// The sessions a dream may read. A Move in scope carries the imported store files; only their trusted text is read
/// and tool output never is. A private domain's pass has no local model in this build, so it is refused here in code
/// before any call and never sent to a cloud route (SPEC_MOVE_IN §10.2, §11).
fn read_scope_sessions(state: &AppState, dream: &Dream) -> ScopedSessions {
    if dream.trigger_kind == trigger::LESSONS {
        return match super::dream_lessons::read_sources(state, dream) {
            Ok(sources) => ScopedSessions::Sessions(sources),
            Err(why) => ScopedSessions::Held(why),
        };
    }
    if dream.scope.trim().is_empty() {
        return ScopedSessions::Sessions(Vec::new());
    }
    let scope: move_in_dream::Scope = match serde_json::from_str(&dream.scope) {
        Ok(scope) => scope,
        Err(e) => return ScopedSessions::Held(format!("the pass's scope could not be read: {e}")),
    };
    // The person may have marked the work since the pass was queued: asked here, just before it is read and sent.
    if let Some(why) = not_to_be_sent(&scope) {
        return ScopedSessions::Held(why);
    }
    let fs = state.global_transcript_store.clone().unwrap_or_else(|| state.filestore.clone());
    let trusted = move_in_dream::read_trusted(&fs, &scope);
    if !trusted.problems.is_empty() {
        tracing::warn!(dream = %dream.id, problems = ?trusted.problems, "move-in dream: some sessions could not be read");
    }
    // A follow-up pass for the same job carries a cursor: it reads the older sources the previous pass
    // omitted, not the newest text again (§10.3).
    let sources = move_in_dream::before_window(trusted.sources, scope.before_source.as_deref());
    ScopedSessions::Sessions(sources)
}

/// The agent's account as a pass uses it: the config folder, the reason the legacy call on the agent's sign-in cannot run (only a
/// call on that sign-in needs the account: the private route uses the route's key), and the account as a walked harness runner
/// on the agent's own credential reads it, which is never replaced by the default.
fn split_account(account: DreamAccount, via: Via) -> (Option<String>, Option<String>, super::dream_harness_call::OwnAccount) {
    use super::dream_harness_call::OwnAccount;
    match account {
        DreamAccount::Dir(dir) => (Some(dir.clone()), None, OwnAccount::folder(dir)),
        DreamAccount::Default => (None, None, OwnAccount::default_sign_in()),
        DreamAccount::Unresolved(why) => (None, (via == Via::Cli).then(|| why.clone()), OwnAccount::unresolved(why)),
    }
}

/// One pass over `files` and `sessions`: resolves the agent's account, builds the pass and the second check, runs it
/// and applies an autonomous pass that passed both checks. `run_next_with` and the Move in runner share this core.
#[allow(clippy::too_many_arguments)]
pub(super) async fn run_core<A, C, Fut, K, KFut>(
    state: &AppState,
    settings: &Settings,
    now_ms: i64,
    dream: &Dream,
    files: Vec<MemoryFile>,
    sessions: Vec<Source>,
    account: A,
    call: C,
    second: Option<Second<K>>,
) -> Result<End, String>
where
    A: FnOnce(&str) -> DreamAccount,
    C: FnOnce(Call, String) -> Fut,
    Fut: Future<Output = Result<ModelAnswer, CallFailed>>,
    K: FnOnce(String, String) -> KFut,
    KFut: Future<Output = Result<ModelAnswer, CallFailed>>,
{
    let lessons = dream.trigger_kind == trigger::LESSONS;
    // Lessons read conversations: they go to the private cloud route whatever route the notes' own dreams use (§4.3).
    let (via, model) = match (lessons, settings.via) {
        (true, Via::Cli) => (Via::Bedrock, BEDROCK_PROPOSER.to_string()),
        _ => (settings.via, settings.model.clone()),
    };
    let (config_dir, unusable, own) = split_account(account(&dream.agent_id), via);
    let received = super::dream_offers::open_for(state, settings, dream, lessons, now_ms);
    let offers: Vec<Offered<'_>> = received.iter().map(|r| r.as_offered()).collect();
    let today = super::dream_offers::today(now_ms);
    let targets = super::dream_offers::targets(state, settings, dream, lessons, &files);
    let held = super::dream_offers::held(state, settings, dream, lessons, &files);
    let pointers = super::dream_offers::pointers(state, settings, dream, lessons, &files);
    let (routing, global_titles) = super::dream_routing::route(state, settings, dream, lessons);
    let pass = Pass {
        dream_id: &dream.id,
        memory_kind: &dream.memory_kind,
        files: &files,
        sessions: &sessions,
        protected: &[],
        caps: if lessons {
            Caps { max_input_tokens: settings.max_tokens, max_ops: super::dream_lessons::MAX_OPS, ..Caps::default() }
        } else {
            Caps { max_input_tokens: settings.max_tokens, ..Caps::default() }
        },
        max_file_bytes: crate::server::native_memory_handlers::MAX_MEMORY_FILE_BYTES as usize,
        lessons,
        offers: &offers,
        today: &today,
        targets: &targets,
        source_agent: &dream.agent_id,
        held: &held,
        pointers: &pointers,
        routing,
        global_titles: &global_titles,
        short: None,
    };
    let extra = state.config_watcher.get_settings().extra;
    let proposer_runner = super::dream_run_record::proposer(&extra, via, &model);
    let (walked, short) = walk_of(state, settings, dream, &extra, &pass, own, now_ms);
    let pass = Pass { short: short.as_deref(), ..pass };
    let second = second.filter(|_| walked.is_none());
    let proposer_priced = via == Via::Bedrock && bedrock_price(&model).is_some();
    let route = Call { model, config_dir, via, agent_id: dream.agent_id.clone() };
    let parts = checker_parts(settings, dream, &extra, state, (second, walked.as_deref()));
    let has_checker = parts.is_some();
    let (walked_check, walked_trust) = (walked.clone(), walked.clone());
    let checker = parts.map(|p| Checker {
        proposer_family: p.proposer_family,
        checker_family: p.checker_family,
        model: p.model,
        autonomous: p.autonomous,
        proposer_trusted: p.proposer_trusted,
        price: p.price,
        proposer_priced,
        call: move |prompt: String| check_call(state, walked_check, p.ask, prompt),
    });
    let (store, dream_id) = (state.id_store.clone(), dream.id.clone());
    let ended = run_with(
        &state.id_store,
        &pass,
        now_ms,
        move |prompt| async move { propose(state, walked.as_deref(), (&store, &dream_id, &proposer_runner), unusable, (call, route), prompt).await },
        checker,
    )
    .await;
    // The result is recorded now: add what earlier failed proposer attempts cost, whether the pass ended well or not.
    if let Some(w) = &walked_trust {
        w.add_held_spend(state);
        w.finish_assistant(state);
    }
    let end = ended?;
    if has_checker {
        super::dream_run_record::set_checker_verdict(&state.id_store, &dream.id);
        super::dream_run_record::name_walked_checker(&state.id_store, &dream.id, super::dream_walk::WALKED_MODEL);
    }
    if let Some(w) = walked_trust {
        super::dream_trust_wire::record_pass(state, &w, now_ms);
    }
    apply_if_checked(state, &dream.id, &end);
    Ok(end)
}

/// The walk of the pass's group, when its agent is in one that lists proposers, and the shorter prompt of the pass when one of
/// them is a connected assistant: it can be shown less than the pass's caps allow, and the other runners still get the whole.
fn walk_of(
    state: &AppState,
    settings: &Settings,
    dream: &Dream,
    extra: &std::collections::HashMap<String, serde_json::Value>,
    pass: &Pass<'_>,
    own: super::dream_harness_call::OwnAccount,
    now_ms: i64,
) -> (Option<std::sync::Arc<super::dream_walk::Ctx>>, Option<std::sync::Arc<Short>>) {
    let Some(walk) = super::dream_walk::context(state, settings, dream, extra, !pass.sessions.is_empty(), now_ms) else { return (None, None) };
    let short = walk.asks_assistant().then(|| Short::of(pass, MAX_PROMPT)).flatten().map(std::sync::Arc::new);
    (Some(std::sync::Arc::new(walk.with_own_account(own).with_short(short.clone()))), short)
}

/// What makes a pass's second check: the makers and model its verdicts carry, whether it applies on its own, and the pass's own
/// second model when the pass is not walked.
struct CheckerParts<K> {
    proposer_family: String,
    checker_family: String,
    model: String,
    autonomous: bool,
    /// A walked pass's second check reads this once the proposer has answered.
    proposer_trusted: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    /// The second model's price, when it is on the priced route (a walked pass's checker is not known yet).
    price: Option<CheckerPrice>,
    ask: Option<Ask<K>>,
}

/// The pass's own second model and where its call is kept on record.
struct Ask<K> {
    call: K,
    runner: super::dream_run_record::Runner,
    store: std::sync::Arc<Store>,
    dream_id: String,
    agent: String,
}

/// The second check of a pass: the group's checkers, walked once the proposer has answered, when the pass is walked and its group
/// lists one; otherwise the pass's own second model. `None`: the pass has no second check and waits for a person.
fn checker_parts<K>(
    settings: &Settings,
    dream: &Dream,
    extra: &std::collections::HashMap<String, serde_json::Value>,
    state: &AppState,
    (second, walked): (Option<Second<K>>, Option<&super::dream_walk::Ctx>),
) -> Option<CheckerParts<K>> {
    use super::dream_walk::{WALKED_CHECKER, WALKED_MODEL, WALKED_PROPOSER};
    if let Some(w) = walked.filter(|w| w.checks()) {
        // The makers are known when the proposer has answered: the walk holds the pass itself when no checker of another one can be called.
        return Some(CheckerParts { proposer_family: WALKED_PROPOSER.into(), checker_family: WALKED_CHECKER.into(), model: WALKED_MODEL.into(), autonomous: w.autonomous(), proposer_trusted: Some(w.proposer_trusted()), price: None, ask: None });
    }
    let s = second?;
    let ask = Ask { call: s.call, runner: super::dream_run_record::checker(extra, &s.model), store: state.id_store.clone(), dream_id: dream.id.clone(), agent: dream.agent_id.clone() };
    // A memory the person put back on review first still gets both checks, and then waits for them.
    let autonomous = s.autonomous && !settings.review_first.iter().any(|id| *id == dream.agent_id);
    let price = checker_price(&s.model, bedrock::profile(extra));
    Some(CheckerParts { proposer_family: s.proposer_family, checker_family: s.checker_family, model: s.model, autonomous, proposer_trusted: None, price, ask: Some(ask) })
}

/// The second check's call: the walk of the group's checkers for a walked pass, otherwise the pass's own second model with its
/// attempt kept on record.
async fn check_call<K, KFut>(state: &AppState, walked: Option<std::sync::Arc<super::dream_walk::Ctx>>, ask: Option<Ask<K>>, prompt: String) -> Result<ModelAnswer, CallFailed>
where
    K: FnOnce(String, String) -> KFut,
    KFut: Future<Output = Result<ModelAnswer, CallFailed>>,
{
    match (walked.filter(|w| w.checks()), ask) {
        (Some(w), _) => super::dream_walk::walk_check(state, &w, prompt).await,
        (None, Some(a)) => {
            let started = agentmux_common::time::now_ms();
            let result = (a.call)(a.agent, prompt).await;
            super::dream_run_record::record(&a.store, &a.dream_id, 1, &a.runner, started, agentmux_common::time::now_ms(), &result);
            result
        }
        (None, None) => Err(CallFailed { reason: "the pass has no second check".to_string(), spent: None, skip: true }),
    }
}

/// A pass that passed both checks, with no person to approve it, is applied now.
fn apply_if_checked(state: &AppState, dream_id: &str, end: &End) {
    if !matches!(end, End::Checked { .. }) {
        return;
    }
    match super::dream_exec::dream_apply_checked_impl(state, dream_id, agentmux_common::time::now_ms()) {
        Ok(super::dream_exec::Ran::Done { steps }) => tracing::info!(dream = %dream_id, steps, "dream pass: applied"),
        Ok(super::dream_exec::Ran::Stale(files)) => tracing::info!(dream = %dream_id, ?files, "dream pass: refused, files changed"),
        Err(e) => tracing::warn!(dream = %dream_id, "dream pass: the apply did not finish: {e}"),
    }
}

/// The proposer's call: the walk of the agent's group when it lists proposers, otherwise the pass's own runner.
async fn propose<C, Fut>(
    state: &AppState,
    walked: Option<&super::dream_walk::Ctx>,
    record: (&Store, &str, &super::dream_run_record::Runner),
    unusable: Option<String>,
    (call, route): (C, Call),
    prompt: String,
) -> Result<ModelAnswer, CallFailed>
where
    C: FnOnce(Call, String) -> Fut,
    Fut: Future<Output = Result<ModelAnswer, CallFailed>>,
{
    match walked {
        Some(ctx) => super::dream_walk::walk(state, ctx, prompt).await,
        None => call_proposer(record, unusable, call, route, prompt).await,
    }
}

/// The proposer's call, with its attempt kept on record whether it ran, was skipped or failed.
async fn call_proposer<C, Fut>(
    (store, dream_id, runner): (&Store, &str, &super::dream_run_record::Runner),
    unusable: Option<String>,
    call: C,
    route: Call,
    prompt: String,
) -> Result<ModelAnswer, CallFailed>
where
    C: FnOnce(Call, String) -> Fut,
    Fut: Future<Output = Result<ModelAnswer, CallFailed>>,
{
    let started = agentmux_common::time::now_ms();
    let result = match unusable {
        Some(reason) => Err(CallFailed { reason, spent: None, skip: true }),
        None => call(route, prompt).await,
    };
    super::dream_run_record::record(store, dream_id, 1, runner, started, agentmux_common::time::now_ms(), &result);
    result
}

/// Serializes the Move in background runner: a click queues passes and this drains them one at a time in order.
static MOVE_IN_LOOP: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Run the queued Move in passes, oldest first, one at a time, until none is left. A pass the schedule holds (a
/// budget cap, or another pass running) is moved to `held` with its reason, so the panel says why and the person can
/// retry it. A pass the person asked for runs even while Dreams' nightly switch is off; the model consent is the
/// plan's own (§5, §10).
pub(crate) async fn run_move_in_queue(state: &AppState) {
    let _guard = MOVE_IN_LOOP.lock().await;
    loop {
        hold_marked_move_in(state, agentmux_common::time::now_ms());
        let Some(dream) = queued_move_in(state).into_iter().next() else { break };
        let settings = settings(state);
        let now = agentmux_common::time::now_ms();
        match run_move_in_one(state, &settings, now, &dream).await {
            Ok(true) => {}
            Ok(false) => break,
            Err(e) => {
                tracing::warn!(dream = %dream.id, "move-in dream: {e}");
                break;
            }
        }
    }
}

/// The Move in passes waiting to run, oldest first.
fn queued_move_in(state: &AppState) -> Vec<Dream> {
    let mut all = state.id_store.dream_list(Some(memory_kind::PERSONAL), None, None, 200).unwrap_or_default();
    all.retain(|d| d.state == dstate::QUEUED && !d.scope.is_empty());
    all.sort_by(|a, b| a.created_at_ms.cmp(&b.created_at_ms).then_with(|| a.id.cmp(&b.id)));
    all
}

/// Hold every waiting Move in pass whose work may not be sent, wherever it stands in the queue: behind a long pass it
/// would otherwise read `queued` until its turn.
fn hold_marked_move_in(state: &AppState, now_ms: i64) {
    for dream in queued_move_in(state) {
        let why = serde_json::from_str::<move_in_dream::Scope>(&dream.scope).ok().and_then(|scope| not_to_be_sent(&scope));
        let Some(why) = why else { continue };
        if let Err(e) = hold_move_in_pass(state, &dream, &why, now_ms) {
            tracing::warn!(dream = %dream.id, "move-in dream: {e}");
        }
    }
}

/// Run one queued Move in pass now. A pass the schedule holds (a cap, or another pass running) is moved to `held`
/// with its reason so the panel says why and the person can retry; a pass held by its own scope (private domain,
/// unreadable scope) is also ended `held`. Returns whether the drain may continue to the next queued pass.
async fn run_move_in_one(state: &AppState, settings: &Settings, now_ms: i64, dream: &Dream) -> Result<bool, String> {
    const L: &str = "dream.move_in";
    let current = state.id_store.dream_get(&dream.id).map_err(|e| format!("{L}: store: {e}"))?;
    if !current.is_some_and(|d| d.state == dstate::QUEUED) {
        return Ok(true);
    }
    let dir = match SelfOwner::Uid(&dream.agent_id).dir_for_write(&state.mstore) {
        Ok(dir) => dir,
        Err(e) => {
            let why = format!("the agent's memory folder could not be resolved: {e}");
            return hold_move_in_pass(state, dream, &why, now_ms);
        }
    };
    let files = match memory_files(&dir) {
        Ok(files) => files,
        Err(e) => {
            let why = format!("the memory could not be read: {e}");
            return hold_move_in_pass(state, dream, &why, now_ms);
        }
    };
    let sessions = match read_scope_sessions(state, dream) {
        ScopedSessions::Sessions(sessions) => sessions,
        ScopedSessions::Held(why) => return hold_move_in_pass(state, dream, &why, now_ms),
    };
    if let Some(reason) = move_in_hold_reason(state, dream, &files, now_ms)? {
        return hold_move_in_pass(state, dream, reason, now_ms);
    }
    let proposer_family = match settings.via {
        Via::Cli => "anthropic".to_string(),
        Via::Bedrock => family_of("bedrock", &settings.model).unwrap_or_default().to_string(),
    };
    let second = settings.mode.map(|mode| Second {
        proposer_family,
        checker_family: family_of("bedrock", &settings.check_model).unwrap_or_default().to_string(),
        model: settings.check_model.clone(),
        autonomous: mode == Mode::Autonomous,
        call: {
            let (st, model) = (state.clone(), settings.check_model.clone());
            move |agent: String, prompt: String| async move { ask_private(&st, &model, &agent, prompt).await }
        },
    });
    let called = state.clone();
    let call = move |c: Call, prompt: String| async move { call_model(&called, c, prompt).await };
    let end = match run_core(
        state,
        settings,
        now_ms,
        dream,
        files,
        sessions,
        |id| agent_dream_account(&state.mstore, id),
        call,
        second,
    )
    .await
    {
        Ok(end) => end,
        Err(e) => {
            let _ = state.id_store.dream_move(&dream.id, dstate::QUEUED, dstate::HELD, &format!("the pass could not start: {e}"), "", now_ms);
            return Err(e);
        }
    };
    tracing::info!(dream = %dream.id, ?end, "move-in dream pass ended");
    Ok(true)
}

/// End a queued Move in pass as `held` with `why`, so the drain moves on to the next pass and the panel shows the
/// reason. A pass that is no longer queued (another caller took it) is left as it is; a store error stops the drain
/// instead of looping on the same pass.
fn hold_move_in_pass(state: &AppState, dream: &Dream, why: &str, now_ms: i64) -> Result<bool, String> {
    state
        .id_store
        .dream_move(&dream.id, dstate::QUEUED, dstate::HELD, why, "", now_ms)
        .map(|_| true)
        .map_err(|e| format!("dream.move_in: the pass could not be held: {e}"))
}

/// Whether any Move in pass is queued and needs the drain started again (for example after a restart).
pub(crate) fn has_queued_move_in(state: &AppState) -> bool {
    state
        .id_store
        .dream_list(Some(memory_kind::PERSONAL), None, None, 200)
        .map(|all| all.iter().any(|d| d.state == dstate::QUEUED && !d.scope.is_empty()))
        .unwrap_or(false)
}

/// Why the cap and one-pass rules hold this pass back now, if they do. The person asked for it, so only the pause
/// of another pass and the Dreams caps apply.
fn move_in_hold_reason(state: &AppState, dream: &Dream, files: &[MemoryFile], now_ms: i64) -> Result<Option<&'static str>, String> {
    const L: &str = "dream.move_in";
    let spend = Spend::read(state, now_ms, std::iter::once(dream.agent_id.as_str())).map_err(|e| format!("{L}: store: {e}"))?;
    let signals = Signals {
        paused: false,
        pass_running: any_pass_running(state),
        daily_cap_micro_usd: Some(dream_budget::AGENT_DAY_MICRO_USD),
        fleet_cap_micro_usd: Some(dream_budget::FLEET_DAY_MICRO_USD),
        fleet_spent_micro_usd: spend.fleet,
        ..Default::default()
    };
    let candidate = Candidate {
        dream,
        agent_mid_turn: false,
        memory_changed: true,
        new_session_text: true,
        conflict_copies: files.iter().filter(|f| f.name.contains("__conflict_")).count(),
        memory_bytes: files.iter().map(|f| f.text.len() as u64).sum(),
        spent_today_micro_usd: spend.of(&dream.agent_id),
    };
    Ok(match crate::backend::memory::dream_schedule::verdict(&candidate, &signals) {
        Verdict::Run => None,
        Verdict::Hold(reason) => Some(reason),
    })
}

/// Whether a pass is running now: one that is only waiting for its assistant to claim the task does not count, so the other
/// agents' dreams go on while it waits (`assistant::dream_inflight`).
fn pass_running(all: &[Dream]) -> bool {
    all.iter().any(|d| (d.state == dstate::RUNNING || d.state == dstate::CHECKING) && !crate::server::assistant::dream_inflight::waiting_for_claim(&d.id))
}

/// Whether a pass of any memory runs now, an agent's (a Move in pass included) or Global Memory's: each holds back the others. A
/// store that cannot be read says yes, so a fault never lets two run at once.
pub(super) fn any_pass_running(state: &AppState) -> bool {
    [memory_kind::PERSONAL, memory_kind::GLOBAL].iter().any(|kind| match state.id_store.dream_list(Some(kind), None, None, RECENT_DREAMS) {
        Ok(all) => pass_running(&all),
        Err(_) => true,
    })
}

/// How long a pass may be `running` before it is taken for dead: the gate and the call each have the call limit, and a
/// minute is left for reading the notes and writing the record.
const STALE_AFTER_MS: i64 = 2 * dream_model::CALL_TIMEOUT.as_millis() as i64 + 60_000;

/// End the dreams left `running` by a srv that quit, or by a loop that died, mid-pass: nothing else moves them, and a
/// `running` dream blocks every later pass and its agent's next dream. A dream running for `older_than_ms` or more is
/// moved to `failed`; `0` at startup takes them all, since no pass of this srv has begun. Returns how many it ended.
pub(crate) fn sweep_interrupted(state: &AppState, now_ms: i64, older_than_ms: i64) -> usize {
    // Every kind: a Global Memory pass left running blocks the next one as a personal pass does.
    let Ok(all) = state.id_store.dream_list(None, None, None, 200) else { return 0 };
    let mut ended = 0;
    for d in all.iter().filter(|d| d.state == dstate::RUNNING || d.state == dstate::CHECKING) {
        let since = d.started_at_ms.unwrap_or(d.created_at_ms);
        if now_ms.saturating_sub(since) < older_than_ms {
            continue;
        }
        // A pass in an assistant's hands may be hours old and well; the sweep at startup (`0`) takes every one.
        if older_than_ms > 0 && crate::server::assistant::dream_inflight::is_assistant_pass(&d.id) {
            continue;
        }
        const WHY: &str = "interrupted: the pass did not end (srv quit or the pass stopped)";
        // A checking dream whose apply began may have written files (the apply says so before its first write, and notes each
        // operation as its files are done): a person finishes or reverts it. Any other one fails.
        let begun = d.state == dstate::CHECKING
            && (d.hold_reason == crate::backend::storage::dreams::APPLYING
                || state.id_store.dream_ops(&d.id).map(|ops| ops.iter().any(|o| !o.applied_version_id.is_empty())).unwrap_or(false));
        let moved = if begun {
            let _ = state.id_store.dream_note(&d.id, WHY);
            state.id_store.dream_move(&d.id, dstate::CHECKING, dstate::READY, "", "", now_ms)
        } else {
            state.id_store.dream_move(&d.id, &d.state, dstate::FAILED, WHY, "", now_ms)
        };
        match moved {
            Ok(true) => ended += 1,
            Ok(false) => {}
            Err(e) => tracing::warn!(dream = %d.id, "dream.sweep: {e}"),
        }
    }
    ended
}

/// The real call of the proposer, by the route the person chose.
async fn call_model(state: &AppState, c: Call, prompt: String) -> Result<ModelAnswer, CallFailed> {
    match c.via {
        Via::Cli => call_cli(c, prompt).await,
        Via::Bedrock => ask_private(state, &c.model, &c.agent_id, prompt).await,
    }
}

/// One call on our private route: no tools, one turn, counted to the dreamed agent. An answer cut off at the token limit
/// is a failure; what it cost is kept.
pub(super) async fn ask_private(state: &AppState, model: &str, agent: &str, prompt: String) -> Result<ModelAnswer, CallFailed> {
    ask_route(state, &RouteCall { route: "bedrock", model, key_label: None, agent }, prompt).await
}

/// Which route a runner calls, with which model and which Vault entry's key (`None`: the route's own), for which agent.
pub(crate) struct RouteCall<'a> {
    pub route: &'a str,
    pub model: &'a str,
    pub key_label: Option<&'a str>,
    pub agent: &'a str,
}

/// One call on any route of the catalog, on the route's own key or a named Vault key: no tools, one turn, counted to the
/// dreamed agent and held by the route's caps. An answer cut off at the token limit is a failure; what it cost is kept.
pub(crate) async fn ask_route(state: &AppState, call: &RouteCall<'_>, prompt: String) -> Result<ModelAnswer, CallFailed> {
    let one = OneShot {
        route: call.route,
        model: call.model,
        system: dream_model::SYSTEM_PROMPT,
        prompt: &prompt,
        max_tokens: MAX_OUTPUT_TOKENS,
        agent: call.agent,
        key_label: call.key_label,
    };
    let used = |a: &Answer| ModelAnswer {
        text: a.text.clone(),
        model: a.model.to_string(),
        account_id: call.route.to_string(),
        input_tokens: a.tokens.input + a.tokens.cache_read + a.tokens.cache_creation,
        output_tokens: a.tokens.output,
        cost_usd: Some(a.cost_usd),
    };
    match ask_once(state, one).await {
        Err(why) => Err(CallFailed::from(why)),
        Ok(a) if a.truncated => {
            Err(CallFailed { reason: format!("the answer of a {} model was cut off at the token limit", a.family), spent: Some(used(&a)), skip: false })
        }
        Ok(a) => Ok(used(&a)),
    }
}

/// The real call: the CLI of the provider, on the agent's account.
async fn call_cli(c: Call, prompt: String) -> Result<ModelAnswer, CallFailed> {
    let Some(cli_path) = crate::ambient::cli_locator::locate("claude").await else {
        return Err(CallFailed::from("the Claude CLI is not installed".to_string()));
    };
    dream_model::invoke(&Route { cli_path, model: c.model, config_dir: c.config_dir }, &prompt).await
}

/// The person's typing and the machine's load, as they are now. The load is sampled once a round (a minute apart), and the first
/// round after srv starts reads no processor figure yet, which counts as not busy.
fn read_live(now_ms: i64) -> Live {
    use crate::backend::memory::dream_schedule::{host_under_load, person_active};
    static SYSTEM: std::sync::Mutex<Option<sysinfo::System>> = std::sync::Mutex::new(None);
    let busy = match SYSTEM.lock() {
        Ok(mut guard) => {
            let sys = guard.get_or_insert_with(sysinfo::System::new);
            sys.refresh_cpu_usage();
            sys.refresh_memory();
            host_under_load(sys.global_cpu_usage(), sys.available_memory(), sys.total_memory())
        }
        Err(_) => false,
    };
    Live { person_active: person_active(super::person_activity::last_typed_ms(), now_ms), host_under_load: busy }
}

/// Queue the passes the schedule calls for, at most once in `SCHEDULE_SCAN_EVERY_MS`. A scan that finds the same agents again
/// adds nothing: none gets a second dream while one is open.
fn scan_for_due(state: &AppState, now_ms: i64) {
    static LAST_SCAN_MS: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(i64::MIN);
    let last = LAST_SCAN_MS.load(std::sync::atomic::Ordering::Relaxed);
    if last != i64::MIN && now_ms.saturating_sub(last) < SCHEDULE_SCAN_EVERY_MS {
        return;
    }
    LAST_SCAN_MS.store(now_ms, std::sync::atomic::Ordering::Relaxed);
    // The night's sweep first: at night a pass is recorded as the sweep's.
    let queued = super::dream_triggers::queue_nightly(state, now_ms) + super::dream_triggers::queue_by_activity(state, now_ms);
    if queued > 0 {
        tracing::info!(queued, "dream schedule: queued the passes that are due");
    }
}

/// One round of passes: the queued dream the schedule allows now, if any, run by the route and the second check the person set.
async fn run_round(state: &AppState, settings: &Settings, now: i64) {
    let proposer_family = match settings.via {
        Via::Cli => "anthropic".to_string(),
        Via::Bedrock => family_of("bedrock", &settings.model).unwrap_or_default().to_string(),
    };
    let second = settings.mode.map(|mode| Second {
        proposer_family,
        checker_family: family_of("bedrock", &settings.check_model).unwrap_or_default().to_string(),
        model: settings.check_model.clone(),
        autonomous: mode == Mode::Autonomous,
        call: {
            let (st, model) = (state.clone(), settings.check_model.clone());
            move |agent: String, prompt: String| async move { ask_private(&st, &model, &agent, prompt).await }
        },
    });
    let called = state.clone();
    let call = move |c: Call, prompt: String| async move { call_model(&called, c, prompt).await };
    // Global Memory's pass takes the round only when no agent's pass did; it is never applied on its own (step 5d is not built).
    let for_global = (call.clone(), second.clone().map(|s| Second { autonomous: false, ..s }));
    match run_next_with(state, settings, now, |id| agent_dream_account(&state.mstore, id), call, second).await {
        Ok(Some((id, end))) => tracing::info!(dream = %id, ?end, "dream pass ended"),
        Ok(None) => match super::dream_global_run::run_next_global(state, settings, now, for_global.0, for_global.1).await {
            Ok(Some((id, end))) => tracing::info!(dream = %id, ?end, "global dream pass ended"),
            Ok(None) => {}
            Err(e) => tracing::warn!("global dream pass: {e}"),
        },
        Err(e) => tracing::warn!("dream pass: {e}"),
    }
}

/// One round of the loop: nothing happens while Dreams are off.
pub(crate) async fn tick(state: &AppState) {
    let mut settings = settings(state);
    if !settings.enabled {
        return;
    }
    let now = agentmux_common::time::now_ms();
    settings.live = read_live(now);
    let ended = sweep_interrupted(state, now, STALE_AFTER_MS);
    if ended > 0 {
        tracing::warn!(ended, "dream pass: ended passes that ran past the limit");
    }
    scan_for_due(state, now);
    // The round of passes runs on a task of its own: a pass that waits for an assistant to claim its task (hours, at most)
    // must not hold the sweep or the nightly scan, and the next round starts a pass again at once.
    // One round holds the loop's slot while it is busy (a round hands it on when its pass starts to wait for an assistant), so a
    // slow round is not overtaken by the next tick's, and two ordinary passes never run at once. The history dream (off unless
    // the person turned it on) comes after the memory dream's round, in the same slot, so it never runs beside another pass.
    if let Some(round) = crate::server::assistant::dream_inflight::rounds().begin() {
        let (st, settings_now) = (state.clone(), settings.clone());
        tokio::spawn(async move {
            round
                .run(async {
                    run_round(&st, &settings_now, now).await;
                    super::dream_history::tick(&st, &settings_now, now).await;
                })
                .await
        });
    }
}

/// Start the loop once per srv: a round a minute. Without a runtime (a test that registers every handler) it starts
/// nothing and a later call may still start it.
pub(crate) fn start_loop(state: &AppState) {
    static STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let Ok(runtime) = tokio::runtime::Handle::try_current() else { return };
    if STARTED.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    let state = state.clone();
    let resume = state.clone();
    runtime.spawn(async move {
        // A pass left `running` by the srv that quit before this one is over: nothing of this srv has begun.
        let ended = sweep_interrupted(&state, agentmux_common::time::now_ms(), 0);
        if ended > 0 {
            tracing::warn!(ended, "dream pass: ended passes interrupted by the last srv");
        }
        let mut every = tokio::time::interval(std::time::Duration::from_secs(60));
        every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            every.tick().await;
            // The snapshots of what each memory holds are taken whether or not Dreams are on: the metrics view shows memory too.
            super::dream_metrics::maybe_take(&state).await;
            tick(&state).await;
        }
    });
    // Move in passes a person asked for are not tied to the nightly switch: resume any left queued by a restart.
    runtime.spawn(async move {
        if has_queued_move_in(&resume) {
            run_move_in_queue(&resume).await;
        }
    });
}

/// A pass the person asked for: queued as a `person` dream, which the loop runs at its next round.
pub(crate) fn dream_now(state: &AppState, agent_id: &str, now_ms: i64) -> Result<String, String> {
    if agent_id == super::dream_global_run::GLOBAL_ID {
        return super::dream_global_run::queue_global(state, trigger::PERSON, now_ms);
    }
    queue_dream(state, agent_id, trigger::PERSON, now_ms)
}

#[cfg(test)]
#[path = "tests/dream_run_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "tests/dream_standin_tests.rs"]
mod standin_tests;

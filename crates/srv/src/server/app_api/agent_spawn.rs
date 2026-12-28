// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `POST /api/v1/agent/spawn`, the `Agents` tool's `spawn`
//! (docs/specs/SPEC_AGENT_WORKERS_2026_10_15.md §3.1, Phase A): the calling
//! agent, the leader, opens a worker: a new agent built from its own
//! definition, on the model it names, with no pane by default (parked, as a start makes
//! it) and in a pane to the right of its own when it asks for `pane: true`.
//! A worker is not a fork (the pane's Fork, an exact copy that carries the
//! conversation): it isn't among the leader's forks, and starts without the
//! leader's conversation or Personal Memory, with the leader's definition
//! (instructions, skills), Global Memory and, from the MCP server, the brief
//! it is sent as the leader's own message.
//!
//! Launching an agent spends tokens until someone stops it, so (§3.5): only
//! a verified agent spawns, host or container (a container leader gets container workers: same image,
//! each with its own container and workspace), a worker doesn't, a leader has at most
//! [`MAX_LIVE_WORKERS`], and unless the user's own turn asked for it the user is told first, in the
//! leader's pane, by a card with a countdown that goes ahead on its own (`announce_start`).

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;

use agentmux_common::api_types::SpawnAgentRequest;

use super::*;

mod container;
mod create;
pub(crate) mod import;
mod many;
pub(crate) mod route;
pub(super) mod team;
pub(crate) use create::handle_agent_create;
pub(crate) use import::handle_agent_import;
pub(crate) use many::handle_agent_spawn_many;

/// The worker pane's leader, `{agent, id, block_id}`: the leader's name, its
/// definition id and its pane. srv writes it when it opens the worker; no
/// client can (`browser_owner::srv_only_keys`).
pub(crate) const COACHED_BY_META_KEY: &str = "agent:coached_by";

/// Live workers a leader may have at once (§3.5).
pub(crate) const MAX_LIVE_WORKERS: usize = 12;

/// The agent that made this one with `Agents create`, `{agent, id}`, kept on the new agent's definition (agent
/// content) so that agent can delete it again (`Agents delete`). srv writes it; a client may not, and a fork does
/// not inherit it.
pub(crate) const CREATED_BY_CONTENT: &str = "agent:created_by";

/// Content only srv writes, and that a fork of the agent does not take along.
pub(crate) fn written_only_by_srv(content_type: &str) -> bool {
    content_type == WORKER_OF_CONTENT || content_type == CREATED_BY_CONTENT || content_type == crate::backend::model_gateway::launch::CONTENT_TYPE || content_type == crate::backend::model_gateway::switch::PREVIOUS_TYPE
        || content_type == crate::backend::model_gateway::launch::LEAVING_TYPE
        || content_type == crate::backend::storage::agents::FALLBACK_FOLDER_CONTENT
}

/// The agent that made `def_id`: the one that created it, or the leader it is a worker of.
pub(crate) fn creator_of(mstore: &Store, def_id: &str) -> Option<String> {
    let id_in = |content_type: &str| -> Option<String> {
        let content = mstore.agent_content_get(def_id, content_type).ok()??;
        let value: serde_json::Value = serde_json::from_str(&content.content).ok()?;
        value.get("id")?.as_str().map(str::to_string)
    };
    id_in(CREATED_BY_CONTENT).or_else(|| id_in(WORKER_OF_CONTENT))
}

/// `setagentcontent`'s check (a client's write): which agent a worker reports
/// to, and which agent made another, are srv's to write: clearing the first would let a worker spawn and free
/// its leader's place, and writing the second would let an agent delete one it did not make.
pub(crate) fn client_may_write_content(content_type: &str) -> Result<(), String> {
    if written_only_by_srv(content_type) {
        return Err(format!("{content_type} is written only by AgentMux itself"));
    }
    Ok(())
}

const MAX_NAME_CHARS: usize = 64;

#[derive(Debug, serde::Serialize)]
pub(crate) struct SpawnAgentResult {
    /// The worker's definition id.
    pub agent_id: String,
    pub name: String,
    /// What `Message` `send` addresses it by (its AGENTMUX_AGENT_ID).
    pub message_to: String,
    pub block_id: String,
    pub tab_id: String,
    pub provider: String,
    pub model: Option<String>,
    /// The model route it runs on (`Agents routes`); absent when it runs on its harness's own sign-in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub route: Option<String>,
    pub effort: Option<String>,
    /// The account it runs on: its name, and its id.
    pub account: String,
    pub account_id: String,
    /// Why it isn't on the account asked for or the leader's, when it isn't.
    pub account_note: Option<String>,
    /// Whether the user was shown a card with a countdown (the turn wasn't the user's own, and neither
    /// "Always" nor the "Agents may start agents" setting applied).
    pub asked_user: bool,
    /// `native` or `container`, and the image of a container agent.
    pub runtime: String,
    pub container_image: Option<String>,
}

/// `native` / `container` for a definition's `agent_type`, and its image when it has one.
fn runtime_of(def: &AgentDefinition) -> (String, Option<String>) {
    if def.runtime().is_container() {
        ("container".to_string(), Some(def.container_image.clone()).filter(|i| !i.is_empty()))
    } else {
        ("native".to_string(), None)
    }
}

#[derive(Debug)]
pub(crate) struct SpawnError {
    status: StatusCode,
    message: String,
}

fn refuse(status: StatusCode, message: impl Into<String>) -> SpawnError {
    SpawnError { status, message: message.into() }
}

pub(crate) async fn handle_agent_spawn(
    State(state): State<AppState>,
    caller: Option<axum::Extension<crate::server::caller::Caller>>,
    Json(req): Json<SpawnAgentRequest>,
) -> Response {
    match spawn_worker(&state, caller.as_deref(), req).await {
        Ok(result) => Json(json!(result)).into_response(),
        Err(e) => (e.status, Json(json!({ "error": e.message }))).into_response(),
    }
}

/// The leader as srv knows it: its pane and its definition.
struct Leader {
    block_id: String,
    def: AgentDefinition,
}

async fn spawn_worker(
    state: &AppState,
    caller: Option<&crate::server::caller::Caller>,
    req: SpawnAgentRequest,
) -> Result<SpawnAgentResult, SpawnError> {
    let leader = leader_of(state, caller, &req.auth)?;
    spawn_with(state, leader, &req, false).await
}

/// Open a worker for `leader` as `req` asks. `operator_approved`: the
/// operator made the decision beforehand (a job they created), so the user
/// isn't asked; the limits and the leader's checks still apply.
async fn spawn_with(
    state: &AppState,
    leader: Leader,
    req: &SpawnAgentRequest,
    operator_approved: bool,
) -> Result<SpawnAgentResult, SpawnError> {
    let brief = req.brief.trim();
    if brief.is_empty() {
        return Err(refuse(StatusCode::BAD_REQUEST, "INVALID_ARG: a brief is required: the worker's task, its first message"));
    }
    let name = req.name.as_deref().map(str::trim).filter(|n| !n.is_empty());
    if let Some(n) = name {
        if n.chars().count() > MAX_NAME_CHARS || n.chars().any(char::is_control) {
            return Err(refuse(StatusCode::BAD_REQUEST, format!("INVALID_ARG: a name is at most {MAX_NAME_CHARS} characters, on one line")));
        }
        if let Err(e) = crate::backend::reserved_names::check_all(&[n]) {
            return Err(refuse(StatusCode::BAD_REQUEST, format!("INVALID_ARG: {e}")));
        }
    }
    let (provider, mut runtime) = route::choose(state, &leader, &req.route, req.model.as_deref(), req.effort.as_deref())?;
    runtime.placement = container::decide_here(state, &req.container, &leader.def, &leader.def, &provider).await?;
    runtime.pane = req.pane;
    let tab_id = super::agent_block::resolve_tab_id_or_active(&state.mstore, &leader.block_id)
        .map_err(|e| refuse(StatusCode::CONFLICT, format!("NO_TAB: your pane isn't in a tab: {e}")))?;
    // Held until the worker's pane exists (or nothing was made), so a second
    // call counts it: parallel spawns can't each see room for one more.
    let lock = leader_lock(&leader.def.id);
    let _one_at_a_time = lock.lock().await;
    let live = live_workers_of(&state.mstore, &leader.def.id);
    if live >= MAX_LIVE_WORKERS {
        return Err(refuse(
            StatusCode::CONFLICT,
            format!(
                "TOO_MANY_WORKERS: you have {live} workers open, the most at once is {MAX_LIVE_WORKERS}; close one \
                 (Agents stop, then Agents delete; Stop pane for one with a pane) when its work is done, then spawn again"
            ),
        ));
    }

    let account = route::account(state, &leader, &provider, &runtime, req.account.as_deref())?;

    let asked_user = if operator_approved {
        false
    } else {
        consent(state, &leader, name, runtime.model.as_deref(), &runtime, &account, brief, &req.user_instruction).await?
    };

    let name = match name {
        Some(n) => n.to_string(),
        None => next_worker_name(&state.mstore, &leader.def.name, &std::collections::HashSet::new()),
    };
    let tab_id = team::tab_for(state, &leader, &tab_id, runtime.pane).await;
    let (worker, opened) = launch(state, &leader, &name, &tab_id, &runtime, &account, None).await?;
    tracing::info!(
        leader = %leader.def.name,
        worker = %worker.name,
        block_id = %opened.block_id,
        model = ?runtime.model,
        account = %account.label,
        switched = account.note.is_some(),
        asked_user,
        "agent.spawn: a worker was launched"
    );
    let (kind, container_image) = runtime_of(&worker);
    Ok(SpawnAgentResult {
        agent_id: worker.id,
        name: worker.name,
        message_to: worker.slug,
        block_id: opened.block_id,
        tab_id: opened.tab_id,
        provider: opened.provider,
        route: runtime.route.as_ref().map(|c| c.route.clone()),
        model: runtime.route.map(|c| c.model).or(runtime.model),
        effort: runtime.effort,
        account: account.label,
        account_id: account.id,
        account_note: account.note,
        asked_user,
        runtime: kind,
        container_image,
    })
}

/// Build the worker from the leader's definition and open it. A worker that
/// doesn't open is removed again, with any pane the open made before it
/// failed: the user didn't get a worker, so there is no definition of one in
/// My Agents and no marked pane taking up one of the leader's places.
async fn launch(
    state: &AppState,
    leader: &Leader,
    name: &str,
    tab_id: &str,
    runtime: &WorkerRuntime,
    account: &WorkerAccount,
    // The stand-in key a batch holds this worker's room under: it becomes the worker's own as soon as
    // the worker exists, so its start is the one that room is for.
    reserved: Option<&str>,
) -> Result<(AgentDefinition, AgentOpenResult), SpawnError> {
    let mut worker = crate::server::agent_handlers::copy_definition(
        &state.mstore,
        &state.id_store,
        &state.identity_store,
        &leader.def.id,
        name,
        false,
    )
    .map_err(|e| {
        let status = if e.contains("already exists") { StatusCode::CONFLICT } else { StatusCode::INTERNAL_SERVER_ERROR };
        refuse(status, e)
    })?;
    state.broker.publish_event::<crate::backend::mps_events::AgentsChanged>(&(), vec![], 0);
    if let Some(stand_in) = reserved {
        crate::server::agent_lifecycle::rekey_reservation(state, stand_in, &worker.id);
    }
    let set_up = set_up_worker(state, leader, &mut worker, runtime, account);
    let opened = match set_up {
        Ok(()) => open_worker(state, leader, &worker, tab_id, runtime).await,
        Err(e) => Err(e),
    };
    match opened {
        Ok(opened) => Ok((worker, opened)),
        Err(e) => {
            discard_worker(state, tab_id, &worker.id).await;
            crate::server::agent_lifecycle::release_start(state, &worker.id);
            Err(refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("the worker couldn't be opened, and was removed: {e}")))
        }
    }
}

/// Make the new definition `worker` the leader's worker: where it runs and on what, whose worker it is, its account, and
/// its row in My Agents.
fn set_up_worker(state: &AppState, leader: &Leader, worker: &mut AgentDefinition, runtime: &WorkerRuntime, account: &WorkerAccount) -> Result<(), String> {
    container::apply(state, worker, &runtime.placement)?;
    route::apply(state, worker, runtime)?;
    state
        .mstore
        .agent_content_set(&crate::backend::storage::store::AgentContent {
            agent_id: worker.id.clone(),
            content_type: WORKER_OF_CONTENT.to_string(),
            content: json!({ "agent": leader.def.name, "id": leader.def.id }).to_string(),
            updated_at: agentmux_common::time::now_ms(),
        })
        .map_err(|e| format!("mark it as a worker: {e}"))?;
    if !account.id.is_empty() {
        state
            .identity_store
            .agent_identity_link(&worker.id, &account.id, &account.provider)
            .map_err(|e| format!("link its account: {e}"))?;
    }
    // My Agents lists agents with a name row, not bare definitions. Without it the worker still works, and the list gives it one later.
    match state.mstore.instance_name_if_unnamed(&worker.id, &account.id) {
        // A list that is already open looks again only when told, and what it was told at the copy came before this row.
        Ok(_) => state.broker.publish_event::<crate::backend::mps_events::AgentsChanged>(&(), vec![], 0),
        Err(e) => tracing::warn!(agent = %worker.id, error = %e, "agent.spawn: the worker is not listed in My Agents yet"),
    }
    Ok(())
}

/// The verified caller, if it may spawn: an agent's own pane, host or container, not a
/// worker's.
fn leader_of(
    state: &AppState,
    caller: Option<&crate::server::caller::Caller>,
    auth: &agentmux_common::api_types::UiAutomationAuth,
) -> Result<Leader, SpawnError> {
    let block_id = crate::server::ui_handlers::verified_block_id(state, caller, auth)
        .map_err(|e| refuse(StatusCode::UNAUTHORIZED, format!("could not verify which agent is asking: {e}")))?;
    leader_at(state, block_id)
}

/// The leader whose pane is `block_id`, if it may spawn: an agent of any kind, host or container, not a
/// worker. A container leader's worker is a container worker (`copy_definition` keeps the type and the image).
fn leader_at(state: &AppState, block_id: String) -> Result<Leader, SpawnError> {
    let block = state
        .mstore
        .get::<Block>(&block_id)
        .ok()
        .flatten()
        .ok_or_else(|| refuse(StatusCode::CONFLICT, "NOT_AN_AGENT_PANE: your pane is gone"))?;
    let def_id = obj::meta_get_string(&block.meta, "agentId", "");
    // Its pane's mark, or its definition's: a worker reopened from My Agents
    // has only the latter.
    if block.meta.get(COACHED_BY_META_KEY).is_some_and(|v| !v.is_null()) || worker_of(&state.mstore, &def_id).is_some() {
        return Err(refuse(
            StatusCode::FORBIDDEN,
            "WORKER_CANNOT_SPAWN: you are a worker; only the agent that coaches you can start workers",
        ));
    }
    let def = state
        .mstore
        .agent_def_list()
        .map_err(|e| refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("agent.spawn: {e}")))?
        .into_iter()
        .find(|d| !def_id.is_empty() && d.id == def_id)
        .ok_or_else(|| refuse(StatusCode::CONFLICT, "NOT_AN_AGENT_PANE: your pane isn't an agent from My Agents"))?;
    Ok(Leader { block_id, def })
}

/// Open a worker for the job whose leader is `leader_uid`, from its running
/// pane: the same path as an agent's `spawn`, without asking the user, since
/// the operator created the job. `MAX_LIVE_WORKERS` and "workers can't
/// spawn" apply.
pub(crate) async fn spawn_for_job(
    state: &AppState,
    leader_uid: &str,
    brief: &str,
    model: Option<String>,
    account: Option<String>,
) -> Result<SpawnAgentResult, String> {
    spawn_beside_leader(state, leader_uid, brief, model, account, true).await
}

/// Open a worker for a drone's Spawn block: the path of [`spawn_for_job`], but the person is told first,
/// by the card with a countdown that goes ahead on its own, unless their settings already allow agents to start
/// agents. A drone run isn't known to be one the operator started, so the block doesn't count as their approval.
pub(crate) async fn spawn_for_drone(
    state: &AppState,
    leader_uid: &str,
    brief: &str,
    model: Option<String>,
    account: Option<String>,
) -> Result<SpawnAgentResult, String> {
    spawn_beside_leader(state, leader_uid, brief, model, account, false).await
}

async fn spawn_beside_leader(
    state: &AppState,
    leader_uid: &str,
    brief: &str,
    model: Option<String>,
    account: Option<String>,
    operator_approved: bool,
) -> Result<SpawnAgentResult, String> {
    let block_id = state
        .reactive_handler
        .block_for_uid(leader_uid)
        .ok_or_else(|| "the leader isn't running: start it, or the worker has no pane to open beside".to_string())?;
    let leader = leader_at(state, block_id).map_err(|e| e.message)?;
    let req = SpawnAgentRequest {
        auth: agentmux_common::api_types::UiAutomationAuth { agent_id: leader.def.name.clone(), ts_secs: 0, sig: String::new() },
        name: None,
        model,
        effort: None,
        account,
        brief: brief.to_string(),
        container: Default::default(),
        route: Default::default(),
        // A job's or a drone's worker is the operator's own setup, not an agent's call: it keeps its pane.
        pane: true,
        user_instruction: String::new(),
    };
    spawn_with(state, leader, &req, operator_approved).await.map_err(|e| e.message)
}

/// The account and provider the next worker of a `spawn` job led by
/// `leader_uid` would run on (`choose_account`), without opening it: what the
/// spending caps weigh before the run starts (jobs spec §5.3). `None` when
/// the leader isn't running or no account can take a worker.
pub(crate) fn account_for_job(state: &AppState, leader_uid: &str, requested: Option<&str>) -> Option<(String, String)> {
    let block_id = state.reactive_handler.block_for_uid(leader_uid)?;
    let leader = leader_at(state, block_id).ok()?;
    let provider = state.id_store.resolve_effective_provider_id(&leader.def);
    let account = choose_account_for(state, &leader, &provider, requested, leader.def.runtime().is_container()).ok()?;
    Some((account.id, account.provider))
}

/// The worker's remembered runtime (`agentlastruntime`): the leader's, with
/// the requested model and effort over it.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct WorkerRuntime {
    /// The normalized JSON to store; empty when there is nothing to remember.
    stored: String,
    model: Option<String>,
    effort: Option<String>,
    /// Where it runs, when it was asked for (`runtime`, `container_image`, `memory_mb`, `cpus`).
    placement: container::Placement,
    /// The model route and model it runs on, when it has one (`Agents routes`).
    route: Option<crate::backend::model_gateway::launch::Choice>,
    /// What the approval says about that route and who pays.
    route_line: String,
    /// The route was named, or differs from the leader's: the person is asked even when their own turn asked for the
    /// worker, because their words asked for a worker and not for spending their key.
    route_asked: bool,
    /// Its harness, when that is not its leader's.
    harness: Option<String>,
    /// Shown in a pane beside its leader's. Not the default: an agent that starts another gets it running with no pane (parked)
    /// unless it asks for one (`pane: true`).
    pane: bool,
}

pub(crate) fn worker_runtime(
    provider: &str,
    leader_runtime: &str,
    model: Option<&str>,
    effort: Option<&str>,
) -> Result<WorkerRuntime, String> {
    use crate::backend::agent_runtime::Remembered;
    let model = model.map(str::trim).filter(|m| !m.is_empty());
    let effort = effort.map(str::trim).filter(|e| !e.is_empty());
    let leader = Remembered::parse(provider, leader_runtime);
    if provider != "claude" {
        if model.is_some() || effort.is_some() {
            return Err(format!("a model and effort can be chosen only for a Claude worker for now; this agent runs {provider}"));
        }
        return Ok(WorkerRuntime::default());
    }
    let mut obj = serde_json::Map::new();
    if let Some(mode) = &leader.permission_mode {
        obj.insert("permissionMode".into(), json!(mode));
    }
    if let Some(m) = model.map(str::to_string).or(leader.model.clone()) {
        obj.insert("model".into(), json!(m));
    }
    if let Some(e) = effort.map(str::to_string).or(leader.effort.clone()) {
        obj.insert("effort".into(), json!(e));
    }
    let raw = serde_json::Value::Object(obj).to_string();
    // What a launch will read back: a value it would drop is refused here.
    let parsed = Remembered::parse(provider, &raw);
    if model.is_some() && parsed.model.as_deref() != model {
        return Err(format!("unknown model {:?}: use opus, sonnet, haiku or a claude-… model id", model.unwrap_or("")));
    }
    if effort.is_some() && parsed.effort.as_deref() != effort {
        return Err(format!("unknown effort {:?}: use low, medium, high, xhigh or max", effort.unwrap_or("")));
    }
    let stored = crate::backend::storage::agents::normalize_last_runtime(&raw)?;
    Ok(WorkerRuntime { stored, model: parsed.model, effort: parsed.effort, ..Default::default() })
}

/// One spawn at a time per leader, from counting its workers to opening the
/// new one, including the wait for the user. Like `agent_open`'s locks, it
/// serializes only this process's calls.
static LEADER_LOCKS: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<String, std::sync::Arc<tokio::sync::Mutex<()>>>>,
> = std::sync::LazyLock::new(Default::default);

pub(crate) fn leader_lock(leader_def_id: &str) -> std::sync::Arc<tokio::sync::Mutex<()>> {
    let mut locks = LEADER_LOCKS.lock().unwrap_or_else(|e| e.into_inner());
    locks.entry(leader_def_id.to_string()).or_default().clone()
}

/// The account a worker runs on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WorkerAccount {
    pub id: String,
    /// Its name as the user sees it (display name, email, else name).
    pub label: String,
    /// The link's provider, the leader's.
    pub provider: String,
    /// Why it isn't the account asked for or the leader's, when it isn't.
    pub note: Option<String>,
}

/// The account to run the worker on (§3.5): the one asked for, else the
/// leader's, else, when the leader's can't run (`account_blocks`), the first
/// of the user's other accounts for the provider that can, with a note
/// saying why. Refused when the one asked for can't run, or none can.
fn choose_account(state: &AppState, leader: &Leader, provider: &str, requested: Option<&str>) -> Result<WorkerAccount, SpawnError> {
    choose_account_for(state, leader, provider, requested, false)
}

/// [`choose_account`] for a worker that runs in a container when `container` is set. A container agent signs in on its own
/// (`container::own_login`), so another account's sign-in says nothing of it: when the leader's account can't run, the worker
/// is not put on another account for the leader, which could have no container sign-in. It is refused with the reason, and
/// the leader names an account (`account`) when it knows the container is signed in there.
fn choose_account_for(state: &AppState, leader: &Leader, provider: &str, requested: Option<&str>, container: bool) -> Result<WorkerAccount, SpawnError> {
    use crate::backend::providers::resolve_provider_alias;
    let provider = resolve_provider_alias(provider).to_string();
    // The channel's own accounts and their sign-in state: what a spawn can
    // launch with (`resolve_account_for_spawn` reads `id_store` only). The
    // global mirror can list an account signed in only in another channel.
    let accounts: Vec<IdentityAccount> = state
        .id_store
        .identity_list(None)
        .map_err(|e| refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("agent.spawn: accounts: {e}")))?
        .into_iter()
        .filter(|a| resolve_provider_alias(&a.provider) == provider)
        .collect();
    let blocked = account_blocks(state, &accounts);
    let pick = |a: &IdentityAccount, note: Option<String>| WorkerAccount {
        id: a.id.clone(),
        label: account_label_in(a, &accounts),
        provider: provider.clone(),
        note,
    };
    let usable = || accounts.iter().find(|o| !blocked.contains_key(&o.id));
    if let Some(wanted) = requested.map(str::trim).filter(|w| !w.is_empty()) {
        let Some(a) = accounts.iter().find(|a| account_matches(a, wanted, &accounts)) else {
            let known: Vec<String> = accounts.iter().map(|a| account_label_in(a, &accounts)).collect();
            return Err(refuse(
                StatusCode::BAD_REQUEST,
                format!("UNKNOWN_ACCOUNT: no {provider} account {wanted:?}; the user's are: {}", known.join(", ")),
            ));
        };
        if let Some(why) = blocked.get(&a.id) {
            return Err(refuse(
                StatusCode::CONFLICT,
                format!("ACCOUNT_CANT_RUN: {} {why}; name another account, or leave account out", account_label_in(a, &accounts)),
            ));
        }
        return Ok(pick(a, None));
    }
    let leader_account = crate::identity::resolver::effective_identity_links(&state.mstore, &state.identity_store, &leader.def)
        .unwrap_or_default()
        .into_iter()
        .filter(|l| resolve_provider_alias(&l.provider) == provider)
        .find_map(|l| accounts.iter().find(|a| a.id == l.account_id));
    match (leader_account, usable()) {
        (Some(a), _) if !blocked.contains_key(&a.id) => Ok(pick(a, None)),
        (Some(a), Some(_)) if container => Err(refuse(
            StatusCode::CONFLICT,
            format!(
                "NO_ACCOUNT: your account {} {}; a container agent signs in on its own, so it is not put on another account for you. Name an account (account) that is signed in inside its container, or wait",
                account_label_in(a, &accounts),
                blocked[&a.id]
            ),
        )),
        (Some(a), Some(other)) => {
            let note = format!("Your account {} {}, so it runs on {} instead.", account_label_in(a, &accounts), blocked[&a.id], account_label_in(other, &accounts));
            Ok(pick(other, Some(note)))
        }
        (Some(a), None) => Err(refuse(
            StatusCode::CONFLICT,
            format!("NO_ACCOUNT: your account {} {}, and none of the user's other {provider} accounts can run", account_label_in(a, &accounts), blocked[&a.id]),
        )),
        (None, Some(other)) => Ok(pick(other, Some(format!("You have no {provider} account linked, so it runs on {}.", account_label_in(other, &accounts))))),
        (None, None) => Err(refuse(StatusCode::CONFLICT, format!("NO_ACCOUNT: none of the user's {provider} accounts can run"))),
    }
}

/// The accounts that can't take a worker now, and why: signed out (its
/// status), or a pane on it whose last run ended on the plan's usage limit or
/// a refused sign-in (`agent:last_failure`, which its next clean turn clears).
/// A usage limit counts until its reset, when one is known, even with the
/// pane still open (SPEC_UNRESPONSIVE_AGENTS_2026_10_23.md §6.3).
pub(crate) fn account_blocks(state: &AppState, accounts: &[IdentityAccount]) -> std::collections::HashMap<String, String> {
    account_blocks_at(state, accounts, agentmux_common::time::now_ms_u64())
}

/// [`account_blocks`] at `now_ms`.
pub(crate) fn account_blocks_at(state: &AppState, accounts: &[IdentityAccount], now_ms: u64) -> std::collections::HashMap<String, String> {
    use crate::agents::failure::FailureClass;
    let mut blocked = std::collections::HashMap::new();
    for a in accounts {
        if agentmux_common::sign_in::status_blocks_agent(&a.status) {
            blocked.insert(a.id.clone(), "needs the user to sign in again".to_string());
        }
    }
    let Ok(blocks) = super::agent_block::blocks_in_tabs_or_parked(&state.mstore) else {
        return blocked;
    };
    for (block, _) in blocks {
        // A container agent's refused sign-in is its own: it blocks no account for the host's agents (`counts_against_account`).
        let failure = crate::backend::agent_state::failure_of_block(&block).filter(|f| crate::backend::agent_state::counts_against_account(&block, f));
        // A model route out of credits is the route key's balance, not the plan's quota (as `blocking_failure` has it).
        let failure = failure.filter(|f| !(f.code == FailureClass::UsageLimit && f.title == crate::agents::failure::ROUTE_CREDITS_TITLE));
        let why = match failure.map(|f| (f.code, f.resets_at_ms)) {
            Some((FailureClass::UsageLimit, reset)) if reset.is_none_or(|r| r > now_ms) => {
                "is out of quota (a pane on it hit the plan's usage limit)"
            }
            Some((FailureClass::Auth, _)) => "had its sign-in refused",
            Some((FailureClass::AccountRefused, _)) => "was refused by its provider (no license, or not eligible)",
            _ => continue,
        };
        // The account that run was on (the rule `unavailable_of_block` shares).
        for account in crate::backend::agent_state::run_accounts_of_block(&state.identity_store, &block) {
            if accounts.iter().any(|a| a.id == account) {
                blocked.entry(account).or_insert_with(|| why.to_string());
            }
        }
    }
    blocked
}

/// `agent:last_failure` (`blockcontroller::core::META_LAST_FAILURE`).
#[cfg(test)]
const LAST_FAILURE_META_KEY: &str = "agent:last_failure";

/// The leader a worker belongs to, and the content type that records it. They live in
/// `backend::agent_seat`, which reads them without naming `server/`.
pub(crate) use crate::backend::agent_seat::{worker_of, WORKER_OF_CONTENT};
/// The account a pane's run launched on (`agent_state::RUN_ACCOUNT_META_KEY`).
pub(crate) use crate::backend::agent_state::RUN_ACCOUNT_META_KEY;

/// [`account_label`] with the organisation's name after it (`a@x.com (Acme Team)`) while another account
/// of the provider (`all`) has the same email. Never a number.
pub(crate) fn account_label_in(a: &IdentityAccount, all: &[IdentityAccount]) -> String {
    crate::identity::account_names::label_in(a, &account_label(a), all)
}

/// What a person sees for an account: an API key by its name; a sign-in by its address, whatever name
/// it was given, and by its name only while it has none.
pub(crate) fn account_label(a: &IdentityAccount) -> String {
    if crate::backend::storage::identities::is_api_key(a) {
        return crate::backend::storage::identities::key_name(a);
    }
    let address = crate::backend::storage::identities::shown_address(a).unwrap_or("");
    // Copilot reports a user name and no address: it stands in while there is none.
    let reported = a.context.get("email").and_then(|e| e.as_str()).unwrap_or("").trim();
    [address, reported, a.display_name.as_str(), a.name.as_str()]
        .into_iter()
        .find(|s| !s.trim().is_empty())
        .unwrap_or(&a.id)
        .to_string()
}

/// `wanted` names `a`: its id, name, display name or email, ignoring case.
fn account_matches(a: &IdentityAccount, wanted: &str, all: &[IdentityAccount]) -> bool {
    crate::identity::account_names::names(a, wanted, all)
}

/// "<Leader> worker N", the first N no agent is named.
fn next_worker_name(mstore: &Store, leader: &str, also_taken: &std::collections::HashSet<String>) -> String {
    let mut taken: std::collections::HashSet<String> =
        mstore.agent_def_list().unwrap_or_default().into_iter().map(|d| d.name.to_lowercase()).collect();
    taken.extend(also_taken.iter().cloned());
    (1..)
        .map(|n| format!("{leader} worker {n}"))
        .find(|n| !taken.contains(&n.to_lowercase()))
        .unwrap_or_default()
}

/// One of a leader's workers, for `Agents` `workers` (§3.4).
#[derive(Debug, serde::Serialize, PartialEq)]
pub(crate) struct WorkerSummary {
    pub name: String,
    /// What `Message` `send` addresses it by.
    pub message_to: String,
    pub agent_id: String,
    pub block_id: String,
    /// working | waiting | idle | stopped | error | limited | signed_out, and
    /// since when (unix ms); absent while srv has no controller for the pane.
    pub state: Option<crate::backend::agent_state::AgentState>,
    pub since_ms: Option<u64>,
    /// Why it can't work while `limited` or `signed_out`: `{state, code,
    /// title, resets_at_ms, since_ms}`, never the account; otherwise null.
    pub unavailable: Option<crate::backend::agent_state::Unavailable>,
    /// When it last messaged the leader (unix ms), since srv started.
    pub last_report_ms: Option<u64>,
}

/// `POST /api/v1/agent/workers`: the caller's own open workers. A caller that
/// isn't a leader gets an empty list.
pub(crate) async fn handle_agent_workers(
    State(state): State<AppState>,
    caller: Option<axum::Extension<crate::server::caller::Caller>>,
    Json(req): Json<agentmux_common::api_types::AgentWorkersRequest>,
) -> Response {
    let block_id = match crate::server::ui_handlers::verified_block_id(&state, caller.as_deref(), &req.auth) {
        Ok(b) => b,
        Err(e) => {
            let error = format!("could not verify which agent is asking: {e}");
            return (StatusCode::UNAUTHORIZED, Json(json!({ "error": error }))).into_response();
        }
    };
    let mstore = state.mstore.clone();
    let listed = tokio::task::spawn_blocking(move || {
        let leader = mstore
            .get::<Block>(&block_id)
            .ok()
            .flatten()
            .map(|b| obj::meta_get_string(&b.meta, "agentId", ""))
            .unwrap_or_default();
        crate::backend::worker_notes::absorb(&crate::backend::reactive::get_global_handler().get_audit_log(usize::MAX));
        workers_of(&mstore, &leader)
    })
    .await
    .unwrap_or_default();
    Json(json!({ "workers": listed })).into_response()
}

/// `leader_def_id`'s workers open in a tab or parked: panes marked as its (on the pane
/// or on their definition), with their state and last report.
pub(crate) fn workers_of(mstore: &Store, leader_def_id: &str) -> Vec<WorkerSummary> {
    if leader_def_id.is_empty() {
        return Vec::new();
    }
    let Ok(in_tabs_or_parked) = super::agent_block::blocks_in_tabs_or_parked(mstore) else {
        return Vec::new();
    };
    let defs = mstore.agent_def_list().unwrap_or_default();
    let blocks: Vec<Block> = in_tabs_or_parked.into_iter().map(|(b, _)| b).collect();
    let leader_panes: Vec<String> = blocks
        .iter()
        .filter(|b| obj::meta_get_string(&b.meta, "agentId", "") == leader_def_id)
        .map(|b| b.oid.clone())
        .collect();
    blocks
        .iter()
        .filter_map(|b| {
            let def_id = obj::meta_get_string(&b.meta, "agentId", "");
            let marked = coached_by_id(&b.meta) == Some(leader_def_id) || worker_of(mstore, &def_id).as_deref() == Some(leader_def_id);
            if def_id.is_empty() || !marked {
                return None;
            }
            let def = defs.iter().find(|d| d.id == def_id)?;
            let status = crate::backend::agent_state::agent_status_of_block(mstore, &b.oid);
            let unavailable = crate::backend::agent_state::unavailable_of_block(mstore, None, &b.oid, agentmux_common::time::now_ms_u64());
            let last_report_ms = crate::backend::worker_notes::last_report(&def.slug, &leader_panes);
            Some(WorkerSummary {
                name: def.name.clone(),
                message_to: def.slug.clone(),
                agent_id: def.id.clone(),
                block_id: b.oid.clone(),
                state: status.map(|s| s.state),
                since_ms: status.map(|s| s.since_ms),
                unavailable,
                last_report_ms,
            })
        })
        .collect()
}

/// How many open panes `leader_def_id` coaches: workers in some tab, or parked (still running).
pub(crate) fn live_workers_of(mstore: &Store, leader_def_id: &str) -> usize {
    let Ok(blocks) = super::agent_block::blocks_in_tabs_or_parked(mstore) else {
        return 0;
    };
    // A pane is the leader's worker by its mark, or by its definition's (a
    // worker reopened from My Agents).
    let mut leader_of_def: std::collections::HashMap<String, Option<String>> = std::collections::HashMap::new();
    blocks
        .iter()
        .map(|(b, _)| b)
        .filter(|b| {
            if coached_by_id(&b.meta) == Some(leader_def_id) {
                return true;
            }
            let def = obj::meta_get_string(&b.meta, "agentId", "");
            !def.is_empty() && leader_of_def.entry(def.clone()).or_insert_with(|| worker_of(mstore, &def)).as_deref() == Some(leader_def_id)
        })
        .count()
}

fn coached_by_id(meta: &MetaMapType) -> Option<&str> {
    meta.get(COACHED_BY_META_KEY)?.get("id")?.as_str()
}

/// Tell the person in the leader's pane that it starts agents, and whether it may go ahead
/// (docs/specs/SPEC_AGENT_SPAWN_NOTICE_IN_THE_PANE_2026_11_08.md). Nothing waits for a click:
/// - the person's own turn asked for it and the agent chose no route (the `QuitSelf` rule,
///   `self_quit::gate`), the "Agents may start agents" setting is on, or the person said Always to
///   this leader: a one-line notice, and it goes ahead;
/// - otherwise a card with a countdown (Stop it, Start now, Always allow), and it goes ahead when
///   the countdown ends. With no window connected there is no one to stop it, so it goes ahead.
///
/// `Err` when the person stopped it, or the leader is gone. Returns whether a card was shown.
pub(super) async fn announce_start(
    state: &AppState,
    leader: &Leader,
    user_instruction: &str,
    route_asked: bool,
    headline: String,
    body: String,
    quote: &str,
) -> Result<bool, SpawnError> {
    announce_card(crate::sagas::agent_notice::Kind::Spawn, state, leader, user_instruction, route_asked, headline, body, quote).await
}

/// `announce_start`, saying what kind of card it is: an import starts nothing, and its card must not say it does.
#[allow(clippy::too_many_arguments)]
pub(super) async fn announce_card(
    kind: crate::sagas::agent_notice::Kind,
    state: &AppState,
    leader: &Leader,
    user_instruction: &str,
    route_asked: bool,
    headline: String,
    body: String,
    quote: &str,
) -> Result<bool, SpawnError> {
    use crate::sagas::agent_notice::{self, Go, Notice, Outcome, Waiver};
    let provenance = blockcontroller::get_controller(&leader.block_id).and_then(|c| c.turn_provenance());
    let gate = crate::sagas::self_quit::gate(provenance.as_ref(), user_instruction);
    let waived = if gate.is_ok() && !route_asked {
        Some(Waiver::UserTurn)
    } else if agents_may_start_agents(state) {
        Some(Waiver::Setting)
    } else {
        None
    };
    let notice = Notice {
        kind,
        block_id: leader.block_id.clone(),
        agent_id: leader.def.id.clone(),
        agent: leader.def.name.clone(),
        connection: String::new(),
        headline,
        body,
        quote: if quote.trim().is_empty() { String::new() } else { one_line(quote, 400) },
        always_label: format!("Always allow {} to start agents", one_line(&leader.def.name, 40)),
        waived,
    };
    match agent_notice::announce(state, notice, || requester_here(state, &leader.block_id)).await {
        Outcome::Go(Go::Waived(_) | Go::Granted | Go::Headless) => Ok(false),
        Outcome::Go(_) => Ok(true),
        Outcome::Stopped => Err(refuse(StatusCode::FORBIDDEN, "NOT_ALLOWED: the user stopped it, so nothing was started")),
        Outcome::Gone => Err(refuse(StatusCode::CONFLICT, "NOT_AN_AGENT_PANE: your pane was closed before the start, so nothing was started")),
    }
}

/// `agent:maystartagents`: the person turned on "Agents may start agents" in Settings, so no
/// agent's start shows a card.
pub(crate) const SETTING_MAY_START_AGENTS: &str = "agent:maystartagents";

fn agents_may_start_agents(state: &AppState) -> bool {
    state.config_watcher.get_settings().extra.get(SETTING_MAY_START_AGENTS).and_then(serde_json::Value::as_bool).unwrap_or(false)
}

/// Whether the requester is still there to start things for: its pane exists and its agent was not
/// stopped since (an explicit stop keeps the pane). A parked agent's pane exists and it still runs.
pub(crate) fn requester_here(state: &AppState, block_id: &str) -> bool {
    state.mstore.get::<Block>(block_id).ok().flatten().is_some() && !super::agent_attach::stopped_this_run(block_id)
}

/// What the person is shown about one worker.
async fn consent(
    state: &AppState,
    leader: &Leader,
    name: Option<&str>,
    model: Option<&str>,
    runtime: &WorkerRuntime,
    account: &WorkerAccount,
    brief: &str,
    user_instruction: &str,
) -> Result<bool, SpawnError> {
    let who = match name {
        Some(n) => format!("a new agent, {}", one_line(n, 60)),
        None => "a new agent".to_string(),
    };
    let headline = format!("{} is starting {who}", one_line(&leader.def.name, 60));
    announce_start(state, leader, user_instruction, runtime.route_asked, headline, consent_message(name, model, runtime, account), brief).await
}

/// The facts of a start, from srv's record: its model, placement, who pays.
fn consent_message(name: Option<&str>, model: Option<&str>, runtime: &WorkerRuntime, account: &WorkerAccount) -> String {
    let who = match name {
        Some(n) => one_line(n, 60),
        None => "A new agent".to_string(),
    };
    let on = model.map(|m| format!(" on {}", one_line(m, 40))).unwrap_or_default();
    let on = format!("{on}{}", runtime.placement.describe());
    let note = account.note.as_deref().map(|n| format!(" {}", one_line(n, 200))).unwrap_or_default();
    let paid_by = if account.id.is_empty() { runtime.route_line.clone() } else { format!(" It runs on the account {}.{note}", one_line(&account.label, 80)) };
    format!("{who}{on}, from its leader's instructions, in the leader's team tab.{} It spends tokens until it is stopped.", if paid_by.trim().is_empty() { String::new() } else { format!(" {}", paid_by.trim()) })
}

/// `s` on one line, at most `max` characters.
fn one_line(s: &str, max: usize) -> String {
    let flat = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= max {
        flat
    } else {
        format!("{}…", flat.chars().take(max).collect::<String>())
    }
}

/// What opening a worker asks of `agent.open`: its command and the pane's mark. With no pane (the default) the open is a start, as
/// `Agents start` makes one: the worker's block is parked and nothing is placed in the layout. With a pane it goes right of the
/// leader's, when that pane is in the tab (a team tab has its own layout). Either way the block is marked as the leader's worker
/// from the moment it exists.
fn worker_open_plan(leader: &Leader, worker: &AgentDefinition, tab_id: &str, pane: bool, leader_in_tab: bool) -> (CommandAgentOpenData, MetaMapType) {
    let mut meta = MetaMapType::new();
    meta.insert(COACHED_BY_META_KEY.to_string(), json!({ "agent": leader.def.name, "id": leader.def.id, "block_id": leader.block_id }));
    if !pane {
        meta.extend(super::agent_attach::start_markers());
    }
    let beside = pane && leader_in_tab;
    let cmd = CommandAgentOpenData {
        agent_id: worker.id.clone(),
        tab_id: Some(tab_id.to_string()),
        split_direction: beside.then(|| "right".to_string()),
        split_reference_block_id: beside.then(|| leader.block_id.clone()),
        focus: Some(false),
        into_block_id: None,
    };
    (cmd, meta)
}

/// Remember the worker's runtime, then open it in `tab_id` (right of the leader's pane when that pane
/// is in the tab), marked as the leader's worker from the moment its block exists.
async fn open_worker(
    state: &AppState,
    leader: &Leader,
    worker: &AgentDefinition,
    tab_id: &str,
    runtime: &WorkerRuntime,
) -> Result<AgentOpenResult, String> {
    if !runtime.stored.is_empty() {
        state
            .mstore
            .agent_last_runtime_set(&worker.id, &runtime.stored)
            .map_err(|e| format!("remember its model: {e}"))?;
    }
    let leader_in_tab = resolve_tab_id_for_block(&state.mstore, &leader.block_id).is_ok_and(|t| t == tab_id);
    let (cmd, meta) = worker_open_plan(leader, worker, tab_id, runtime.pane, leader_in_tab);
    super::agent_open::open_agent_inner(state, cmd, None, meta).await
}

/// Remove a worker whose open failed: the pane the open may have made in
/// `tab_id` before failing (closed as any pane is, `delete_block`), then the
/// agent itself, as the `deleteagent` RPC deletes one.
async fn discard_worker(state: &AppState, tab_id: &str, def_id: &str) {
    if let Ok(Some(block)) = super::find_agent_block(&state.mstore, tab_id, def_id) {
        if let Err(e) = crate::sagas::delete_block::run(state, tab_id.to_string(), block.oid.clone()).await {
            tracing::warn!(def_id, block_id = %block.oid, error = %e, "agent.spawn: the unopened worker's pane is left behind");
        }
    }
    // The whole delete the `deleteagent` RPC runs: the open may have got as far as a gateway token or a container's storage.
    if let Err(e) = crate::server::agent_handlers::delete_agent_definition(state, def_id, "agent.spawn").await {
        tracing::warn!(def_id, error = %e, "agent.spawn: the unopened worker is left behind");
    }
}

#[cfg(test)]
#[path = "tests/agent_spawn_tests.rs"]
mod tests;

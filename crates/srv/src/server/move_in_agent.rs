// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The Move in MuxAPI actions (SPEC_MOVE_IN_MIGRATION_2026_12_11.md §15): the `MoveIn` tool's five actions,
//! served by the host's route so a native or container agent asks the host to do the reads and writes. Each
//! action calls the same handler the panel calls. The person is asked in the agent's pane where the panel
//! would ask (a dry run's consent once, each costed step of `run`, and `undo`), and the answer is kept with
//! the plan it was given for. A container agent reaches this route on the host it is attached to, which is
//! the person's own host; there is no way to aim an action at another machine.

use std::path::Path;

use axum::body::to_bytes;
use axum::extract::{Extension, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::backend::base::get_mux_data_dir;
use crate::backend::move_in::{inventory, plan, team};
use crate::sagas::agent_notice::{self, Go, Kind, Notice, Outcome, Waiver};
use crate::server::app_api::agent_block::agent_blocks_by_uid;
use crate::server::app_api::agent_spawn;
use crate::server::caller::Caller;
use crate::server::move_in_handlers::{
    self, CreateBody, DomainsBody, DomainsEditBody, DreamBody, DreamsBody, DryRunBody, IngestBody, StatusBody,
    TeamBody, TeamEditBody, UndoBody,
};
use crate::server::AppState;

/// What the `MoveIn` tool sends. Every field is optional except `action`; each action reads only what it needs.
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ActionBody {
    action: String,
    #[serde(default)]
    plan_id: String,
    #[serde(default)]
    tools: Vec<String>,
    #[serde(default)]
    extra_folders: Vec<String>,
    #[serde(default)]
    exclusions: Vec<String>,
    #[serde(default)]
    model: bool,
    #[serde(default)]
    domain_edits: Vec<Value>,
    #[serde(default)]
    team_edits: Vec<Value>,
    #[serde(default)]
    dream: bool,
    #[serde(default)]
    keep_agents: bool,
    #[serde(default)]
    user_instruction: String,
    #[serde(default)]
    reason: String,
    /// This agent's own block id (the MCP context): where the approval card is shown.
    #[serde(default)]
    block_id: String,
}

/// Who asked, and where the person is asked. The pane is resolved only when an action shows a card, so
/// `plan` and `status` work for an agent without a pane.
struct Asker {
    agent_id: String,
    name: String,
    requested_block: String,
    requested_by: String,
    reason: String,
}

impl Asker {
    fn resolve(state: &AppState, caller: Option<&Caller>, block_id: &str, reason: &str) -> Result<Self, Response> {
        let uid = caller
            .and_then(|c| c.uid())
            .map(str::to_string)
            .ok_or_else(|| fail(StatusCode::FORBIDDEN, "Move in is an agent action: it needs the agent's own token"))?;
        let def = state
            .mstore
            .agent_def_get(&uid)
            .ok()
            .flatten()
            .ok_or_else(|| fail(StatusCode::NOT_FOUND, "the agent this token names is no longer here"))?;
        let slug = if def.slug.trim().is_empty() { def.id.clone() } else { def.slug.clone() };
        Ok(Self {
            agent_id: def.id.clone(),
            name: def.name.clone(),
            requested_block: block_id.trim().to_string(),
            requested_by: format!("{} ({})", def.name, slug),
            reason: reason.trim().to_string(),
        })
    }

    /// This agent's pane to show the approval card in: the block id the tool sent when it is one of this
    /// agent's panes, else its first pane when none was sent.
    fn pane(&self, state: &AppState) -> Result<String, Response> {
        let blocks = agent_blocks_by_uid(&state.mstore, &self.agent_id).unwrap_or_default();
        if self.requested_block.is_empty() {
            return blocks.first().map(|b| b.block.oid.clone()).ok_or_else(|| {
                fail(
                    StatusCode::CONFLICT,
                    "Move in asks the person in your agent pane, and this agent has no open pane: open it in a pane and retry",
                )
            });
        }
        blocks
            .iter()
            .find(|b| b.block.oid.as_str() == self.requested_block)
            .map(|b| b.block.oid.clone())
            .ok_or_else(|| fail(StatusCode::BAD_REQUEST, "Move in: that block id is not one of your agent panes"))
    }

    /// Ask the person in this agent's pane, unless their own turn asked for it. Returns the outcome and
    /// whether it lets the action run, with how the answer was given.
    async fn ask(
        &self,
        state: &AppState,
        user_instruction: &str,
        headline: &str,
        body: String,
    ) -> Result<(Outcome, bool, &'static str), Response> {
        let block_id = self.pane(state)?;
        let waived = waived_for(state, &block_id, user_instruction);
        let notice = Notice {
            kind: Kind::MoveIn,
            block_id: block_id.clone(),
            agent_id: self.agent_id.clone(),
            agent: self.name.clone(),
            connection: String::new(),
            headline: headline.to_string(),
            body,
            quote: if self.reason.is_empty() { String::new() } else { one_line(&self.reason, 300) },
            always_label: String::new(),
            waived,
        };
        let st = state.clone();
        let block = block_id;
        let outcome = agent_notice::announce(state, notice, move || agent_spawn::requester_here(&st, &block)).await;
        let (approved, via) = answer_of(outcome);
        Ok((outcome, approved, via))
    }
}

/// The agent's own words, one line, at most `max` characters (as the notice card quotes them).
fn one_line(text: &str, max: usize) -> String {
    let clean: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if clean.chars().count() <= max {
        return clean;
    }
    let mut clipped: String = clean.chars().take(max.saturating_sub(1)).collect();
    clipped.push('…');
    clipped
}

/// When the person's own current turn asked for the action, no card is shown (the `QuitSelf` rule).
fn waived_for(state: &AppState, block_id: &str, user_instruction: &str) -> Option<Waiver> {
    if user_instruction.trim().is_empty() {
        return None;
    }
    let provenance = crate::backend::blockcontroller::get_controller(block_id).and_then(|c| c.turn_provenance());
    crate::sagas::self_quit::gate(provenance.as_ref(), user_instruction).ok().map(|_| Waiver::UserTurn)
}

/// Whether the person's answer lets the action run, and how it was given. Only an explicit Allow now, an
/// "Always" grant or the person's own turn runs it: a 30 s timeout or no connected window is a refusal, so a
/// container agent cannot have the host read folders, make agents or undo without the person answering.
fn answer_of(outcome: Outcome) -> (bool, &'static str) {
    match outcome {
        Outcome::Go(Go::Waived(Waiver::UserTurn)) => (true, "user_turn"),
        Outcome::Go(Go::Now) => (true, "now"),
        Outcome::Go(Go::Always) | Outcome::Go(Go::Granted) => (true, "always"),
        Outcome::Go(Go::Deadline) => (false, "deadline"),
        Outcome::Go(Go::Headless) => (false, "headless"),
        Outcome::Go(Go::Waived(Waiver::Setting)) => (false, "setting"),
        Outcome::Stopped => (false, "stopped"),
        Outcome::Gone => (false, "gone"),
    }
}

fn fail(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({ "ok": false, "error": message }))).into_response()
}

/// A step handler's answer as JSON; a non-success answer is passed back exactly as the panel receives it.
async fn step_json(response: Response) -> Result<Value, Response> {
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.map_err(|e| {
        fail(StatusCode::INTERNAL_SERVER_ERROR, &format!("the step's answer could not be read: {e}"))
    })?;
    let value: Value = serde_json::from_slice(&bytes).map_err(|e| {
        fail(StatusCode::INTERNAL_SERVER_ERROR, &format!("the step answered HTTP {status} but not with JSON ({e})"))
    })?;
    if !status.is_success() {
        let message = value["error"].as_str().map(str::to_string).unwrap_or_else(|| value.to_string());
        return Err(fail(status, &message));
    }
    Ok(value)
}

fn parse<T: serde::de::DeserializeOwned + Default>(value: Value) -> Result<T, Response> {
    serde_json::from_value(value).map_err(|e| fail(StatusCode::BAD_REQUEST, &format!("MoveIn: {e}")))
}

/// Append one entry to the plan's approval log. The caller decides whether a failure stops the action.
fn append_approval(
    data_dir: &Path,
    plan_id: &str,
    asker: &Asker,
    action: &str,
    outcome: &str,
    via: &str,
    detail: Value,
) -> Result<(), String> {
    let approval = plan::Approval {
        action: action.to_string(),
        at_ms: agentmux_common::time::now_ms(),
        requested_by: asker.requested_by.clone(),
        outcome: outcome.to_string(),
        via: via.to_string(),
        detail,
    };
    plan::append_approval(data_dir, plan_id, &approval).map_err(|e| {
        tracing::warn!(plan_id, action, outcome, error = %e, "move-in: the approval could not be recorded");
        format!("the person's answer could not be recorded, so this step was not run: {e}")
    })
}

/// The person's yes or no to an action, recorded before any work starts. The record is what lets the work
/// happen, so a log that cannot be written stops the action: an approval that exists nowhere is not one.
fn record_approval(
    data_dir: &Path,
    plan_id: &str,
    asker: &Asker,
    action: &str,
    approved: bool,
    via: &str,
    detail: Value,
) -> Result<(), Response> {
    append_approval(data_dir, plan_id, asker, action, if approved { "approved" } else { "refused" }, via, detail)
        .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, &e))
}

/// The person's answer where no work depends on it: the inventory's approval is written after its dry run,
/// and a refusal records that nothing will run. A failure is only a warning; the action keeps its answer.
fn record_answer_best_effort(
    data_dir: &Path,
    plan_id: &str,
    asker: &Asker,
    action: &str,
    approved: bool,
    via: &str,
    detail: Value,
) {
    let _ = append_approval(data_dir, plan_id, asker, action, if approved { "approved" } else { "refused" }, via, detail);
}

/// How an approved step ended: recorded after the work, so a failure after partial writes is kept too. A
/// step that already ran keeps its answer when this record cannot be written; the warning is the trace.
fn record_result(data_dir: &Path, plan_id: &str, asker: &Asker, action: &str, ok: bool, via: &str, detail: Value) {
    record_outcome(data_dir, plan_id, asker, action, if ok { "completed" } else { "failed" }, via, detail);
}

/// [`record_result`] with the word for how the step ended, for one that can end partly done.
fn record_outcome(data_dir: &Path, plan_id: &str, asker: &Asker, action: &str, outcome: &str, via: &str, detail: Value) {
    let _ = append_approval(data_dir, plan_id, asker, action, outcome, via, detail);
}

/// The person's stop, timeout, missing window or closed pane, as the action's answer and the approval log's
/// refusal. Nothing runs on a timeout or with no window connected.
fn refused_by_person(data_dir: &Path, plan_id: &str, asker: &Asker, action: &str, outcome: Outcome, via: &str, detail: Value) -> Response {
    if !plan_id.is_empty() {
        record_answer_best_effort(data_dir, plan_id, asker, action, false, via, detail);
    }
    let message = match outcome {
        Outcome::Stopped => "the person stopped it, so nothing was done",
        Outcome::Gone => "your pane was closed before the person answered, so nothing was done",
        Outcome::Go(Go::Deadline) => "the person did not answer in time, so nothing was done",
        Outcome::Go(Go::Headless) => "no AgentMux window is connected to ask the person, so nothing was done",
        Outcome::Go(Go::Waived(Waiver::Setting)) => "this action needs the person's own answer, and none was given, so nothing was done",
        _ => "the person did not allow it, so nothing was done",
    };
    fail(StatusCode::FORBIDDEN, message)
}

/// The stores a dry run reads, in words for the person's consent card.
fn describe_consent(consent: &plan::Consent) -> String {
    let stores = if consent.tools.is_empty() {
        "every detected store".to_string()
    } else {
        consent.tools.join(", ")
    };
    let folders = if consent.extra_folders.is_empty() {
        "no extra folders".to_string()
    } else {
        format!("extra folders: {}", consent.extra_folders.join(", "))
    };
    let exclusions = if consent.exclusions.is_empty() {
        String::new()
    } else {
        format!("; never read: {}", consent.exclusions.join(", "))
    };
    format!(
        "Reads {stores} and {folders}{exclusions}. Sources are only read, never changed. Model use is {}.",
        if consent.model { "on (for labelling and memory drafts later)" } else { "off" }
    )
}

/// Whether the person already gave this exact consent for the last dry run (§15: "consent once, if not already given").
fn consent_already_given(data_dir: &Path, consent: &plan::Consent) -> Option<String> {
    let last = plan::last_plan_id(data_dir)?;
    let inventory = plan::read(data_dir, &last)?;
    (&inventory.consent == consent).then_some(last)
}

/// The costed steps of `run`, in words for the person's approval card, before anything is imported.
fn import_card_body(plan_id: &str, inv: &inventory::Inventory, approved_agents: Option<usize>) -> String {
    let mb = inv.summary.bytes as f64 / (1024.0 * 1024.0);
    let agents = match approved_agents {
        Some(n) => format!("make {n} approved agents ready"),
        None => "propose the team and make its approved agents ready".to_string(),
    };
    format!(
        "Plan {plan_id}: import {} sessions ({mb:.1} MB) into AgentMux and {agents}. No model is used in this step.",
        inv.summary.sessions
    )
}

/// What both cards of `run` add about a private mark of the person's that an agent removed.
fn privacy_note(data_dir: &Path, plan_id: &str) -> String {
    let map = plan::read_domains(data_dir, plan_id).ok().flatten();
    map.map(|m| crate::backend::move_in::privacy::removed_note(&m)).unwrap_or_default()
}

/// The dreaming jobs' estimates, in words for the person's cost card.
fn dream_card_body(dreaming: &Value) -> String {
    let route = dreaming["route"]["label"]
        .as_str()
        .or_else(|| dreaming["route"]["model"].as_str())
        .unwrap_or("the configured Dreams route")
        .to_string();
    let mut out = format!("Dreams route: {route}.");
    for job in dreaming["jobs"].as_array().map(Vec::as_slice).unwrap_or(&[]) {
        let name = job["agentName"].as_str().unwrap_or("an agent");
        let reason = job["reason"].as_str().unwrap_or("");
        if !reason.trim().is_empty() {
            out.push_str(&format!(" {name}: held ({reason})."));
            continue;
        }
        let est = &job["estimate"];
        let sessions = est["sessionsFound"].as_u64().unwrap_or(0);
        let tokens = est["tokens"].as_u64().unwrap_or(0);
        let passes = est["passes"].as_u64().unwrap_or(0);
        let cost = match (est["costLowUsd"].as_f64(), est["costHighUsd"].as_f64()) {
            (Some(low), Some(high)) => format!("about ${low:.2}–${high:.2}"),
            _ => "no dollar price on this route".to_string(),
        };
        out.push_str(&format!(
            " {name}: {sessions} sessions, {tokens} tokens, {passes} passes, {cost}."
        ));
    }
    out
}

/// `POST /api/v1/agent/move-in`: the `MoveIn` MuxAPI tool's single action route (§15). Served to every agent,
/// native and container alike, by the host that holds the histories; container requests are carried out on that
/// host, never inside the container.
pub(crate) async fn handle_move_in_action(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    Json(body): Json<ActionBody>,
) -> Response {
    let action = body.action.trim().to_string();
    let data_dir = get_mux_data_dir();
    let asker = match Asker::resolve(&state, caller.as_ref().map(|e| &e.0), &body.block_id, &body.reason) {
        Ok(asker) => asker,
        Err(response) => return response,
    };
    match action.as_str() {
        "inventory" => inventory_action(&state, &data_dir, &asker, &body).await,
        "plan" => plan_action(&state, &data_dir, &body).await,
        "run" => run_action(&state, &data_dir, &asker, &body).await,
        "status" => status_action(&state, &body).await,
        "undo" => undo_action(&state, &data_dir, &asker, &body).await,
        "" => fail(StatusCode::BAD_REQUEST, "MoveIn needs action: inventory, plan, run, status or undo"),
        other => fail(StatusCode::BAD_REQUEST, &format!("MoveIn: unknown action {other:?}; use inventory, plan, run, status or undo")),
    }
}

async fn inventory_action(state: &AppState, data_dir: &Path, asker: &Asker, body: &ActionBody) -> Response {
    if let Some(entry) = crate::backend::move_in::never_read::unreadable(&body.exclusions) {
        return fail(StatusCode::BAD_REQUEST, &format!("never read: {entry:?} can't be read as a pattern; use a path, or *, ** and ?"));
    }
    let consent = plan::Consent {
        model: body.model,
        tools: body.tools.clone(),
        extra_folders: body.extra_folders.clone(),
        exclusions: body.exclusions.clone(),
    };
    let mut via = "existing_consent";
    let prior = consent_already_given(data_dir, &consent);
    if prior.is_none() {
        let (outcome, approved, answer_via) = match asker
            .ask(state, &body.user_instruction, "Move in: read your history for a dry run?", describe_consent(&consent))
            .await
        {
            Ok(answer) => answer,
            Err(response) => return response,
        };
        if !approved {
            return refused_by_person(data_dir, "", asker, "inventory", outcome, answer_via, Value::Null);
        }
        via = answer_via;
    }
    let dry = match parse::<DryRunBody>(json!({
        "tools": body.tools.clone(),
        "extraFolders": body.extra_folders.clone(),
        "exclusions": body.exclusions.clone(),
        "model": body.model,
    })) {
        Ok(dry) => dry,
        Err(response) => return response,
    };
    let value = match step_json(move_in_handlers::handle_inventory(State(state.clone()), Json(dry)).await).await {
        Ok(value) => value,
        Err(response) => return response,
    };
    let plan_id = value["inventory"]["planId"].as_str().unwrap_or_default().to_string();
    if !plan_id.is_empty() {
        let mut detail = serde_json::to_value(&consent).unwrap_or(Value::Null);
        if let Some(prev) = prior {
            detail["consentFrom"] = json!(prev);
        }
        record_answer_best_effort(data_dir, &plan_id, asker, "inventory", true, via, detail);
    }
    Json(json!({ "ok": true, "action": "inventory", "planId": plan_id, "inventory": value.get("inventory"), "plan": value.get("plan") })).into_response()
}

async fn plan_action(state: &AppState, data_dir: &Path, body: &ActionBody) -> Response {
    let plan_id = match move_in_handlers::plan_id_of(data_dir, &body.plan_id) {
        Ok(id) => id,
        Err(e) => return fail(StatusCode::BAD_REQUEST, &e),
    };
    let domains_body = match parse::<DomainsBody>(json!({ "planId": plan_id })) {
        Ok(b) => b,
        Err(response) => return response,
    };
    let mut domains = match step_json(move_in_handlers::handle_domains(State(state.clone()), Json(domains_body)).await).await {
        Ok(value) => value,
        Err(response) => return response,
    };
    for edit in &body.domain_edits {
        let edit_body = match parse::<DomainsEditBody>(json!({ "planId": plan_id, "edit": edit })) {
            Ok(b) => b,
            Err(response) => return response,
        };
        domains = match step_json(move_in_handlers::edit_domains(edit_body, crate::backend::move_in::privacy::Editor::Agent).await).await {
            Ok(value) => value,
            Err(response) => return response,
        };
    }
    let team_body = match parse::<TeamBody>(json!({ "planId": plan_id })) {
        Ok(b) => b,
        Err(response) => return response,
    };
    let mut team_value = match step_json(move_in_handlers::handle_team(State(state.clone()), Json(team_body)).await).await {
        Ok(value) => value,
        Err(response) => return response,
    };
    for edit in &body.team_edits {
        let edit_body = match parse::<TeamEditBody>(json!({ "planId": plan_id, "edit": edit })) {
            Ok(b) => b,
            Err(response) => return response,
        };
        team_value = match step_json(move_in_handlers::handle_team_edit(State(state.clone()), Json(edit_body)).await).await {
            Ok(value) => value,
            Err(response) => return response,
        };
    }
    Json(json!({
        "ok": true,
        "action": "plan",
        "planId": plan_id,
        "domains": domains.get("domains"),
        "team": team_value.get("team"),
    }))
    .into_response()
}

async fn run_action(state: &AppState, data_dir: &Path, asker: &Asker, body: &ActionBody) -> Response {
    let plan_id = match move_in_handlers::plan_id_of(data_dir, &body.plan_id) {
        Ok(id) => id,
        Err(e) => return fail(StatusCode::BAD_REQUEST, &e),
    };
    let Some(inventory) = plan::read(data_dir, &plan_id) else {
        return fail(StatusCode::BAD_REQUEST, "that plan could not be read");
    };
    if body.dream && !inventory.consent.model {
        return fail(
            StatusCode::BAD_REQUEST,
            "model use was not turned on for this dry run; run the inventory action again with model: true",
        );
    }
    let approved = plan::read_team(data_dir, &plan_id)
        .ok()
        .flatten()
        .map(|t: team::TeamState| t.agents.iter().filter(|a| a.included).count());
    let ask_body = import_card_body(&plan_id, &inventory, approved) + &privacy_note(data_dir, &plan_id);
    let (outcome, approved_import, via) = match asker
        .ask(state, &body.user_instruction, "Move in: import your history and set up your agents?", ask_body)
        .await
    {
        Ok(answer) => answer,
        Err(response) => return response,
    };
    let import_detail = json!({ "stage": "import_and_create", "sessions": inventory.summary.sessions, "bytes": inventory.summary.bytes });
    if !approved_import {
        return refused_by_person(data_dir, &plan_id, asker, "run", outcome, via, import_detail);
    }
    // Record the person's approval before any work starts, so a failure after partial writes is still
    // covered by the record; the outcome is a second entry after the steps return. No record, no work.
    if let Err(response) = record_approval(data_dir, &plan_id, asker, "run", true, via, import_detail.clone()) {
        return response;
    }
    let (ingest_value, domains_value, team_value, ready_value) = match import_and_create(state, &plan_id).await {
        Ok(values) => values,
        Err(response) => {
            record_result(data_dir, &plan_id, asker, "run", false, via, json!({ "stage": "import_and_create", "status": response.status().as_u16() }));
            return response;
        }
    };
    let made = ready_value["ready"]["agents"].as_array().map(|a| a.len()).unwrap_or(0);
    // An approved agent that could not be made is named, and the step is never called completed.
    let failed = ready_value.get("failed").cloned().unwrap_or_else(|| json!([]));
    let all_made = failed.as_array().is_none_or(|f| f.is_empty());
    let ended = match (all_made, made) {
        (true, _) => "completed",
        (false, 0) => "failed",
        (false, _) => "partly_done",
    };
    record_outcome(
        data_dir,
        &plan_id,
        asker,
        "run",
        ended,
        via,
        json!({ "stage": "import_and_create", "sessions": inventory.summary.sessions, "bytes": inventory.summary.bytes, "agents": made, "failed": failed }),
    );
    let mut answer = json!({
        "ok": all_made,
        "action": "run",
        "outcome": ended,
        "failed": failed,
        "planId": plan_id,
        "ingest": ingest_value.get("report"),
        "domains": domains_value.get("domains"),
        "team": team_value.get("team"),
        "ready": ready_value.get("ready"),
    });
    // With nobody made there is nothing to pass over, and asking would lose the list of why.
    if body.dream && ended != "failed" {
        match run_dreams(state, data_dir, asker, &plan_id).await {
            Ok(extra) => {
                if let (Some(answer), Some(extra)) = (answer.as_object_mut(), extra.as_object()) {
                    for (key, value) in extra {
                        answer.insert(key.clone(), value.clone());
                    }
                }
            }
            Err(response) => return response,
        }
    }
    Json(answer).into_response()
}

/// The import and agent-creation half of `run`, through the panel's own handlers in order. Each step is
/// idempotent: a second `run` continues from what the plan already has.
async fn import_and_create(state: &AppState, plan_id: &str) -> Result<(Value, Value, Value, Value), Response> {
    let ingest_body = parse::<IngestBody>(json!({ "planId": plan_id }))?;
    let ingest_value = step_json(move_in_handlers::handle_ingest(State(state.clone()), Json(ingest_body)).await).await?;
    let domains_body = parse::<DomainsBody>(json!({ "planId": plan_id }))?;
    let domains_value = step_json(move_in_handlers::handle_domains(State(state.clone()), Json(domains_body)).await).await?;
    let team_body = parse::<TeamBody>(json!({ "planId": plan_id }))?;
    let team_value = step_json(move_in_handlers::handle_team(State(state.clone()), Json(team_body)).await).await?;
    let create_body = parse::<CreateBody>(json!({ "planId": plan_id }))?;
    let ready_value = step_json(move_in_handlers::handle_create(State(state.clone()), Json(create_body)).await).await?;
    Ok((ingest_value, domains_value, team_value, ready_value))
}

/// The `dream: true` half of `run`: estimate each pass, ask the person with the cost, then queue them. The
/// returned object is merged into `run`'s answer; a stop at the cost card keeps the agents it made. The cost
/// card is never waived by `user_instruction`: the person sees the estimate and answers on the card.
async fn run_dreams(state: &AppState, data_dir: &Path, asker: &Asker, plan_id: &str) -> Result<Value, Response> {
    let dreams_body = parse::<DreamsBody>(json!({ "planId": plan_id }))?;
    let dreams_value = step_json(move_in_handlers::handle_dreams(State(state.clone()), Json(dreams_body)).await).await?;
    let dreaming = dreams_value.get("dreaming").cloned().unwrap_or(Value::Null);
    if dreaming.is_null() {
        return Err(fail(StatusCode::BAD_REQUEST, "there are no memory passes for this plan"));
    }
    let cost_body = dream_card_body(&dreaming) + &privacy_note(data_dir, plan_id);
    let (_, approved_dream, dream_via) = asker
        .ask(state, "", "Move in: run memory passes for your agents?", cost_body.clone())
        .await?;
    let dream_detail = json!({ "stage": "dreams", "estimate": cost_body });
    if !approved_dream {
        record_answer_best_effort(data_dir, plan_id, asker, "run", false, dream_via, dream_detail);
        return Ok(json!({
            "dreaming": null,
            "dreamingStopped": true,
            "note": "the person did not allow the memory passes; the agents were created and no passes were started",
        }));
    }
    record_approval(data_dir, plan_id, asker, "run", true, dream_via, dream_detail.clone())?;
    let dream_body = parse::<DreamBody>(json!({ "planId": plan_id, "proposedId": "" }))?;
    let started = match step_json(move_in_handlers::handle_dream(State(state.clone()), Json(dream_body)).await).await {
        Ok(value) => value,
        Err(response) => {
            record_result(data_dir, plan_id, asker, "run", false, dream_via, json!({ "stage": "dreams", "status": response.status().as_u16() }));
            return Err(response);
        }
    };
    record_result(
        data_dir,
        plan_id,
        asker,
        "run",
        true,
        dream_via,
        json!({ "stage": "dreams", "estimate": cost_body, "started": started.get("started"), "skipped": started.get("skipped") }),
    );
    Ok(json!({
        "dreaming": started.get("dreaming").cloned().unwrap_or(Value::Null),
        "started": started.get("started").cloned().unwrap_or(json!([])),
        "skipped": started.get("skipped").cloned().unwrap_or(json!([])),
    }))
}

async fn status_action(state: &AppState, body: &ActionBody) -> Response {
    let status_body = match parse::<StatusBody>(json!({ "planId": body.plan_id })) {
        Ok(b) => b,
        Err(response) => return response,
    };
    match step_json(move_in_handlers::handle_status(State(state.clone()), Json(status_body)).await).await {
        Ok(value) => {
            let mut answer = value;
            if let Some(obj) = answer.as_object_mut() {
                obj.insert("action".to_string(), json!("status"));
            }
            Json(answer).into_response()
        }
        Err(response) => response,
    }
}

async fn undo_action(state: &AppState, data_dir: &Path, asker: &Asker, body: &ActionBody) -> Response {
    let plan_id = match move_in_handlers::plan_id_of(data_dir, &body.plan_id) {
        Ok(id) => id,
        Err(e) => return fail(StatusCode::BAD_REQUEST, &e),
    };
    let card_body = format!(
        "Remove what Move in plan {plan_id} made: the imported sessions, the agents it created and the folders it made, the tabs it opened, the seeded board and its cards, the Vault requests it opened (never entries you saved), and undo its memory passes. Your own folders, your saved Vault entries and your source tools stay. {}",
        if body.keep_agents {
            "The created agents are kept, stopped, in their folders, with their imported history."
        } else {
            "The created agents are removed with their imported history."
        }
    );
    let (outcome, approved, via) = match asker
        .ask(state, &body.user_instruction, "Move in: undo this plan?", card_body)
        .await
    {
        Ok(answer) => answer,
        Err(response) => return response,
    };
    let detail = json!({ "keepAgents": body.keep_agents });
    if !approved {
        return refused_by_person(data_dir, &plan_id, asker, "undo", outcome, via, detail);
    }
    if let Err(response) = record_approval(data_dir, &plan_id, asker, "undo", true, via, detail.clone()) {
        return response;
    }
    let undo_body = match parse::<UndoBody>(json!({ "planId": plan_id, "keepAgents": body.keep_agents, "keepRecord": true })) {
        Ok(b) => b,
        Err(response) => return response,
    };
    let value = match step_json(move_in_handlers::handle_undo(State(state.clone()), Json(undo_body)).await).await {
        Ok(value) => value,
        Err(response) => {
            record_result(data_dir, &plan_id, asker, "undo", false, via, json!({ "keepAgents": body.keep_agents, "status": response.status().as_u16() }));
            return response;
        }
    };
    record_result(data_dir, &plan_id, asker, "undo", true, via, detail);
    let mut answer = value;
    if let Some(obj) = answer.as_object_mut() {
        obj.insert("action".to_string(), json!("undo"));
    }
    Json(answer).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sagas::agent_notice;

    #[test]
    fn the_person_s_answer_is_recorded_as_approved_or_refused_with_how_it_was_given() {
        assert_eq!(answer_of(Outcome::Go(Go::Waived(Waiver::UserTurn))), (true, "user_turn"));
        assert_eq!(answer_of(Outcome::Go(Go::Now)), (true, "now"));
        assert_eq!(answer_of(Outcome::Go(Go::Always)), (true, "always"));
        // A timeout or no connected window never lets a Move in action run: the person did not answer.
        assert_eq!(answer_of(Outcome::Go(Go::Deadline)), (false, "deadline"));
        assert_eq!(answer_of(Outcome::Go(Go::Headless)), (false, "headless"));
        assert_eq!(answer_of(Outcome::Go(Go::Waived(Waiver::Setting))), (false, "setting"));
        assert_eq!(answer_of(Outcome::Stopped), (false, "stopped"));
        assert_eq!(answer_of(Outcome::Gone), (false, "gone"));
    }

    #[test]
    fn a_refusal_says_whether_the_person_stopped_it_or_did_not_answer() {
        let dir = tempfile::tempdir().unwrap();
        let asker = Asker {
            agent_id: "ag-1".to_string(),
            name: "Deephar".to_string(),
            requested_block: "blk".to_string(),
            requested_by: "Deephar (deephar)".to_string(),
            reason: String::new(),
        };
        let response = refused_by_person(dir.path(), "p1", &asker, "run", Outcome::Go(Go::Deadline), "deadline", Value::Null);
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        let kept = plan::read_approvals(dir.path(), "p1").unwrap();
        assert_eq!((kept[0].outcome.as_str(), kept[0].via.as_str()), ("refused", "deadline"));
    }

    #[test]
    fn the_consent_card_names_stores_folders_exclusions_and_model_use() {
        let consent = plan::Consent {
            model: true,
            tools: vec!["claude_code".into()],
            extra_folders: vec!["C:/code/demo".into()],
            exclusions: vec!["*.tmp".into()],
        };
        let said = describe_consent(&consent);
        assert!(said.contains("claude_code") && said.contains("C:/code/demo") && said.contains("*.tmp"), "{said}");
        assert!(said.contains("Model use is on"), "{said}");
        let none = describe_consent(&plan::Consent::default());
        assert!(none.contains("every detected store") && none.contains("Model use is off"), "{none}");
    }

    #[test]
    fn the_dream_card_carries_the_estimate_and_any_hold_reason() {
        let dreaming = json!({
            "route": { "label": "claude-sonnet-5-5" },
            "jobs": [
                { "agentName": "Webby", "estimate": { "sessionsFound": 2, "tokens": 1200, "passes": 1, "costLowUsd": 0.02, "costHighUsd": 0.05 }, "reason": null },
                { "agentName": "Booky", "estimate": { "sessionsFound": 0, "tokens": 0, "passes": 0 }, "reason": "this domain is private" }
            ]
        });
        let said = dream_card_body(&dreaming);
        assert!(said.contains("claude-sonnet-5-5") && said.contains("Webby") && said.contains("$0.02–$0.05"), "{said}");
        assert!(said.contains("Booky: held (this domain is private)"), "{said}");
    }

    #[test]
    fn an_agent_s_words_on_the_card_are_one_clipped_line() {
        assert_eq!(one_line("  one\ntwo   three ", 40), "one two three");
        let clipped = one_line("abcdefghij", 5);
        assert_eq!(clipped.chars().count(), 5);
        assert!(clipped.ends_with('…'));
    }

    #[test]
    fn an_approval_is_recorded_against_the_plan_with_who_asked_and_how() {
        let dir = tempfile::tempdir().unwrap();
        let asker = Asker {
            agent_id: "ag-1".to_string(),
            name: "Deephar".to_string(),
            requested_block: "blk".to_string(),
            requested_by: "Deephar (deephar)".to_string(),
            reason: String::new(),
        };
        record_approval(dir.path(), "p1", &asker, "inventory", true, "now", json!({ "model": true })).unwrap();
        record_result(dir.path(), "p1", &asker, "inventory", true, "now", json!({ "stage": "done" }));
        let kept = plan::read_approvals(dir.path(), "p1").unwrap();
        assert_eq!(kept.len(), 2);
        assert_eq!(kept[0].action, "inventory");
        assert_eq!(kept[0].requested_by, "Deephar (deephar)");
        assert_eq!((kept[0].outcome.as_str(), kept[0].via.as_str()), ("approved", "now"));
        assert_eq!(kept[0].detail["model"], true);
        assert_eq!(kept[1].outcome, "completed");
    }

    /// A pre-work approval that cannot be written stops the action: there is no record of the person's
    /// answer, and the guarantee is that the work never starts without one. The post-work result stays
    /// best-effort: a step that already ran keeps its answer.
    #[test]
    fn an_approval_that_cannot_be_written_stops_the_work_it_covers() {
        let dir = tempfile::tempdir().unwrap();
        let asker = Asker {
            agent_id: "ag-1".to_string(),
            name: "Deephar".to_string(),
            requested_block: "blk".to_string(),
            requested_by: "Deephar (deephar)".to_string(),
            reason: String::new(),
        };
        let plan_id = "p1";
        std::fs::create_dir_all(plan::plan_dir(dir.path(), plan_id)).unwrap();
        std::fs::write(plan::plan_dir(dir.path(), plan_id).join(plan::APPROVALS_JSON), r#"{"version": 99, "approvals": []}"#).unwrap();

        let refused = record_approval(dir.path(), plan_id, &asker, "run", true, "now", json!({ "stage": "import_and_create" }));
        let response = refused.expect_err("an approval log from another version must stop the work");
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);

        // The outcome write is best-effort: the step ran, so its answer stands.
        record_result(dir.path(), plan_id, &asker, "run", true, "now", json!({ "stage": "import_and_create" }));
    }

    /// The asking agent in a pane, and a window where the person presses Allow now on each card for it.
    async fn an_agent_whose_person_allows(state: &AppState) -> (String, String) {
        use crate::server::tests::dispatch_apply;
        use agentmux_common::ipc::{Command, Event};
        let made = |events: Vec<Event>| {
            events
                .into_iter()
                .find_map(|e| match e {
                    Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id),
                    Event::TabCreated { tab_id, .. } => Some(tab_id),
                    Event::BlockCreated { block_id, .. } => Some(block_id),
                    _ => None,
                })
                .expect("the command made something")
        };
        let define = serde_json::from_value(json!({ "name": "Asker", "provider": "claude" })).unwrap();
        let uid = crate::server::app_api::agent_define_core(state.mstore.clone(), state.broker.clone(), define).await.unwrap().definition_id;
        let workspace_id = made(dispatch_apply(state, Command::CreateWorkspace { name: "w".into() }).await);
        let tab_id = made(dispatch_apply(state, Command::CreateTab { workspace_id, name: "t".into() }).await);
        let block_id = made(dispatch_apply(state, Command::CreateBlock { tab_id, meta: json!({ "view": "agent", "agentId": uid }) }).await);

        *state.host_ipc.lock().await = Some(crate::server::HostIpc { port: 1, token: "t".into() });
        let (answering, block) = (state.clone(), block_id.clone());
        tokio::spawn(async move {
            loop {
                for card in agent_notice::pending().into_iter().filter(|card| card.block_id == block) {
                    let _ = agent_notice::decide(&answering, &card.id, "now");
                }
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        });
        (uid, block_id)
    }

    async fn call(state: &AppState, uid: &str, body: ActionBody) -> Value {
        let caller = Some(Extension(Caller::Agent { uid: uid.to_string() }));
        let response = handle_move_in_action(State(state.clone()), caller, Json(body)).await;
        let status = response.status();
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let value: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        assert!(status.is_success(), "{status}: {value}");
        value
    }

    /// Work in two folders, so two agents are proposed: the plan's id and the two agents' ids.
    async fn a_plan_of_two_agents(state: &AppState, plan_id: &str, names: [&str; 2]) -> [String; 2] {
        use crate::backend::move_in::inventory::{Inventory, RowState, SessionRow};
        let data_dir = get_mux_data_dir();
        let session = |id: &str, cwd: &str| SessionRow {
            tool: "claude_code".to_string(),
            session_id: id.to_string(),
            path: format!("/h/{id}.jsonl"),
            cwd: Some(cwd.to_string()),
            started_ms: Some(10),
            ended_ms: Some(20),
            messages: 3,
            bytes: 10,
            state: RowState::Parsed,
            content_hash: Some(id.to_string()),
            reason: None,
        };
        plan::write(
            &data_dir,
            &Inventory {
                plan_id: plan_id.to_string(),
                created_ms: 1,
                os: "linux".to_string(),
                consent: Default::default(),
                tools: Vec::new(),
                sessions: vec![session("s1", "/work/site"), session("s2", "/work/books")],
                problems: Vec::new(),
                summary: Default::default(),
            },
        )
        .unwrap();
        let answer = call_plan(state, plan_id).await;
        let ids: Vec<String> = answer["team"]["agents"].as_array().unwrap().iter().map(|a| a["id"].as_str().unwrap().to_string()).collect();
        let ids: [String; 2] = ids.try_into().expect("one agent for each folder");
        for (id, name) in ids.iter().zip(names) {
            name_agent(state, plan_id, id, name).await;
        }
        ids
    }

    async fn call_plan(state: &AppState, plan_id: &str) -> Value {
        let domains = parse::<DomainsBody>(json!({ "planId": plan_id })).unwrap();
        step_json(move_in_handlers::handle_domains(State(state.clone()), Json(domains)).await).await.unwrap();
        let team = parse::<TeamBody>(json!({ "planId": plan_id })).unwrap();
        step_json(move_in_handlers::handle_team(State(state.clone()), Json(team)).await).await.unwrap()
    }

    async fn name_agent(state: &AppState, plan_id: &str, id: &str, name: &str) {
        let edit = parse::<TeamEditBody>(json!({ "planId": plan_id, "edit": { "op": "name", "id": id, "name": name } })).unwrap();
        step_json(move_in_handlers::handle_team_edit(State(state.clone()), Json(edit)).await).await.unwrap();
    }

    fn action(action: &str, plan_id: &str, block_id: &str) -> ActionBody {
        ActionBody { action: action.to_string(), plan_id: plan_id.to_string(), block_id: block_id.to_string(), ..Default::default() }
    }

    fn agents_called(state: &AppState, name: &str) -> usize {
        state.mstore.agent_def_list().unwrap().iter().filter(|def| def.name == name).count()
    }

    fn last_outcome(plan_id: &str) -> String {
        plan::read_approvals(&get_mux_data_dir(), plan_id).unwrap().last().expect("an approval log").outcome.clone()
    }

    /// Two approved agents with one name: one is made. The run and a later status say which was not and why,
    /// the log does not call it completed, and running again makes the rest without making anyone twice.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_run_that_could_not_make_an_agent_says_so_and_can_be_run_again() {
        let _env = crate::test_support::ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _data = crate::data_env_tests::DataEnv::new();
        let state = crate::server::tests::test_state();
        let (uid, block) = an_agent_whose_person_allows(&state).await;
        let plan_id = "p-run-partly";
        let [first, second] = a_plan_of_two_agents(&state, plan_id, ["Twin", "Twin"]).await;

        let answer = call(&state, &uid, action("run", plan_id, &block)).await;
        let named = |answer: &Value| -> Vec<(String, String)> {
            answer["failed"]
                .as_array()
                .unwrap_or_else(|| panic!("no failed list: {answer}"))
                .iter()
                .map(|f| (f["proposedId"].as_str().unwrap().to_string(), f["name"].as_str().unwrap().to_string()))
                .collect()
        };
        assert_eq!(named(&answer), [(second.clone(), "Twin".to_string())]);
        assert!(!answer["failed"][0]["reason"].as_str().unwrap().is_empty());
        assert_eq!((answer["ok"].as_bool(), answer["outcome"].as_str()), (Some(false), Some("partly_done")));
        assert_eq!(last_outcome(plan_id), "partly_done");
        assert_eq!(answer["ready"]["agents"][0]["proposedId"], json!(first));

        // A later status says the same.
        let status = call(&state, &uid, action("status", plan_id, &block)).await;
        assert_eq!(named(&status), [(second.clone(), "Twin".to_string())]);
        assert_eq!(status["failed"][0]["reason"], answer["failed"][0]["reason"]);

        // And after a restart: a server that holds nothing from the run reads the same from the plan's files.
        let body = parse::<StatusBody>(json!({ "planId": plan_id })).unwrap();
        let restarted = State(crate::server::tests::test_state());
        let status = step_json(move_in_handlers::handle_status(restarted, Json(body)).await).await.unwrap();
        assert_eq!(named(&status), [(second.clone(), "Twin".to_string())]);

        // Run again as it stands: the name is taken now, so it fails again and nobody is made twice.
        let again = call(&state, &uid, action("run", plan_id, &block)).await;
        assert_eq!(named(&again), [(second.clone(), "Twin".to_string())]);
        assert_eq!(again["outcome"], json!("partly_done"));
        assert_eq!(agents_called(&state, "Twin"), 1);

        // With another name the one left is made, and nothing is failed any more.
        name_agent(&state, plan_id, &second, "Other").await;
        let done = call(&state, &uid, action("run", plan_id, &block)).await;
        assert_eq!((done["ok"].as_bool(), done["outcome"].as_str()), (Some(true), Some("completed")));
        assert_eq!(done["failed"], json!([]));
        assert_eq!(last_outcome(plan_id), "completed");
        assert_eq!((agents_called(&state, "Twin"), agents_called(&state, "Other")), (1, 1));
        let status = call(&state, &uid, action("status", plan_id, &block)).await;
        assert_eq!(status["failed"], json!([]));
    }

    /// Nothing made at all is recorded as failed, and an agent the person has since left out is no longer named.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_run_that_made_nobody_is_recorded_as_failed() {
        let _env = crate::test_support::ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _data = crate::data_env_tests::DataEnv::new();
        let state = crate::server::tests::test_state();
        let (uid, block) = an_agent_whose_person_allows(&state).await;
        let plan_id = "p-run-failed";
        // Both names are taken by the asking agent.
        let [first, _] = a_plan_of_two_agents(&state, plan_id, ["Asker", "Asker"]).await;

        let answer = call(&state, &uid, action("run", plan_id, &block)).await;
        assert_eq!(answer["failed"].as_array().map(Vec::len), Some(2), "{answer}");
        assert_eq!((answer["ok"].as_bool(), answer["outcome"].as_str()), (Some(false), Some("failed")));
        assert_eq!(last_outcome(plan_id), "failed");

        let edit = parse::<TeamEditBody>(json!({ "planId": plan_id, "edit": { "op": "include", "id": first, "value": false } })).unwrap();
        step_json(move_in_handlers::handle_team_edit(State(state.clone()), Json(edit)).await).await.unwrap();
        let status = call(&state, &uid, action("status", plan_id, &block)).await;
        assert_eq!(status["failed"].as_array().map(Vec::len), Some(1), "{status}");

        // An undone plan has nobody left to make.
        let undone = crate::backend::move_in::create::undone(&crate::backend::move_in::create::new_ready(plan_id, 1), 2);
        plan::write_ready(&get_mux_data_dir(), &undone).unwrap();
        let status = call(&state, &uid, action("status", plan_id, &block)).await;
        assert_eq!(status["failed"], json!([]));
    }
}

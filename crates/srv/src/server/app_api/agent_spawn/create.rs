// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `POST /api/v1/agent/create`, the `Agents` tool's `create`: a named agent made from a seeded template, the way the
//! new-agent picker makes one (`agentdefcreatefromtemplate`), so an agent can add to My Agents without the operator's
//! hands. It is not a worker: it has no leader, takes no place among the caller's live workers, can be given a seat
//! (`Agents set_seat`) and is started with `Agents open`.
//!
//! Where it runs is asked for as in `spawn` (`container::decide`): `runtime`, `container_image` and container
//! limits. Making an agent starts nothing and spends nothing, but it adds an agent the user will see, so it asks the
//! user as `spawn` does, unless the user's own turn asked for it.

use agentmux_common::api_types::CreateAgentRequest;

use super::container::{self, Placement};
use super::*;
use crate::backend::rpc_types::CommandAgentDefCreateFromTemplateData;
use crate::server::agent_handlers::AccountLink;

/// `account: none`: the new agent starts signed out, whatever accounts the user has.
const NO_ACCOUNT: &str = "none";

fn asks_for_no_account(requested: Option<&str>) -> bool {
    requested.is_some_and(|a| a.trim().eq_ignore_ascii_case(NO_ACCOUNT))
}

pub(crate) async fn handle_agent_create(
    State(state): State<AppState>,
    caller: Option<axum::Extension<crate::server::caller::Caller>>,
    Json(req): Json<CreateAgentRequest>,
) -> Response {
    match create(&state, caller.as_deref(), req).await {
        Ok(body) => Json(body).into_response(),
        Err(e) => (e.status, Json(json!({ "error": e.message }))).into_response(),
    }
}

/// The seeded template `wanted` names: its id, slug or name.
pub(super) fn find_template(state: &AppState, wanted: &str) -> Result<AgentDefinition, SpawnError> {
    let wanted = wanted.trim();
    let all = state
        .mstore
        .agent_def_list()
        .map_err(|e| refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("agent.create: {e}")))?;
    let templates: Vec<AgentDefinition> = all.into_iter().filter(|d| d.is_seeded == 1).collect();
    templates
        .iter()
        .find(|t| t.id == wanted || t.slug.eq_ignore_ascii_case(wanted) || t.name.eq_ignore_ascii_case(wanted))
        .cloned()
        .ok_or_else(|| {
            let known: Vec<String> = templates.iter().map(|t| t.slug.clone()).collect();
            refuse(StatusCode::NOT_FOUND, format!("UNKNOWN_TEMPLATE: no template {wanted:?}; the templates are: {}", known.join(", ")))
        })
}

fn message(template: &str, placement: &Placement, account: Option<&WorkerAccount>, signed_out: bool, route_line: &str) -> String {
    let on = match (account, signed_out) {
        (Some(a), _) => format!(" on the account {}", one_line(&a.label, 80)),
        (None, true) => ", signed out (no account)".to_string(),
        (None, false) => String::new(),
    };
    format!("A new agent in My Agents, from the template {}{}{on}.{route_line} It is not started until someone starts it.", one_line(template, 60), placement.describe())
}

/// The route and model a created agent is asked to run on. A created agent has no leader to inherit from; the
/// harness is its template's, so `harness` can only confirm it.
fn pick_route(state: &AppState, req: &CreateAgentRequest, template: &AgentDefinition, provider: &str) -> Result<Option<crate::backend::model_gateway::ask::Picked>, SpawnError> {
    if let Some(h) = req.route.harness.as_deref().map(str::trim).filter(|h| !h.is_empty()) {
        if crate::backend::providers::resolve_provider_alias(h) != crate::backend::providers::resolve_provider_alias(provider) {
            return Err(refuse(StatusCode::BAD_REQUEST, format!("INVALID_ARG: the template {} runs {provider}, not {h}; name a template for {h}", template.slug)));
        }
    }
    let picked = crate::backend::model_gateway::ask::resolve(provider, req.route.route.as_deref(), req.model.as_deref(), None, route::key_present(state)).map_err(|e| {
        if e.starts_with("KEY_MISSING") { refuse(StatusCode::CONFLICT, e) } else { refuse(StatusCode::BAD_REQUEST, format!("INVALID_ARG: {e}")) }
    })?;
    if picked.is_none() && req.model.as_deref().is_some_and(|m| !m.trim().is_empty()) {
        return Err(refuse(StatusCode::BAD_REQUEST, "INVALID_ARG: model on create needs a route (see Agents routes); an agent on its harness's own sign-in picks its model when it runs"));
    }
    Ok(picked)
}

async fn create(state: &AppState, caller: Option<&crate::server::caller::Caller>, req: CreateAgentRequest) -> Result<serde_json::Value, SpawnError> {
    let leader = leader_of(state, caller, &req.auth)?;
    let name = req.name.trim();
    if name.is_empty() || name.chars().count() > MAX_NAME_CHARS || name.chars().any(char::is_control) {
        return Err(refuse(StatusCode::BAD_REQUEST, format!("INVALID_ARG: a name is required, at most {MAX_NAME_CHARS} characters, on one line")));
    }
    if let Err(e) = crate::backend::reserved_names::check_all(&[name]) {
        return Err(refuse(StatusCode::BAD_REQUEST, format!("INVALID_ARG: {e}")));
    }
    let template = find_template(state, &req.template)?;
    let provider = state.id_store.resolve_effective_provider_id(&template);
    let placement = container::decide_here(state, &req.container, &leader.def, &template, &provider).await?;
    let picked = pick_route(state, &req, &template, &provider)?;
    placement.container_refusal(&template, &provider, &template.name, picked.is_some())?;
    // An account is linked when one is named, or the caller's can be used; an agent with none is refused at its first open
    // until someone signs it in. `account: none` asks for that on purpose: nothing is linked, whatever accounts exist.
    // An agent on a model route is billed to the route's key and has none.
    let signed_out = asks_for_no_account(req.account.as_deref());
    if signed_out && picked.is_none() {
        refuse_inherited_account(state, &template, &provider)?;
    }
    let account = match (&picked, signed_out) {
        (Some(_), _) if req.account.is_some() => return Err(refuse(StatusCode::BAD_REQUEST, "INVALID_ARG: an agent on a model route has no account; leave account out")),
        (Some(_), _) | (None, true) => None,
        (None, false) => match choose_account_for(state, &leader, &provider, req.account.as_deref(), placement.is_container(&template)) {
            Ok(account) => Some(account),
            Err(e) if req.account.is_some() => return Err(e),
            Err(_) => None,
        },
    };
    let link = if signed_out { AccountLink::SignedOut } else { AccountLink::Auto };
    let route_line = picked.as_ref().map(crate::backend::model_gateway::ask::consent_line).unwrap_or_default();

    let headline = format!("{} is adding an agent, {}", one_line(&leader.def.name, 60), one_line(name, 60));
    let asked_user = announce_start(state, &leader, &req.user_instruction, picked.is_some(), headline, message(&template.name, &placement, account.as_ref(), signed_out && picked.is_none(), &route_line), "").await?;

    let mut made = make(state, &leader, &template, name, &placement, account.as_ref(), link, asked_user).await?;
    if let Some(p) = picked {
        let id = made["agent_id"].as_str().unwrap_or_default().to_string();
        if let Err(e) = crate::backend::model_gateway::launch::set_choice(&state.mstore, &id, &provider, p.route.id, p.model.id) {
            discard_created(state, &id).await;
            return Err(refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("the agent couldn't be given its model route, and was removed: {e}")));
        }
        made["route"] = json!(p.route.id);
        made["model"] = json!(p.model.id);
    }
    Ok(made)
}

/// A template with an account of its own passes it to every agent made from it that has none (the spawn gate's template
/// fallback), so an agent asked to start signed out would not be.
fn refuse_inherited_account(state: &AppState, template: &AgentDefinition, provider: &str) -> Result<(), SpawnError> {
    use crate::backend::providers::resolve_provider_alias;
    let provider = resolve_provider_alias(provider);
    let links = state
        .identity_store
        .agent_identity_list_for_agent(&template.id)
        .map_err(|e| refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("agent.create: the template's accounts: {e}")))?;
    if links.iter().any(|l| resolve_provider_alias(&l.provider) == provider) {
        return Err(refuse(
            StatusCode::CONFLICT,
            format!("TEMPLATE_HAS_ACCOUNT: the template {} is linked to an account, which an agent made from it would run on; unlink the template, or name another template", template.slug),
        ));
    }
    Ok(())
}

/// Make the agent, as `placement` says, and link its account as `link` says; removed again if it can't be finished.
pub(super) async fn make(
    state: &AppState,
    leader: &Leader,
    template: &AgentDefinition,
    name: &str,
    placement: &Placement,
    account: Option<&WorkerAccount>,
    link: AccountLink,
    asked_user: bool,
) -> Result<serde_json::Value, SpawnError> {
    let provider = state.id_store.resolve_effective_provider_id(template);
    let cmd = CommandAgentDefCreateFromTemplateData {
        template_id: template.id.clone(),
        name: name.to_string(),
        identity_id: None,
        memory_id: None,
        bundle_ids: None,
        // A native agent made from a template that is a container one is native from the start: the clone is checked for the
        // runtime it is made as, not the template's.
        agent_type: matches!(placement, Placement::Native).then(|| "host".to_string()),
        model_vendor_base_url: None,
        container_image: None,
        cli_source: None,
        greeted: None,
    };
    let made = crate::server::agent_handlers::create_from_template_linked(&state.mstore, &state.id_store, &state.identity_store, &state.broker, cmd, link).map_err(|e| {
        let status = if e.contains("already exists") || e.contains("still addresses") { StatusCode::CONFLICT } else { StatusCode::INTERNAL_SERVER_ERROR };
        refuse(status, e)
    })?;
    let mut def = state
        .mstore
        .agent_def_get(&made.definition_id)
        .ok()
        .flatten()
        .ok_or_else(|| refuse(StatusCode::INTERNAL_SERVER_ERROR, "the new agent is missing right after it was made"))?;
    let finished = container::apply(state, &mut def, placement)
        .and_then(|()| match account {
            Some(a) => state.identity_store.agent_identity_link(&def.id, &a.id, &a.provider).map_err(|e| format!("link its account: {e}")),
            None => Ok(()),
        })
        .and_then(|()| {
            // Who made it, so that agent can delete it again.
            state
                .mstore
                .agent_content_set(&crate::backend::storage::store::AgentContent {
                    agent_id: def.id.clone(),
                    content_type: super::CREATED_BY_CONTENT.to_string(),
                    content: json!({ "agent": leader.def.name, "id": leader.def.id }).to_string(),
                    updated_at: agentmux_common::time::now_ms(),
                })
                .map_err(|e| format!("record who made it: {e}"))
        });
    if let Err(e) = finished {
        discard_created(state, &def.id).await;
        return Err(refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("the agent couldn't be set up, and was removed: {e}")));
    }
    state.broker.publish_event::<crate::backend::mps_events::AgentsChanged>(&(), vec![], 0);

    let (runtime, container_image) = runtime_of(&def);
    let (memory_mb, cpus) = state.mstore.container_limits_get(&def.id).ok().flatten().unwrap_or_default();
    tracing::info!(leader = %leader.def.name, agent = %def.name, template = %template.slug, %runtime, asked_user, "agent.create: an agent was made");
    Ok(json!({
        "agent_id": def.id,
        "name": def.name,
        "slug": def.slug,
        "message_to": def.slug,
        "template": template.slug,
        "provider": provider,
        "runtime": runtime,
        "container_image": container_image,
        "limits": if crate::backend::runtime_adapter::RuntimeKind::of_agent_mode(&runtime).is_container() { json!({ "memory_mb": memory_mb, "cpus": cpus }) } else { serde_json::Value::Null },
        "account": account.map(|a| a.label.clone()),
        "account_note": account.and_then(|a| a.note.clone()),
        "signed_out": link == AccountLink::SignedOut,
        "asked_user": asked_user,
        "note": if link == AccountLink::SignedOut {
            "created signed out, with no account: Agents open is refused until someone signs it in (its pane shows the sign-in card), and Agents set_seat gives it a seat"
        } else {
            "created, not started: Agents open starts it, and Agents set_seat gives it a seat"
        },
    }))
}

/// Remove an agent whose set-up failed after it was made: the whole delete the `deleteagent` RPC runs (its gateway token, its
/// container storage and the rows kept for it), not a shorter list.
pub(super) async fn discard_created(state: &AppState, def_id: &str) {
    if let Err(e) = crate::server::agent_handlers::delete_agent_definition(state, def_id, "agent.create").await {
        tracing::warn!(def_id, error = %e, "agent.create: the unfinished agent is left behind");
    }
}

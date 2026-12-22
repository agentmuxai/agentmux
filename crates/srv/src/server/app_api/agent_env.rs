// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `Agents env_get` and `Agents env_set`: an agent, host or container, reads and edits the
//! extra environment variables a definition launches with (its `env` content,
//! `backend::agent_env`), its own or another's. The change applies at that
//! agent's next launch, to the pane it already has too (see [`update_panes`]).
//!
//! The caller is the agent its token names; a request without one (the UI has
//! `setagentcontent` for this) is refused, so the change is never attributed
//! to the operator. Each change, and each refused attempt, is recorded in the
//! audit log under the calling agent's slug and in the `identity` log with
//! its UID.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;

use crate::backend::agent_env;
use crate::backend::endpoint_notice;
use crate::backend::storage::store::{AgentContent, AgentDefinition};
use crate::server::caller::Caller;
use crate::server::state::AppState;

/// The audit entry's action for a change.
pub(crate) const AUDIT_ACTION: &str = "agent.env.set";

#[derive(Debug, Deserialize)]
pub(crate) struct AgentEnvRequest {
    /// `get` or `set`.
    action: String,
    /// The definition's id or slug; the caller's own when absent.
    #[serde(default)]
    agent: Option<String>,
    /// `set`: the whole new text, comments and blank lines as written.
    #[serde(default)]
    lines: Option<String>,
    /// `set`: variables to add or change, the rest left alone.
    #[serde(default)]
    set: Option<BTreeMap<String, String>>,
    /// `set`: variables to remove.
    #[serde(default)]
    unset: Option<Vec<String>>,
}

struct Refusal {
    status: StatusCode,
    message: String,
}

fn refuse(status: StatusCode, message: impl Into<String>) -> Refusal {
    Refusal { status, message: message.into() }
}

fn bad_request(message: impl Into<String>) -> Refusal {
    refuse(StatusCode::BAD_REQUEST, message)
}

/// The definition stored under `id`, if there is one.
fn stored_def(state: &AppState, id: &str) -> Result<Option<AgentDefinition>, Refusal> {
    state.mstore.agent_def_get(id).map_err(|e| refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("agent env: {e}")))
}

/// Writes `content` as `agent_id`'s environment.
fn save_text(state: &AppState, agent_id: &str, content: String) -> Result<(), String> {
    let content = AgentContent {
        agent_id: agent_id.to_string(),
        content_type: agent_env::CONTENT_TYPE.to_string(),
        content,
        updated_at: agentmux_common::time::now_ms(),
    };
    state.mstore.agent_content_set(&content).map_err(|e| format!("agent env: {e}"))
}

/// The agent making the request.
struct Actor {
    uid: String,
    slug: String,
    name: String,
}

fn actor_of(state: &AppState, caller: Option<&Caller>) -> Result<Actor, Refusal> {
    let Some(uid) = caller.and_then(Caller::uid) else {
        return Err(refuse(
            StatusCode::UNAUTHORIZED,
            "no agent token: Agents env_get and env_set act as the calling agent; the operator edits an environment in My Agents",
        ));
    };
    let def = stored_def(state, uid)?.ok_or_else(|| refuse(StatusCode::UNAUTHORIZED, "the agent token names no agent on this machine"))?;
    Ok(Actor { uid: uid.to_string(), slug: def.slug, name: def.name })
}

/// The definition `agent` names, the caller's own when it names none.
fn target_of(state: &AppState, actor: &Actor, agent: Option<&str>) -> Result<AgentDefinition, Refusal> {
    let id = match agent.map(str::trim).filter(|a| !a.is_empty()) {
        None => actor.uid.clone(),
        Some(named) => crate::backend::agent_resolve::resolve_agent_id(&state.mstore, named)
            .map_err(|_| refuse(StatusCode::NOT_FOUND, format!("no agent '{named}' on this machine")))?,
    };
    let def = stored_def(state, &id)?.ok_or_else(|| refuse(StatusCode::NOT_FOUND, format!("no agent '{id}' on this machine")))?;
    if def.is_seeded != 0 {
        return Err(bad_request(format!("{} is a template; only an agent has an environment", def.name)));
    }
    Ok(def)
}

fn current_text(state: &AppState, id: &str) -> Result<String, Refusal> {
    state
        .mstore
        .agent_content_get(id, agent_env::CONTENT_TYPE)
        .map(|c| c.map(|c| c.content).unwrap_or_default())
        .map_err(|e| refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("agent env: {e}")))
}

/// The text `req` would leave, refused when it breaks a rule.
fn proposed(current: &str, req: &AgentEnvRequest) -> Result<String, Refusal> {
    let text = match (&req.lines, &req.set, &req.unset) {
        (Some(_), Some(_), _) | (Some(_), _, Some(_)) => return Err(bad_request("give lines (the whole new text) or set and unset, not both")),
        (Some(lines), None, None) => agent_env::resolve_lines(current, lines).map_err(bad_request)?,
        (None, None, None) => return Err(bad_request("env_set needs lines, or set and/or unset")),
        (None, set, unset) => {
            agent_env::edit(current, set.as_ref().unwrap_or(&BTreeMap::new()), unset.as_deref().unwrap_or(&[])).map_err(bad_request)?
        }
    };
    agent_env::check_size(&text).map_err(bad_request)?;
    Ok(text)
}

fn audit(state: &AppState, actor: &Actor, target: &AgentDefinition, ok: bool, error: Option<&str>, note: &str) -> String {
    let request_id = uuid::Uuid::new_v4().to_string();
    let block_id = state.reactive_handler.block_for_uid(&actor.uid).unwrap_or_default();
    // An agent that edits its own environment is "on itself", not "on <its own name>".
    let on = if agentmux_common::self_ref::same_agent(&actor.uid, &target.id) { "itself".to_string() } else { format!("{} ({})", target.name, target.id) };
    let reason = format!("{} (uid {}) on {on}: {note}", actor.slug, actor.uid);
    state.reactive_handler.log_fleet_action_audit(
        Some(&actor.slug),
        &target.slug,
        &block_id,
        AUDIT_ACTION,
        ok,
        error,
        &request_id,
        Some(&reason),
    );
    request_id
}

/// Why this change to `target`'s model endpoint is refused, if it is. Not for what it does (the notice and its
/// undo window answer that) but for where it would not work: an agent on a model route keeps the route's
/// server and keys, a container agent's address is one srv will not call (its own, a link-local one), and a key must be a
/// Vault entry the person opened to that agent. A key is
/// also one the acting agent could use itself: srv does not put a key in a server's hands for an agent
/// that could not have read it. (An agent on another machine names none: it has no agent here.) The
/// answer is the same for an entry that is missing, of another kind or closed to an agent, so it never
/// says which entries exist.
fn endpoint_refusal(state: &AppState, actor: &Actor, target: &AgentDefinition, current: &str, new: &str) -> Option<Refusal> {
    if crate::backend::model_gateway::launch::choice_of(&state.mstore, &target.id).is_some() {
        return Some(bad_request(format!(
            "{} is on a model route, which sets its server, key and models: switch its route instead (the model panel, or Agents update)",
            target.name
        )));
    }
    if let refusal @ Some(_) = container_address_refusal(target, new) {
        return refusal;
    }
    key_refusal(state, actor, target, current, new)
}

/// A container agent's server is called by srv (`model_gateway::own_endpoint`), which will not call itself or a link-local
/// address: the call that writes such an address is refused with the reason, where a request would only fail later.
fn container_address_refusal(target: &AgentDefinition, new: &str) -> Option<Refusal> {
    if !target.runtime().is_container() {
        return None;
    }
    let url = agent_env::effective(new).into_iter().find(|(k, _)| k.eq_ignore_ascii_case("ANTHROPIC_BASE_URL")).map(|(_, v)| v)?;
    if agent_env::is_anthropic_url(&url) {
        return None;
    }
    crate::backend::model_gateway::own_endpoint::address_problem(&url, &crate::backend::model_gateway::own_endpoint::srv_addresses())
        .map(|why| bad_request(format!("ANTHROPIC_BASE_URL: {} is a container agent, which reaches its server through AgentMux, and AgentMux will not call that address: {why}", target.name)))
}

/// The refusal for a Vault entry (`vault:<entry id>` written to `name`) that the acting agent could not use itself or
/// the person has not opened to `target`, the one test a model endpoint's key and a provider key both meet. An agent on
/// another machine names none. It is the same answer for a missing entry, another kind and a closed Vault.
fn entry_refusal(state: &AppState, actor: &Actor, target: &AgentDefinition, name: &str, entry: &str) -> Option<Refusal> {
    let usable = |agent_id: &str| crate::backend::vault::endpoint_key::problem(&state.identity_store, entry, agent_id).is_none();
    (actor.uid.starts_with("remote:") || !usable(&actor.uid) || !usable(&target.id)).then(|| {
        bad_request(format!("{name}: {}; the person opens a Vault to an agent in the Vault's agents setting", crate::backend::vault::endpoint_key::NOT_AVAILABLE))
    })
}

/// Why the keys the new environment holds may not go to its server. When the call moves the address, every
/// key in the environment goes with it, so every one is checked, the ones already there as well as the
/// ones the call writes: a `vault:` reference must be usable by the acting agent and by the target, and a
/// key written in the clear (the operator's, from My Agents) is never handed to an address an agent chose.
/// When only a key changes, that key is checked. A key is only written for a server of its own: with no
/// address, or Anthropic's, the launch passes it through next to the person's login and the CLI would send
/// that string to Anthropic as its key; so a call that takes the address away takes those keys with it.
fn key_refusal(state: &AppState, actor: &Actor, target: &AgentDefinition, current: &str, new: &str) -> Option<Refusal> {
    let bad = |m: String| Some(bad_request(m));
    let (before, after) = (agent_env::effective(current), agent_env::effective(new));
    let url = |m: &BTreeMap<String, String>| m.iter().find(|(k, _)| k.eq_ignore_ascii_case("ANTHROPIC_BASE_URL")).map(|(_, v)| v.trim().to_string());
    let moved = url(&before) != url(&after);
    let custom = url(&after).is_some_and(|u| !agent_env::is_anthropic_url(&u));
    for (name, value) in &after {
        if !(name.eq_ignore_ascii_case("ANTHROPIC_AUTH_TOKEN") || name.eq_ignore_ascii_case("ANTHROPIC_API_KEY")) {
            continue;
        }
        let written = before.get(name) != Some(value);
        let value = value.trim();
        if !custom {
            if written {
                return bad(format!("{name}: a key goes with the address of a server of its own; set ANTHROPIC_BASE_URL in the same call"));
            }
            // A placeholder or a Vault reference was for the server being left; a key the person wrote is theirs.
            if moved && (agent_env::vault_ref(value).is_some() || agent_env::is_placeholder(value)) {
                return bad(format!("{name}: is for the server this agent was pointed at; unset it in the same call that takes the address away"));
            }
            continue;
        }
        // With a server of its own the key goes there if it is new or the address is.
        if !(written || moved) {
            continue;
        }
        let Some(entry) = agent_env::vault_ref(value) else {
            if !value.is_empty() && !agent_env::is_placeholder(value) {
                return bad(format!(
                    "{name}: holds a key written in the environment, which would go to the new address; replace it with vault:<entry id> or have the person set the address in My Agents"
                ));
            }
            continue;
        };
        if let refusal @ Some(_) = entry_refusal(state, actor, target, name, entry) {
            return refusal;
        }
    }
    None
}

/// Why a Vault reference this call writes may not go to `target`, if it may not: a provider key variable
/// (`agent_env::VAULT_KEY_NAMES`) is given only as `vault:<entry id>`, and the entry must be one the
/// acting agent could use itself and the person has opened to the target, the same test a model endpoint's
/// key meets. A container agent takes none (its credentials are brokered per use, never written into
/// it), and an agent on another machine names none. Only a reference this call writes is checked; one
/// already there stays as it was. The answer is the same for a missing entry, another kind and a closed
/// Vault, so it never says which entries exist.
fn vault_key_refusal(state: &AppState, actor: &Actor, target: &AgentDefinition, current: &str, new: &str) -> Option<Refusal> {
    let before = agent_env::effective(current);
    // An agent pointed at a server of its own talks to a model that server controls, and that model can run a
    // command that prints the environment: a key never goes into the environment of one, and an agent that holds a
    // key is not pointed at one by an agent.
    // Any variable that names a server counts, whoever set it and whichever harness reads it.
    let (servers_before, servers_after) = (agent_env::server_settings(&before), agent_env::server_settings(&agent_env::effective(new)));
    let moved = servers_before != servers_after;
    let own_server = !servers_after.is_empty() || agent_env::points_at_own_server_with(new, &target.model_vendor_base_url);
    for (name, value) in agent_env::effective(new) {
        let Some(entry) = agent_env::vault_ref(&value).filter(|_| agent_env::is_vault_key_name(&name)) else { continue };
        let written = before.get(&name) != Some(&value);
        if own_server && (written || moved) {
            return Some(bad_request(format!(
                "{name}: {} runs against a server of its own, and a key is not put in the environment of one; the operator sets that in My Agents",
                target.name
            )));
        }
        if !written {
            continue;
        }
        // A Google key stands in for the sign-in of the account linked to the agent: on an agent that has one,
        // an agent could swap the account that agent works under, so only the operator may.
        if agent_env::is_google_key_name(&name) && has_linked_google_account(state, target) {
            return Some(bad_request(format!(
                "{name}: {} works under a linked Google account, and a key would replace it; the operator unlinks the account or sets the key in My Agents",
                target.name
            )));
        }
        if target.runtime().is_container() {
            return Some(bad_request(format!(
                "{name}: {} is a container agent: a key is brokered to it per use and is not written into its environment",
                target.name
            )));
        }
        if let refusal @ Some(_) = entry_refusal(state, actor, target, &name, entry) {
            return refusal;
        }
    }
    None
}


/// Whether `target` has an account linked for the Google harness or for Google itself. A store that can't be
/// read counts as one, so a failure never lets a key through.
fn has_linked_google_account(state: &AppState, target: &AgentDefinition) -> bool {
    match state.identity_store.agent_identity_list_for_agent(&target.id) {
        Ok(links) => links.iter().any(|l| l.provider.eq_ignore_ascii_case("google") || l.provider.eq_ignore_ascii_case("gemini")),
        Err(_) => true,
    }
}

/// The entry ids a call writes into provider key variables, for the record: ids, never values.
fn vault_refs_written(current: &str, new: &str) -> Vec<String> {
    let before = agent_env::effective(current);
    agent_env::effective(new)
        .into_iter()
        .filter(|(name, value)| agent_env::is_vault_key_name(name) && before.get(name) != Some(value))
        .filter_map(|(name, value)| agent_env::vault_ref(&value).map(|id| format!("{name}->{id}")))
        .collect()
}

/// The refusal, recorded in the audit log, for a change that moves a model endpoint or writes a provider key
/// the acting agent or the target may not have. Setting an endpoint name is checked in full; taking one away
/// only for the keys it leaves behind.
fn address_and_key_refusal(
    state: &AppState,
    actor: &Actor,
    target: &AgentDefinition,
    current: &str,
    new: &str,
    change: &agent_env::Change,
) -> Option<Refusal> {
    let refusal = if change.sets_endpoint() {
        endpoint_refusal(state, actor, target, current, new)
    } else if change.touches_endpoint() {
        key_refusal(state, actor, target, current, new)
    } else {
        None
    };
    if let Some(refusal) = refusal {
        audit(state, actor, target, false, Some(&refusal.message), "refused (model endpoint)");
        return Some(refusal);
    }
    let refusal = vault_key_refusal(state, actor, target, current, new)?;
    audit(state, actor, target, false, Some(&refusal.message), "refused (Vault key)");
    Some(refusal)
}

/// Held from reading an environment to writing it, so two changes to the same
/// definition at once (two agents, or an agent and My Agents) don't lose one.
static ENV_WRITE: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn write_lock() -> std::sync::MutexGuard<'static, ()> {
    ENV_WRITE.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn run(state: &AppState, caller: Option<&Caller>, req: AgentEnvRequest) -> Result<Value, Refusal> {
    let actor = actor_of(state, caller)?;
    run_as(state, actor, req)
}

/// `env_get` or `env_set` for an agent on another machine (`remote_ops::agent_ops`): the same rules and
/// write a local call has, recorded under `who` (`slug@machine`). The agent must be named: a remote
/// caller has no definition here to default to.
pub(crate) fn run_remote(state: &AppState, who: &str, req: AgentEnvRequest) -> Result<Value, (StatusCode, String)> {
    if req.agent.as_deref().map(str::trim).filter(|a| !a.is_empty()).is_none() {
        return Err((StatusCode::BAD_REQUEST, "INVALID_ARG: agent is required: the id or slug of an agent on this machine".to_string()));
    }
    let actor = Actor { uid: format!("remote:{who}"), slug: who.to_string(), name: who.to_string() };
    run_as(state, actor, req).map_err(|r| (r.status, r.message))
}

fn run_as(state: &AppState, actor: Actor, req: AgentEnvRequest) -> Result<Value, Refusal> {
    let target = target_of(state, &actor, req.agent.as_deref())?;
    let _writing = (req.action == "set").then(write_lock);
    let current = current_text(state, &target.id)?;
    let agent = json!({ "id": target.id, "slug": target.slug, "name": target.name });
    match req.action.as_str() {
        "get" => Ok(json!({
            "agent": agent,
            "lines": agent_env::redacted(&current),
            "note": "values of names an agent may not set are shown as [hidden]; a change applies at the agent's next launch",
        })),
        "set" => set_env(state, &actor, &target, &current, &req, agent),
        other => Err(bad_request(format!("unknown env action '{other}': get or set"))),
    }
}

/// A client's save of an environment (`setagentcontent`, My Agents): stored, and taken to the pane the agent already
/// has, as `env_set` does.
pub(crate) fn save_by_client(state: &AppState, content: &AgentContent) -> Result<(), String> {
    let _writing = write_lock();
    let current = state.mstore.agent_content_get(&content.agent_id, agent_env::CONTENT_TYPE).map_err(|e| e.to_string())?;
    state.mstore.agent_content_set(content).map_err(|e| e.to_string())?;
    update_panes(state, &content.agent_id, &current.map(|c| c.content).unwrap_or_default(), &content.content);
    Ok(())
}

/// A pane the agent already has launches with the `cmd:env` it was made with (copied from the definition once, when the
/// pane was opened), so a saved change would never reach it. Moves each such pane from the definition's environment in
/// `old_text` to the one in `new_text`: a name that is new is added unless the pane already has it from the provider's own
/// entries, a name that changed is changed where the pane still has the old value, and a name that is gone is removed
/// where the pane has the old value. Reads the texts themselves, not a `Change`, whose values are hidden for a key.
/// Returns how many panes were updated. A running process keeps the environment it started with.
fn update_panes(state: &AppState, agent_id: &str, old_text: &str, new_text: &str) -> usize {
    let Ok(blocks) = super::agent_block::agent_blocks_by_uid(&state.mstore, agent_id) else { return 0 };
    let (old, new) = (agent_env::effective(old_text), agent_env::effective(new_text));
    // The launch gives the definition's structured model vendor URL precedence over the text: a pane that holds that value
    // holds it for the definition, whatever the text says, so taking a line of the text away never takes it from the pane.
    let vendor_url = state.mstore.agent_def_get(agent_id).ok().flatten().map(|d| d.model_vendor_base_url.trim().to_string()).unwrap_or_default();
    let mut updated = 0;
    for found in blocks {
        let Some(mut env) = found.block.meta.get("cmd:env").and_then(|v| v.as_object()).cloned() else { continue };
        let before = env.clone();
        for (name, value) in &new {
            let to = match old.get(name) {
                None if !env.contains_key(name) => true,
                Some(was) if was != value => env.get(name).and_then(Value::as_str) == Some(was.as_str()),
                _ => false,
            };
            if to {
                crate::backend::transcript::withhold_sources::env_credential(agent_id, name, value);
                env.insert(name.clone(), json!(value));
            }
        }
        for (name, was) in &old {
            let vendors_own = !vendor_url.is_empty() && name.eq_ignore_ascii_case("ANTHROPIC_BASE_URL") && was.trim() == vendor_url;
            if !vendors_own && !new.contains_key(name) && env.get(name).and_then(Value::as_str) == Some(was.as_str()) {
                env.remove(name);
            }
        }
        if env == before {
            continue;
        }
        let patch = crate::backend::obj::MetaMapType::from([("cmd:env".to_string(), Value::Object(env))]);
        match crate::server::service::update_object_meta(&state.mstore, &format!("block:{}", found.block.oid), &patch) {
            // The window merges its own copy of `cmd:env` into a launch, so it is told of the change.
            Ok(()) => {
                crate::backend::blockcontroller::core::broadcast_block_update(&state.mstore, &state.event_bus, &found.block.oid);
                updated += 1;
            }
            Err(e) => tracing::warn!(agent_id, block_id = %found.block.oid, "agent.env.set: could not update the pane's launch environment: {e}"),
        }
    }
    updated
}

/// `env_set`: the change `req` asks for, refused when it breaks a rule, else saved, audited and announced.
fn set_env(state: &AppState, actor: &Actor, target: &AgentDefinition, current: &str, req: &AgentEnvRequest, agent: Value) -> Result<Value, Refusal> {
    let new = match proposed(current, req) {
        Ok(new) => new,
        Err(refusal) => {
            audit(state, actor, target, false, Some(&refusal.message), "refused");
            return Err(refusal);
        }
    };
    let change = agent_env::diff(current, &new);
    if new == current {
        return Ok(json!({ "agent": agent, "changed": change, "note": "nothing changed" }));
    }
    // A name that changes nothing is refused, not accepted: ANTHROPIC_MODEL is read only for an agent pointed
    // at a server of its own, and the launch passes the pane's own `--model` to every other.
    if change.sets_model_name() && !agent_env::points_at_own_server_with(&new, &target.model_vendor_base_url) {
        let message = format!(
            "ANTHROPIC_MODEL has no effect on {}: it runs on Anthropic's own service with the model its pane's picker chose, which the launch passes as --model. Use Agents update with model (and effort) to change it; ANTHROPIC_MODEL is read only for an agent pointed at a server of its own (ANTHROPIC_BASE_URL in the same call, or the definition's model vendor URL)",
            target.name
        );
        audit(state, actor, target, false, Some(&message), "refused (ANTHROPIC_MODEL has no effect)");
        return Err(bad_request(message));
    }
    let endpoint = change.touches_endpoint();
    if let Some(refusal) = address_and_key_refusal(state, actor, target, current, &new, &change) {
        return Err(refusal);
    }
    if let Err(message) = save_text(state, &target.id, new.clone()) {
        audit(state, actor, target, false, Some(&message), "not saved");
        return Err(refuse(StatusCode::INTERNAL_SERVER_ERROR, message));
    }
    let panes = update_panes(state, &target.id, current, &new);
    let mut summary = if endpoint { format!("{} [model endpoint]", change.summary()) } else { change.summary() };
    let refs = vault_refs_written(current, &new);
    if !refs.is_empty() {
        summary = format!("{summary} [Vault keys: {}]", refs.join(", "));
    }
    let audit_id = audit(state, actor, target, true, None, &summary);
    tracing::info!(
        target: "identity",
        actor_uid = %actor.uid,
        actor = %actor.name,
        agent_id = %target.id,
        agent = %target.name,
        "agent.env.set: {summary}"
    );
    state.broker.publish_event::<crate::backend::mps_events::AgentContentChanged>(&(), vec![], 0);
    // A card and an Undo are for a change of address: not for a model name, nor for a key or a timeout on the address it had.
    let pointed = endpoint_notice::pointed(current, &new);
    let noticed = pointed.moved;
    let notice = noticed.then(|| {
        let event = endpoint_notice::open((&target.id, &target.slug, &target.name), (&actor.uid, &actor.name), pointed, current, &new, agentmux_common::time::now_ms());
        state.broker.publish_event::<crate::backend::mps_events::AgentEndpointNotice>(&event, vec![], 0);
        json!({ "id": event.id, "undo_for_ms": event.window_ms })
    });
    Ok(json!({
        "agent": agent,
        "changed": change,
        "lines": agent_env::redacted(&new),
        "audit_id": audit_id,
        "note": if noticed {
            "applies at the agent's next launch, on a conversation of its own: its pane and My Agents say who pointed it where, with an Undo for 30 seconds"
        } else if panes > 0 {
            "applies at the agent's next launch: its pane's launch environment is updated now, and a running process keeps the one it started with"
        } else {
            "applies at the agent's next launch"
        },
        "notice": notice,
    }))
}

/// Undo a model-server change within its window, for the person's Undo on the notice: puts the environment
/// back as it was. `by` is who pressed it, for the record.
pub(crate) fn undo_endpoint(state: &AppState, notice_id: &str, by: &str) -> Result<(), String> {
    let agent_id = endpoint_notice::agent_id_of(notice_id).ok_or_else(|| endpoint_notice::Refusal::Unknown.words().to_string())?;
    let def = stored_def(state, &agent_id).map_err(|r| r.message)?.ok_or_else(|| format!("no agent '{agent_id}' on this machine"))?;
    let actor = Actor { uid: format!("ui:{by}"), slug: by.to_string(), name: by.to_string() };
    let _writing = write_lock();
    let current = current_text(state, &def.id).map_err(|r| r.message)?;
    let (previous, event) = endpoint_notice::check_for_undo(notice_id, &current, agentmux_common::time::now_ms()).map_err(|r| r.words().to_string())?;
    if let Err(message) = save_text(state, &def.id, previous.clone()) {
        audit(state, &actor, &def, false, Some(&message), "undo of a model endpoint change: not saved");
        return Err(message);
    }
    // The pane the agent already has was given the endpoint too: it goes back with the definition.
    update_panes(state, &def.id, &current, &previous);
    endpoint_notice::finish_undo(notice_id);
    audit(state, &actor, &def, true, None, &format!("undid the model endpoint change {} made", event.by));
    state.broker.publish_event::<crate::backend::mps_events::AgentContentChanged>(&(), vec![], 0);
    state.broker.publish_event::<crate::backend::mps_events::AgentEndpointNotice>(&event, vec![], 0);
    Ok(())
}

/// `POST /api/v1/agent/env`
pub(crate) async fn handle_agent_env(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    Json(req): Json<AgentEnvRequest>,
) -> Response {
    let caller = caller.map(|Extension(c)| c);
    match tokio::task::spawn_blocking(move || run(&state, caller.as_ref(), req)).await {
        Ok(Ok(body)) => Json(body).into_response(),
        Ok(Err(r)) => (r.status, Json(json!({ "error": r.message }))).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": format!("agent env: {e}") }))).into_response(),
    }
}

#[cfg(test)]
#[path = "tests/agent_env_tests.rs"]
mod tests;

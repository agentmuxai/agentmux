// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The person's control of their connected assistants, from Connectors, Assistants: the list, pause, resume, revoke and
//! the scopes (SPEC_CONNECT_AN_ASSISTANT_REMOTE_MCP_2026_12_15.md, 2A step 6 and D7).
//!
//! AgentMux Cloud holds the connections; this asks it, with the person's own sign-in, and records who did what.
//!
//! - **Anyone** (the person, or an agent on their computer) may pause, resume or revoke a connection, and may **narrow**
//!   its scopes: each makes it do less. The record names who did it.
//! - **Widening** a connection's scopes is the person's consent, as the consent page is, so only the person's own window
//!   may do it. An agent may only *ask* for a wider set (the Assistants tool): the request waits on the connection's row for
//!   the person to allow or dismiss, and it changes nothing by itself.
//! - Revoking also gives back every task the assistant held, at once, with a history line.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::entry::{parse_list, Entry};
use crate::backend::rpc::actor::{actor_of, Actor};
use crate::backend::rpc::engine::WshRpcEngine;
use crate::backend::rpc_types::{RpcContext, COMMAND_ASSISTANT_ACT, COMMAND_ASSISTANT_SCOPES, COMMAND_LIST_ASSISTANTS};
use crate::backend::storage::work_queue::work_state;
use crate::server::work_tasks::record;
use crate::server::AppState;

const HTTP_TIMEOUT: Duration = Duration::from_secs(15);
/// The audit entry's action for a change to a connection.
const AUDIT_CHANGE: &str = "assistant.change";

// A connected assistant as the person's window shows it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct AssistantRow {
    pub id: String,
    pub name: String,
    pub vendor: String,
    // connected, paused (the same words the connection's status has in AgentMux Cloud)
    pub status: String,
    pub scopes: Vec<String>,
    // Seconds since 1970.
    #[ts(type = "number")]
    pub created_at: i64,
    #[ts(type = "number | null")]
    pub last_used_at: Option<i64>,
    // The slug of the board it works from.
    pub board: String,
    // The scopes an agent asked for on the person's behalf and that wait for the person's answer.
    pub wanted: Vec<String>,
}

// What the Assistants section shows: where an assistant connects to, and the ones that have.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct AssistantList {
    // The address the person gives their assistant's settings.
    pub mcp_url: String,
    pub assistants: Vec<AssistantRow>,
}

#[derive(Debug, Default, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ListAssistantsReq {
    #[serde(default)]
    pub refresh: bool,
}

#[derive(Debug, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct AssistantActReq {
    pub id: String,
    // pause, resume, revoke, or dismiss (the person puts away an agent's request for more scopes)
    pub action: String,
}

#[derive(Debug, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct AssistantScopesReq {
    pub id: String,
    pub scopes: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct AssistantDone {
    // Who the record says did it.
    pub by: String,
}

/// Who acts: the person's own window, or an agent (by its record label).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Who {
    Person(String),
    Agent(String),
}

impl Who {
    pub(crate) fn of(ctx: &RpcContext) -> Result<Who, String> {
        let actor = actor_of(ctx);
        match actor {
            Actor::Operator | Actor::Person(_) => Ok(Who::Person(actor.label())),
            Actor::Agent(_) => Ok(Who::Agent(actor.label())),
            Actor::Unproven | Actor::Srv => Err("FORBIDDEN: a connection is changed from the person's own AgentMux window or by one of their agents".to_string()),
        }
    }

    fn label(&self) -> &str {
        match self {
            Who::Person(l) | Who::Agent(l) => l,
        }
    }

    fn is_person(&self) -> bool {
        matches!(self, Who::Person(_))
    }
}

/// The scopes a change asks for, cleaned: each once, at least one. Whether Cloud knows them it answers itself.
fn clean_scopes(wanted: &[String]) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = Vec::new();
    for s in wanted.iter().map(|s| s.trim()) {
        if s.is_empty() || s.len() > 40 || !s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, ':' | '_' | '-')) {
            return Err("BAD_REQUEST: a scope is a short name such as tasks or tasks:write".to_string());
        }
        if !out.iter().any(|o| o == s) {
            out.push(s.to_string());
        }
    }
    if out.is_empty() {
        return Err("BAD_REQUEST: a connection keeps at least one scope; to end it, revoke it, and to stop it for now, pause it".to_string());
    }
    Ok(out)
}

/// The scopes to set, or why not. An agent may only take scopes away.
pub(crate) fn scopes_to_set(who: &Who, current: &[String], wanted: &[String]) -> Result<Vec<String>, String> {
    let wanted = clean_scopes(wanted)?;
    if !who.is_person() {
        let more: Vec<&str> = wanted.iter().filter(|w| !current.contains(w)).map(String::as_str).collect();
        if !more.is_empty() {
            return Err(format!(
                "FORBIDDEN: giving a connection more ({}) is the person's consent, as on the page they connected it from, so an agent can't. \
                 Ask for it with the Assistants tool's ask_scopes: the person sees the request on the connection's row in Connectors, Assistants, and allows it there.",
                more.join(", ")
            ));
        }
    }
    Ok(wanted)
}

/// Requests for more scopes that wait for the person, by connection. Kept in memory: a request is a note on a row, not a record.
fn wanted() -> &'static Mutex<HashMap<String, Vec<String>>> {
    static WANTED: OnceLock<Mutex<HashMap<String, Vec<String>>>> = OnceLock::new();
    WANTED.get_or_init(|| Mutex::new(HashMap::new()))
}

fn wanted_of(id: &str) -> Vec<String> {
    wanted().lock().map(|m| m.get(id).cloned().unwrap_or_default()).unwrap_or_default()
}

fn forget_wanted(id: &str) {
    if let Ok(mut m) = wanted().lock() {
        m.remove(id);
    }
}

/// A connection id as it goes into a URL: only the characters Cloud makes ids of.
fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 80 && id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
}

async fn cloud(state: &AppState) -> Result<(String, String), String> {
    let scheduler = crate::broker::get_global().ok_or("UNAVAILABLE: AgentMux Cloud is not reachable from here")?;
    let token = crate::muxbus::cloud_subscriber::load_valid_token(&state.id_store, &scheduler)
        .await
        .ok_or("UNAVAILABLE: sign in to AgentMux Cloud to see and change your connected assistants")?;
    Ok((crate::muxbus::gateway::rest_base_url(), token))
}

async fn list_entries(state: &AppState) -> Result<Vec<Entry>, String> {
    let (base, token) = cloud(state).await?;
    let res = state
        .http_client
        .get(format!("{base}/api/assistant/v1/connections"))
        .bearer_auth(&token)
        .timeout(HTTP_TIMEOUT)
        .send()
        .await
        .map_err(|_| "UNAVAILABLE: AgentMux Cloud did not answer".to_string())?;
    if !res.status().is_success() {
        return Err("UNAVAILABLE: AgentMux Cloud did not give the list of connected assistants".to_string());
    }
    let body = res.text().await.map_err(|_| "UNAVAILABLE: AgentMux Cloud did not answer".to_string())?;
    Ok(parse_list(&body))
}

async fn post_cloud(state: &AppState, id: &str, what: &str, body: Value) -> Result<(), String> {
    let (base, token) = cloud(state).await?;
    let res = state
        .http_client
        .post(format!("{base}/api/assistant/v1/connections/{id}/{what}"))
        .bearer_auth(&token)
        .timeout(HTTP_TIMEOUT)
        .json(&body)
        .send()
        .await
        .map_err(|_| "UNAVAILABLE: AgentMux Cloud did not answer; nothing was changed".to_string())?;
    match res.status().as_u16() {
        200..=299 => Ok(()),
        404 => Err("NOT_FOUND: that connection is gone (ended, or not yours)".to_string()),
        400 => Err("BAD_REQUEST: AgentMux Cloud does not know one of those scopes".to_string()),
        _ => Err("UNAVAILABLE: AgentMux Cloud refused the change; nothing was changed".to_string()),
    }
}

fn row_of(e: &Entry) -> AssistantRow {
    AssistantRow {
        id: e.id.clone(),
        name: e.name.clone(),
        vendor: e.vendor.clone(),
        status: e.status.clone(),
        scopes: e.scopes.clone(),
        created_at: e.created_at,
        last_used_at: e.last_used_at,
        board: e.board_slug(),
        wanted: wanted_of(&e.id),
    }
}

/// The connections of the signed-in account, as the window shows them. `refresh` also wakes the loop that answers
/// assistants, so it lists again at once and the gate holds what the person just changed.
pub(crate) async fn list(state: &AppState, refresh: bool) -> Result<AssistantList, String> {
    if refresh {
        crate::muxbus::assistant_wake::notifier().notify_one();
    }
    let assistants = list_entries(state).await?.iter().map(row_of).collect();
    Ok(AssistantList { mcp_url: format!("{}/api/assistant/mcp", crate::muxbus::gateway::rest_base_url().trim_end_matches('/')), assistants })
}

/// The audit line for a change: who, what, which connection and how it went. No content.
fn audit(state: &AppState, who: &Who, id: &str, what: &str, outcome: &Result<(), String>) {
    let request_id = uuid::Uuid::new_v4().to_string();
    let reason = format!("{} {what} {}", who.label(), super::pull::clip(id));
    let error = outcome.as_ref().err().map(|_| "refused");
    state.reactive_handler.log_fleet_action_audit(Some(who.label()), "assistant", "", AUDIT_CHANGE, outcome.is_ok(), error, &request_id, Some(&reason));
}

async fn entry_of(state: &AppState, id: &str) -> Result<Entry, String> {
    if !valid_id(id) {
        return Err("BAD_REQUEST: that is not a connection id".to_string());
    }
    list_entries(state).await?.into_iter().find(|e| e.id == id).ok_or_else(|| "NOT_FOUND: no such connected assistant".to_string())
}

/// Pause, resume or revoke a connection, or put away a request for more scopes.
pub(crate) async fn act(state: &AppState, who: &Who, id: &str, action: &str) -> Result<AssistantDone, String> {
    let entry = entry_of(state, id).await?;
    let outcome = match action {
        "pause" | "resume" => post_cloud(state, id, action, json!({})).await,
        "revoke" => {
            let ended = post_cloud(state, id, "revoke", json!({})).await;
            if ended.is_ok() {
                forget_wanted(id);
                give_back_tasks(state, &entry, who);
            }
            ended
        }
        "dismiss" if who.is_person() => {
            forget_wanted(id);
            Ok(())
        }
        "dismiss" => Err("FORBIDDEN: only the person puts away a request for more scopes".to_string()),
        _ => Err("BAD_REQUEST: the action is pause, resume, revoke or dismiss".to_string()),
    };
    audit(state, who, id, action, &outcome);
    outcome.map(|()| AssistantDone { by: who.label().to_string() })
}

/// Set the connection's scopes: the person any set, an agent only a narrower one.
pub(crate) async fn set_scopes(state: &AppState, who: &Who, id: &str, wanted_scopes: &[String]) -> Result<AssistantDone, String> {
    let entry = entry_of(state, id).await?;
    let scopes = scopes_to_set(who, &entry.scopes, wanted_scopes)?;
    let outcome = post_cloud(state, id, "scopes", json!({ "scopes": scopes })).await;
    if outcome.is_ok() {
        // What was asked for and is now given (or no longer wanted) is not waiting any more.
        if let Ok(mut m) = wanted().lock() {
            if let Some(w) = m.get_mut(id) {
                w.retain(|s| !scopes.contains(s));
                if w.is_empty() {
                    m.remove(id);
                }
            }
        }
    }
    audit(state, who, id, "scopes", &outcome);
    outcome.map(|()| AssistantDone { by: who.label().to_string() })
}

/// What an agent's request adds to the row: the scopes the connection does not have, or why there is nothing to ask for.
fn wanted_after(current: &[String], asked: &[String]) -> Result<Vec<String>, String> {
    let more: Vec<String> = clean_scopes(asked)?.into_iter().filter(|s| !current.contains(s)).collect();
    if more.is_empty() {
        return Err("BAD_REQUEST: the connection already has those scopes".to_string());
    }
    Ok(more)
}

/// An agent asks for more scopes for a connection: nothing changes, the request shows on the connection's row in Connectors,
/// Assistants, where the person allows or dismisses it.
pub(crate) async fn ask_scopes(state: &AppState, who: &Who, id: &str, asked: &[String]) -> Result<AssistantDone, String> {
    let entry = entry_of(state, id).await?;
    let more = wanted_after(&entry.scopes, asked)?;
    if let Ok(mut m) = wanted().lock() {
        let list = m.entry(id.to_string()).or_default();
        for s in more {
            if !list.contains(&s) {
                list.push(s);
            }
        }
    }
    let outcome: Result<(), String> = Ok(());
    audit(state, who, id, "asked for more scopes", &outcome);
    Ok(AssistantDone { by: who.label().to_string() })
}

/// Every task the connection held goes back to the pool, with a history line: work is never stranded behind a connection
/// nobody can use. A task waiting for the person's answer to its question goes back too, its question cleared.
pub(super) fn give_back_tasks(state: &AppState, entry: &Entry, who: &Who) {
    let holder = entry.holder();
    let now = agentmux_common::time::now_ms();
    let reason = format!("{}: the connection {} was ended", who.label(), entry.name.trim());
    let mut any = false;
    for s in [work_state::CLAIMED, work_state::BLOCKED] {
        let items = crate::server::work_queue::list_items(state, s, Some(500), Some(&entry.board_slug()), None).unwrap_or_default();
        for item in items.iter().filter(|i| i.get("claimed_by").and_then(Value::as_str) == Some(holder.as_str())) {
            let Some(work_id) = item.get("id").and_then(Value::as_str) else { continue };
            if let Ok(Some(back)) = state.work_store.work_take_back(work_id, None, &reason, now) {
                let kind = if who.is_person() { "operator" } else { "agent" };
                record(state, work_id, who.label(), kind, "taken_back", s, &back.state, &reason);
                any = true;
            }
        }
    }
    if any {
        crate::server::work_queue::publish_changed(state);
    }
}

/// The window's commands: list, pause or resume or revoke or dismiss, and set the scopes. They are the window's alone (no
/// agent may call them: see `action_access`); an agent's way is the Assistants tool, which narrows and only asks to widen.
pub(crate) fn register(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let s = state.clone();
    engine.register_typed(COMMAND_LIST_ASSISTANTS, move |cmd: Option<ListAssistantsReq>, ctx| {
        let s = s.clone();
        async move {
            Who::of(&ctx)?;
            list(&s, cmd.is_some_and(|c| c.refresh)).await
        }
    });
    let s = state.clone();
    engine.register_typed(COMMAND_ASSISTANT_ACT, move |cmd: AssistantActReq, ctx| {
        let s = s.clone();
        async move { act(&s, &Who::of(&ctx)?, cmd.id.trim(), cmd.action.trim()).await }
    });
    let s = state.clone();
    engine.register_typed(COMMAND_ASSISTANT_SCOPES, move |cmd: AssistantScopesReq, ctx| {
        let s = s.clone();
        async move { set_scopes(&s, &Who::of(&ctx)?, cmd.id.trim(), &cmd.scopes).await }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(list: &[&str]) -> Vec<String> {
        list.iter().map(|x| x.to_string()).collect()
    }
    fn person() -> Who {
        Who::Person("operator".into())
    }
    fn agent() -> Who {
        Who::Agent("agent:loap".into())
    }

    #[test]
    fn an_agent_may_narrow_a_connection_and_the_person_may_set_any() {
        let now = s(&["tasks", "tasks:write", "status"]);
        assert_eq!(scopes_to_set(&agent(), &now, &s(&["tasks"])).unwrap(), s(&["tasks"]));
        assert_eq!(scopes_to_set(&agent(), &now, &s(&["status", "tasks", "status"])).unwrap(), s(&["status", "tasks"]));
        // The same set is not a widening.
        assert!(scopes_to_set(&agent(), &now, &now).is_ok());
        assert_eq!(scopes_to_set(&person(), &s(&["tasks"]), &s(&["tasks", "tasks:write"])).unwrap(), s(&["tasks", "tasks:write"]));
    }

    #[test]
    fn an_agent_cannot_widen_and_is_told_what_to_do_instead() {
        let now = s(&["tasks"]);
        let why = scopes_to_set(&agent(), &now, &s(&["tasks", "tasks:write", "memory:own"])).unwrap_err();
        assert!(why.starts_with("FORBIDDEN"), "{why}");
        assert!(why.contains("tasks:write") && why.contains("memory:own") && !why.contains("(tasks,"), "{why}");
        assert!(why.contains("ask_scopes") && why.contains("Connectors, Assistants"), "{why}");
        // A scope swapped for another one is a widening too.
        assert!(scopes_to_set(&agent(), &now, &s(&["status"])).is_err());
    }

    #[test]
    fn a_connection_keeps_one_scope_and_a_scope_is_a_plain_word() {
        for bad in [s(&[]), s(&[""]), s(&["tasks write"]), s(&["tasks/../x"]), vec!["x".repeat(41)]] {
            assert!(scopes_to_set(&person(), &s(&["tasks"]), &bad).unwrap_err().starts_with("BAD_REQUEST"), "{bad:?}");
        }
    }

    #[test]
    fn a_request_for_more_names_only_what_the_connection_lacks() {
        let now = s(&["tasks"]);
        assert_eq!(wanted_after(&now, &s(&["tasks", "tasks:write", "tasks:write"])).unwrap(), s(&["tasks:write"]));
        assert!(wanted_after(&now, &s(&["tasks"])).unwrap_err().starts_with("BAD_REQUEST"));
        assert!(wanted_after(&now, &s(&[])).is_err());
    }

    #[test]
    fn an_id_goes_into_a_url_only_when_it_is_one() {
        assert!(valid_id("conn_AbC-123_x"));
        for bad in ["", "conn/../x", "conn x", "conn?x=1", &"c".repeat(81)] {
            assert!(!valid_id(bad), "{bad}");
        }
    }

    #[test]
    fn a_request_for_more_waits_on_the_row_until_it_is_given_or_put_away() {
        forget_wanted("conn_manage_test");
        wanted().lock().unwrap().insert("conn_manage_test".into(), s(&["tasks:write"]));
        assert_eq!(wanted_of("conn_manage_test"), s(&["tasks:write"]));
        forget_wanted("conn_manage_test");
        assert!(wanted_of("conn_manage_test").is_empty());
    }
}

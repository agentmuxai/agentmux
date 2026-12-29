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

use super::entry::{parse_ended, parse_list, Ended, Entry};
use crate::backend::rpc::actor::{actor_of, Actor};
use crate::backend::rpc::engine::WshRpcEngine;
use crate::backend::rpc_types::{AuditEntry, AuditQueryReq, RpcContext, COMMAND_ASSISTANT_ACT, COMMAND_ASSISTANT_ACTIVITY, COMMAND_ASSISTANT_MINT, COMMAND_ASSISTANT_SCOPES, COMMAND_LIST_ASSISTANTS};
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
    // The lead agent that answers it (its name), or none while no leader is chosen.
    pub leader: Option<String>,
    // The agents of this computer that may be its leader (those whose seat is leader): the choices the row offers.
    pub leaders: Vec<String>,
    // `abuse` when AgentMux Cloud paused it for repeated refused calls (it resumes by itself); none for a pause the person made.
    pub paused_for: Option<String>,
    // Seconds since 1970: when that pause ends.
    #[ts(type = "number | null")]
    pub paused_until: Option<i64>,
    // The slug of the board it works from.
    pub board: String,
    // The scopes an agent asked for on the person's behalf and that wait for the person's answer.
    pub wanted: Vec<String>,
    // Its vendor may see public work only (Grok, Meta Muse).
    pub public_only: bool,
    // The person marked its board as holding public work only; a public-only assistant sees nothing before that.
    pub public: bool,
    // Seconds since 1970: when a connection made with a token ends.
    #[ts(type = "number | null")]
    pub expires_at: Option<i64>,
    // Which computer answers its calls: `here`, `this_computer` (another AgentMux on this one), `elsewhere`, `none`, or empty when AgentMux Cloud says nothing about it.
    pub answers: String,
    // That computer's name, when it is `elsewhere`.
    pub answers_on: String,
}

// A connection that ran out, so the person sees why that assistant stopped.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct AssistantEnded {
    pub id: String,
    pub name: String,
    pub vendor: String,
    // Seconds since 1970.
    #[ts(type = "number")]
    pub ended_at: i64,
}

// The brief assistants are told to follow. Any agent on this computer can edit it, so the person sees when it last changed
// and whether it is being served: it is not when it holds something that must not leave this computer.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct AssistantBrief {
    // When the entry was last saved, in milliseconds; none when it is not set up.
    #[ts(type = "number | null")]
    pub changed_at: Option<i64>,
    // Whether assistants are given it now.
    pub served: bool,
    // Why not, when it is not served (never the content).
    pub why_not: Option<String>,
}

// What the Assistants section shows: where an assistant connects to, and the ones that have.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct AssistantList {
    // The address the person gives their assistant's settings.
    pub mcp_url: String,
    pub assistants: Vec<AssistantRow>,
    pub ended: Vec<AssistantEnded>,
    pub brief: AssistantBrief,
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
    // pause, resume, revoke, answer_here, or dismiss (the person puts away an agent's request for more scopes), or leader
    // (with `leader`)
    pub action: String,
    // leader: the agent that receives the assistant's messages and may answer it, one of the row's `leaders`
    #[serde(default)]
    #[ts(optional)]
    pub leader: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct AssistantScopesReq {
    pub id: String,
    pub scopes: Vec<String>,
}

// What the person asks for when they make a connection with a token (for a vendor that takes a header instead of a sign-in).
#[derive(Debug, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct AssistantMintReq {
    // What the person calls it, 2 to 60 characters.
    pub name: String,
    // The vendor's id (claude, chatgpt, gemini, grok, muse, ...).
    pub vendor: String,
    pub scopes: Vec<String>,
    // How many days the token lives, 1 to 90; left out it is 30 (AgentMux Cloud's own default).
    #[serde(default)]
    #[ts(optional)]
    pub days: Option<u32>,
}

// The new connection and its token. The token is in this answer and nowhere else: show it once, never log it.
#[derive(Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct AssistantMinted {
    pub id: String,
    pub token: String,
    // Seconds since 1970: when the token stops working (90 days).
    #[ts(type = "number")]
    pub expires_at: i64,
}

impl std::fmt::Debug for AssistantMinted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AssistantMinted").field("id", &self.id).field("token", &"[shown once]").field("expires_at", &self.expires_at).finish()
    }
}

// Which connection's calls to list.
#[derive(Debug, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct AssistantActivityReq {
    pub id: String,
}

// One call an assistant made, with no content: what it called and whether it was carried out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct AssistantCall {
    // Milliseconds since 1970.
    #[ts(type = "number")]
    pub at: u64,
    // The tool (Tasks, Memory, ...), as the assistant wrote it, cut to letters and digits.
    pub tool: String,
    // The tool's action (claim, update, ...); empty when the call named none.
    pub action: String,
    // What it named (a task id, a memory file); empty when it named none.
    pub object: String,
    // False when it was refused or failed.
    pub ok: bool,
}

// The last calls one connection made, newest first.
#[derive(Debug, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct AssistantActivity {
    pub calls: Vec<AssistantCall>,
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
pub(super) fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 80 && id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
}

/// A stand-in for AgentMux Cloud in the tests of this file: what it lists, and what was posted to it.
#[cfg(test)]
pub(super) mod fake_cloud {
    use super::{Entry, Value};
    use std::sync::Mutex;

    #[derive(Default)]
    pub(in super::super) struct Cloud {
        pub entries: Vec<Entry>,
        /// (connection id, what was posted: pause, resume, revoke or scopes, body)
        pub posted: Vec<(String, String, Value)>,
        /// The bodies posted to make a connection with a token.
        pub minted: Vec<Value>,
    }
    pub(in super::super) static CLOUD: Mutex<Option<Cloud>> = Mutex::new(None);
}

async fn cloud(state: &AppState) -> Result<(String, String), String> {
    let scheduler = crate::broker::get_global().ok_or("UNAVAILABLE: AgentMux Cloud is not reachable from here")?;
    let token = crate::muxbus::cloud_subscriber::load_valid_token(&state.id_store, &scheduler)
        .await
        .ok_or("UNAVAILABLE: sign in to AgentMux Cloud to see and change your connected assistants")?;
    Ok((crate::muxbus::gateway::rest_base_url(), token))
}

async fn list_entries(state: &AppState) -> Result<Vec<Entry>, String> {
    list_all(state).await.map(|(entries, _)| entries)
}

/// The connections, and the ones that ran out.
async fn list_all(state: &AppState) -> Result<(Vec<Entry>, Vec<Ended>), String> {
    #[cfg(test)]
    if let Some(fake) = fake_cloud::CLOUD.lock().unwrap().as_ref() {
        return Ok((fake.entries.clone(), Vec::new()));
    }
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
    Ok((parse_list(&body), parse_ended(&body)))
}

async fn post_cloud(state: &AppState, id: &str, what: &str, body: Value) -> Result<(), String> {
    #[cfg(test)]
    if let Some(fake) = fake_cloud::CLOUD.lock().unwrap().as_mut() {
        fake.posted.push((id.to_string(), what.to_string(), body));
        return Ok(());
    }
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

/// Asks Cloud to make a connection with a token. The answer is the new connection's id, its token and when it ends; the
/// token is in nothing else and is not logged.
async fn post_mint(state: &AppState, body: Value) -> Result<AssistantMinted, String> {
    #[cfg(test)]
    if let Some(fake) = fake_cloud::CLOUD.lock().unwrap().as_mut() {
        fake.minted.push(body);
        return Ok(AssistantMinted { id: "conn_FakeMint1234".to_string(), token: "amct_fake".to_string(), expires_at: 1_800_000_000 });
    }
    let (base, token) = cloud(state).await?;
    let res = state
        .http_client
        .post(format!("{base}/api/assistant/v1/connections/token"))
        .bearer_auth(&token)
        .timeout(HTTP_TIMEOUT)
        .json(&body)
        .send()
        .await
        .map_err(|_| "UNAVAILABLE: AgentMux Cloud did not answer; nothing was made".to_string())?;
    match res.status().as_u16() {
        201 => res.json::<AssistantMinted>().await.map_err(|_| "UNAVAILABLE: AgentMux Cloud's answer could not be read; revoke the new connection in Connectors, Assistants if one appeared".to_string()),
        409 => Err("CONFLICT: five connections made with a token are already live; revoke one first".to_string()),
        429 => Err("RATE_LIMITED: ten connections were made with a token in the last hour; try again later".to_string()),
        403 => Err("FORBIDDEN: this AgentMux account can't connect assistants".to_string()),
        400 => Err("BAD_REQUEST: AgentMux Cloud does not know that vendor or one of those scopes".to_string()),
        _ => Err("UNAVAILABLE: AgentMux Cloud refused; nothing was made".to_string()),
    }
}

/// Makes a connection with a token, for a vendor that takes a header. A token is a credential: only the person, in their own
/// window, makes one (an agent never does).
pub(crate) async fn mint(state: &AppState, who: &Who, ask: &AssistantMintReq) -> Result<AssistantMinted, String> {
    if !who.is_person() {
        return Err("FORBIDDEN: a connection token is a credential: only the person makes one, in Connectors, Assistants".to_string());
    }
    let mut body = mint_body(ask)?;
    // Which install the token is made on, and the computer's name.
    if let Some(id) = crate::backend::fleet_source::install_id() {
        body["install"] = json!(id);
        body["instance"] = json!(super::pull::instance_name());
    }
    let made = post_mint(state, body).await;
    let id = made.as_ref().map(|m| m.id.clone()).unwrap_or_default();
    audit(state, who, &id, "mint", &made.as_ref().map(|_| ()).map_err(|e| e.clone()));
    if made.is_ok() {
        // The loop lists again at once, so the new connection's board is made and the gate holds it.
        crate::muxbus::assistant_wake::notifier().notify_one();
    }
    made
}

/// What Cloud is asked, or why the ask is not one: a name of 2 to 60 characters, a vendor id, at least one scope.
fn mint_body(ask: &AssistantMintReq) -> Result<Value, String> {
    let name = ask.name.trim();
    let length = name.chars().count();
    if !(2..=60).contains(&length) {
        return Err("BAD_REQUEST: the name is 2 to 60 characters".to_string());
    }
    let vendor = ask.vendor.trim().to_ascii_lowercase();
    if vendor.is_empty() || vendor.len() > 30 || !vendor.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-') {
        return Err("BAD_REQUEST: the vendor is its id: letters, digits and hyphens".to_string());
    }
    let scopes = clean_scopes(&ask.scopes)?;
    let mut body = json!({ "name": name, "vendor": vendor, "scopes": scopes });
    if let Some(days) = ask.days {
        if !(1..=90).contains(&days) {
            return Err("BAD_REQUEST: a token lives 1 to 90 days".to_string());
        }
        body["days"] = json!(days);
    }
    Ok(body)
}

fn row_of(e: &Entry, leader: Option<String>, leaders: Vec<String>) -> AssistantRow {
    // A Cloud that says nothing about homes gets no line and no button (`answers` empty).
    let (answers, answers_on) = match &e.home {
        None => ("", String::new()),
        Some(home) => super::entry::answers(home.as_ref(), crate::backend::fleet_source::install_id().as_deref(), &super::pull::instance_name()),
    };
    AssistantRow {
        answers: answers.to_string(),
        answers_on,
        id: e.id.clone(),
        name: e.name.clone(),
        vendor: e.vendor.clone(),
        status: e.status.clone(),
        scopes: e.scopes.clone(),
        created_at: e.created_at,
        last_used_at: e.last_used_at,
        leader,
        leaders,
        paused_for: e.paused_for.clone(),
        paused_until: e.paused_until,
        board: e.board_slug(),
        wanted: wanted_of(&e.id),
        public_only: e.public_only(),
        public: super::public_mark::is_marked(&e.id),
        expires_at: e.expires_at,
    }
}

/// The address the person gives their assistant: the connector's own name, `mcp.<zone>`, beside AgentMux Cloud's relay
/// (`muxbus.<zone>`), which stays for this computer's own calls. A relay address that is not named `muxbus.` (a local or
/// custom one) is used as it is.
fn connector_url(relay_base: &str) -> String {
    let base = relay_base.trim_end_matches('/');
    let own = match base.split_once("://") {
        Some((scheme, rest)) if rest.starts_with("muxbus.") => format!("{scheme}://mcp.{}", &rest["muxbus.".len()..]),
        _ => base.to_string(),
    };
    format!("{own}/api/assistant/mcp")
}

/// The connections of the signed-in account, as the window shows them. `refresh` also wakes the loop that answers
/// assistants, so it lists again at once and the gate holds what the person just changed.
pub(crate) async fn list(state: &AppState, refresh: bool) -> Result<AssistantList, String> {
    if refresh {
        crate::muxbus::assistant_wake::notifier().notify_one();
    }
    let leaders = super::leader::leader_ids(state);
    let (entries, ended) = list_all(state).await?;
    let assistants = entries.iter().map(|e| row_of(e, super::leader::leader_of(state, &e.id), leaders.clone())).collect();
    let ended = ended.into_iter().map(|e| AssistantEnded { id: e.id, name: e.name, vendor: e.vendor, ended_at: e.ended_at }).collect();
    let brief = super::memory_read::brief_status(state);
    Ok(AssistantList { mcp_url: connector_url(&crate::muxbus::gateway::rest_base_url()), assistants, ended, brief })
}

/// The audit line for a change: who, what, which connection and how it went. No content.
fn audit(state: &AppState, who: &Who, id: &str, what: &str, outcome: &Result<(), String>) {
    let request_id = uuid::Uuid::new_v4().to_string();
    let reason = format!("{} {what} {}", who.label(), super::pull::clip(id));
    let error = outcome.as_ref().err().map(|_| "refused");
    state.reactive_handler.log_fleet_action_audit(Some(who.label()), "assistant", "", AUDIT_CHANGE, outcome.is_ok(), error, &request_id, Some(&reason));
}

pub(super) async fn entry_of(state: &AppState, id: &str) -> Result<Entry, String> {
    if !valid_id(id) {
        return Err("BAD_REQUEST: that is not a connection id".to_string());
    }
    list_entries(state).await?.into_iter().find(|e| e.id == id).ok_or_else(|| "NOT_FOUND: no such connected assistant".to_string())
}

/// The most calls the window lists for one connection.
const ACTIVITY_MAX: u32 = 200;

/// The calls in a page of the Audit that this connection made, newest first. `pull::audit` writes a call as an action
/// row `assistant.call` with the reason `<actor>: <tool> <action> <object>` (each word cut to letters and digits, so
/// none holds a space) and no content; a failure shows in the row's summary. Another connection's rows are left out
/// by the exact lead (`assistant:<id>: `), so an id that begins with this one is not taken for it.
fn calls_of(entries: &[AuditEntry], actor: &str) -> Vec<AssistantCall> {
    let lead = format!("{actor}: ");
    entries
        .iter()
        .filter(|e| e.kind == "action" && e.outcome.as_deref() == Some(super::pull::AUDIT_CALL))
        .filter_map(|e| {
            // One space between the words, so an empty action stays empty and the object stays the object.
            let mut words = e.reason.as_deref()?.strip_prefix(lead.as_str())?.trim().split(' ');
            let tool = words.next().filter(|t| !t.is_empty())?.to_string();
            let action = words.next().unwrap_or("").to_string();
            let object = words.next().unwrap_or("").to_string();
            Some(AssistantCall { at: e.ts_ms, tool, action, object, ok: !e.summary.contains(" (failed") })
        })
        .take(ACTIVITY_MAX as usize)
        .collect()
}

/// The actor name the audit holds for this connection, or why the person's window may not list its calls.
fn activity_actor(who: &Who, id: &str) -> Result<String, String> {
    if !who.is_person() {
        return Err("FORBIDDEN: what an assistant did is for the person, in Connectors, Assistants".to_string());
    }
    if !valid_id(id) {
        return Err("BAD_REQUEST: that is not a connection id".to_string());
    }
    Ok(format!("assistant:{id}"))
}

/// What one connection did lately, for the window's Activity list: only the person's window reads it (the calls of
/// another assistant are not for an agent to read), and no row holds any content.
pub(crate) async fn activity(state: &AppState, who: &Who, id: &str) -> Result<AssistantActivity, String> {
    let actor = activity_actor(who, id)?;
    // The filter holds the lead's colon and space, so the limit counts this connection's rows and not an id that begins with it.
    let ask = AuditQueryReq { kinds: Some(vec!["action".to_string()]), text: Some(format!("{actor}: ")), limit: Some(ACTIVITY_MAX), ..Default::default() };
    let page = {
        let state = state.clone();
        // Reads files and the registry: off the async workers.
        tokio::task::spawn_blocking(move || crate::server::app_api::audit_query::query_here(&state, &ask, false)).await.map_err(|e| format!("FAILED: {e}"))??
    };
    Ok(AssistantActivity { calls: calls_of(&page.entries, &actor) })
}

/// What Cloud is asked to make `install`, on the computer `name`, the one that answers a connection.
fn home_request(install: &str, name: &str) -> String {
    format!("home?install={install}&instance={name}")
}

/// Pause, resume or revoke a connection, have this computer answer it, or put away a request for more scopes.
pub(crate) async fn act(state: &AppState, who: &Who, id: &str, action: &str) -> Result<AssistantDone, String> {
    let entry = entry_of(state, id).await?;
    let outcome = match action {
        "pause" | "resume" => post_cloud(state, id, action, json!({})).await,
        "revoke" => {
            let ended = post_cloud(state, id, "revoke", json!({})).await;
            if ended.is_ok() {
                forget_wanted(id);
                let _ = super::public_mark::set_marked(id, false);
                give_back_tasks(state, &entry, who);
            }
            ended
        }
        // This computer answers its calls from now on: the person's choice, or an agent's of theirs. The assistant has no way here.
        "answer_here" => match crate::backend::fleet_source::install_id() {
            Some(install) => {
                let moved = post_cloud(state, id, &home_request(&install, &super::pull::instance_name()), json!({})).await;
                if moved.is_ok() {
                    // The loop lists again at once, so this computer has the connection's board.
                    crate::muxbus::assistant_wake::notifier().notify_one();
                }
                moved
            }
            None => Err("UNAVAILABLE: this AgentMux has no id to be named by; nothing was changed".to_string()),
        },
        "public" | "private" if !entry.public_only() => Err("BAD_REQUEST: that assistant is not limited to public work".to_string()),
        // Marking the board public lets a public-only vendor read it: the person's consent, as widening scopes is.
        "public" if who.is_person() => super::public_mark::set_marked(id, true).map_err(|e| format!("FAILED: {e}")),
        "public" => Err("FORBIDDEN: marking a board as holding public work lets a public-only assistant read it, which is the person's call. Ask them to do it in Connectors, Assistants".to_string()),
        // Taking the mark away makes it see less: anyone may.
        "private" => super::public_mark::set_marked(id, false).map_err(|e| format!("FAILED: {e}")),
        "dismiss" if who.is_person() => {
            forget_wanted(id);
            Ok(())
        }
        "dismiss" => Err("FORBIDDEN: only the person puts away a request for more scopes".to_string()),
        _ => Err("BAD_REQUEST: the action is pause, resume, revoke, answer_here, dismiss, public or private".to_string()),
    };
    audit(state, who, id, action, &outcome);
    outcome.map(|()| AssistantDone { by: who.label().to_string() })
}

/// Choose which leader agent receives an assistant's messages and may answer it: one of this computer's leader-seat agents.
/// The person or an agent may; it is recorded as whoever did it.
pub(crate) async fn set_leader(state: &AppState, who: &Who, id: &str, leader: &str) -> Result<AssistantDone, String> {
    entry_of(state, id).await?;
    let outcome = super::leader::set(state, id, leader);
    audit(state, who, id, "leader", &outcome);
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
    let kind = if who.is_person() { "operator" } else { "agent" };
    give_back(state, entry, who.label(), kind);
}

/// [`give_back_tasks`], recorded as `by`, of the kind `by_kind`. False when a task it holds may not have gone back.
pub(super) fn give_back(state: &AppState, entry: &Entry, by: &str, by_kind: &str) -> bool {
    let holder = entry.holder();
    let now = agentmux_common::time::now_ms();
    match state.work_store.work_board_resolve(Some(&entry.board_slug()), now) {
        Ok(_) => {}
        // No board of its own here, so it holds nothing here.
        Err(crate::backend::storage::work_boards::BoardError::Refused(_)) => return true,
        Err(e) => {
            tracing::warn!(error = %e, "assistant: the board of an ended connection could not be read");
            return false;
        }
    }
    let reason = format!("{by}: the connection {} was ended", entry.label());
    let mut any = false;
    let mut all = true;
    for s in [work_state::CLAIMED, work_state::BLOCKED] {
        let items = crate::server::work_queue::list_items(state, s, Some(500), Some(&entry.board_slug()), None).unwrap_or_else(|e| {
            tracing::warn!(error = %e, "assistant: the tasks of an ended connection could not be read");
            all = false;
            Vec::new()
        });
        for item in items.iter().filter(|i| i.get("claimed_by").and_then(Value::as_str) == Some(holder.as_str())) {
            let Some(work_id) = item.get("id").and_then(Value::as_str) else { continue };
            match state.work_store.work_take_back(work_id, None, &reason, now) {
                Ok(Some(back)) => {
                    record(state, work_id, by, by_kind, "taken_back", s, &back.state, &reason);
                    any = true;
                }
                // Not held any more.
                Ok(None) => {}
                Err(e) => {
                    tracing::warn!(error = %e, "assistant: a task of an ended connection could not be given back");
                    all = false;
                }
            }
        }
    }
    if any {
        crate::server::work_queue::publish_changed(state);
    }
    all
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
        async move {
            let who = Who::of(&ctx)?;
            match cmd.action.trim() {
                "leader" => set_leader(&s, &who, cmd.id.trim(), cmd.leader.as_deref().unwrap_or("")).await,
                other => act(&s, &who, cmd.id.trim(), other).await,
            }
        }
    });
    let s = state.clone();
    engine.register_typed(COMMAND_ASSISTANT_ACTIVITY, move |cmd: AssistantActivityReq, ctx| {
        let s = s.clone();
        async move { activity(&s, &Who::of(&ctx)?, cmd.id.trim()).await }
    });
    let s = state.clone();
    engine.register_typed(COMMAND_ASSISTANT_MINT, move |cmd: AssistantMintReq, ctx| {
        let s = s.clone();
        async move { mint(&s, &Who::of(&ctx)?, &cmd).await }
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
    fn a_token_connection_asks_for_a_name_a_vendor_and_scopes_and_nothing_else() {
        let ask = |name: &str, vendor: &str, scopes: &[&str]| AssistantMintReq { name: name.to_string(), vendor: vendor.to_string(), scopes: s(scopes), days: None };
        let body = mint_body(&ask("  Grok on my phone ", " Grok ", &["tasks", "tasks", "memory:brief"])).unwrap();
        assert_eq!(body, json!({ "name": "Grok on my phone", "vendor": "grok", "scopes": ["tasks", "memory:brief"] }));
        for bad in [ask("x", "grok", &["tasks"]), ask(&"n".repeat(61), "grok", &["tasks"]), ask("Grok", "", &["tasks"]), ask("Grok", "gr ok", &["tasks"]), ask("Grok", "../x", &["tasks"]), ask("Grok", "grok", &[])] {
            assert!(mint_body(&bad).unwrap_err().starts_with("BAD_REQUEST"), "{:?}", bad);
        }
    }

    #[test]
    fn a_token_may_ask_for_one_to_ninety_days() {
        let ask = |days: Option<u32>| AssistantMintReq { name: "Grok".into(), vendor: "grok".into(), scopes: s(&["tasks"]), days };
        assert_eq!(mint_body(&ask(Some(90))).unwrap()["days"], json!(90));
        assert_eq!(mint_body(&ask(Some(1))).unwrap()["days"], json!(1));
        assert!(mint_body(&ask(None)).unwrap().get("days").is_none(), "left out, Cloud's own default applies");
        for bad in [0, 91, 365] {
            assert!(mint_body(&ask(Some(bad))).unwrap_err().starts_with("BAD_REQUEST"), "{bad}");
        }
    }

    #[test]
    fn a_row_says_which_computer_answers() {
        use super::super::entry::{answers, Home};
        let home = Home { install: "abc".into(), name: "desk".into() };
        assert_eq!(answers(None, Some("abc"), "desk"), ("none", String::new()));
        assert_eq!(answers(Some(&home), Some("abc"), "laptop"), ("here", String::new()));
        assert_eq!(answers(Some(&home), Some("xyz"), "desk"), ("this_computer", String::new()));
        assert_eq!(answers(Some(&home), Some("xyz"), "laptop"), ("elsewhere", "desk".to_string()));
        assert_eq!(answers(Some(&home), None, "laptop"), ("elsewhere", "desk".to_string()));
        assert_eq!(home_request("abc", "desk"), "home?install=abc&instance=desk");
    }

    #[test]
    fn a_row_carries_the_leader_and_why_cloud_paused_it() {
        let mut e = Entry { id: "conn_RowTest1234".into(), name: "Claude".into(), vendor: "claude".into(), scopes: vec![], status: "paused".into(), created_at: 1, last_used_at: None, paused_for: Some("abuse".into()), paused_until: Some(900), home: None, expires_at: None };
        let row = row_of(&e, Some("Lead".into()), vec![]);
        assert_eq!((row.leader.as_deref(), row.paused_for.as_deref(), row.paused_until), (Some("Lead"), Some("abuse"), Some(900)));
        e.paused_for = None;
        e.paused_until = None;
        let own = row_of(&e, None, vec![]);
        assert_eq!((own.leader, own.paused_for, own.paused_until), (None, None, None), "a pause the person made says nothing of abuse");
    }

    #[test]
    fn a_row_carries_the_day_its_token_ends_and_the_list_carries_the_ones_that_ran_out() {
        let body = r#"{"connections":[{"id":"conn_DatedTest1","name":"Grok","vendor":"grok","status":"active","expires_at":900}],
            "ended":[{"id":"conn_EndedTest1","name":"Grok","vendor":"grok","ended_at":800}]}"#;
        let entries = parse_list(body);
        assert_eq!(row_of(&entries[0], None, vec![]).expires_at, Some(900));
        assert_eq!(parse_ended(body)[0].ended_at, 800);
        assert!(parse_ended(r#"{"connections":[]}"#).is_empty(), "an AgentMux Cloud that gives none");
    }

    #[test]
    fn what_is_known_of_a_minted_token_never_prints_it() {
        let made = AssistantMinted { id: "conn_x".to_string(), token: "amct_secretsecretsecret".to_string(), expires_at: 1 };
        let shown = format!("{made:?}");
        assert!(!shown.contains("secretsecret") && shown.contains("conn_x"), "{shown}");
    }

    fn audit_row(ts: u64, outcome: &str, reason: &str, summary: &str) -> AuditEntry {
        AuditEntry {
            id: format!("a{ts}"),
            ts_ms: ts,
            kind: "action".to_string(),
            agent_id: None,
            from: None,
            to: None,
            summary: summary.to_string(),
            outcome: Some(outcome.to_string()),
            reason: Some(reason.to_string()),
            cost: None,
            links: Default::default(),
            provenance: None,
            prompt: None,
            answer: None,
            level: None,
            standing: None,
        }
    }

    #[test]
    fn the_activity_lists_only_this_connections_calls_newest_first_with_no_content() {
        let rows = vec![
            audit_row(30, "assistant.call", "assistant:conn_ab: Tasks claim 12", "assistant:conn_ab assistant.call on Tasks"),
            audit_row(25, "assistant.call", "assistant:conn_abcd: Tasks claim 99", "assistant:conn_abcd assistant.call on Tasks"),
            audit_row(20, "assistant.change", "operator pause conn_ab", "operator assistant.change on assistant"),
            audit_row(15, "assistant.call", "assistant:conn_ab: Memory write notes.md", "assistant:conn_ab assistant.call on Memory (failed: refused)"),
            audit_row(10, "assistant.call", "assistant:conn_ab: Presence", "assistant:conn_ab assistant.call on Presence"),
            // `pull::audit` writes an empty action as two spaces: the object stays the object.
            audit_row(5, "assistant.call", "assistant:conn_ab: Tasks  77", "assistant:conn_ab assistant.call on Tasks"),
        ];
        let got = calls_of(&rows, "assistant:conn_ab");
        assert_eq!(
            got,
            vec![
                AssistantCall { at: 30, tool: "Tasks".into(), action: "claim".into(), object: "12".into(), ok: true },
                AssistantCall { at: 15, tool: "Memory".into(), action: "write".into(), object: "notes.md".into(), ok: false },
                AssistantCall { at: 10, tool: "Presence".into(), action: "".into(), object: "".into(), ok: true },
                AssistantCall { at: 5, tool: "Tasks".into(), action: "".into(), object: "77".into(), ok: true },
            ]
        );
        // Not more than the window lists.
        let many: Vec<_> = (0..300).map(|i| audit_row(1000 - i, "assistant.call", "assistant:conn_ab: Tasks list", "x")).collect();
        assert_eq!(calls_of(&many, "assistant:conn_ab").len(), 200);
    }

    #[test]
    fn only_the_person_reads_what_an_assistant_did_and_only_for_a_real_id() {
        assert_eq!(activity_actor(&person(), "conn_AbCdEf123456").unwrap(), "assistant:conn_AbCdEf123456");
        assert!(activity_actor(&agent(), "conn_AbCdEf123456").unwrap_err().starts_with("FORBIDDEN"));
        for bad in ["", "../x", "conn_ a", "assistant:conn_AbCdEf123456"] {
            assert!(activity_actor(&person(), bad).unwrap_err().starts_with("BAD_REQUEST"), "{bad}");
        }
    }

    #[test]
    fn the_address_given_to_an_assistant_is_the_connectors_own_name() {
        assert_eq!(connector_url("https://muxbus.agentmux.ai"), "https://mcp.agentmux.ai/api/assistant/mcp");
        assert_eq!(connector_url("https://muxbus.staging.agentmux.ai/"), "https://mcp.staging.agentmux.ai/api/assistant/mcp");
        // Not a relay name: kept, so a local or custom setup still shows an address that works.
        assert_eq!(connector_url("http://127.0.0.1:3100"), "http://127.0.0.1:3100/api/assistant/mcp");
        assert_eq!(connector_url("https://relay.example.test"), "https://relay.example.test/api/assistant/mcp");
        assert_eq!(connector_url("https://muxbus-next.agentmux.ai"), "https://muxbus-next.agentmux.ai/api/assistant/mcp");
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

    // The commands of the window and the Assistants tool run through these functions, so what an agent may and may not do
    // is proved here, with Cloud standing in: what is posted to it is what would change.
    fn connection(scopes: &[&str]) -> Entry {
        Entry { id: "conn_ManageTest1".into(), name: "Claude".into(), vendor: "claude".into(), scopes: s(scopes), status: "active".into(), created_at: 0, last_used_at: None, paused_for: None, paused_until: None, home: None, expires_at: None }
    }

    fn with_cloud(entries: Vec<Entry>) {
        *fake_cloud::CLOUD.lock().unwrap() = Some(fake_cloud::Cloud { entries, ..Default::default() });
        forget_wanted("conn_ManageTest1");
    }

    fn posted() -> Vec<(String, String, Value)> {
        fake_cloud::CLOUD.lock().unwrap().as_ref().map(|c| c.posted.clone()).unwrap_or_default()
    }

    #[tokio::test]
    async fn an_agent_narrows_a_connection_through_the_tool_and_cannot_widen_it() {
        let state = crate::server::tests::test_state();
        with_cloud(vec![connection(&["tasks", "tasks:write"])]);
        let id = "conn_ManageTest1";

        // Narrowing goes through, and what reaches Cloud is the narrower set.
        let done = set_scopes(&state, &agent(), id, &s(&["tasks"])).await.unwrap();
        assert_eq!(done.by, "agent:loap");
        assert_eq!(posted(), vec![(id.to_string(), "scopes".to_string(), json!({ "scopes": ["tasks"] }))]);

        // Widening is refused with what to do instead, and nothing is posted.
        with_cloud(vec![connection(&["tasks"])]);
        let why = set_scopes(&state, &agent(), id, &s(&["tasks", "tasks:write"])).await.unwrap_err();
        assert!(why.starts_with("FORBIDDEN") && why.contains("ask_scopes") && why.contains("Connectors, Assistants"), "{why}");
        assert!(posted().is_empty());

        // The person's own window may widen it.
        let done = set_scopes(&state, &person(), id, &s(&["tasks", "tasks:write"])).await.unwrap();
        assert_eq!(done.by, "operator");
        assert_eq!(posted().len(), 1);
    }

    #[tokio::test]
    async fn an_agent_can_only_ask_for_more_and_the_person_sees_the_ask_on_the_row() {
        let state = crate::server::tests::test_state();
        with_cloud(vec![connection(&["tasks"])]);
        let id = "conn_ManageTest1";
        ask_scopes(&state, &agent(), id, &s(&["tasks:write", "tasks"])).await.unwrap();
        assert!(posted().is_empty(), "an ask changes nothing at Cloud");
        let rows = list(&state, false).await.unwrap();
        assert_eq!(rows.assistants[0].wanted, s(&["tasks:write"]));
        assert!(rows.mcp_url.ends_with("/api/assistant/mcp"));
        // An ask for what it already has is refused; so is putting one away, which is the person's.
        assert!(ask_scopes(&state, &agent(), id, &s(&["tasks"])).await.is_err());
        assert!(act(&state, &agent(), id, "dismiss").await.unwrap_err().starts_with("FORBIDDEN"));
        assert_eq!(wanted_of(id), s(&["tasks:write"]));
        // The person gives it, and the ask is no longer waiting.
        set_scopes(&state, &person(), id, &s(&["tasks", "tasks:write"])).await.unwrap();
        assert!(wanted_of(id).is_empty());
        // Or puts it away.
        ask_scopes(&state, &agent(), id, &s(&["status"])).await.unwrap();
        act(&state, &person(), id, "dismiss").await.unwrap();
        assert!(wanted_of(id).is_empty());
    }

    #[tokio::test]
    async fn only_the_person_marks_a_public_only_board_and_anyone_takes_the_mark_away() {
        let state = crate::server::tests::test_state();
        let mut grok = connection(&["tasks"]);
        grok.vendor = "grok".into();
        grok.id = "conn_PublicTest1".into();
        with_cloud(vec![grok, connection(&["tasks"])]);
        let id = "conn_PublicTest1";
        assert!(list(&state, false).await.unwrap().assistants.iter().any(|r| r.id == id && r.public_only && !r.public));
        // An agent cannot widen what the vendor sees, and nothing is marked.
        let why = act(&state, &agent(), id, "public").await.unwrap_err();
        assert!(why.starts_with("FORBIDDEN") && why.contains("Connectors, Assistants"), "{why}");
        assert!(!super::super::public_mark::is_marked(id));
        // The person does, and the row says so.
        assert_eq!(act(&state, &person(), id, "public").await.unwrap().by, "operator");
        assert!(list(&state, false).await.unwrap().assistants.iter().any(|r| r.id == id && r.public));
        // An agent may take it away (the vendor sees less), recorded as itself.
        assert_eq!(act(&state, &agent(), id, "private").await.unwrap().by, "agent:loap");
        assert!(!super::super::public_mark::is_marked(id));
        // An assistant that is not limited has nothing to mark.
        assert!(act(&state, &person(), "conn_ManageTest1", "public").await.unwrap_err().starts_with("BAD_REQUEST"));
        // Ending the connection ends the mark.
        act(&state, &person(), id, "public").await.unwrap();
        act(&state, &person(), id, "revoke").await.unwrap();
        assert!(!super::super::public_mark::is_marked(id));
    }

    #[tokio::test]
    async fn an_agent_pauses_resumes_and_ends_a_connection_recorded_as_itself() {
        let state = crate::server::tests::test_state();
        with_cloud(vec![connection(&["tasks"])]);
        let id = "conn_ManageTest1";
        for action in ["pause", "resume", "revoke"] {
            assert_eq!(act(&state, &agent(), id, action).await.unwrap().by, "agent:loap");
        }
        let whats: Vec<String> = posted().into_iter().map(|(_, what, _)| what).collect();
        assert_eq!(whats, s(&["pause", "resume", "revoke"]));
        // A connection that is not in the list, and an odd id, are not acted on.
        assert!(act(&state, &agent(), "conn_Nope", "pause").await.unwrap_err().starts_with("NOT_FOUND"));
        assert!(act(&state, &agent(), "conn/../x", "pause").await.unwrap_err().starts_with("BAD_REQUEST"));
        assert!(act(&state, &agent(), id, "erase").await.unwrap_err().starts_with("BAD_REQUEST"));
    }
}

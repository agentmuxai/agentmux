// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! The operator's side of the Kanban (docs/specs/SPEC_WARDEN_KANBAN_2026_10_20.md
//! §6.4, §7.2), websocket RPCs from the Kanban pane:
//!
//! - `kanban.list`: every task the board shows, with its card and its holder's
//!   live state, and this instance's agents.
//! - `kanban.stage-counts`: per-stage counts for one board, without the board
//!   (`kanban_counts.rs`).
//! - `kanban.task`: one task and its history.
//! - `kanban.act`: one of the operator's moves (`create`, `edit`, `move`,
//!   `start`, `answer`, `accept`, `send_back`, `cancel`, `retry`, `track`,
//!   `release`, `reassign`).
//!
//! `kanban.act` is the operator's alone: it needs the host's proof that the
//! connection is the AgentMux window (`RpcContext::operator_only`). Agents
//! reach the queue through the HTTP routes (`work_queue.rs`, `work_tasks.rs`).

use std::sync::Arc;

use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use agentmux_common::time::now_ms;

use crate::backend::agent_state::{self, AgentState};
use crate::backend::message_origin::MessageOrigin;
use crate::backend::reactive::sanitize::{neutralize_markers, quote_in_system_note, sanitize_message, sanitize_text};
use crate::backend::reactive::types::AgentRegistration;
use crate::backend::rpc::engine::WshRpcEngine;
use crate::backend::rpc_types::*;
use crate::backend::storage::store::Store;
use crate::backend::storage::work_board::{requested, BoardTask, NewCard};
use crate::backend::storage::work_boards::Board;
use crate::backend::storage::work_queue::{work_state, WorkItem};
use crate::server::agent_handlers::AgentTurnDeps;
use crate::server::work_tasks::{clean, record, resolve_after, resolve_id};

use super::AppState;

/// The lease of a task the operator starts on an agent; a live holder keeps it.
pub(crate) const LEASE_MS: i64 = 120_000;
use crate::backend::kanban::{self, FINISHED_WINDOW_MS};
/// The most tasks one list returns.
const LIST_LIMIT: usize = 500;

pub fn register(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let s = state.clone();
    engine.register_typed(COMMAND_KANBAN_LIST, move |_data: Value, _ctx| {
        let s = s.clone();
        async move { list(&s, &_data).await }
    });
    let s = state.clone();
    engine.register_typed(COMMAND_KANBAN_TASK, move |data: Value, _ctx| {
        let s = s.clone();
        async move { task(&s, &data).await }
    });
    super::kanban_counts::register(engine, state);
    let s = state.clone();
    engine.register_typed(COMMAND_KANBAN_TOKENS, move |data: Value, _ctx| {
        let s = s.clone();
        async move { super::kanban_rollup::tokens(&s, &data).await }
    });
    let s = state.clone();
    engine.register_typed(COMMAND_KANBAN_ACT, move |data: Value, ctx: RpcContext| {
        let s = s.clone();
        async move {
            ctx.operator_only("only the operator acts on Kanban tasks")?;
            act(&s, data).await
        }
    });
}

/// An agent of this instance as the board shows it, with its colour
/// (SPEC_KANBAN_STAGES_COLOURS_AND_NARROW_VIEW_2026_10_23.md §7.2).
fn agent_json(
    reg: &AgentRegistration,
    state: Option<AgentState>,
    color: Option<String>,
    names: &Names,
    unavailable: Option<Value>,
) -> Value {
    let mut v = json!({
        "name": reg.agent_id,
        "display": reg.uid.as_deref().and_then(|u| names.get(u)),
        "uid": reg.uid,
        "block_id": reg.block_id,
        "state": state.map(AgentState::as_str).unwrap_or("gone"),
        "color": color,
        // When it went quiet, while it owes work and has done nothing for the quiet time (the Swarm's "quiet 22 min").
        "quiet_since_ms": reg.uid.as_deref().and_then(crate::backend::quiet_watch::quiet_view).map(|q| q.since_ms),
    });
    // Why it can't work (out of quota / signed out), so a delta that only changes the agent's state refreshes its
    // holders' tasks without resending the unchanged rows.
    if let (Some(o), Some(u)) = (v.as_object_mut(), unavailable) {
        o.insert("unavailable".into(), u);
    }
    v
}

/// Agents' display names by uid ("Tess"), where a card or an agent names one by its id ("tess-2").
type Names = std::collections::HashMap<String, String>;

/// The display names of the agents these uids name, those whose definition is known.
fn names_of<'a>(mstore: &crate::backend::storage::store::Store, uids: impl Iterator<Item = &'a str>) -> Names {
    let mut out = Names::new();
    for uid in uids.filter(|u| !u.is_empty()) {
        if out.contains_key(uid) {
            continue;
        }
        if let Some(def) = mstore.agent_def_get(uid).ok().flatten().filter(|d| !d.name.trim().is_empty()) {
            out.insert(uid.to_string(), def.name);
        }
    }
    out
}

/// The colour an agent definition keeps (`ui:color`, `#rrggbb`), the one its
/// pane and Swarm row are drawn from.
fn color_of(mstore: &crate::backend::storage::store::Store, uid: &str) -> Option<String> {
    if uid.is_empty() {
        return None;
    }
    let c = mstore.agent_content_get(uid, "ui:color").ok().flatten()?.content;
    crate::backend::agent_color::is_valid_agent_color(c.trim()).then(|| c.trim().to_string())
}

/// Who makes a Kanban move: the operator from the Kanban, or an agent. The history carries the name, and a
/// message to another agent arrives as that agent's, never as the operator's.
pub(crate) struct Actor {
    pub name: String,
    /// The agent's UID when the request proved it: a board's agent list may name it instead of the slug.
    pub uid: String,
    pub is_operator: bool,
}

impl Actor {
    pub(crate) fn operator() -> Self {
        Actor { name: OPERATOR.to_string(), uid: String::new(), is_operator: true }
    }

    pub(crate) fn agent(name: &str) -> Self {
        Actor { name: name.to_string(), uid: String::new(), is_operator: false }
    }

    /// The same agent, with the UID its token proved.
    pub(crate) fn with_uid(mut self, uid: &str) -> Self {
        self.uid = uid.to_string();
        self
    }

    /// The history's actor kind.
    fn kind(&self) -> &'static str {
        if self.is_operator { OPERATOR } else { "agent" }
    }

    /// How a message in this actor's voice refers to itself.
    fn me(&self) -> String {
        if self.is_operator { "me".to_string() } else { quote_in_system_note(&self.name) }
    }

    /// Who a message says took a move: "The operator", or the agent's name.
    fn who(&self) -> String {
        if self.is_operator { "The operator".to_string() } else { quote_in_system_note(&self.name) }
    }
}

pub(crate) use super::kanban_decide::{accept_task, send_back_task, Decider};
#[cfg(test)]
use super::kanban_decide::send_back_text;

/// The registration holding a task, by UID when the task has one.
pub(crate) fn holder_of<'a>(regs: &'a [AgentRegistration], item: &WorkItem) -> Option<&'a AgentRegistration> {
    holder_of_claim(regs, &item.claimed_by, &item.claimed_by_uid)
}

fn holder_of_claim<'a>(regs: &'a [AgentRegistration], claimed_by: &str, claimed_by_uid: &str) -> Option<&'a AgentRegistration> {
    if claimed_by.is_empty() && claimed_by_uid.is_empty() {
        return None;
    }
    regs.iter().find(|r| {
        if claimed_by_uid.is_empty() {
            r.agent_id == claimed_by
        } else {
            r.uid.as_deref() == Some(claimed_by_uid)
        }
    })
}

/// The recently accepted tasks, for a Done card's Reopen and the line that says an agent accepted it.
type Accepts = std::collections::HashMap<String, (String, String, i64, String)>;

fn task_json(t: &BoardTask, holder: Option<Value>, unavailable: Option<Value>, accepts: &Accepts, names: &Names) -> Value {
    let mut v = serde_json::to_value(&t.item).unwrap_or_else(|_| json!({}));
    if let Some(o) = v.as_object_mut() {
        if let Some((name, said, at, kind)) = accepts.get(&t.item.id).filter(|_| t.item.state == work_state::DONE) {
            o.insert("reopen_by".into(), json!({ "name": name, "you": kind == "operator" }));
            // Only an agent's acceptance is named on the card.
            if kind == "delegate" {
                o.insert("accepted_by".into(), json!({ "name": name, "said": said, "at": at }));
            }
        }
        o.insert("card".into(), serde_json::to_value(&t.card).unwrap_or_default());
        o.insert("holder".into(), holder.unwrap_or(Value::Null));
        // The owner's display name, for a card that holds or waits on an agent by its id.
        o.insert("claimed_by_name".into(), json!(names.get(&t.item.claimed_by_uid)));
        o.insert("target_agent_name".into(), json!(names.get(&t.item.target_agent_uid)));
        // Why its holder can't work (out of quota, signed out), when it can't.
        o.insert("holder_unavailable".into(), unavailable.unwrap_or(Value::Null));
    }
    v
}

/// The longest a task's long texts (what it was asked, what it answered) run in the list. The board shows a card
/// from its other fields, and the drawer reads the whole text from `kanban.task`: sent whole for every task on every
/// change, they made the answer megabytes that the window parsed on its UI thread.
const LIST_TEXT_CHARS: usize = 400;

/// A task as the list carries it: its long texts cut to `LIST_TEXT_CHARS`.
fn summarized(mut v: Value) -> Value {
    fn cut(o: &mut serde_json::Map<String, Value>, key: &str) {
        let Some(Value::String(s)) = o.get_mut(key) else { return };
        if let Some((at, _)) = s.char_indices().nth(LIST_TEXT_CHARS) {
            s.truncate(at);
        }
    }
    if let Some(o) = v.as_object_mut() {
        cut(o, "payload");
        cut(o, "result");
        if let Some(card) = o.get_mut("card").and_then(Value::as_object_mut) {
            cut(card, "request_text");
        }
    }
    v
}

/// A row's version, `v`: a hash of the row as the list sends it. A window tells a changed task from an unchanged one by
/// comparing two short strings, instead of serializing every old and every new task to compare them.
fn versioned(mut v: Value) -> Value {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    v.to_string().hash(&mut hasher);
    if let Some(o) = v.as_object_mut() {
        o.insert("v".into(), json!(format!("{:016x}", hasher.finish())));
    }
    v
}

/// The tasks one `kanban.list` answers with: a finished page, a delta since a stamp, or the initial board; with the
/// stamp, whether the answer is partial/a page, whether older finished tasks can be paged in, and (for a delta) the
/// current full-list task count so the client detects a deleted/purged row and resyncs.
#[allow(clippy::too_many_arguments)]
fn list_tasks(
    work: &crate::backend::storage::store::Store,
    scope_id: Option<&str>,
    cutoff: i64,
    limit: usize,
    since: Option<i64>,
    finished_before: Option<i64>,
    finished_before_id: Option<&str>,
    finished_limit: usize,
    now: i64,
) -> Result<(Vec<BoardTask>, i64, bool, bool, Option<bool>, Option<i64>), String> {
    if let Some(before) = finished_before {
        let (rows, more) = work
            .work_board_finished_before(scope_id, before, finished_before_id, finished_limit, now)
            .map_err(|e| e.to_string())?;
        return Ok((rows, work.work_board_stamp().unwrap_or(0), true, true, Some(more), None));
    }
    if let Some(since_ms) = since {
        let (rows, stamp, total) = work
            .work_board_list_since_in(scope_id, cutoff, since_ms, limit, now)
            .map_err(|e| e.to_string())?;
        return Ok((rows, stamp, true, false, None, Some(total)));
    }
    let stamp = work.work_board_stamp().unwrap_or(0);
    let rows = work.work_board_list_in(scope_id, cutoff, limit, now).map_err(|e| e.to_string())?;
    let more = work.work_board_has_finished_before(scope_id, cutoff).unwrap_or(false);
    Ok((rows, stamp, false, false, Some(more), None))
}

/// The board list only: what Tower's tokens, the share panel and the status bar's Factory item read. `factory` says
/// which boards have a factory record; it is left out when the records cannot be read, as the rest needs none.
fn boards_only_answer(work: &Store, boards: &[Board], default_board: Option<String>) -> Value {
    let factories: Option<std::collections::HashSet<String>> = match work.factory_records_list() {
        Ok(records) => Some(records.into_iter().map(|r| r.board_id).collect()),
        Err(e) => {
            tracing::warn!(error = %e, "kanban: factory records not read; the board list leaves `factory` out");
            None
        }
    };
    let boards: Vec<Value> = boards
        .iter()
        .map(|b| {
            let mut row = crate::server::work_boards::board_with_history(work, b);
            if let Some(factories) = &factories {
                row["factory"] = factories.contains(&b.id).into();
            }
            row
        })
        .collect();
    json!({ "boards": boards, "default_board": default_board })
}

/// The Needs-you counts only: regular needs by board plus the unavailable-holder groups an episode can cover, and the
/// ids of the tasks counted in either.
fn counts_only_answer(
    work: &Store,
    regs: &[AgentRegistration],
    states: &[Option<AgentState>],
    boards: &[Board],
    limit: usize,
    cutoff: i64,
    now: i64,
) -> Result<(Value, Vec<String>), String> {
    let rows = work.work_board_need_rows(cutoff, limit, now).map_err(|e| e.to_string())?;
    let mut counted: Vec<String> = Vec::new();
    let live_boards: std::collections::HashMap<&str, &str> =
        boards.iter().filter(|b| !b.archived).map(|b| (b.id.as_str(), b.slug.as_str())).collect();
    let mut regular: std::collections::BTreeMap<String, i64> = std::collections::BTreeMap::new();
    let mut groups: std::collections::BTreeMap<(String, String, String), std::collections::BTreeMap<String, i64>> =
        std::collections::BTreeMap::new();
    for row in rows {
        let Some(slug) = live_boards.get(row.board_id.as_str()).copied() else { continue };
        match row.state.as_str() {
            work_state::BLOCKED | work_state::FAILED => *regular.entry(slug.to_string()).or_default() += 1,
            work_state::CLAIMED => match holder_of_claim(regs, &row.claimed_by, &row.claimed_by_uid).map(|r| {
                let i = regs.iter().position(|x| x.block_id == r.block_id).unwrap_or(0);
                (r, states.get(i).copied().flatten())
            }) {
                None => *regular.entry(slug.to_string()).or_default() += 1,
                Some((r, Some(AgentState::Limited | AgentState::SignedOut))) => {
                    let key = (r.block_id.clone(), r.uid.clone().unwrap_or_default(), row.claimed_by_uid.clone());
                    *groups.entry(key).or_default().entry(slug.to_string()).or_default() += 1;
                }
                Some((_, None | Some(AgentState::Waiting | AgentState::Stopped | AgentState::Error))) => {
                    *regular.entry(slug.to_string()).or_default() += 1;
                }
                Some((_, _)) => continue,
            },
            _ => continue,
        }
        counted.push(row.id);
    }
    let unavailable: Vec<Value> = groups
        .into_iter()
        .map(|((block_id, uid, claimed_by_uid), by_board)| {
            let count: i64 = by_board.values().sum();
            json!({
                "block_id": block_id, "uid": uid, "claimed_by_uid": claimed_by_uid,
                "counts": by_board, "count": count,
            })
        })
        .collect();
    Ok((json!({ "counts": { "needs_by_board": regular, "unavailable": unavailable }, "now": now }), counted))
}

/// The counted tasks as the list sends them, so a window reads why each needs the person by the board's own rule.
fn need_tasks_json(
    work: &Store,
    mstore: &Store,
    identity: &Store,
    regs: &[AgentRegistration],
    states: &[Option<AgentState>],
    ids: &[String],
) -> Result<Vec<Value>, String> {
    let mut tasks = Vec::with_capacity(ids.len());
    for id in ids {
        // A task removed since it was counted is left out; the change that removed it brings the next read.
        tasks.extend(work.work_board_get(id).map_err(|e| e.to_string())?);
    }
    let unavailable = list_unavailable(mstore, Some(identity), regs, states);
    let names = names_of(
        mstore,
        regs.iter()
            .filter_map(|r| r.uid.as_deref())
            .chain(tasks.iter().flat_map(|t| [t.item.target_agent_uid.as_str(), t.item.claimed_by_uid.as_str()])),
    );
    let colors = vec![None; regs.len()];
    Ok(list_tasks_json(&tasks, false, regs, states, &colors, &unavailable, &names, &Accepts::new()))
}

/// The unavailable reason for each live agent that is out of quota or signed out.
fn list_unavailable(
    mstore: &Store,
    identity: Option<&Store>,
    regs: &[AgentRegistration],
    states: &[Option<AgentState>],
) -> Vec<Option<Value>> {
    regs.iter()
        .zip(states.iter())
        .map(|(r, s)| match s {
            Some(AgentState::Limited | AgentState::SignedOut) => {
                agent_state::unavailable_of_block(mstore, identity, &r.block_id, agentmux_common::time::now_ms_u64())
                    .and_then(|u| serde_json::to_value(&u).ok())
            }
            _ => None,
        })
        .collect()
}

/// One task row as the list sends it: the small index projection or the summarized full row.
fn list_tasks_json(
    tasks: &[BoardTask],
    index_only: bool,
    regs: &[AgentRegistration],
    states: &[Option<AgentState>],
    colors: &[Option<String>],
    unavailable: &[Option<Value>],
    names: &Names,
    accepts: &Accepts,
) -> Vec<Value> {
    tasks
        .iter()
        .map(|t| {
            let held = holder_of(regs, &t.item).and_then(|r| regs.iter().position(|x| x.block_id == r.block_id));
            let holder = held.map(|i| agent_json(&regs[i], states[i], colors[i].clone(), names, unavailable[i].clone()));
            if index_only {
                versioned(json!({
                    "id": t.item.id, "title": t.item.title, "state": t.item.state,
                    "updated_at": t.item.updated_at,
                    "claimed_by": t.item.claimed_by, "claimed_by_uid": t.item.claimed_by_uid,
                    "target_agent": t.item.target_agent, "target_agent_uid": t.item.target_agent_uid,
                    "claimed_by_name": names.get(&t.item.claimed_by_uid),
                    "target_agent_name": names.get(&t.item.target_agent_uid),
                    "holder": holder.unwrap_or(Value::Null),
                    "card": {
                        "num": t.card.num, "board": t.card.board, "board_id": t.card.board_id,
                        "task_ref": t.card.task_ref,
                    },
                }))
            } else {
                versioned(summarized(task_json(t, holder, held.and_then(|i| unavailable[i].clone()), accepts, names)))
            }
        })
        .collect()
}

fn list_agents_json(
    regs: &[AgentRegistration],
    states: &[Option<AgentState>],
    colors: &[Option<String>],
    unavailable: &[Option<Value>],
    names: &Names,
) -> Vec<Value> {
    regs.iter()
        .zip(states.iter())
        .zip(colors.iter())
        .zip(unavailable.iter())
        .map(|(((r, s), c), u)| agent_json(r, *s, c.clone(), names, u.clone()))
        .collect()
}

/// The colours of agents tasks name that aren't running here (closed, or in another channel), by uid.
fn list_agent_colors(mstore: &Store, tasks: &[BoardTask], regs: &[AgentRegistration]) -> serde_json::Map<String, Value> {
    let live: std::collections::HashSet<&str> = regs.iter().filter_map(|r| r.uid.as_deref()).collect();
    let mut agent_colors = serde_json::Map::new();
    for uid in tasks.iter().flat_map(|t| [t.item.target_agent_uid.as_str(), t.item.claimed_by_uid.as_str()]) {
        if uid.is_empty() || live.contains(uid) || agent_colors.contains_key(uid) {
            continue;
        }
        if let Some(c) = color_of(mstore, uid) {
            agent_colors.insert(uid.to_string(), Value::String(c));
        }
    }
    agent_colors
}

/// The Epics view's own read, so that a board that loads never hides epics that didn't.
async fn list_epics(state: &AppState) -> Result<Value, String> {
    let (work, mstore) = (state.work_store.clone(), state.mstore.clone());
    tokio::task::spawn_blocking(move || {
        let mut read = crate::server::work_epics::person_list(&work)?;
        // An owner's colour, running or not: the board carries colours only for the agents on its tasks.
        for epic in read["epics"].as_array_mut().into_iter().flatten() {
            if let Some(color) = epic["owner_uid"].as_str().and_then(|uid| color_of(&mstore, uid)) {
                epic["owner_color"] = Value::String(color);
            }
        }
        Ok(read)
    })
    .await
    .map_err(|e| e.to_string())?
}

async fn list(state: &AppState, data: &Value) -> Result<Value, String> {
    if data.get("epics_only").and_then(Value::as_bool).unwrap_or(false) {
        return list_epics(state).await;
    }
    let regs = state.reactive_handler.list_agents();
    // One board's tasks: the one named, else the default board's. `all` is every board.
    let board_key = data.get("board").and_then(Value::as_str).map(str::trim).filter(|b| !b.is_empty()).map(str::to_string);
    // Incremental read: only rows changed at or since this stamp. A finished page: done/cancelled/failed tasks older
    // than `finished_before`, newest first. Without either: the initial board (open tasks + the finished window).
    let since = data.get("since").and_then(Value::as_i64).filter(|s| *s > 0);
    let finished_before = data.get("finished_before").and_then(Value::as_i64);
    let finished_before_id = data.get("finished_before_id").and_then(Value::as_str).map(str::to_string);
    let finished_limit = data.get("finished_limit").and_then(Value::as_u64).map(|n| n.clamp(1, 200) as usize).unwrap_or(50);
    // Callers that only need the board list, a count, or the small link/palette fields ask for that answer instead of
    // the whole board.
    let boards_only = data.get("boards_only").and_then(Value::as_bool).unwrap_or(false);
    let counts_only = data.get("counts_only").and_then(Value::as_bool).unwrap_or(false);
    // With `counts_only`: the counted tasks too, for the status bar's open tasks panel.
    let needs_tasks = data.get("needs_tasks").and_then(Value::as_bool).unwrap_or(false);
    let index_only = data.get("index_only").and_then(Value::as_bool).unwrap_or(false);
    // Each row with the steps it went through, for a timeline, and then finished tasks back to `finished_since`.
    let with_steps = data.get("steps").and_then(Value::as_bool).unwrap_or(false);
    let finished_since = data.get("finished_since").and_then(Value::as_i64).filter(|_| with_steps);
    // The board is in the work store; an agent's accounts (below) are in the identity store.
    let (work, identity) = (state.work_store.clone(), state.identity_store.clone());
    let (mstore, id_store) = (state.mstore.clone(), state.id_store.clone());
    tokio::task::spawn_blocking(move || {
        let now = now_ms();
        let boards = work.work_boards_list(true, now).map_err(|e| e.to_string())?;
        let default_board = boards.iter().find(|b| b.is_default).map(|b| b.slug.clone());
        if boards_only {
            return Ok(boards_only_answer(&work, &boards, default_board));
        }
        let states: Vec<Option<AgentState>> = regs.iter().map(|r| agent_state::shown_state(&mstore, &r.block_id)).collect();
        if counts_only {
            let limit = LIST_LIMIT * boards.len().clamp(1, 8);
            let cutoff = now - FINISHED_WINDOW_MS;
            let (mut answer, counted) = counts_only_answer(&work, &regs, &states, &boards, limit, cutoff, now)?;
            if needs_tasks {
                answer["tasks"] = need_tasks_json(&work, &mstore, &identity, &regs, &states, &counted)?.into();
            }
            return Ok(answer);
        }
        let scope = match board_key.as_deref() {
            Some(k) if k.eq_ignore_ascii_case("all") => None,
            k => Some(work.work_board_resolve(k, now).map_err(|e| e.to_string())?),
        };
        // The limit is for one board; every board's answer is as long as the boards need, so a busy board
        // does not push another's open tasks out of the counts.
        let limit = if scope.is_some() { LIST_LIMIT } else { LIST_LIMIT * boards.len().clamp(1, 8) };
        let cutoff = finished_since.unwrap_or(now - FINISHED_WINDOW_MS);
        let scope_id = scope.as_ref().map(|b| b.id.as_str());
        let (mut tasks, stamp, partial, page, finished_more, task_total) = list_tasks(
            &work,
            scope_id,
            cutoff,
            limit,
            since,
            finished_before,
            finished_before_id.as_deref(),
            finished_limit,
            now,
        )?;
        if !index_only {
            for t in &mut tasks {
                fill_media_paths(t);
            }
            super::kanban_tokens::mark_not_measured(&work, &mstore, &id_store, &mut tasks);
        }
        let accepts = if index_only {
            std::collections::HashMap::new()
        } else {
            work.work_recent_accepts(now - crate::backend::kanban_delegate::REOPEN_WINDOW_MS).unwrap_or_default()
        };
        let unavailable = list_unavailable(&mstore, Some(&identity), &regs, &states);
        let names = names_of(
            &mstore,
            regs.iter()
                .filter_map(|r| r.uid.as_deref())
                .chain(tasks.iter().flat_map(|t| [t.item.target_agent_uid.as_str(), t.item.claimed_by_uid.as_str()])),
        );
        let colors: Vec<Option<String>> = regs.iter().map(|r| r.uid.as_deref().and_then(|u| color_of(&mstore, u))).collect();
        let mut tasks_json = list_tasks_json(&tasks, index_only, &regs, &states, &colors, &unavailable, &names, &accepts);
        if with_steps {
            add_steps(&work, &tasks, &mut tasks_json, &step_names(&tasks, &regs, &names), now);
        }
        let agents = list_agents_json(&regs, &states, &colors, &unavailable, &names);
        let agent_colors = list_agent_colors(&mstore, &tasks, &regs);
        Ok(super::kanban_audit::logged(json!({
            "tasks": tasks_json, "agents": agents, "agent_colors": agent_colors, "names": names, "stamp": stamp, "now": now,
            "boards": boards.iter().map(|b| crate::server::work_boards::board_listed(&work, &mstore, b)).collect::<Vec<_>>(), "board": scope.as_ref().map(|b| b.slug.clone()).unwrap_or_else(|| "all".into()),
            "default_board": default_board,
            "partial": partial, "page": if page { Some("finished") } else { None },
            "finished_more": finished_more, "task_total": task_total,
            "task_limit": if task_total.is_some() { Some(limit) } else { None },
        })))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// The steps each task went through (`work_steps.rs`), written first so they reach now. `tasks` and `rows` are in the
/// same order.
fn add_steps(work: &Store, tasks: &[BoardTask], rows: &mut [Value], who: &Names, now: i64) {
    let ids: Vec<String> = tasks.iter().map(|t| t.item.id.clone()).collect();
    if let Err(e) = work.work_steps_record(&ids, now) {
        tracing::debug!(error = %e, "kanban: steps not written");
    }
    let mut steps = work.work_steps_of(&ids).unwrap_or_default();
    let mut why = work.autostart_whys().unwrap_or_default();
    for (t, row) in tasks.iter().zip(rows) {
        let mut list = json!(steps.remove(&t.item.id).unwrap_or_default());
        for step in list.as_array_mut().into_iter().flatten() {
            if let Some(name) = step["who"].as_str().and_then(|id| who.get(id)).cloned() {
                step["who_name"] = json!(name);
            }
        }
        row["steps"] = list;
        if let Some(why) = why.remove(&t.item.id) {
            row["start_why"] = json!(why);
        }
    }
}

/// Agent id to display name, for the agents a task's steps name by id: the open ones, and each task's holder.
fn step_names(tasks: &[BoardTask], regs: &[AgentRegistration], names: &Names) -> Names {
    let open = regs.iter().filter_map(|r| Some((r.agent_id.clone(), names.get(r.uid.as_deref()?)?.clone())));
    let holders = tasks.iter().filter_map(|t| Some((t.item.claimed_by.clone(), names.get(&t.item.claimed_by_uid)?.clone())));
    open.chain(holders).collect()
}

/// Where a task's pictures are stored, for the card's thumbnails and the Editor.
fn fill_media_paths(t: &mut BoardTask) {
    let Some(root) = crate::backend::task_media::default_root() else { return };
    for p in &mut t.card.media.first {
        if let Some(path) = crate::backend::task_media::blob_path(&root, &p.sha256, &p.mime) {
            p.path = path.to_string_lossy().into_owned();
        }
        if let Some(thumb) = crate::backend::task_media::thumb_path(&root, &p.sha256).filter(|t| t.exists()) {
            p.thumb = thumb.to_string_lossy().into_owned();
        }
    }
}

/// Every file a task carries, with where each is stored (a removed one has no path).
fn media_json(id: &str, store: &crate::backend::storage::store::Store) -> Value {
    let root = crate::backend::task_media::default_root();
    let rows = store.work_media_list(id).unwrap_or_default();
    Value::Array(
        rows.into_iter()
            .map(|mut m| {
                let mut thumb = String::new();
                if let (Some(root), None) = (&root, m.removed_at) {
                    m.path = crate::backend::task_media::blob_path(root, &m.sha256, &m.mime).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
                    if let Some(t) = crate::backend::task_media::thumb_path(root, &m.sha256).filter(|t| t.exists()) {
                        thumb = t.to_string_lossy().into_owned();
                    }
                }
                let mut v = serde_json::to_value(&m).unwrap_or_default();
                v["thumb"] = json!(thumb);
                v
            })
            .collect(),
    )
}

async fn task(state: &AppState, data: &Value) -> Result<Value, String> {
    let id = data.get("id").and_then(Value::as_str).ok_or("kanban.task: id is required")?;
    let id = resolve_id(state, id);
    let mut t = state.work_store.work_board_get(&id).map_err(|e| e.to_string())?.ok_or("no such task")?;
    fill_media_paths(&mut t);
    super::kanban_tokens::mark_not_measured(&state.work_store, &state.mstore, &state.id_store, std::slice::from_mut(&mut t));
    let events = state.work_store.work_events(&t.item.id, 200).map_err(|e| e.to_string())?;
    let accepts = state.work_store.work_recent_accepts(now_ms() - crate::backend::kanban_delegate::REOPEN_WINDOW_MS).unwrap_or_default();
    // The open agents too, as the list does: a step can name one that no longer holds the task.
    let regs = state.reactive_handler.list_agents();
    let names = names_of(
        &state.mstore,
        regs.iter().filter_map(|r| r.uid.as_deref()).chain([t.item.target_agent_uid.as_str(), t.item.claimed_by_uid.as_str()]),
    );
    let mut out = json!({ "task": task_json(&t, None, None, &accepts, &names), "events": events, "media": media_json(&t.item.id, &state.work_store) });
    let who = step_names(std::slice::from_ref(&t), &regs, &names);
    add_steps(&state.work_store, std::slice::from_ref(&t), std::slice::from_mut(&mut out["task"]), &who, now_ms());
    let gate_marks = super::factory_gates::marks_of_task(&state.work_store, &t, now_ms());
    if !gate_marks.is_empty() {
        out["gate_marks"] = Value::Array(gate_marks);
    }
    // Where the task's tokens went (the card's `tokens` stays the figure): the drawer's tabs and "worth a look" list.
    if let Ok(Some(detail)) = state.work_store.work_tokens_detail(&t.item.id) {
        out["tokens_detail"] = detail.for_card();
    }
    Ok(out)
}

#[derive(Debug, Deserialize, Default)]
struct ActRequest {
    action: String,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    payload: Option<String>,
    /// create, move: the agent it is for (`""` = anyone); start: the agent to
    /// start it on.
    #[serde(default)]
    agent: Option<String>,
    #[serde(default)]
    hold: Option<bool>,
    #[serde(default)]
    review: Option<bool>,
    #[serde(default)]
    repo: Option<String>,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    priority: Option<i64>,
    #[serde(default)]
    rank: Option<f64>,
    /// answer, send_back, cancel: the operator's words.
    #[serde(default)]
    text: Option<String>,
    /// track: the agent pane whose work becomes a task.
    #[serde(default)]
    block_id: Option<String>,
    /// release, reassign: the operator saw the warning that the task has a
    /// branch or PR and wants it taken back anyway.
    #[serde(default)]
    confirm: Option<bool>,
    /// create, edit: the tasks it starts after (ids or numbers); edit
    /// replaces the list, `[]` clears it.
    #[serde(default)]
    after: Option<Vec<Value>>,
    /// create: `"spec"` or `"research"` files that task and a build that
    /// starts after it (§5.1).
    #[serde(default)]
    first: Option<String>,
    /// cancel, on a spec or research task: what happens to the tasks waiting
    /// on it, `"cancel"` (the default) or `"hold"` (§6).
    #[serde(default)]
    followers: Option<String>,
    /// media_remove: the file to take off the task.
    #[serde(default)]
    media_id: Option<i64>,
    /// ui_change: whether the task changes the UI (then it needs media to be handed in for review).
    #[serde(default)]
    ui_change: Option<bool>,
    /// create, edit: the "done means" points (`work_done.rs`); edit replaces them, `[]` clears them.
    #[serde(default)]
    done_when: Option<Vec<Value>>,
    /// pr_link, pr_unlink, pr_dismiss: the pull request, as an address or `owner/repo#12`; or by `repo` and `number`.
    #[serde(default)]
    pr: Option<String>,
    #[serde(default)]
    number: Option<u64>,
    /// create: the board to file on (name or slug); the default board when absent. move: the board
    /// to move the task to.
    #[serde(default)]
    board: Option<String>,
    /// move to a board: remove the task's dependencies, which stay inside one board.
    #[serde(default)]
    drop_deps: Option<bool>,
    /// board_create, board_edit: the board's display name and slug, whether AgentMux Cloud may read it
    /// (a cloud board), and the agents that see it (`[]` means all). `board` names the board acted on.
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    slug: Option<String>,
    #[serde(default)]
    readable: Option<bool>,
    #[serde(default)]
    agents: Option<Vec<String>>,
    /// board_edit: the whole new stage set, a reset to the default, and the revision the editor read.
    #[serde(default)]
    stages: Option<Value>,
    #[serde(default)]
    stages_reset: Option<bool>,
    #[serde(default)]
    stages_rev: Option<i64>,
}

/// "#12, #15" for the history.
fn after_words(store: &crate::backend::storage::store::Store, ids: &[String]) -> String {
    if ids.is_empty() {
        return "starts whenever it's taken".into();
    }
    let nums: Vec<String> = ids
        .iter()
        .map(|id| store.work_board_get(id).ok().flatten().map(|t| t.card.name()).unwrap_or_else(|| id.clone()))
        .collect();
    format!("starts after {}", nums.join(", "))
}

pub(super) const OPERATOR: &str = "operator";

fn changed(state: &AppState) {
    crate::server::work_queue::publish_changed(state);
}

/// The agent of this instance with this name (or UID), if exactly one.
pub(crate) fn agent_named(regs: &[AgentRegistration], name: &str) -> Option<AgentRegistration> {
    let name = name.trim();
    if let Some(r) = regs.iter().find(|r| r.uid.as_deref() == Some(name)) {
        return Some(r.clone());
    }
    let mut named = regs.iter().filter(|r| r.agent_id.eq_ignore_ascii_case(name));
    match (named.next(), named.next()) {
        (Some(r), None) => Some(r.clone()),
        _ => None,
    }
}

/// The name and uid a task is for, from what was typed: a registered agent, else an agent the
/// identity store knows by uid or by slug (stopped now, either letter case when only one has it),
/// else the bare name.
fn target_of(state: &AppState, regs: &[AgentRegistration], typed: &str) -> (String, String) {
    let typed = typed.trim();
    if typed.is_empty() {
        return (String::new(), String::new());
    }
    if let Some(r) = agent_named(regs, typed) {
        return (r.agent_id.clone(), r.uid.clone().unwrap_or_default());
    }
    if let Some(found) = by_id(state, typed) {
        return found;
    }
    stored_by_slug(state, typed).unwrap_or_else(|| (typed.to_string(), String::new()))
}

/// The slug and id when `typed` is already an agent's id. A local row wins. Otherwise the
/// shared definition registry, which holds an agent this computer's table does not.
fn by_id(state: &AppState, typed: &str) -> Option<(String, String)> {
    slug_of(state, typed).map(|slug| (slug, typed.to_string()))
}

/// The slug and id of the one stored agent `typed` names, when it is not already an id.
/// An exact slug wins. A different letter case counts only when one stored agent has it.
/// None or more than one keeps the bare name. A store error does the same, and does not fail the move.
/// A display name is not a slug, and the named-agent registry is not consulted.
fn stored_by_slug(state: &AppState, typed: &str) -> Option<(String, String)> {
    exact_slug(state, typed).or_else(|| folded_slug(state, typed))
}

/// The stored agent whose slug is `typed`, letter for letter. A template or a hidden row is not.
fn exact_slug(state: &AppState, typed: &str) -> Option<(String, String)> {
    let id = match state.mstore.instance_get_by_slug(typed) {
        Ok(Some(instance)) if !instance.id.is_empty() => instance.id,
        _ => return None,
    };
    if !assignable(state, &id) {
        return None;
    }
    slug_of(state, &id).map(|slug| (slug, id))
}

/// The slug `id` is stored under. A local row, else the shared definition registry.
fn slug_of(state: &AppState, id: &str) -> Option<String> {
    match state.mstore.agent_names_by_id(id) {
        Ok(Some(row)) => return Some(row.slug),
        Ok(None) => {}
        Err(_) => return None,
    }
    match state.mstore.agent_def_get(id) {
        Ok(Some(def)) if !def.slug.is_empty() => Some(def.slug),
        _ => None,
    }
}

/// The one real agent whose slug matches `typed` with case aside. A template or a hidden row
/// does not count. None or more than one keeps the bare name.
fn folded_slug(state: &AppState, typed: &str) -> Option<(String, String)> {
    let Ok(ids) = state.mstore.agent_ids_for_slug_folded(typed) else {
        return None;
    };
    let mut ids: Vec<String> = ids.into_iter().filter(|id| assignable(state, id)).collect();
    if ids.len() != 1 {
        return None;
    }
    let id = ids.remove(0);
    slug_of(state, &id).map(|slug| (slug, id))
}

/// A row a task may be given to. A template or a hidden row is not.
fn assignable(state: &AppState, id: &str) -> bool {
    match state.mstore.agent_def_get(id) {
        Ok(Some(def)) => def.is_seeded == 0 && def.user_hidden == 0,
        _ => false,
    }
}

/// Whether this agent's process runs. To ask whether a message reaches it, ask `factory_operate::reachable`.
pub(crate) fn alive(reg: &AgentRegistration) -> bool {
    crate::backend::blockcontroller::get_block_controller_status(&reg.block_id)
        .is_some_and(|s| s.shellprocstatus == crate::backend::blockcontroller::STATUS_RUNNING)
}

/// A message to an agent from `from`. The operator's, clicked in the Kanban, is a turn of theirs; an agent's
/// is an automated turn that names the agent, so it can't pass for the operator's.
pub(super) async fn tell(state: &AppState, reg: &AgentRegistration, from: &Actor, text: String) -> Result<(), String> {
    let deps = AgentTurnDeps::from_state(state);
    if from.is_operator {
        return super::fleet::deliver_broadcast_turn(&deps, reg.block_id.clone(), text, MessageOrigin::user()).await;
    }
    let text = crate::backend::reactive::sanitize::kanban_agent_message(&from.name, &text);
    super::fleet::deliver_broadcast_turn(&deps, reg.block_id.clone(), text, MessageOrigin::from_agent(&from.name)).await
}

/// Text another agent wrote, quoted line by line so it reads as theirs.
pub(super) fn quoted(text: &str) -> String {
    neutralize_markers(&sanitize_message(text)).lines().map(|l| format!("> {l}")).collect::<Vec<_>>().join("\n")
}

/// What an agent receives when a task is started on it.
pub(super) fn start_text(t: &BoardTask, attempt: i64, by: &Actor) -> String {
    let (name, n) = (t.card.name(), t.card.id_arg());
    let title = quote_in_system_note(&t.item.title);
    // A message holds less than a brief can: say where the rest is rather than hand over half without a word.
    let cut = sanitize_message(&t.item.payload) != sanitize_text(&t.item.payload);
    let rest = if cut { format!(" The brief above is cut to fit a message: read all of it with Tasks get (id {n}).") } else { String::new() };
    let report = format!(
        "Report on it with Tasks (id {n}, attempt {attempt}): update at milestones, ask if you need {}, submit when it's done.{rest}",
        by.me()
    );
    let operator_wrote = t.card.filed_by.is_empty() && t.item.created_by == OPERATOR;
    if operator_wrote {
        format!("Task {name} from the Kanban: {title}\n\n{}\n\n{report}", neutralize_markers(&sanitize_message(&t.item.payload)))
    } else {
        let by = if t.card.filed_by.is_empty() { t.item.created_by.clone() } else { t.card.filed_by.clone() };
        let asked = match t.card.requested_by_kind.as_str() {
            requested::OPERATOR if !t.card.request_text.is_empty() => {
                format!("\n\nWhat I asked at the time:\n{}", quoted(&t.card.request_text))
            }
            _ => String::new(),
        };
        format!(
            "Task {name} from the Kanban: {title}. {} wrote it down; here it is as they wrote it:\n{}{asked}\n\n{report}",
            quote_in_system_note(&by),
            quoted(&t.item.payload)
        )
    }
}

/// One task the operator filed: the row, what it starts after, its card and
/// its first history line. Returns its id and number.
#[allow(clippy::too_many_arguments)]
fn create_one(
    state: &AppState,
    regs: &[AgentRegistration],
    req: &ActRequest,
    title: &str,
    payload: &str,
    kind: &str,
    after: &[String],
    now: i64,
) -> Result<(String, i64), String> {
    let payload = crate::server::work_tasks::payload_text(payload)?;
    let done_when = crate::server::work_done::parse_done_when(req.done_when.as_deref())?;
    let store = &state.work_store;
    // The operator sees every board; an archived one takes no new tasks.
    let board = crate::server::work_tasks::pick_board(state, req.board.as_deref(), None, true)?;
    for a in after {
        if let Ok(Some((other, n))) = store.work_task_board(a) {
            if other.id != board.id {
                return Err(format!("{} is on board {}: a task starts only after tasks on its own board ({})", other.task_ref(n), other.slug, board.slug));
            }
        }
    }
    let (target, target_uid) = match req.agent.as_deref().map(str::trim).filter(|a| !a.is_empty()) {
        Some(a) => target_of(state, regs, a),
        None => (String::new(), String::new()),
    };
    let item = WorkItem {
        id: Uuid::new_v4().to_string(),
        title: clean(title),
        payload,
        kind: kind.to_string(),
        target_agent: target,
        target_group: String::new(),
        priority: req.priority.unwrap_or(0),
        state: if req.hold == Some(true) { work_state::HELD.into() } else { String::new() },
        claimed_by: String::new(),
        target_agent_uid: target_uid,
        claimed_by_uid: String::new(),
        claim_expires: None,
        attempts: 0,
        max_attempts: 3,
        created_by: OPERATOR.into(),
        created_by_uid: String::new(),
        created_at: now,
        updated_at: now,
        not_before: None,
        result: String::new(),
    };
    // The row and what it starts after in one transaction, so no claim
    // takes it in between.
    if after.is_empty() {
        store.work_queue_enqueue(&item).map_err(|e| e.to_string())?;
    } else if let Some(why) = store.work_queue_enqueue_after(&item, after).map_err(|e| e.to_string())? {
        return Err(why);
    }
    let card = NewCard {
        board: board.id,
        repo: req.repo.clone().unwrap_or_default(),
        branch: String::new(),
        // Review is the PR's (muxreview), not the operator's: a task waits
        // for an Accept only when asked to (§4.5).
        review_required: req.review.unwrap_or(false),
        requested_by: OPERATOR.into(),
        requested_by_kind: requested::OPERATOR.into(),
        request_text: String::new(),
        filed_by: String::new(),
    };
    let num = store.work_card_create(&item.id, &card, now).map_err(|e| e.to_string())?;
    let first = if req.hold == Some(true) { work_state::HELD } else { work_state::OPEN };
    let body = if after.is_empty() { String::new() } else { after_words(store, after) };
    record(state, &item.id, OPERATOR, OPERATOR, "created", "", first, &body);
    // Of a spec and its build, the points are the build's.
    if let Some(points) = done_when.filter(|p| !p.is_empty() && !(req.first.is_some() && kanban::is_research_kind(kind))) {
        crate::server::work_done::set_points(state, &item.id, &points, (OPERATOR, OPERATOR), false)?;
    }
    crate::server::task_flow_notes::note(state, &item.id, crate::backend::task_flow::TaskFlowKind::Filed, OPERATOR, &item.target_agent);
    Ok((item.id, num))
}

async fn act(state: &AppState, data: Value) -> Result<Value, String> {
    act_as(state, data, &Actor::operator()).await
}

/// One Kanban move by `actor`. An agent makes every move but `create` (it files with `Tasks enqueue`) and `track`.
pub(crate) async fn act_as(state: &AppState, data: Value, actor: &Actor) -> Result<Value, String> {
    let req: ActRequest = serde_json::from_value(data).map_err(|e| format!("kanban.act: {e}"))?;
    if !actor.is_operator && matches!(req.action.as_str(), "create" | "track") {
        return Err(format!("{}: file a task with Tasks enqueue and take it with claim", req.action));
    }
    if !actor.is_operator && req.action.starts_with("epic_") {
        return Err(format!("{}: an agent works with epics through Tasks", req.action));
    }
    // An agent decides on a task in review through its own routes, which record the agent
    // (and its own work); here the decision would be recorded as the operator's.
    if !actor.is_operator && matches!(req.action.as_str(), "accept" | "send_back") {
        return Err(format!("{}: an agent decides with Tasks {}", req.action, req.action));
    }
    // A card's pull requests are the operator's to correct here; the holder does it with `Tasks update`
    // (`links.pr` adds one, `links.unpr` takes one off), which records the agent by name.
    if !actor.is_operator && req.action.starts_with("pr_") {
        return Err(format!("{}: an agent changes a task's pull requests with Tasks update (links.pr, links.unpr)", req.action));
    }
    // The boards themselves (SPEC_SHARED_KANBAN_ACROSS_MACHINES_2026_11_01.md §9.2): the same moves the
    // MuxAPI has, as the operator's. An agent makes them through `Tasks`, which records it by name.
    if let Some(board_action) = req.action.strip_prefix("board_") {
        if !actor.is_operator {
            return Err(format!("{}: an agent manages boards with Tasks {}", req.action, req.action));
        }
        let board_req = crate::server::work_boards::BoardsRequest {
            action: board_action.to_string(),
            board: req.board.clone(),
            name: req.name.clone(),
            slug: req.slug.clone(),
            tier: None,
            readable: req.readable,
            agents: req.agents.clone(),
            stages: req.stages.clone(),
            stages_reset: req.stages_reset,
            stages_rev: req.stages_rev,
        };
        return crate::server::work_boards::board_act(state, None, &actor.name, board_req);
    }
    let now = now_ms();
    let regs = state.reactive_handler.list_agents();
    let text = req.text.as_deref().map(clean).unwrap_or_default();
    let act = act_steps::Act { state, req: &req, actor, regs: &regs, text: &text, now };
    let out: Value = match req.action.as_str() {
        "create" => act.create()?,
        "epic_create" => act.epic_create()?,
        "epic_take_out" => act.epic_take_out()?,
        "edit" => act.edit()?,
        "move" => act.move_task()?,
        "start" => act.start().await?,
        "answer" => act.answer().await?,
        "accept" => accept_task(state, &act.task()?, &Decider::operator(), &text, now)?,
        "send_back" => send_back_task(state, &regs, &act.task()?, &Decider::operator(), &text, now).await?,
        "reopen" => act.reopen()?,
        "cancel" => act.cancel()?,
        "retry" => act.retry()?,
        "track" => act.track().await?,
        "release" | "reassign" => match act.take_back().await? {
            // Asking first changes nothing, so the board isn't told it changed.
            act_steps::TakeBack::Asked(question) => return Ok(question),
            act_steps::TakeBack::Done(done) => done,
        },
        "media_remove" => act.media_remove()?,
        "ui_change" => act.ui_change()?,
        "pr_link" => act.pr_link().await?,
        "pr_unlink" => act.pr_unlink().await?,
        "pr_unmatched" => act.pr_unmatched()?,
        "pr_dismiss" => act.pr_dismiss()?,
        other => return Err(format!("kanban.act: unknown action {other:?}")),
    };
    changed(state);
    Ok(out)
}

#[path = "kanban_act.rs"]
mod act_steps;
pub(super) use act_steps::start_message;
#[cfg(test)]
#[path = "kanban_act_tests.rs"]
mod act_tests;

#[cfg(test)]
#[path = "kanban_tests.rs"]
mod tests;

/// The Kanban's list as the pane gets it, for the tests of the routes that file on boards.
#[cfg(test)]
pub(crate) async fn list_for_tests(state: &AppState, data: Value) -> Value {
    list(state, &data).await.unwrap()
}

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! People on the window's RPC (docs/specs/SPEC_PEOPLE_2026_12_07.md §4.1, §5 PR 1): list the people you know,
//! share a thing with one, stop sharing, rename, remove, and fold two entries for one human into one.
//!
//! Every command here is the person's own, accepted only from the proven AgentMux window (`operator_only`):
//! an agent cannot share your things with someone, widen what they see, or remove them. Nothing here is a route
//! another person calls; that is the sharer's `Store::people_may`, asked by each route that serves them.
//!
//! A person is added by a completed pairing or an accepted invitation (`Store::people_person_upsert`, called by
//! that code), never by a command here, so there is no way to make someone one of your people from a request.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::backend::mps_events::PeopleChanged;
use crate::backend::people_events::PeopleChangedEvent;
use crate::backend::rpc::engine::WshRpcEngine;
use crate::backend::storage::people::{PersonRow, ShareRow};
use crate::server::people_editor_path;
use crate::server::AppState;
use agentmux_common::time::now_ms;

pub const COMMAND_PEOPLE_LIST: &str = "people.list";
pub const COMMAND_PEOPLE_GET: &str = "people.get";
pub const COMMAND_PEOPLE_SHARED: &str = "people.shared";
pub const COMMAND_PEOPLE_GRANT: &str = "people.grant";
pub const COMMAND_PEOPLE_REVOKE: &str = "people.revoke";
pub const COMMAND_PEOPLE_RESTORE: &str = "people.restore";
pub const COMMAND_PEOPLE_RENAME: &str = "people.rename";
pub const COMMAND_PEOPLE_REMOVE: &str = "people.remove";
pub const COMMAND_PEOPLE_MERGE: &str = "people.merge";
pub const COMMAND_PEOPLE_SPLIT: &str = "people.split";

/// One of your people, as the People section lists them.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct PersonView {
    /// `acct:…` when they are signed in, `loc:…` when they are not.
    pub person_id: String,
    /// The name their machine claims.
    pub name: String,
    /// Your own name for them (empty when you have not set one); never sent to them.
    pub nickname: String,
    /// How they reach you: `lan`, `cloud`.
    pub sources: Vec<String>,
    #[ts(type = "number")]
    pub added_ms: i64,
    /// How many things you share with them now.
    #[ts(type = "number")]
    pub you_share: i64,
}

/// One thing shared with a person.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ShareView {
    #[ts(type = r#""kanban_board" | "audit_agents" | "editor_path" | "atlas" | "agent_message""#)]
    pub kind: String,
    /// A board id, an agent uid, a canonical path (a folder ends in `/`), or `*` (the whole Atlas).
    pub r#ref: String,
    #[ts(type = r#""read" | "write" | "co-edit" | "message""#)]
    pub mode: String,
    #[ts(type = "number")]
    pub granted_ms: i64,
    pub note: String,
}

/// `people.list`: the people you know, oldest first.
#[derive(Debug, Clone, Serialize, Deserialize, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct PeopleListResult {
    pub people: Vec<PersonView>,
}

/// Data for `people.get`, `people.remove`: the person.
#[derive(Debug, Clone, Serialize, Deserialize, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandPeoplePersonData {
    pub person_id: String,
}

/// `people.get`: one person and what you share with them now.
#[derive(Debug, Clone, Serialize, Deserialize, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct PeopleGetResult {
    pub person: PersonView,
    pub shares: Vec<ShareView>,
    /// The agents of yours they may message (the `agent_message` shares), by agent uid.
    pub agents: Vec<String>,
}

/// Data for `people.shared`: one thing, by kind and ref.
#[derive(Debug, Clone, Serialize, Deserialize, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandPeopleSharedData {
    #[ts(type = r#""kanban_board" | "audit_agents" | "editor_path" | "atlas" | "agent_message""#)]
    pub kind: String,
    pub r#ref: String,
}

/// `people.shared`: who the thing is shared with now (person ids), oldest grant first.
#[derive(Debug, Clone, Serialize, Deserialize, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct PeopleSharedResult {
    pub people: Vec<String>,
}

/// Data for `people.grant`.
#[derive(Debug, Clone, Serialize, Deserialize, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandPeopleGrantData {
    pub person_id: String,
    #[ts(type = r#""kanban_board" | "audit_agents" | "editor_path" | "atlas" | "agent_message""#)]
    pub kind: String,
    pub r#ref: String,
    #[ts(type = r#""read" | "message""#)]
    pub mode: String,
    #[serde(default)]
    #[ts(optional)]
    pub note: Option<String>,
}

/// Data for `people.revoke` and `people.restore`: one share.
#[derive(Debug, Clone, Serialize, Deserialize, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandPeopleShareData {
    pub person_id: String,
    pub kind: String,
    pub r#ref: String,
}

/// Data for `people.rename`: your own name for them; an empty one clears it.
#[derive(Debug, Clone, Serialize, Deserialize, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandPeopleRenameData {
    pub person_id: String,
    pub nickname: String,
}

/// Data for `people.merge` (`from` becomes part of `into`) and `people.split` (the undo of that merge).
#[derive(Debug, Clone, Serialize, Deserialize, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandPeopleMergeData {
    pub from_id: String,
    pub into_id: String,
}

/// What a command that may find nothing to do answers: whether it did anything.
#[derive(Debug, Clone, Serialize, Deserialize, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct PeopleDoneResult {
    pub done: bool,
}

/// `people.grant`: the share as stored.
#[derive(Debug, Clone, Serialize, Deserialize, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct PeopleGrantResult {
    pub share: ShareView,
}

fn person_view(p: PersonRow, shares: i64) -> PersonView {
    PersonView { person_id: p.person_id, name: p.name, nickname: p.nickname, sources: p.sources, added_ms: p.added_ms, you_share: shares }
}

fn share_view(s: ShareRow) -> ShareView {
    ShareView { kind: s.kind, r#ref: s.r#ref, mode: s.mode, granted_ms: s.granted_ms, note: s.note }
}

fn changed(state: &AppState, person_id: Option<&str>) {
    state.broker.publish_event::<PeopleChanged>(&PeopleChangedEvent { person_id: person_id.map(String::from) }, vec![], 1);
}

const WINDOW_ONLY: &str = "only the person can change who they share with";

/// Register `people.*`. All of them are the window's own.
pub fn register(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let s = state.clone();
    engine.register_typed(COMMAND_PEOPLE_LIST, move |_cmd: Option<crate::backend::rpc_types::NoArgsReq>, ctx| {
        let state = s.clone();
        async move {
            ctx.operator_only(WINDOW_ONLY)?;
            let counts = state.work_store.people_share_counts().map_err(|e| e.to_string())?;
            let people = state.work_store.people_person_list().map_err(|e| e.to_string())?;
            Ok(PeopleListResult { people: people.into_iter().map(|p| { let n = counts.get(&p.person_id).copied().unwrap_or(0); person_view(p, n) }).collect() })
        }
    });
    let s = state.clone();
    engine.register_typed(COMMAND_PEOPLE_GET, move |cmd: CommandPeoplePersonData, ctx| {
        let state = s.clone();
        async move {
            ctx.operator_only(WINDOW_ONLY)?;
            let store = &state.work_store;
            let person = store.people_person_get(&cmd.person_id).map_err(|e| e.to_string())?.ok_or_else(|| "NOT_FOUND: not one of your people".to_string())?;
            let shares = store.people_shares(&cmd.person_id).map_err(|e| e.to_string())?;
            let agents = shares.iter().filter(|s| s.kind == "agent_message").map(|s| s.r#ref.clone()).collect();
            let n = shares.len() as i64;
            Ok(PeopleGetResult { person: person_view(person, n), shares: shares.into_iter().map(share_view).collect(), agents })
        }
    });
    let s = state.clone();
    engine.register_typed(COMMAND_PEOPLE_SHARED, move |cmd: CommandPeopleSharedData, ctx| {
        let state = s.clone();
        async move {
            ctx.operator_only(WINDOW_ONLY)?;
            Ok(PeopleSharedResult { people: state.work_store.people_with(&cmd.kind, &cmd.r#ref).map_err(|e| e.to_string())? })
        }
    });
    let s = state.clone();
    engine.register_typed(COMMAND_PEOPLE_GRANT, move |cmd: CommandPeopleGrantData, ctx| {
        let state = s.clone();
        async move {
            ctx.operator_only(WINDOW_ONLY)?;
            let note = cmd.note.unwrap_or_default();
            // A shared path is stored as the real path (links, case and short names resolved), a folder with its `/`.
            let shared_ref = if cmd.kind == "editor_path" { people_editor_path::grant_ref(&cmd.r#ref)? } else { cmd.r#ref.clone() };
            let row = state.work_store.people_grant(&cmd.person_id, &cmd.kind, &shared_ref, &cmd.mode, "operator", &note, now_ms()).map_err(|e| e.to_string())?;
            changed(&state, Some(&cmd.person_id));
            Ok(PeopleGrantResult { share: share_view(row) })
        }
    });
    let s = state.clone();
    engine.register_typed(COMMAND_PEOPLE_REVOKE, move |cmd: CommandPeopleShareData, ctx| {
        let state = s.clone();
        async move {
            ctx.operator_only(WINDOW_ONLY)?;
            let done = state.work_store.people_revoke(&cmd.person_id, &cmd.kind, &cmd.r#ref, now_ms()).map_err(|e| e.to_string())?;
            if done {
                changed(&state, Some(&cmd.person_id));
            }
            Ok(PeopleDoneResult { done })
        }
    });
    let s = state.clone();
    engine.register_typed(COMMAND_PEOPLE_RESTORE, move |cmd: CommandPeopleShareData, ctx| {
        let state = s.clone();
        async move {
            ctx.operator_only(WINDOW_ONLY)?;
            let done = state.work_store.people_restore(&cmd.person_id, &cmd.kind, &cmd.r#ref, now_ms()).map_err(|e| e.to_string())?;
            if done {
                changed(&state, Some(&cmd.person_id));
            }
            Ok(PeopleDoneResult { done })
        }
    });
    register_manage(engine, state);
}

/// Rename, remove, merge and split.
fn register_manage(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let s = state.clone();
    engine.register_typed(COMMAND_PEOPLE_RENAME, move |cmd: CommandPeopleRenameData, ctx| {
        let state = s.clone();
        async move {
            ctx.operator_only(WINDOW_ONLY)?;
            let done = state.work_store.people_set_nickname(&cmd.person_id, &cmd.nickname).map_err(|e| e.to_string())?;
            if done {
                changed(&state, Some(&cmd.person_id));
            }
            Ok(PeopleDoneResult { done })
        }
    });
    let s = state.clone();
    engine.register_typed(COMMAND_PEOPLE_REMOVE, move |cmd: CommandPeoplePersonData, ctx| {
        let state = s.clone();
        async move {
            ctx.operator_only(WINDOW_ONLY)?;
            let done = state.work_store.people_remove(&cmd.person_id).map_err(|e| e.to_string())?;
            if done {
                changed(&state, Some(&cmd.person_id));
            }
            Ok(PeopleDoneResult { done })
        }
    });
    let s = state.clone();
    engine.register_typed(COMMAND_PEOPLE_MERGE, move |cmd: CommandPeopleMergeData, ctx| {
        let state = s.clone();
        async move {
            ctx.operator_only(WINDOW_ONLY)?;
            let done = state.work_store.people_merge(&cmd.from_id, &cmd.into_id, now_ms()).map_err(|e| e.to_string())?;
            if done {
                changed(&state, None);
            }
            Ok(PeopleDoneResult { done })
        }
    });
    let s = state.clone();
    engine.register_typed(COMMAND_PEOPLE_SPLIT, move |cmd: CommandPeopleMergeData, ctx| {
        let state = s.clone();
        async move {
            ctx.operator_only(WINDOW_ONLY)?;
            let done = state.work_store.people_split(&cmd.from_id, &cmd.into_id).map_err(|e| e.to_string())?;
            if done {
                changed(&state, None);
            }
            Ok(PeopleDoneResult { done })
        }
    });
}

#[cfg(test)]
#[path = "people_tests.rs"]
mod tests;

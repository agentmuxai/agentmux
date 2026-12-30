// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! The Atlas map as another person sees it (docs/specs/SPEC_PEOPLE_2026_12_07.md §3.2, §4.2, §5 PR 6).
//!
//! The map is drawn in the window, from the Swarm's own rows, so the window hands srv a **redacted snapshot** of it
//! (`people.atlas_publish`, the person's own window only): hosts, agents and the lead lines between them, with names,
//! states and nothing else. No summary line, tool, tokens, spend, account, container, pane or task or flow text is in
//! it, and srv refuses what does not fit that shape. [`view`] is what a person gets: the snapshot cut down to what
//! `Store::people_may` says they may read, asked afresh for every node on every call, so a revoke shows on the next
//! one. Nothing here reads `db_people_share` itself.
//!
//! The route that serves a person calls [`shared_map`]; it attaches when the LAN envelope and gate land (that is
//! the caller identity: nothing here takes a person id from a request body).
//!
//! TODO(people audit): every read by another person adds an Audit row (who, what, when, never content) through the
//! shared helper of the Kanban sharing PR; the route that calls [`shared_map`] writes it.

use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

use crate::backend::rpc::engine::WshRpcEngine;
use crate::backend::storage::store::Store;
use crate::server::AppState;
use agentmux_common::time::now_ms;

pub const COMMAND_PEOPLE_ATLAS_PUBLISH: &str = "people.atlas_publish";

/// The ref of the whole map in a grant.
pub const ATLAS_ALL: &str = "*";

/// The states an agent is drawn in (the window's own set); anything else is stored as `idle`.
const STATES: [&str; 7] = ["working", "waiting", "idle", "error", "limited", "signed_out", "stopped"];

/// Bounds on one snapshot, so a window cannot make srv hold an unbounded map.
const MAX_HOSTS: usize = 200;
const MAX_AGENTS: usize = 5000;
const MAX_EDGES: usize = 5000;
const MAX_TEXT: usize = 200;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct SharedAtlasHost {
    /// `host:<machine key>`.
    pub r#ref: String,
    pub title: String,
    #[serde(default)]
    #[ts(optional)]
    pub platform: Option<String>,
    #[serde(default)]
    pub stale: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct SharedAtlasAgent {
    /// `agent:<uid>` for an agent of this computer; none for one of another computer, whose id is not stable.
    #[serde(default)]
    #[ts(optional)]
    pub r#ref: Option<String>,
    /// Unique in the snapshot, so a line can name its ends.
    pub key: String,
    pub name: String,
    #[ts(type = r#""working" | "waiting" | "idle" | "error" | "limited" | "signed_out" | "stopped""#)]
    pub state: String,
    /// The `SharedAtlasHost.ref` it runs on.
    pub host: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct SharedAtlasEdge {
    pub from: String,
    pub to: String,
    #[ts(type = r#""lead" | "spawned" | "also_lead""#)]
    pub kind: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct SharedAtlas {
    pub hosts: Vec<SharedAtlasHost>,
    pub agents: Vec<SharedAtlasAgent>,
    pub edges: Vec<SharedAtlasEdge>,
}

/// What a person is shown: the map they may read, and how old the window's last report of it is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct SharedAtlasView {
    pub atlas: SharedAtlas,
    /// When the window last reported the map, in ms since 1970.
    pub as_of_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandPeopleAtlasPublishData {
    pub atlas: SharedAtlas,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct PeopleAtlasPublishResult {
    pub hosts: i64,
    pub agents: i64,
}

fn clip(s: &str) -> String {
    s.chars().take(MAX_TEXT).collect()
}

fn ref_ok(r: &str, prefix: &str) -> bool {
    r.strip_prefix(prefix).is_some_and(|rest| !rest.is_empty() && rest.len() <= MAX_TEXT)
}

/// The snapshot as srv keeps it: bounded, with states it knows, and with every line, agent and host it names present.
/// Anything that does not fit is dropped rather than kept as given.
pub fn sanitize(a: SharedAtlas) -> SharedAtlas {
    let hosts: Vec<SharedAtlasHost> = a
        .hosts
        .into_iter()
        .filter(|h| ref_ok(&h.r#ref, "host:"))
        .take(MAX_HOSTS)
        .map(|h| SharedAtlasHost { r#ref: h.r#ref, title: clip(&h.title), platform: h.platform.as_deref().map(clip), stale: h.stale })
        .collect();
    let host_refs: std::collections::HashSet<&str> = hosts.iter().map(|h| h.r#ref.as_str()).collect();
    let agents: Vec<SharedAtlasAgent> = a
        .agents
        .into_iter()
        .filter(|g| host_refs.contains(g.host.as_str()) && !g.key.is_empty() && g.key.len() <= MAX_TEXT && g.r#ref.as_deref().map_or(true, |r| ref_ok(r, "agent:")))
        .take(MAX_AGENTS)
        .map(|g| SharedAtlasAgent {
            r#ref: g.r#ref,
            key: g.key,
            name: clip(&g.name),
            state: if STATES.contains(&g.state.as_str()) { g.state } else { "idle".into() },
            host: g.host,
        })
        .collect();
    let keys: std::collections::HashSet<&str> = agents.iter().map(|g| g.key.as_str()).collect();
    let edges = a
        .edges
        .into_iter()
        .filter(|e| keys.contains(e.from.as_str()) && keys.contains(e.to.as_str()))
        .take(MAX_EDGES)
        .map(|e| SharedAtlasEdge { from: e.from, to: e.to, kind: edge_kind(&e.kind).into() })
        .collect();
    SharedAtlas { hosts, agents, edges }
}

/// The kinds of line the map shows. Any other kind a window reports is shown as a plain reports-to line.
fn edge_kind(kind: &str) -> &'static str {
    match kind {
        "spawned" => "spawned",
        "also_lead" => "also_lead",
        _ => "lead",
    }
}

/// What `person_id` may see of `map`: each host and agent only when `people_may(person, "atlas", ref, "read")`
/// says so (a grant of `*` covers every ref), a host that holds a visible agent with the host's own row (no other
/// agent of it), and a line only when both its ends are shown.
pub fn view(store: &Store, person_id: &str, map: &SharedAtlas) -> SharedAtlas {
    let may = |r: &str| store.people_may(person_id, "atlas", r, "read");
    let whole_hosts: std::collections::HashSet<&str> = map.hosts.iter().filter(|h| may(&h.r#ref)).map(|h| h.r#ref.as_str()).collect();
    let agents: Vec<SharedAtlasAgent> = map
        .agents
        .iter()
        .filter(|g| whole_hosts.contains(g.host.as_str()) || g.r#ref.as_deref().is_some_and(may))
        .cloned()
        .collect();
    let host_refs: std::collections::HashSet<&str> = agents.iter().map(|g| g.host.as_str()).chain(whole_hosts.iter().copied()).collect();
    let keys: std::collections::HashSet<&str> = agents.iter().map(|g| g.key.as_str()).collect();
    SharedAtlas {
        hosts: map.hosts.iter().filter(|h| host_refs.contains(h.r#ref.as_str())).cloned().collect(),
        edges: map.edges.iter().filter(|e| keys.contains(e.from.as_str()) && keys.contains(e.to.as_str())).cloned().collect(),
        agents,
    }
}

/// The window's last report of the map, and when it came.
#[derive(Default)]
struct Held {
    at_ms: i64,
    map: SharedAtlas,
}

fn held() -> &'static Mutex<Held> {
    static HELD: std::sync::OnceLock<Mutex<Held>> = std::sync::OnceLock::new();
    HELD.get_or_init(|| Mutex::new(Held::default()))
}

fn keep(map: SharedAtlas, at_ms: i64) {
    *held().lock().unwrap() = Held { at_ms, map };
}

/// The map `person_id` may see, with its age; `None` when the window has not reported one yet. The map is empty for
/// a person with no atlas grant. The caller's person id comes from the verified envelope, never from a request.
pub fn shared_map(store: &Store, person_id: &str) -> Option<SharedAtlasView> {
    let h = held().lock().unwrap();
    if h.at_ms == 0 {
        return None;
    }
    Some(SharedAtlasView { atlas: view(store, person_id, &h.map), as_of_ms: h.at_ms })
}

/// Register `people.atlas_publish`, the person's own window only.
pub fn register(engine: &Arc<WshRpcEngine>, _state: &AppState) {
    engine.register_typed(COMMAND_PEOPLE_ATLAS_PUBLISH, move |cmd: CommandPeopleAtlasPublishData, ctx| async move {
        ctx.operator_only("only the person's own window reports the map")?;
        let map = sanitize(cmd.atlas);
        let result = PeopleAtlasPublishResult { hosts: map.hosts.len() as i64, agents: map.agents.len() as i64 };
        keep(map, now_ms());
        Ok(result)
    });
}

#[cfg(test)]
#[path = "people_atlas_tests.rs"]
mod tests;

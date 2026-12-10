// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A host agent's grant is refused when its sender is placed outside the processes AgentMux gave it to and their descendants.
//! The setting `agent:hostcredentialcheck` turns the refusal off.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::confirm_peer::Conn;
use crate::backend::host_grant::HostGrant;
use crate::backend::process_tracker::registry::{AgentProcessRegistry, Placement};

/// The counters (`GET /agentmux/identity/fallbacks`, `agentmux-mcp doctor`).
pub(crate) const REFUSED: &str = "m4.host_grant_refused";
pub(crate) const UNPLACED: &str = "m4.host_grant_unplaced";

/// What a refused request is told.
pub(crate) const REFUSED_TEXT: &str = "this agent credential works only from the agent's own processes, and this request came from outside them: restart the agent. To turn this check off, set agent:hostcredentialcheck to false in Settings";

/// How long what was found about a connection is kept.
const TTL: Duration = Duration::from_secs(60);
/// A lookup that takes longer than this is logged: every tool call of an agent waits on it.
const SLOW: Duration = Duration::from_millis(100);
const MAX_KEPT: usize = 4096;

/// Where a request's sender stands against the processes its grant was given to, with why for the log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stands {
    Inside,
    Outside(&'static str),
    Unplaced(&'static str),
}

#[derive(Clone)]
struct Found {
    stands: Stands,
    pid: Option<u32>,
    /// The process and its parents, nearest first, each with its program's name.
    parents: String,
}

impl Found {
    fn of(stands: Stands) -> Self {
        Found { stands, pid: None, parents: String::new() }
    }
}

/// What was found, by connection and the grant's block.
static KEPT: Mutex<Option<HashMap<(u64, String), (Instant, Found)>>> = Mutex::new(None);

/// Where a sender with this chain of processes stands, given where the registry places it. `srv`: this process.
fn stands_of(placement: Placement, chain: &[u32], srv: u32) -> Stands {
    match placement {
        Placement::Holder => Stands::Inside,
        Placement::AnotherBlock => Stands::Outside("the sender is one of another pane's processes"),
        Placement::NoBlock if chain.contains(&srv) => Stands::Unplaced("AgentMux started the sender and has no record of it"),
        Placement::NoBlock => Stands::Outside("the sender is none of the agent's processes"),
        Placement::Unknown => Stands::Unplaced("the agent's processes are not all known here"),
    }
}

/// Where a sender with this chain of processes stands against `holders`.
fn judge(registry: Option<&AgentProcessRegistry>, holders: &[String], chain: Option<&[u32]>, srv: u32) -> Stands {
    let Some(chain) = chain else { return Stands::Unplaced("the process table could not be read") };
    let Some(registry) = registry else { return Stands::Unplaced("processes are not tracked here") };
    stands_of(registry.placement(holders, chain), chain, srv)
}

/// `chain` as `pid(program) < parent(program)`.
fn describe(chain: &[u32]) -> String {
    let all = agentmux_procstats::snapshot().unwrap_or_default();
    let name = |pid: &u32| all.iter().find(|p| p.pid == *pid).map_or("?", |p| p.name.as_str()).to_string();
    chain.iter().map(|pid| format!("{pid}({})", name(pid))).collect::<Vec<_>>().join(" < ")
}

/// Looks up the sender of a request on `conn` carrying the grant of `block_id`. Reads the process tables.
fn look(conn: Conn, block_id: &str) -> Found {
    let Some(server) = conn.local else { return Found::of(Stands::Unplaced("the connection's own address is not known")) };
    let Some(pid) = super::peer_process::owner_of(conn.peer, server) else {
        let this_host = crate::backend::lan::listeners::cached_local_addresses();
        return Found::of(if super::token_origin::this_host_unplaced(conn.peer, server, &this_host) {
            Stands::Outside("the sender came by an address an agent's tools do not use")
        } else if !conn.peer.ip().to_canonical().is_loopback() {
            Stands::Outside("the sender is on another computer")
        } else {
            Stands::Unplaced("no process could be found for the sender")
        });
    };
    if agentmux_procstats::key_of(pid).is_none() {
        return Found { stands: Stands::Unplaced("the sender's process could not be read"), pid: Some(pid), parents: String::new() };
    }
    let chain = super::confirm_peer::ancestors_of(pid);
    let holders = crate::backend::host_grant::holder_blocks(block_id);
    let registry = crate::backend::process_tracker::registry::global();
    let stands = judge(registry.as_deref(), &holders, chain.as_deref(), std::process::id());
    let parents = match stands {
        Stands::Inside => String::new(),
        _ => describe(chain.as_deref().unwrap_or(&[pid])),
    };
    Found { stands, pid: Some(pid), parents }
}

fn kept(key: &(u64, String), now: Instant) -> Option<Found> {
    let guard = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    let (at, found) = guard.as_ref()?.get(key)?;
    (now.duration_since(*at) < TTL).then(|| found.clone())
}

fn keep(key: (u64, String), found: Found, now: Instant) {
    let mut guard = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    let table = guard.get_or_insert_with(HashMap::new);
    if table.len() >= MAX_KEPT {
        table.retain(|_, (at, _)| now.duration_since(*at) < TTL);
    }
    if table.len() < MAX_KEPT {
        table.insert(key, (now, found));
    }
}

/// What was found for this connection, and whether it was looked up just now.
async fn found_of(conn: Option<Conn>, block_id: &str) -> (Found, bool) {
    let Some(conn) = conn else { return (Found::of(Stands::Unplaced("the connection's own address is not known")), true) };
    let key = (conn.id, block_id.to_string());
    let started = Instant::now();
    if let Some(found) = kept(&key, started) {
        return (found, false);
    }
    let block = block_id.to_string();
    let found = tokio::task::spawn_blocking(move || look(conn, &block))
        .await
        .unwrap_or_else(|_| Found::of(Stands::Unplaced("the lookup did not finish")));
    if started.elapsed() > SLOW {
        tracing::warn!(block_id, ms = started.elapsed().as_millis() as u64, "looking up a host credential's sender was slow");
    }
    keep(key, found.clone(), started);
    (found, true)
}

/// Counts and logs what was found, and says whether the request is served. `new`: looked up for this request.
fn settle(found: &Found, new: bool, block_id: &str, path: &str) -> bool {
    match found.stands {
        Stands::Inside => true,
        Stands::Unplaced(reason) => {
            if new {
                crate::backend::agent_resolve::record_uid_fallback(UNPLACED);
                tracing::warn!(block_id, peer_pid = ?found.pid, parents = %found.parents, reason, path, "a host credential's sender could not be placed");
            }
            true
        }
        Stands::Outside(reason) => {
            crate::backend::agent_resolve::record_uid_fallback(REFUSED);
            tracing::warn!(block_id, peer_pid = ?found.pid, parents = %found.parents, reason, path, "a host credential was refused: its sender is outside the agent's processes");
            false
        }
    }
}

/// Whether a request on `grant` is served (`conn`: `None` when the connection's address is not known).
pub(crate) async fn admit(conn: Option<Conn>, grant: &HostGrant, path: &str) -> bool {
    if crate::backend::process_tracker::registry::global().is_some_and(|r| !r.host_credential_check()) {
        return true;
    }
    let (found, new) = found_of(conn, &grant.block_id).await;
    settle(&found, new, &grant.block_id, path)
}

#[cfg(test)]
#[path = "tests/grant_origin_tests.rs"]
mod tests;

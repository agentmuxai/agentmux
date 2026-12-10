// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Whether a request on a host agent's grant comes from a process AgentMux gave that grant to, or a descendant of one
//! (docs/specs/SPEC_HOST_GRANT_FROM_ITS_OWN_PROCESSES_2026_12_10.md). This release only reports: a request that would be
//! refused is served, counted ([`WOULD_REFUSE`]) and logged in one line.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::confirm_peer::Conn;
use crate::backend::host_grant::HostGrant;
use crate::backend::process_tracker::registry::AgentProcessRegistry;

/// The counter of requests that would have been refused (`GET /agentmux/identity/fallbacks`, `agentmux-mcp doctor`).
pub(crate) const WOULD_REFUSE: &str = "m4.host_grant_origin_would_refuse";
/// How long a connection whose sender passed is not looked up again.
const TTL: Duration = Duration::from_secs(60);
/// A lookup that takes longer than this is logged: every tool call of an agent waits on it.
const SLOW: Duration = Duration::from_millis(100);
const MAX_KEPT: usize = 4096;

/// The connections whose sender passed, by connection and the grant's block.
static PASSED: Mutex<Option<HashMap<(u64, String), Instant>>> = Mutex::new(None);

/// What a lookup found of a sender that would be refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Refusal {
    pub(crate) pid: Option<u32>,
    /// The process and its parents, nearest first, each with its program's name.
    pub(crate) parents: String,
    pub(crate) reason: &'static str,
}

fn refusal(pid: Option<u32>, reason: &'static str) -> Refusal {
    Refusal { pid, parents: String::new(), reason }
}

/// Why a sender with this chain of processes would be refused, or `None` when one of `holders` holds it.
fn judge(registry: Option<&AgentProcessRegistry>, holders: &[String], chain: Option<&[u32]>) -> Option<&'static str> {
    let Some(chain) = chain else { return Some("the process table could not be read") };
    let Some(registry) = registry else { return Some("processes are not tracked here") };
    (!registry.started_by_any(holders, chain)).then_some("the sender is not a process AgentMux gave this credential to")
}

/// `chain` as `pid(program) < parent(program)`.
fn describe(chain: &[u32]) -> String {
    let all = agentmux_procstats::snapshot().unwrap_or_default();
    let name = |pid: &u32| all.iter().find(|p| p.pid == *pid).map_or("?", |p| p.name.as_str()).to_string();
    chain.iter().map(|pid| format!("{pid}({})", name(pid))).collect::<Vec<_>>().join(" < ")
}

/// Looks up the sender of a request on `conn` carrying the grant of `block_id`. Reads the process tables.
fn look(conn: Conn, block_id: &str) -> Option<Refusal> {
    let Some(server) = conn.local else { return Some(refusal(None, "the connection's own address is not known")) };
    let Some(pid) = super::peer_process::owner_of(conn.peer, server) else {
        let this_host = crate::backend::lan::listeners::cached_local_addresses();
        let reason = if super::token_origin::this_host_unplaced(conn.peer, server, &this_host) {
            "the sender is on this computer, by an address the process lookup does not cover"
        } else {
            "no process could be found for the sender"
        };
        return Some(refusal(None, reason));
    };
    let chain = super::confirm_peer::ancestors_of(pid);
    let holders = crate::backend::host_grant::holder_blocks(block_id);
    let registry = crate::backend::process_tracker::registry::global();
    let reason = judge(registry.as_deref(), &holders, chain.as_deref())?;
    Some(Refusal { pid: Some(pid), parents: describe(chain.as_deref().unwrap_or(&[pid])), reason })
}

fn passed(key: &(u64, String), now: Instant) -> bool {
    let guard = PASSED.lock().unwrap_or_else(|e| e.into_inner());
    guard.as_ref().and_then(|t| t.get(key)).is_some_and(|at| now.duration_since(*at) < TTL)
}

fn keep_passed(key: (u64, String), now: Instant) {
    let mut guard = PASSED.lock().unwrap_or_else(|e| e.into_inner());
    let table = guard.get_or_insert_with(HashMap::new);
    if table.len() >= MAX_KEPT {
        table.retain(|_, at| now.duration_since(*at) < TTL);
    }
    if table.len() < MAX_KEPT {
        table.insert(key, now);
    }
}

/// Looks at one request on `grant` (`conn`: `None` when the connection's address is not known), and reports it when it
/// would be refused. Never refuses.
pub(crate) async fn observe(conn: Option<Conn>, grant: &HostGrant, uid: &str, path: &str) {
    let found = match conn {
        None => Some(refusal(None, "the connection's own address is not known")),
        Some(conn) => {
            let key = (conn.id, grant.block_id.clone());
            let started = Instant::now();
            if passed(&key, started) {
                return;
            }
            let block_id = grant.block_id.clone();
            let found = tokio::task::spawn_blocking(move || look(conn, &block_id))
                .await
                .unwrap_or_else(|_| Some(refusal(None, "the lookup did not finish")));
            if started.elapsed() > SLOW {
                tracing::warn!(block_id = %grant.block_id, ms = started.elapsed().as_millis() as u64, "looking up a host credential's sender was slow");
            }
            if found.is_none() {
                keep_passed(key, started);
            }
            found
        }
    };
    if let Some(r) = found {
        crate::backend::agent_resolve::record_uid_fallback(WOULD_REFUSE);
        tracing::warn!(agent_uid = uid, block_id = %grant.block_id, peer_pid = ?r.pid, parents = %r.parents, reason = r.reason, path, "a host credential would be refused (report only)");
    }
}

#[cfg(test)]
#[path = "tests/grant_origin_tests.rs"]
mod tests;

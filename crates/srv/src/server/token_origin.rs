// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! An agent's token is honoured only from the process tree of the agent it was issued to. A request that carries a token is
//! tied to the process that holds the other end of its connection; the token is taken only when that process is inside the
//! tree of the agent the token names. A process outside every agent's tree, or inside another agent's, is refused.
//!
//! Where the process cannot be determined (the peer is not on IPv4 loopback, the system's tables could not be read, no process
//! was found) the token is taken and the case is counted (`m4.token_origin_undetermined`), once per connection.
//!
//! The answer is kept per connection for [`TTL`], so a connection that keeps its socket open is looked up once.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::confirm_peer::Conn;
use super::AppState;

/// How long what was found about a connection is kept.
pub(crate) const TTL: Duration = Duration::from_secs(60);
/// The most connections kept at once; past it the expired ones go first, then the oldest.
const MAX_KEPT: usize = 4096;

/// Where the process at the other end of a connection stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Located {
    /// Inside the tree of the agent with this uid.
    Agent(String),
    /// Found, and inside no agent's tree.
    NoAgent,
    /// Could not be said.
    Undetermined,
}

/// What is done with a request that carries the token of agent `uid`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Verdict {
    Honour,
    Refuse,
    /// The process could not be determined: taken, and counted.
    AdmitUndetermined,
}

/// The decision, from where the sender stands and whose token it carries.
pub(crate) fn decide(token_uid: &str, located: &Located) -> Verdict {
    match located {
        Located::Agent(uid) if uid == token_uid => Verdict::Honour,
        Located::Agent(_) | Located::NoAgent => Verdict::Refuse,
        Located::Undetermined => Verdict::AdmitUndetermined,
    }
}

/// What a refused request is told.
pub(crate) const REFUSED_TEXT: &str = "this credential is honoured only from the agent's own process tree: run the command from the agent's own shell";

struct Kept {
    at: Instant,
    located: Located,
}

static KEPT: Mutex<Option<HashMap<u64, Kept>>> = Mutex::new(None);

type Table = HashMap<u64, Kept>;

/// What `table` holds for connection `id` less than [`TTL`] before `now`.
fn get_in(table: &Table, id: u64, now: Instant) -> Option<Located> {
    table.get(&id).filter(|k| now.duration_since(k.at) < TTL).map(|k| k.located.clone())
}

fn put_in(table: &mut Table, id: u64, located: Located, now: Instant) {
    if table.len() >= MAX_KEPT {
        table.retain(|_, k| now.duration_since(k.at) < TTL);
    }
    if table.len() >= MAX_KEPT {
        if let Some(oldest) = table.iter().min_by_key(|(_, k)| k.at).map(|(id, _)| *id) {
            table.remove(&oldest);
        }
    }
    table.insert(id, Kept { at: now, located });
}

fn kept(id: u64, now: Instant) -> Option<Located> {
    let guard = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    get_in(guard.as_ref()?, id, now)
}

fn keep(id: u64, located: Located, now: Instant) {
    let mut guard = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    put_in(guard.get_or_insert_with(HashMap::new), id, located, now);
}

/// Where the sender of a request on `conn` stands. Reads the process tables, so it runs off the async threads.
fn locate(state: &AppState, conn: Conn) -> Located {
    #[cfg(test)]
    if let Some(located) = hook::take() {
        return located;
    }
    let Some(server) = conn.local else { return Located::Undetermined };
    let Some(pid) = super::peer_process::owner_of(conn.peer, server) else { return Located::Undetermined };
    let Some(registry) = crate::backend::process_tracker::registry::global() else { return Located::Undetermined };
    let Some(chain) = super::confirm_peer::ancestors_of(pid) else { return Located::Undetermined };
    match registry.agent_block_holding(&chain) {
        None => Located::NoAgent,
        Some(block) => match crate::backend::agent_resolve::uid_for_block(&state.mstore, &block) {
            Some(uid) => Located::Agent(uid),
            None => Located::Undetermined,
        },
    }
}

/// What to do with a request on `conn` (`None`: the connection's own address is not known) that carries the token of `uid`.
pub(crate) async fn check(state: &AppState, conn: Option<Conn>, uid: &str) -> Verdict {
    let Some(conn) = conn else {
        crate::backend::agent_resolve::record_uid_fallback("m4.token_origin_undetermined");
        return Verdict::AdmitUndetermined;
    };
    let now = Instant::now();
    let located = match kept(conn.id, now) {
        Some(located) => located,
        None => {
            let state = state.clone();
            let located = tokio::task::spawn_blocking(move || locate(&state, conn)).await.unwrap_or(Located::Undetermined);
            keep(conn.id, located.clone(), now);
            if located == Located::Undetermined {
                crate::backend::agent_resolve::record_uid_fallback("m4.token_origin_undetermined");
                tracing::warn!(peer = %conn.peer, "an agent's token came from a process that could not be determined; it was taken");
            }
            located
        }
    };
    let verdict = decide(uid, &located);
    if verdict == Verdict::Refuse {
        crate::backend::agent_resolve::record_uid_fallback("m4.token_origin_refused");
    }
    verdict
}

/// What a test makes the next lookup find: no process table, no tracker.
#[cfg(test)]
pub(crate) mod hook {
    use super::Located;
    use std::sync::Mutex;

    static NEXT: Mutex<Option<Located>> = Mutex::new(None);

    pub(crate) fn set(located: Located) {
        *NEXT.lock().unwrap_or_else(|e| e.into_inner()) = Some(located);
    }

    pub(super) fn take() -> Option<Located> {
        NEXT.lock().unwrap_or_else(|e| e.into_inner()).take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_is_honoured_from_inside_its_own_agents_tree_and_nowhere_else() {
        assert_eq!(decide("uid-a", &Located::Agent("uid-a".into())), Verdict::Honour);
        assert_eq!(decide("uid-a", &Located::Agent("uid-b".into())), Verdict::Refuse);
        assert_eq!(decide("uid-a", &Located::NoAgent), Verdict::Refuse);
    }

    #[test]
    fn a_process_that_could_not_be_determined_is_taken_and_counted_not_refused() {
        assert_eq!(decide("uid-a", &Located::Undetermined), Verdict::AdmitUndetermined);
    }

    #[test]
    fn what_was_found_is_kept_for_the_ttl_and_not_past_it() {
        let now = Instant::now();
        let mut table = Table::new();
        put_in(&mut table, 1, Located::Agent("uid-a".into()), now);
        assert_eq!(get_in(&table, 1, now + TTL - Duration::from_secs(1)), Some(Located::Agent("uid-a".into())));
        assert_eq!(get_in(&table, 1, now + TTL), None);
        assert_eq!(get_in(&table, 2, now), None, "another connection has its own answer");
    }

    #[test]
    fn the_connection_table_is_bounded() {
        let now = Instant::now();
        let mut table = Table::new();
        for id in 0..(MAX_KEPT as u64 + 50) {
            put_in(&mut table, id, Located::NoAgent, now);
        }
        assert!(table.len() <= MAX_KEPT, "{} connections kept", table.len());
    }
}

#[cfg(test)]
#[path = "tests/token_origin_tests.rs"]
mod route_tests;

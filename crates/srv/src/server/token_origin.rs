// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! An agent's token is honoured only from the process tree of the agent it was issued to. A request that carries a token is
//! tied to the process that holds the other end of its connection; the token is honoured only when that process is inside the
//! tree of the agent the token names. A process outside every agent's tree, or inside another agent's, is refused, and so is a
//! sender whose process cannot be identified. Every refusal of a token logs one line with the reason.
//!
//! A sender on this host that reached srv by an address other than IPv4 loopback (the host's own LAN address, `::1`) cannot be
//! placed in a tree, and is refused: the agent's own tools connect over IPv4 loopback.
//!
//! Where agent processes are tracked by their ancestry (macOS, and Linux without a delegated cgroup), a process whose parent has
//! exited and been replaced by init is no longer in the agent's tree and is refused: run the call from the agent's shell, or keep
//! the process's parent running.
//!
//! A sender whose process cannot be determined is counted (`m4.token_origin_undetermined`), once per connection. A request
//! with no token from such a sender is admitted ([`decide_untokened`]).
//!
//! The answer is kept per connection for [`TTL`], so a connection that keeps its socket open is looked up once.

use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, SocketAddr};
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
    /// A process on this host that reached srv by an address the process lookup does not cover.
    ThisHostUnplaced,
    /// Could not be said.
    Undetermined,
}

/// What is done with a request that carries the token of agent `uid`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Verdict {
    Honour,
    Refuse,
    /// The process could not be determined and the request carries no token: served, and counted.
    AdmitUndetermined,
}

/// The decision, from where the sender stands and whose token it carries.
pub(crate) fn decide(token_uid: &str, located: &Located) -> Verdict {
    match located {
        Located::Agent(uid) if uid == token_uid => Verdict::Honour,
        Located::Agent(_) | Located::NoAgent | Located::ThisHostUnplaced | Located::Undetermined => Verdict::Refuse,
    }
}

/// Why a token was refused, for its log line. `pid`: the process found at the other end, when there was one.
fn reason(located: &Located, pid: Option<u32>) -> &'static str {
    match located {
        Located::Agent(_) => "the sender is in another agent's process tree",
        Located::NoAgent => "the sender is in no agent's process tree",
        Located::ThisHostUnplaced => "the sender is on this computer, by an address the process lookup does not cover",
        Located::Undetermined if pid.is_some() => "the sender's process could not be placed in a tree",
        Located::Undetermined => "no process could be found for the sender",
    }
}

/// What a refused request is told.
pub(crate) const REFUSED_TEXT: &str = "this credential is honoured only from the agent's own process tree: this process could not be identified as part of it (it is outside it, or left it when its parent exited): run the call from the agent's shell, or keep the process's parent running";

struct Kept {
    at: Instant,
    located: Located,
    /// The process found at the other end, for the log line of a refusal.
    pid: Option<u32>,
    /// A refusal on this connection has been logged.
    warned: bool,
}

static KEPT: Mutex<Option<HashMap<u64, Kept>>> = Mutex::new(None);

type Table = HashMap<u64, Kept>;

/// What `table` holds for connection `id` less than [`TTL`] before `now`.
fn get_in(table: &Table, id: u64, now: Instant) -> Option<Located> {
    table.get(&id).filter(|k| now.duration_since(k.at) < TTL).map(|k| k.located.clone())
}

/// Keeps what was found for connection `id`. Full of fresh entries, each insert scans the table (at most [`MAX_KEPT`] entries)
/// while the caller holds the table's lock: a flood of new connections pays that scan per request, and no more.
fn put_in(table: &mut Table, id: u64, found: Found, now: Instant) {
    if table.len() >= MAX_KEPT {
        table.retain(|_, k| now.duration_since(k.at) < TTL);
    }
    if table.len() >= MAX_KEPT {
        if let Some(oldest) = table.iter().min_by_key(|(_, k)| k.at).map(|(id, _)| *id) {
            table.remove(&oldest);
        }
    }
    table.insert(id, Kept { at: now, located: found.located, pid: found.pid, warned: false });
}

/// Whether this is the first refusal on connection `id` (and so is logged), and the process found there. A connection no longer
/// kept counts as a first refusal.
fn first_refusal_in(table: &mut Table, id: u64) -> (bool, Option<u32>) {
    match table.get_mut(&id) {
        Some(k) => (!std::mem::replace(&mut k.warned, true), k.pid),
        None => (true, None),
    }
}

fn kept(id: u64, now: Instant) -> Option<Located> {
    let guard = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    get_in(guard.as_ref()?, id, now)
}

fn keep(id: u64, found: Found, now: Instant) {
    let mut guard = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    put_in(guard.get_or_insert_with(HashMap::new), id, found, now);
}

fn first_refusal(id: u64) -> (bool, Option<u32>) {
    let mut guard = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    first_refusal_in(guard.get_or_insert_with(HashMap::new), id)
}

/// What a lookup found: where the sender stands, and the process at the other end when there was one.
struct Found {
    located: Located,
    pid: Option<u32>,
}

impl Found {
    fn of(located: Located) -> Self {
        Found { located, pid: None }
    }
}

/// Whether a sender on `peer` is a process on this host that the process lookup does not cover: it did not connect from IPv4
/// loopback to IPv4 loopback, and its address is `::1` or the address of one of this host's own interfaces.
pub(crate) fn this_host_unplaced(peer: SocketAddr, server: SocketAddr, this_host: &HashSet<IpAddr>) -> bool {
    let (peer_ip, server_ip) = (peer.ip().to_canonical(), server.ip().to_canonical());
    let covered = peer_ip.is_ipv4() && peer_ip.is_loopback() && server_ip.is_ipv4() && server_ip.is_loopback();
    !covered && (peer_ip.is_loopback() || this_host.contains(&peer_ip))
}

/// Where the sender of a request on `conn` stands. Reads the process tables, so it runs off the async threads.
fn locate(state: &AppState, conn: Conn) -> Found {
    #[cfg(test)]
    if let Some(located) = hook::take() {
        return Found::of(located);
    }
    let Some(server) = conn.local else { return Found::of(Located::Undetermined) };
    let Some(pid) = super::peer_process::owner_of(conn.peer, server) else {
        let this_host = crate::backend::lan::listeners::cached_local_addresses();
        let located = if this_host_unplaced(conn.peer, server, &this_host) { Located::ThisHostUnplaced } else { Located::Undetermined };
        return Found::of(located);
    };
    Found { located: locate_process(state, pid), pid: Some(pid) }
}

/// Where process `pid` stands. Reads the process tables.
fn locate_process(state: &AppState, pid: u32) -> Located {
    let Some(registry) = crate::backend::process_tracker::registry::global() else { return Located::Undetermined };
    let Some(chain) = super::confirm_peer::ancestors_of(pid) else { return Located::Undetermined };
    // By how the process was started, never by its environment: a copy of an agent's environment is not its tree.
    match registry.agent_block_by_origin(&chain) {
        None => Located::NoAgent,
        Some(block) => match crate::backend::agent_resolve::uid_for_block(&state.mstore, &block) {
            Some(uid) => Located::Agent(uid),
            None => Located::Undetermined,
        },
    }
}

/// Who sent a request that did not come over HTTP: the process the system names at the other end of its pipe or socket.
#[derive(Debug, Clone)]
pub(crate) enum Sender {
    /// `None`: the system did not say.
    Process(Option<u32>),
    /// What a test says the lookup found.
    #[cfg(test)]
    Found(Located),
}

/// What to do with a token of `uid` that `sender` presents: the same decision as [`check`], for the local endpoint.
pub(crate) async fn check_sender(state: &AppState, sender: &Sender, uid: &str) -> Verdict {
    let (located, pid) = match sender {
        Sender::Process(None) => (Located::Undetermined, None),
        Sender::Process(Some(pid)) => {
            let (state, pid) = (state.clone(), *pid);
            let located = tokio::task::spawn_blocking(move || locate_process(&state, pid)).await.unwrap_or(Located::Undetermined);
            (located, Some(pid))
        }
        #[cfg(test)]
        Sender::Found(located) => (located.clone(), None),
    };
    let verdict = decide(uid, &located);
    if located == Located::Undetermined {
        crate::backend::agent_resolve::record_uid_fallback("m4.token_origin_undetermined");
    }
    if verdict == Verdict::Refuse {
        crate::backend::agent_resolve::record_uid_fallback("m4.token_origin_refused");
        tracing::warn!(token_uid = uid, peer_pid = ?pid, found = ?located, reason = reason(&located, pid), "jekt endpoint: an agent's token was refused: its sender could not be identified as that agent's");
    }
    verdict
}

/// Where the sender of a request on `conn` (`None`: the connection's own address is not known) stands, from what is kept for the
/// connection or a new lookup.
async fn located_of(state: &AppState, conn: Option<Conn>) -> (Located, Option<Conn>) {
    let Some(conn) = conn else {
        crate::backend::agent_resolve::record_uid_fallback("m4.token_origin_undetermined");
        return (Located::Undetermined, None);
    };
    let now = Instant::now();
    let located = match kept(conn.id, now) {
        Some(located) => located,
        None => {
            let state = state.clone();
            let found = tokio::task::spawn_blocking(move || locate(&state, conn)).await.unwrap_or(Found::of(Located::Undetermined));
            let located = found.located.clone();
            keep(conn.id, found, now);
            if located == Located::Undetermined {
                crate::backend::agent_resolve::record_uid_fallback("m4.token_origin_undetermined");
                tracing::warn!(peer = %conn.peer, "the process at the other end of a connection could not be determined");
            }
            located
        }
    };
    (located, Some(conn))
}

/// What to do with a request on `conn` (`None`: the connection's own address is not known) that carries the token of `uid`.
pub(crate) async fn check(state: &AppState, conn: Option<Conn>, uid: &str) -> Verdict {
    // Both of srv's listeners record each connection. A test's router does not, and has no sender to ask about.
    if cfg!(test) && conn.is_none() {
        return Verdict::AdmitUndetermined;
    }
    let (located, conn) = located_of(state, conn).await;
    let verdict = decide(uid, &located);
    if verdict == Verdict::Refuse {
        crate::backend::agent_resolve::record_uid_fallback("m4.token_origin_refused");
        // Every refusal is logged; the program's name is looked up for a connection's first one.
        let (first, pid) = conn.map_or((true, None), |conn| first_refusal(conn.id));
        log_refusal(Some(uid), conn.map(|c| c.peer), pid, &located, first).await;
    }
    verdict
}

/// What is done with a request that carries no token, on a route that acts for an agent or for the person: it is refused when it
/// comes from inside an agent's tree, or from this host by an address the lookup does not cover (an agent could use one to hide
/// where it stands), and served from anywhere else. A sender that cannot be determined is admitted and counted.
pub(crate) fn decide_untokened(located: &Located) -> Verdict {
    match located {
        Located::Agent(_) | Located::ThisHostUnplaced => Verdict::Refuse,
        Located::NoAgent => Verdict::Honour,
        Located::Undetermined => Verdict::AdmitUndetermined,
    }
}

/// What to do with a request on `conn` that carries no token and acts for an agent or for the person.
pub(crate) async fn check_untokened(state: &AppState, conn: Option<Conn>) -> Verdict {
    let (located, conn) = located_of(state, conn).await;
    let verdict = decide_untokened(&located);
    if let (Verdict::Refuse, Some(conn)) = (verdict, conn) {
        crate::backend::agent_resolve::record_uid_fallback("m4.untokened_agent_refused");
        let (first, pid) = first_refusal(conn.id);
        if first {
            log_refusal(None, Some(conn.peer), pid, &located, true).await;
        }
    }
    verdict
}

/// One warning for a refusal: whose token it carried (`None`: none), who sent it and why, never the token. `name_it`:
/// also look up the sender's program name.
async fn log_refusal(uid: Option<&str>, peer: Option<SocketAddr>, pid: Option<u32>, located: &Located, name_it: bool) {
    let image = match pid.filter(|_| name_it) {
        Some(pid) => tokio::task::spawn_blocking(move || {
            agentmux_procstats::snapshot().ok().and_then(|all| all.into_iter().find(|p| p.pid == pid)).map(|p| p.name)
        })
        .await
        .ok()
        .flatten(),
        None => None,
    };
    let image = image.as_deref().unwrap_or("unknown");
    match uid {
        Some(uid) => tracing::warn!(
            token_uid = uid,
            ?peer,
            peer_pid = ?pid,
            peer_image = image,
            found = ?located,
            reason = reason(located, pid),
            "an agent's token was refused: its sender could not be identified as that agent's"
        ),
        None => tracing::warn!(
            ?peer,
            peer_pid = ?pid,
            peer_image = image,
            found = ?located,
            "a request with no token was refused: it acts for an agent and came from inside an agent's process tree"
        ),
    }
}

/// What a test makes the next lookup find: no process table, no tracker.
#[cfg(test)]
pub(crate) mod hook {
    use super::Located;
    use std::sync::Mutex;

    static NEXT: Mutex<Option<Located>> = Mutex::new(None);

    /// The lookup's answer is one process-wide slot, so the tests that set it take turns.
    pub(crate) static TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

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
        assert_eq!(decide("uid-a", &Located::ThisHostUnplaced), Verdict::Refuse);
    }

    #[test]
    fn a_sender_on_this_host_that_came_by_another_address_is_told_from_another_host() {
        let this_host: HashSet<IpAddr> = ["203.0.113.20".parse().unwrap(), "2001:db8::20".parse().unwrap()].into();
        let at = |s: &str| -> SocketAddr { s.parse().unwrap() };
        // IPv4 loopback to IPv4 loopback is what the process lookup covers.
        assert!(!this_host_unplaced(at("127.0.0.1:5000"), at("127.0.0.1:9000"), &this_host));
        // The host's own LAN address, `::1`, and an IPv4 address mapped into IPv6 are this host's, and are not covered.
        assert!(this_host_unplaced(at("203.0.113.20:5000"), at("203.0.113.20:9000"), &this_host));
        assert!(this_host_unplaced(at("[2001:db8::20]:5000"), at("[2001:db8::20]:9000"), &this_host));
        assert!(this_host_unplaced(at("[::1]:5000"), at("[::1]:9000"), &this_host));
        assert!(this_host_unplaced(at("[::ffff:203.0.113.20]:5000"), at("203.0.113.20:9000"), &this_host));
        // Another host (a LAN peer, a virtual-machine guest) is not this host's.
        assert!(!this_host_unplaced(at("203.0.113.77:5000"), at("203.0.113.20:9000"), &this_host));
        assert!(!this_host_unplaced(at("198.51.100.2:5000"), at("198.51.100.1:9000"), &this_host));
    }

    #[test]
    fn a_connections_first_refusal_is_told_from_its_later_ones() {
        let now = Instant::now();
        let mut table = Table::new();
        put_in(&mut table, 5, Found { located: Located::NoAgent, pid: Some(4242) }, now);
        assert_eq!(first_refusal_in(&mut table, 5), (true, Some(4242)));
        assert_eq!(first_refusal_in(&mut table, 5), (false, Some(4242)));
        assert_eq!(first_refusal_in(&mut table, 6).0, true, "a connection no longer kept counts as new");
    }

    #[test]
    fn a_sender_that_could_not_be_identified_is_refused_a_token_and_served_without_one() {
        assert_eq!(decide("uid-a", &Located::Undetermined), Verdict::Refuse);
        assert_eq!(decide_untokened(&Located::Undetermined), Verdict::AdmitUndetermined);
    }

    #[test]
    fn a_refusal_says_whether_a_process_was_found() {
        assert_ne!(reason(&Located::Undetermined, None), reason(&Located::Undetermined, Some(7)));
    }

    #[test]
    fn what_was_found_is_kept_for_the_ttl_and_not_past_it() {
        let now = Instant::now();
        let mut table = Table::new();
        put_in(&mut table, 1, Found::of(Located::Agent("uid-a".into())), now);
        assert_eq!(get_in(&table, 1, now + TTL - Duration::from_secs(1)), Some(Located::Agent("uid-a".into())));
        assert_eq!(get_in(&table, 1, now + TTL), None);
        assert_eq!(get_in(&table, 2, now), None, "another connection has its own answer");
    }

    #[test]
    fn the_connection_table_is_bounded() {
        let now = Instant::now();
        let mut table = Table::new();
        for id in 0..(MAX_KEPT as u64 + 50) {
            put_in(&mut table, id, Found::of(Located::NoAgent), now);
        }
        assert!(table.len() <= MAX_KEPT, "{} connections kept", table.len());
    }
}

#[cfg(test)]
#[path = "tests/token_origin_tests.rs"]
mod route_tests;

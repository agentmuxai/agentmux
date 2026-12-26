// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Who each route of the main router is for. These tests read the server's own route table, so they live in the
//! server layer; the exceptions and their other tests stay in `backend/route_audience.rs`.

use std::collections::BTreeSet;

use crate::backend::audience::Audience;
use crate::backend::route_audience::{self, Match, EXCEPTIONS};
use crate::server::route_table::serves;

/// The path of every route the main router serves, as declared.
fn served_paths() -> Vec<&'static str> {
    crate::server::route_table::declared().map(|route| route.path).collect()
}

/// Who `path` is for, as the container listener asks.
fn audience_of(path: &str) -> Option<Audience> {
    route_audience::audience_of(path, serves)
}

/// What a container agent that calls `path` is told, `None` when it is let in.
fn refusal(path: &str) -> Option<&'static str> {
    route_audience::refusal(path, serves)
}

/// A route as a request would carry it: `:name` and `*name` filled in.
fn sample(route: &str) -> String {
    route.split('/').map(|s| if s.starts_with(':') || s.starts_with('*') { "x" } else { s }).collect::<Vec<_>>().join("/")
}

/// Routes srv serves that `routes.rs` does not register itself: the viewer, the peers' stop, the
/// discovery file, the WebSocket, srv's own signing.
const ELSEWHERE: [&str; 5] = ["/agentmux/jobs/stop-run", "/.well-known/", "/agentmux/viewer/", "/ws", "/agentmux/agents/self/keys"];

/// An entry that names a route srv does not have is a typo, or stale.
#[test]
fn every_entry_names_a_route_srv_serves() {
    let registered = served_paths();
    for (m, _) in EXCEPTIONS {
        let named = match m {
            Match::Exact(p) | Match::Prefix(p) => {
                registered.iter().any(|r| r.starts_with(p)) || ELSEWHERE.contains(p)
            }
            Match::Route(p) => registered.iter().any(|r| r == p),
        };
        assert!(named, "{m:?} is not a route srv serves");
    }
}

/// The operator's rule: the tools a native agent has are open to a container agent.
#[test]
fn what_a_native_agent_can_do_beyond_the_host_is_open() {
    for open in [
        "/api/v1/work-facts/who",
        "/api/v1/coord/posts",
        "/api/v1/vault",
        "/api/v1/vault/archive",
        "/api/v1/vault/check",
        "/api/v1/vault/generate",
        "/api/v1/vault/history",
        "/api/v1/vault/import",
        "/api/v1/vault/import_batch",
        "/api/v1/vault/merge",
        "/api/v1/vault/share",
        "/api/v1/vault/show",
        "/api/v1/vault/update",
        "/api/v1/vault/verify",
        "/api/v1/vault/health",
        "/api/v1/vault/request",
        "/api/v1/ui/browser/open",
        "/api/v1/ui/browser/snapshot",
        "/api/v1/ui/browser/find",
        "/api/v1/ui/browser/locate",
        "/api/v1/ui/browser/act",
        "/api/v1/ui/browser/navigate",
        "/api/v1/ui/browser/eval",
        "/api/v1/ui/browser/vault_fill",
        "/api/v1/ui/browser/signin",
        "/api/v1/ui/browser/generate_password",
        "/api/v1/ui/screenshot",
        "/api/v1/ui/record",
        "/api/v1/ui/query",
        "/api/v1/ui/click",
        "/api/v1/ui/shortcuts/list",
        "/api/v1/agent/dev_server/register",
        "/api/v1/widgets/install",
        "/agentmux/work",
        "/agentmux/cron",
        "/agentmux/reactive/inject",
        "/api/v1/agent/memory/write",
        "/api/v1/agent/spawn",
        "/api/v1/agent/create",
        "/api/v1/agent/open",
        "/api/v1/agent/tool-chunk",
        "/api/v1/agent/compaction-started",
        "/health",
        "/",
    ] {
        assert_eq!(refusal(open), None, "{open} should be open to containers");
    }
}

/// A container agent is told why it cannot open a streamed pane and what to use instead.
#[test]
fn a_container_agent_is_refused_the_streamed_browser_in_words() {
    let why = refusal("/agentmux/streamed-browser").expect("refused");
    assert!(why.contains("server's own network reach"), "{why}");
    assert!(why.contains("Use your own Browser tool"), "{why}");
}

/// The map's read of the person's other computers is the windows' own; an agent, in a container or not, is told what to use.
#[test]
fn an_agent_is_refused_the_maps_read_of_other_computers_in_words() {
    let why = refusal("/api/v1/peer-tasks").expect("refused");
    assert!(why.contains("Tasks list and host"), "{why}");
    assert_eq!(route_audience::host_grant_refusal("/api/v1/peer-tasks", serves), Some(why));
}

const AUDIENCE_SNAPSHOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/src/server/tests/route_audience.snapshot.txt");
const UPDATE_AUDIENCE_SNAPSHOT: &str = "UPDATE_ROUTE_AUDIENCE_SNAPSHOT";

/// Paths that are not routes of the main router, or sit beside one: what answers them must not move either.
const PROBES: [&str; 25] = [
    "/.well-known/agentmux",
    "/agentmux/agents/self/keys",
    "/agentmux/not-a-route-yet",
    "/agentmux/viewer/agents",
    "/agentmux/viewer/agents/x/feed",
    "/agentmux/viewer/hello",
    "/agentmux/viewer/pair",
    "/agentmux/work/",
    "/agentmux/work/x/more",
    "/api/v1/agent/desktops",
    "/api/v1/hostile",
    "/api/v1/not-a-route-yet",
    "/api/v1/shells",
    "/api/v1/vault/",
    "/api/v1/vault/more",
    "/assets/index-abc.js",
    "/auth/enter",
    "/auth/enter.js",
    "/auth/hello",
    "/auth/sessions",
    "/docsite/",
    "/favicon.ico",
    "/index.html",
    "/nope",
    "/ws",
];

/// One line per path: the path, who it is for, and what a container agent that calls it is told.
/// The paths are every route the main router serves (`:name` and `*name` filled in), every path and prefix
/// an exception names, and [`PROBES`].
fn rendered_audiences() -> String {
    let mut out = String::new();
    for path in snapshot_paths() {
        let audience = match audience_of(&path) {
            Some(Audience::Everyone) => "everyone".to_string(),
            Some(a @ Audience::NativeOnly(..)) => format!("native only ({})", a.cap_name()),
            Some(Audience::AppOnly(_)) => "app only".to_string(),
            Some(Audience::ContainerOnly) => "container only".to_string(),
            None => "no entry".to_string(),
        };
        let answer = refusal(&path).map_or("open".to_string(), |why| format!("refused: {why}"));
        out.push_str(&format!("{path}\t{audience}\t{answer}\n"));
    }
    out
}

/// One line per path: the path and what a host agent's grant that calls it is told. `/ws` shows open here because `admit_host_agent` refuses it before this list is asked.
fn rendered_host_grant() -> String {
    snapshot_paths()
        .iter()
        .map(|path| {
            let answer = route_audience::host_grant_refusal(path, serves).map_or("open".to_string(), |why| format!("refused: {why}"));
            format!("{path}\t{answer}\n")
        })
        .collect()
}

/// Every route the main router serves (`:name` and `*name` filled in), every path and prefix an exception names, and [`PROBES`].
fn snapshot_paths() -> BTreeSet<String> {
    let mut paths: BTreeSet<String> = served_paths().into_iter().map(sample).collect();
    for (m, _) in EXCEPTIONS {
        match m {
            Match::Exact(p) => paths.extend([p.to_string()]),
            Match::Prefix(p) => paths.extend([p.to_string(), format!("{p}more")]),
            Match::Route(p) => paths.extend([sample(p)]),
        }
    }
    paths.extend(PROBES.iter().map(|p| p.to_string()));
    paths
}

/// Who may call a route is decided once and is never a side effect: moving where a route's
/// audience is written must leave this file as it is, and a change that means to open or close a
/// route, or adds a route, rewrites the file in the same commit, where the diff shows who the
/// route is for.
#[test]
fn every_route_answers_a_container_agent_as_the_snapshot_says() {
    let now = rendered_audiences();
    if std::env::var_os(UPDATE_AUDIENCE_SNAPSHOT).is_some() {
        std::fs::write(AUDIENCE_SNAPSHOT, &now).expect("write the snapshot");
        return;
    }
    let was = std::fs::read_to_string(AUDIENCE_SNAPSHOT).expect("read the snapshot").replace("\r\n", "\n");
    let (a, b): (Vec<&str>, Vec<&str>) = (was.lines().collect(), now.lines().collect());
    let first = (0..a.len().max(b.len())).find(|&i| a.get(i) != b.get(i));
    assert!(
        first.is_none(),
        "who may call the routes differs from {AUDIENCE_SNAPSHOT}, first at line {}\n  snapshot: {}\n  code:     {}\nIf the change is meant, rewrite the snapshot and commit it:\n  {UPDATE_AUDIENCE_SNAPSHOT}=1 cargo test -p agentmux-srv every_route_answers_a_container_agent_as_the_snapshot_says",
        first.unwrap_or(0) + 1,
        first.and_then(|i| a.get(i)).unwrap_or(&"<end>"),
        first.and_then(|i| b.get(i)).unwrap_or(&"<end>"),
    );
}

const HOST_GRANT_SNAPSHOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/src/server/tests/route_audience_host_grant.snapshot.txt");

/// What a host agent's grant is refused is decided once too: a route it may not call, or a new route, shows in this file's diff.
#[test]
fn every_route_answers_a_host_agents_grant_as_the_snapshot_says() {
    let now = rendered_host_grant();
    if std::env::var_os(UPDATE_AUDIENCE_SNAPSHOT).is_some() {
        std::fs::write(HOST_GRANT_SNAPSHOT, &now).expect("write the snapshot");
        return;
    }
    let was = std::fs::read_to_string(HOST_GRANT_SNAPSHOT).expect("read the snapshot").replace("\r\n", "\n");
    let (a, b): (Vec<&str>, Vec<&str>) = (was.lines().collect(), now.lines().collect());
    let first = (0..a.len().max(b.len())).find(|&i| a.get(i) != b.get(i));
    assert!(
        first.is_none(),
        "what a host agent's grant may call differs from {HOST_GRANT_SNAPSHOT}, first at line {}\n  snapshot: {}\n  code:     {}\nIf the change is meant, rewrite the snapshot and commit it:\n  {UPDATE_AUDIENCE_SNAPSHOT}=1 cargo test -p agentmux-srv every_route_answers_a_host_agents_grant_as_the_snapshot_says",
        first.unwrap_or(0) + 1,
        first.and_then(|i| a.get(i)).unwrap_or(&"<end>"),
        first.and_then(|i| b.get(i)).unwrap_or(&"<end>"),
    );
}

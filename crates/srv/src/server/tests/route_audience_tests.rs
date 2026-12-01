// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The route audience table against the routes the main router serves. These tests read the server's own route
//! table, so they live in the server layer; the audiences and their other tests stay in `backend/route_audience.rs`.

use std::collections::BTreeSet;

use crate::backend::audience::Audience;
use crate::backend::route_audience::*;

/// The path of every route the main router serves, as declared.
fn served_paths() -> Vec<&'static str> {
    crate::server::route_table::declared().map(|route| route.path).collect()
}

/// A route as a request would carry it: `:name` and `*name` filled in.
fn sample(route: &str) -> String {
    route.split('/').map(|s| if s.starts_with(':') || s.starts_with('*') { "x" } else { s }).collect::<Vec<_>>().join("/")
}

/// Routes srv serves that `routes.rs` does not register itself: the viewer, the peers' stop, the
/// discovery file, the WebSocket, srv's own signing.
const ELSEWHERE: [&str; 5] = ["/agentmux/jobs/stop-run", "/.well-known/", "/agentmux/viewer/", "/ws", "/agentmux/agents/self/keys"];

#[test]
fn every_registered_route_has_an_audience() {
    let routes = served_paths();
    assert!(routes.len() > 200, "the table has {} routes", routes.len());
    let unclaimed: Vec<_> = routes.iter().filter(|p| audience_of(&sample(p)).is_none()).collect();
    assert!(unclaimed.is_empty(), "routes with no audience in backend/route_audience.rs (add an entry; Everyone is the normal answer): {unclaimed:?}");
}

/// An entry that names a route srv does not have is a typo, or stale.
#[test]
fn every_entry_names_a_route_srv_serves() {
    let registered = served_paths();
    for (m, _) in ROUTES {
        let named = match m {
            Match::Exact(p) | Match::Prefix(p) => {
                registered.iter().any(|r| r.starts_with(p)) || ELSEWHERE.contains(p)
            }
            Match::Route(p) => registered.iter().any(|r| r == p),
        };
        assert!(named, "{m:?} is not a route srv serves");
    }
}

/// The refusals before this change, entry for entry. The audiences must produce exactly this set
/// and these messages: moving a route in either direction is a separate, reviewed change.
fn todays_refused() -> Vec<(Match, &'static str)> {
    vec![
        (Match::Prefix("/api/v1/shell/"), HOST_COMMANDS),
        (Match::Prefix("/api/v1/ptyshell/"), HOST_COMMANDS),
        (Match::Prefix("/api/v1/conn/"), HOST_COMMANDS),
        (Match::Exact("/api/v1/askpass"), HOST_COMMANDS),
        (Match::Prefix("/api/v1/agent/desktop/"), DESKTOP),
        (Match::Prefix("/api/v1/host/"), APP_ONLY),
        (Match::Prefix("/agentmux/reactive/poller/"), APP_ONLY),
        (Match::Exact("/agentmux/reactive/unregister"), APP_ONLY),
        (Match::Exact("/agentmux/reactive/ensure-signing-key"), APP_ONLY),
        (Match::Exact("/agentmux/reactive/agents"), APP_ONLY),
        (Match::Exact("/agentmux/reactive/audit"), APP_ONLY),
        (Match::Exact("/agentmux/audit/own"), APP_ONLY),
        (Match::Exact("/agentmux/agent/holding"), APP_ONLY),
        (Match::Exact("/agentmux/diag/sagas"), APP_ONLY),
        (Match::Prefix("/api/messaging/"), APP_ONLY),
        (Match::Exact("/api/post-chat-message"), APP_ONLY),
        (Match::Prefix("/webhook/"), APP_ONLY),
        (Match::Exact("/agentmux/service"), GATEWAY),
        (Match::Exact("/ws"), GATEWAY),
        (Match::Exact("/agentmux/streamed-browser"), STREAMED_BROWSER),
        (Match::Exact("/agentmux/wps/publish"), GATEWAY),
        (Match::Exact("/agentmux/stream-local-file"), HOST_FILES),
        (Match::Exact("/agentmux/file"), HOST_FILES),
        (Match::Exact("/agentmux/file-icon"), HOST_FILES),
        (Match::Exact("/api/v1/agent/globalmemory/write"), GLOBAL_MEMORY),
        (Match::Exact("/api/v1/agent/globalmemory/remove"), GLOBAL_MEMORY),
        (Match::Exact("/api/v1/agent/globalmemory/revert"), GLOBAL_MEMORY),
        (Match::Exact("/api/v1/agent/globalmemory/reach"), GLOBAL_MEMORY),
        (Match::Exact("/api/v1/agent/self/upgrade"), UPGRADE),
        (Match::Exact("/agentmux/agents/self/keys"), "srv signs for a container agent, which holds no key to fetch."),
        (Match::Exact("/api/v1/agent/self/mcp-beat"), "health beats belong to persistent controllers; a container's turns are per-exec."),
        (Match::Exact("/agentmux/reactive/register"), SRV_DOES_IT),
        (Match::Exact("/agentmux/jobs/stop-run"), INSTANCE_ONLY),
        (Match::Route("/agentmux/hook/:job"), LOCAL_SCRIPTS),
        (Match::Prefix("/agentmux/viewer/"), INSTANCE_ONLY),
        (Match::Prefix("/.well-known/"), INSTANCE_ONLY),
    ]
}

fn todays_refusal(path: &str) -> Option<&'static str> {
    todays_refused().into_iter().find(|(m, _)| m.matches(path)).map(|(_, why)| why)
}

#[test]
fn the_refused_set_is_the_one_before_audiences() {
    // Every route srv registers, and the paths the refusals name, answer as they did.
    let mut paths: Vec<String> = served_paths().into_iter().map(sample).collect();
    for (m, _) in todays_refused() {
        match m {
            Match::Exact(p) => paths.push(p.to_string()),
            Match::Prefix(p) => {
                paths.push(p.to_string());
                paths.push(format!("{p}more"));
            }
            Match::Route(_) => {}
        }
    }
    for path in paths {
        assert_eq!(refusal(&path), todays_refusal(&path), "{path}");
    }
    // Entry for entry: the same number of refusals, none added, none dropped.
    let refused_now = ROUTES.iter().filter(|(_, a)| !matches!(a, Audience::Everyone)).count();
    assert_eq!(refused_now, todays_refused().len());
}

/// A container agent is told why it cannot open a streamed pane and what to use instead.
#[test]
fn a_container_agent_is_refused_the_streamed_browser_in_words() {
    let why = refusal("/agentmux/streamed-browser").expect("refused");
    assert!(why.contains("server's own network reach"), "{why}");
    assert!(why.contains("Use your own Browser tool"), "{why}");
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
/// a refusal names, and [`PROBES`].
fn rendered_audiences() -> String {
    let mut paths: BTreeSet<String> = served_paths().into_iter().map(sample).collect();
    for (m, _) in todays_refused() {
        match m {
            Match::Exact(p) => paths.extend([p.to_string()]),
            Match::Prefix(p) => paths.extend([p.to_string(), format!("{p}more")]),
            Match::Route(p) => paths.extend([sample(p)]),
        }
    }
    paths.extend(PROBES.iter().map(|p| p.to_string()));
    let mut out = String::new();
    for path in paths {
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

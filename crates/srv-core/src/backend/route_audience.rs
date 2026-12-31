// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Which of srv's routes a container agent may call: a route srv serves is for everyone unless an
//! entry here says otherwise, and a path that is neither served nor named here is refused.
//!
//! The rule (operator, 2026-10-28): a sandbox agent can do everything a native agent can do except
//! directly update and run files on the machine. [`Audience::Everyone`] is the normal answer, so
//! it is not written down: declaring a route (srv's `server/route_table.rs`) is what makes it
//! everyone's. [`EXCEPTIONS`] is the whole boundary: a `NativeOnly` entry names the host capability
//! (`host_exec`, `host_write` or `host_read`) that is the reason and tells the caller what to do
//! instead; an `AppOnly` entry is the app's own plumbing. `docs/specs/container-agent-runtime.md`
//! has the table of what is refused and why.
//!
//! Who each route is for is pinned, one line per route, in srv's
//! `server/tests/route_audience.snapshot.txt`: a new route adds a line there that says `everyone`
//! unless an entry here names it, so a route cannot be added without its audience being read. A
//! path under srv's route namespaces that is neither served nor named, such as a route registered
//! some way the table does not know, is refused with a message that says so; the container
//! listener logs the path. Matched on the raw path, exactly as the router matches it.

use super::audience::{Audience, HostCap, RuntimeCaps};

/// Run a command on the host, in any form.
pub const HOST_COMMANDS: &str = "container agents can't run commands on the host. Run it in your own shell in the container, \
                             or ask a native agent or your leader.";
/// The app's own plumbing: approvals and state the user's windows report.
pub const APP_ONLY: &str = "this route is for the AgentMux app itself, not for agents.";
/// The tasks of the agents on the person's other computers, as the Atlas map draws them.
pub const PEER_TASKS: &str = "this is for the app's own windows, not for agents. An agent reads another computer's board with Tasks list and host.";
/// Driving the operating system.
pub const DESKTOP: &str = "desktop control can launch programs on the host, so container agents can't use it. \
                       Ask a native agent or your leader.";
/// Generic gateways that reach everything else.
pub const GATEWAY: &str = "this is a generic gateway to the host that container agents can't use. Use the specific tool for what you need.";
/// A streamed Browser pane runs its page in the server's own network position.
pub const STREAMED_BROWSER: &str = "a streamed page runs with the server's own network reach, which an agent does not have. Use your own Browser tool.";
/// Reading host files for the windows.
pub const HOST_FILES: &str = "this reads files on the host for the app's windows. A container agent reads its own files in /workspace directly; \
                          to show one in a pane, open it with the editor.";
/// Reading the other agent tools' histories on this computer.
pub const HOST_HISTORY: &str = "this reads the histories of the other agent tools on the host, which a container agent cannot read. \
                             Use the MoveIn tool, whose actions the host carries out, ask a native agent or your leader, or open the Move in pane on the host.";
/// Replacing the app.
pub const UPGRADE: &str = "upgrading AgentMux replaces the app on the host, so container agents can't. Ask a native agent or your leader.";
/// Global Memory is composed into every native agent's context at launch.
pub const GLOBAL_MEMORY: &str = "Global Memory is read by every native agent at launch, so a container agent can read it but not change it. \
                             Ask a native agent or your leader to write it.";
/// Srv does this for a container agent.
pub const SRV_DOES_IT: &str = "srv does this for container agents itself.";
/// Peer-to-peer routes between AgentMux instances.
pub const INSTANCE_ONLY: &str = "this route is for other AgentMux instances, not for agents.";
/// The local hook an event job offers to scripts on this computer.
pub const LOCAL_SCRIPTS: &str = "this is the hook a job offers to scripts on this computer, with its own secret; an agent starts a job with Run now.";
/// The generic gateway that writes any object, as a host agent's grant meets it.
pub const HOST_GATEWAY: &str = "this is the generic gateway that writes any object, so a host agent's credential is not accepted on it. Use the specific tool for what you need.";
/// What a path with no entry is told.
pub const UNCLASSIFIED: &str = "this route has not been classified for container agents yet. Ask your leader to have its audience set.";

/// How an entry matches a path.
#[derive(Debug, Clone, Copy)]
pub enum Match {
    Exact(&'static str),
    Prefix(&'static str),
    /// A route as the router takes it: `:name` stands for one segment, `*name` for the rest.
    Route(&'static str),
}

impl Match {
    pub fn matches(&self, path: &str) -> bool {
        match *self {
            Match::Exact(p) => path == p,
            Match::Prefix(p) => path.starts_with(p),
            Match::Route(pattern) => route_matches(pattern, path),
        }
    }
}

fn route_matches(pattern: &str, path: &str) -> bool {
    let mut pat = pattern.split('/');
    let mut got = path.split('/');
    loop {
        match (pat.next(), got.next()) {
            (None, None) => return true,
            (Some(p), Some(g)) if p.starts_with('*') => return !g.is_empty(),
            (Some(p), Some(g)) if p.starts_with(':') => {
                if g.is_empty() {
                    return false;
                }
            }
            (Some(p), Some(g)) if p == g => {}
            _ => return false,
        }
    }
}

/// The routes that are not for everyone, first match wins. Every other route srv serves is for
/// everyone.
pub const EXCEPTIONS: &[(Match, Audience)] = &[
    // Commands on the host
    (Match::Prefix("/api/v1/shell/"), Audience::NativeOnly(HostCap::Exec, HOST_COMMANDS)),
    (Match::Prefix("/api/v1/ptyshell/"), Audience::NativeOnly(HostCap::Exec, HOST_COMMANDS)),
    (Match::Prefix("/api/v1/conn/"), Audience::NativeOnly(HostCap::Exec, HOST_COMMANDS)),
    (Match::Exact("/api/v1/askpass"), Audience::NativeOnly(HostCap::Exec, HOST_COMMANDS)),
    // Driving the OS
    (Match::Prefix("/api/v1/agent/desktop/"), Audience::NativeOnly(HostCap::Exec, DESKTOP)),
    // The other agent tools' histories on this computer
    (Match::Prefix("/api/v1/move-in/"), Audience::NativeOnly(HostCap::Read, HOST_HISTORY)),
    // The app's own plumbing
    (Match::Prefix("/api/v1/host/"), Audience::AppOnly(APP_ONLY)),
    (Match::Prefix("/api/v1/person/"), Audience::AppOnly(APP_ONLY)),
    // The app's and the relay's own controls: no agent tool calls them and the handlers don't check who asks
    (Match::Prefix("/agentmux/reactive/poller/"), Audience::AppOnly(APP_ONLY)),
    (Match::Exact("/agentmux/reactive/unregister"), Audience::AppOnly(APP_ONLY)),
    (Match::Exact("/agentmux/reactive/ensure-signing-key"), Audience::AppOnly(APP_ONLY)),
    (Match::Exact("/agentmux/reactive/agents"), Audience::AppOnly(APP_ONLY)),
    (Match::Exact("/agentmux/reactive/audit"), Audience::AppOnly(APP_ONLY)),
    (Match::Exact("/agentmux/audit/own"), Audience::AppOnly(APP_ONLY)),
    // The status-bar chip of an attach (Debug tool): the window reads it and presses Stop; an agent has `Debug status` and `detach`.
    (Match::Exact("/api/v1/debug-attach/state"), Audience::AppOnly(APP_ONLY)),
    (Match::Exact("/api/v1/debug-attach/stop"), Audience::AppOnly(APP_ONLY)),
    // The Atlas map's read of the person's other computers, asked in the name of one of this computer's agents
    (Match::Exact("/api/v1/peer-tasks"), Audience::AppOnly(PEER_TASKS)),
    (Match::Exact("/agentmux/service/notice"), Audience::AppOnly(APP_ONLY)),
    // A widget's call from its pane host, with the widget's session: only the window opens one
    (Match::Exact("/agentmux/widget/call"), Audience::AppOnly(APP_ONLY)),
    (Match::Exact("/agentmux/agent/holding"), Audience::AppOnly(APP_ONLY)),
    (Match::Exact("/agentmux/diag/sagas"), Audience::AppOnly(APP_ONLY)),
    (Match::Prefix("/api/messaging/"), Audience::AppOnly(APP_ONLY)),
    (Match::Exact("/api/post-chat-message"), Audience::AppOnly(APP_ONLY)),
    (Match::Prefix("/webhook/"), Audience::AppOnly(APP_ONLY)),
    // The web UI's streamed Browser pane (404 unless the headless server switched it on): its page reaches whatever the
    // server reaches, so it is the signed-in person's, never a container agent's
    (Match::Exact("/agentmux/streamed-browser"), Audience::AppOnly(STREAMED_BROWSER)),
    // Generic gateways
    (Match::Exact("/agentmux/service"), Audience::NativeOnly(HostCap::Exec, GATEWAY)),
    (Match::Exact("/ws"), Audience::NativeOnly(HostCap::Exec, GATEWAY)),
    (Match::Exact("/agentmux/wps/publish"), Audience::NativeOnly(HostCap::Exec, GATEWAY)),
    // Host files: the windows read them to draw panes; a container agent reads its own in /workspace
    (Match::Exact("/agentmux/stream-local-file"), Audience::NativeOnly(HostCap::Read, HOST_FILES)),
    (Match::Exact("/agentmux/file"), Audience::NativeOnly(HostCap::Read, HOST_FILES)),
    (Match::Exact("/agentmux/file-icon"), Audience::NativeOnly(HostCap::Read, HOST_FILES)),
    // What every native agent reads at launch
    (Match::Exact("/api/v1/agent/globalmemory/write"), Audience::NativeOnly(HostCap::Write, GLOBAL_MEMORY)),
    (Match::Exact("/api/v1/agent/globalmemory/remove"), Audience::NativeOnly(HostCap::Write, GLOBAL_MEMORY)),
    (Match::Exact("/api/v1/agent/globalmemory/revert"), Audience::NativeOnly(HostCap::Write, GLOBAL_MEMORY)),
    (Match::Exact("/api/v1/agent/globalmemory/reach"), Audience::NativeOnly(HostCap::Write, GLOBAL_MEMORY)),
    // Replacing the app
    (Match::Exact("/api/v1/agent/self/upgrade"), Audience::NativeOnly(HostCap::Write, UPGRADE)),
    // Srv's own work for a container agent
    (Match::Exact("/agentmux/agents/self/keys"), Audience::AppOnly("srv signs for a container agent, which holds no key to fetch.")),
    (Match::Exact("/api/v1/agent/self/mcp-beat"), Audience::AppOnly("health beats belong to persistent controllers; a container's turns are per-exec.")),
    (Match::Exact("/agentmux/reactive/register"), Audience::AppOnly(SRV_DOES_IT)),
    // Between instances
    (Match::Exact("/agentmux/jobs/stop-run"), Audience::AppOnly(INSTANCE_ONLY)),
    (Match::Prefix("/agentmux/viewer/"), Audience::AppOnly(INSTANCE_ONLY)),
    (Match::Prefix("/agentmux/lan/pair/"), Audience::AppOnly(INSTANCE_ONLY)),
    (Match::Exact("/agentmux/chat/lan"), Audience::AppOnly(INSTANCE_ONLY)),
    (Match::Exact("/agentmux/lan/viewer-offer"), Audience::AppOnly(INSTANCE_ONLY)),
    (Match::Exact("/agentmux/lan/viewer-offer/ask"), Audience::AppOnly(INSTANCE_ONLY)),
    (Match::Prefix("/.well-known/"), Audience::AppOnly(INSTANCE_ONLY)),
    // A job's local hook
    (Match::Route("/agentmux/hook/:job"), Audience::AppOnly(LOCAL_SCRIPTS)),
];

/// Whether srv serves a route at a path. Srv answers it from its route table and hands it to whoever asks
/// here, so nothing in this crate can ask without saying what is served.
pub type Served = fn(&str) -> bool;

/// The audience of `path`: what an entry of [`EXCEPTIONS`] says, else everyone when srv serves a
/// route at `path`, else `None`.
pub fn audience_of(path: &str, served: Served) -> Option<Audience> {
    match EXCEPTIONS.iter().find(|(m, _)| m.matches(path)) {
        Some((_, audience)) => Some(*audience),
        None if served(path) => Some(Audience::Everyone),
        None => None,
    }
}

/// The app-only routes a host agent's own tools call (key fetch, health beat, pane binding): open to its grant.
const HOST_KEEPS: [&str; 3] = ["/agentmux/agents/self/keys", "/api/v1/agent/self/mcp-beat", "/agentmux/reactive/register"];

/// Why a host agent's grant may not call `path`, or `None` when it may. The grant reaches what the instance key reached, minus the
/// app's own plumbing ([`Audience::AppOnly`], except [`HOST_KEEPS`]) and the generic gateway. It reads the same entries as a
/// container agent's list, so the two cannot drift.
pub fn host_grant_refusal(path: &str, served: Served) -> Option<&'static str> {
    if path == "/agentmux/service" {
        return Some(HOST_GATEWAY);
    }
    if HOST_KEEPS.contains(&path) {
        return None;
    }
    match audience_of(path, served) {
        Some(Audience::AppOnly(why)) => Some(why),
        _ => None,
    }
}

/// Where srv's own routes live. A path under one that is neither served nor named might be a route the
/// table does not know, so it is refused.
const ROUTE_NAMESPACES: [&str; 2] = ["/api/", "/agentmux/"];

/// Why a container agent may not call `path`, or `None` when it may. A path with no audience is refused
/// as [`UNCLASSIFIED`] when it is under srv's route namespaces. Any other path is what the router's
/// fallback serves (the frontend's files, or a 404), as it always was.
pub fn refusal(path: &str, served: Served) -> Option<&'static str> {
    match audience_of(path, served) {
        Some(audience) => audience.refusal(RuntimeCaps::CONTAINER),
        None if ROUTE_NAMESPACES.iter().any(|ns| path.starts_with(ns)) => Some(UNCLASSIFIED),
        None => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A route as a request would carry it: `:name` and `*name` filled in.
    fn sample(route: &str) -> String {
        route.split('/').map(|s| if s.starts_with(':') || s.starts_with('*') { "x" } else { s }).collect::<Vec<_>>().join("/")
    }

    /// Srv serves nothing: the answers of the entries alone.
    fn nothing(_: &str) -> bool {
        false
    }

    /// No entry that an earlier one already claims.
    #[test]
    fn no_entry_is_dead() {
        for (i, (m, _)) in EXCEPTIONS.iter().enumerate() {
            if let Match::Route(p) = m {
                let s = sample(p);
                let first = EXCEPTIONS.iter().position(|(e, _)| e.matches(&s)).unwrap();
                assert_eq!(first, i, "{p} is claimed by an earlier entry ({:?})", EXCEPTIONS[first].0);
            }
        }
    }

    /// A route srv serves is for everyone, unless an entry names it: the entry wins.
    #[test]
    fn a_served_route_is_for_everyone_unless_an_entry_names_it() {
        let served: Served = |path| ["/api/v1/vault", "/api/v1/shell/create", "/agentmux/hook/x"].contains(&path);
        assert_eq!(audience_of("/api/v1/vault", served), Some(Audience::Everyone));
        assert_eq!(refusal("/api/v1/vault", served), None);
        assert_eq!(refusal("/api/v1/shell/create", served), Some(HOST_COMMANDS));
        assert_eq!(refusal("/agentmux/hook/x", served), Some(LOCAL_SCRIPTS));
        assert_eq!(audience_of("/api/v1/vault", nothing), None);
    }

    #[test]
    fn a_route_nobody_classified_is_refused_with_a_message_that_says_so() {
        assert_eq!(refusal("/api/v1/not-a-route-yet", nothing), Some(UNCLASSIFIED));
        assert_eq!(refusal("/agentmux/not-a-route-yet", nothing), Some(UNCLASSIFIED));
        assert!(UNCLASSIFIED.contains("Ask your leader"));
    }

    /// The frontend's files and unknown paths are not routes: the router serves or 404s them, as before.
    #[test]
    fn a_path_the_frontend_fallback_serves_is_not_refused() {
        for path in ["/assets/index-abc.js", "/index.html", "/favicon.ico", "/nope"] {
            assert_eq!(refusal(path, nothing), None, "{path}");
        }
    }

    #[test]
    fn a_param_matches_one_segment_and_a_rest_matches_one_or_more() {
        assert!(route_matches("/agentmux/work/:id", "/agentmux/work/12"));
        assert!(!route_matches("/agentmux/work/:id", "/agentmux/work/"));
        assert!(!route_matches("/agentmux/work/:id", "/agentmux/work/12/accept"));
        assert!(route_matches("/docsite/*path", "/docsite/a/b/c.html"));
        assert!(!route_matches("/docsite/*path", "/docsite/"));
        assert!(route_matches("/", "/"));
        assert!(!route_matches("/", "/x"));
    }

    /// What a host agent's grant is refused, and what its tools still reach.
    #[test]
    fn a_host_grant_is_refused_the_apps_plumbing_and_the_gateway_but_not_what_its_tools_call() {
        let served: Served = |_| true;
        for path in ["/agentmux/service", "/api/v1/host/vault", "/api/messaging/discord/send", "/agentmux/reactive/ensure-signing-key", "/webhook/x"] {
            assert!(host_grant_refusal(path, served).is_some(), "{path}");
        }
        for path in HOST_KEEPS.iter().copied().chain(["/api/v1/shell/create", "/api/v1/askpass", "/agentmux/wps/publish", "/agentmux/file", "/agentmux/work"]) {
            assert_eq!(host_grant_refusal(path, served), None, "{path}");
        }
    }

    /// Every entry names the capability it needs, or says it is the app's, so the boundary reads in
    /// one pass.
    #[test]
    fn the_boundary_in_one_table() {
        let mut table = String::new();
        for (m, a) in EXCEPTIONS {
            table.push_str(&format!("{:<12} {:?}\n", a.cap_name(), m));
        }
        assert!(table.contains("host_exec") && table.contains("host_write") && table.contains("host_read"), "{table}");
    }
}

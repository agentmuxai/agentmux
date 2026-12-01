// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What a container agent is told when it calls a route it may not. Which routes those are is in
//! `route_audience` (a route srv serves is for everyone unless an entry there says otherwise; a path
//! that is neither is refused), so there is one list to read. This module is the container
//! listener's view of it. `served` says whether srv serves a route at a path; srv answers it from
//! its route table.

use crate::backend::route_audience::{self, Served, UNCLASSIFIED};

/// Why a container agent may not call `path`, or `None` when it may.
pub fn refusal(path: &str, served: Served) -> Option<&'static str> {
    route_audience::refusal(path, served)
}

/// What a refused container agent is told: the reason, in a sentence of its own. A path with no
/// audience is logged, so it gets one.
pub fn refusal_message(path: &str, served: Served) -> Option<String> {
    let why = refusal(path, served)?;
    if why == UNCLASSIFIED {
        tracing::warn!(path, "a container agent called a route with no audience; declare it in srv's route table or name it in backend/route_audience.rs");
    }
    Some(format!("this route is not available to container agents: {why}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Srv serves nothing: the answers of `route_audience`'s entries alone. What is open is tested in srv, which
    /// has the route table (`server/tests/route_audience_tests.rs`).
    fn nothing(_: &str) -> bool {
        false
    }

    #[test]
    fn what_a_container_agent_cannot_do_says_why_and_what_to_do() {
        let cases = [
            ("/api/v1/shell/create", "can't run commands on the host"),
            ("/api/v1/ptyshell/input", "can't run commands on the host"),
            ("/api/v1/conn/list", "can't run commands on the host"),
            ("/api/v1/agent/desktop/authorize", "launch programs"),
            ("/api/v1/host/vault", "for the AgentMux app itself"),
            ("/agentmux/reactive/poller/config", "for the AgentMux app itself"),
            ("/api/messaging/discord/send", "for the AgentMux app itself"),
            ("/agentmux/service", "generic gateway"),
            ("/ws", "generic gateway"),
            ("/agentmux/stream-local-file", "reads files on the host"),
            ("/api/v1/agent/self/upgrade", "replaces the app"),
            ("/api/v1/agent/globalmemory/write", "read it but not change it"),
        ];
        for (path, says) in cases {
            let message = refusal_message(path, nothing).unwrap_or_else(|| panic!("{path} should be refused"));
            assert!(message.starts_with("this route is not available to container agents: "), "{message}");
            assert!(message.contains(says), "{path}: {message}");
        }
    }

    #[test]
    fn near_misses_are_not_taken_for_a_refused_prefix() {
        // Not routes, so nothing claims them; they are told so, not that a host route is closed.
        for path in ["/api/v1/shells", "/api/v1/hostile", "/api/v1/agent/desktops"] {
            assert_eq!(refusal(path, nothing), Some(UNCLASSIFIED), "{path}");
        }
    }
}

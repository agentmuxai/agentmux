// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Which HTTP routes are recorded (`super::http_action`), decided for every route that can change
//! state. A route is `"METHOD /path/:param"`, exactly as it is registered. A route declared with
//! `route_table::declared_routes!` carries its policy on its own line and is not in these lists;
//! every other route is decided here. The tests in `tests/http_action_tests.rs` compare the two
//! with the registered routes, so a new route cannot be added without deciding it, and pin every
//! decision in a snapshot. A route decided nowhere is recorded.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Policy {
    Always,
    Plumbing,
    Handler,
    Never,
}

/// Changes state, runs or stops a process, writes files, sends to an agent or changes who may do
/// what.
pub(super) const ALWAYS: &[&str] = &[
    "POST /agentmux/hook/:job",
];

/// Window and host plumbing, and the service call the window makes.
pub(super) const PLUMBING: &[&str] = &[];

/// Recorded by the route's own handler when it goes through; a refusal is recorded by the layer.
pub(super) const HANDLER: &[&str] = &[];

/// Answers a question or carries a stream; nothing it changes is kept.
pub(super) const NEVER: &[&str] = &[];

/// How `route` (`"METHOD /template"`) is recorded: by its declaration when it has one, else by
/// the list it is in; `None` for a route decided nowhere.
pub(super) fn policy(route: &str) -> Option<Policy> {
    if let Some(declared) = super::route_table::policy(route) {
        return Some(declared);
    }
    if ALWAYS.contains(&route) {
        Some(Policy::Always)
    } else if PLUMBING.contains(&route) {
        Some(Policy::Plumbing)
    } else if HANDLER.contains(&route) {
        Some(Policy::Handler)
    } else if NEVER.contains(&route) {
        Some(Policy::Never)
    } else {
        None
    }
}

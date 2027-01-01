// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Which websocket connection may call which command, decided at dispatch.
//!
//! The instance key opens `/ws`, and a native agent has it in its environment, so holding it proves nothing
//! about who is calling. A command is the AgentMux window's alone unless `backend::rpc::action_access` lists it:
//!
//! - a connection the host proved is the window (`RpcContext::operator_proven_now`) calls anything;
//! - any connection calls an open command (`OPEN`: reads the window shows anyone who can open it, and the calls
//!   the handler itself decides per caller);
//! - a connection registered as an agent reaches only the open commands and the ones whose handler checks the
//!   pane (`OWN_PANE`); everything else is refused, whatever the agent's own rules say;
//! - any other connection is refused with the words the app matches to prove the connection again.
//!
//! A headless srv with no registered external host and no sign-in of its own has nothing that could vouch for a
//! connection, so it admits an unproven one and logs once per connection (the same fallback as the composer's
//! `agentinput`, `agent_handlers::composer_origin`); with either present the guard is strict.
//!
//! A dev build runs the guard like any other. `AGENTMUX_DEV_OPEN_RPC=1`, given when a dev instance is started, turns
//! it off for the harnesses in `tools/tests` that drive an unproven connection; any other mode ignores it.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

use crate::backend::rpc::action_access;
use crate::backend::rpc::engine::{DispatchGuard, WshRpcEngine};
use crate::backend::rpc_types::RpcContext;

/// The environment variable that turns the guard off, in a dev build only.
pub(crate) const DEV_SWITCH: &str = "AGENTMUX_DEV_OPEN_RPC";

/// What the decision reads besides the call: how this srv was started.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Mode {
    /// The dev switch was given and this is a dev build.
    pub dev_open: bool,
    /// This kind's `page.access` in the capability table is not `HostProves`.
    pub headless: bool,
    /// A registered external host that attests connections.
    pub external_host: bool,
    /// A browser can sign in to this srv, or one has.
    pub local_sign_in: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Verdict {
    Allow,
    /// Allowed because nothing could prove the caller (headless, no host, no sign-in): the caller logs it.
    AllowUnproven,
    Refuse(String),
}

pub(crate) fn decide(command: &str, data: &serde_json::Value, ctx: &RpcContext, mode: Mode) -> Verdict {
    if mode.dev_open || action_access::is_open_for(command, data) {
        return Verdict::Allow;
    }
    if !ctx.agent_id.is_empty() {
        return if action_access::is_own_pane(command) {
            Verdict::Allow
        } else {
            Verdict::Refuse(format!("FORBIDDEN: {command} is the AgentMux window's call; an agent reaches AgentMux with its MuxAPI tools"))
        };
    }
    if ctx.operator_proven_now() {
        return Verdict::Allow;
    }
    if mode.headless && !mode.external_host && !mode.local_sign_in && !ctx.operator_proven {
        return Verdict::AllowUnproven;
    }
    match ctx.operator_only(&format!("{command} is the AgentMux window's call")) {
        Err(refusal) => Verdict::Refuse(refusal),
        Ok(()) => Verdict::Allow,
    }
}

/// How this srv was started, for the other checks of who is calling (`channel_policy`).
pub(crate) fn current_mode() -> Mode {
    mode()
}

/// How this srv was started, read once.
fn mode() -> Mode {
    // The srv's own tests drive commands over sockets that are not the window (the router's tests, the live ones); the
    // guard is tested with explicit modes, through `decide` and `guard_with`.
    #[cfg(test)]
    return Mode { dev_open: true, ..Mode::default() };
    #[cfg(not(test))]
    live_mode()
}

#[cfg(not(test))]
fn live_mode() -> Mode {
    static DEV_OPEN: OnceLock<bool> = OnceLock::new();
    let dev_open = *DEV_OPEN.get_or_init(|| {
        dev_open_for(agentmux_common::is_dev_self(), std::env::var(DEV_SWITCH).ok().as_deref())
    });
    Mode {
        dev_open,
        headless: agentmux_common::server_kind::caps().page_access != agentmux_common::server_kind::PageAccess::HostProves,
        external_host: super::external_host::host().is_some(),
        local_sign_in: super::local_session_routes::sign_in_exists(),
    }
}

/// The switch counts only when the binary itself is a source-tree build, decided from its path on disk and never from the environment
/// that started it: an installed or portable build ignores it, whatever its environment says.
pub(crate) fn dev_open_for(binary_is_dev: bool, var: Option<&str>) -> bool {
    binary_is_dev && matches!(var, Some("1") | Some("true"))
}

/// Guard `engine`'s connection. The unproven-admission is logged once for this connection.
pub(crate) fn install(engine: &Arc<WshRpcEngine>) {
    engine.set_dispatch_guard(guard_with(mode));
}

fn guard_with(mode: impl Fn() -> Mode + Send + Sync + 'static) -> DispatchGuard {
    let logged = AtomicBool::new(false);
    Arc::new(move |command: &str, data: &serde_json::Value, ctx: &RpcContext| {
        // The window's own calls, keystrokes among them, take no further look.
        if ctx.agent_id.is_empty() && ctx.operator_proven_now() {
            return Ok(());
        }
        match decide(command, data, ctx, mode()) {
            Verdict::Allow => Ok(()),
            Verdict::AllowUnproven => {
                if !logged.swap(true, Ordering::Relaxed) {
                    tracing::warn!(client_type = %ctx.client_type, "a connection no host proved calls the window's commands, in a headless srv with no host to prove it");
                }
                Ok(())
            }
            Verdict::Refuse(refusal) => {
                if action_access::EVENT_COMMANDS.contains(&command) {
                    note_refused_subscription(command, data, ctx);
                }
                Err(refusal)
            }
        }
    })
}

/// The scopes (block ids) a subscription asked for, at most five, for the log.
fn scopes_text(data: &serde_json::Value) -> String {
    let scopes: Vec<&str> = data.get("scopes").and_then(serde_json::Value::as_array).into_iter().flatten().filter_map(serde_json::Value::as_str).collect();
    let shown = scopes.iter().take(5).copied().collect::<Vec<_>>().join(",");
    if scopes.len() > 5 { format!("{shown} (+{} more)", scopes.len() - 5) } else { shown }
}

/// A subscription refused to a connection the host has not proven is answered, but the window sends it without waiting
/// for the answer, so nothing else shows that a pane's output stopped being pushed to it. One line a minute, with how
/// many more were refused since the last.
fn note_refused_subscription(command: &str, data: &serde_json::Value, ctx: &RpcContext) {
    use std::sync::atomic::AtomicI64;
    static LAST_MS: AtomicI64 = AtomicI64::new(0);
    static SKIPPED: AtomicU64 = AtomicU64::new(0);
    let now = agentmux_common::time::now_ms();
    let last = LAST_MS.load(Ordering::Relaxed);
    if now - last < 60_000 || LAST_MS.compare_exchange(last, now, Ordering::Relaxed, Ordering::Relaxed).is_err() {
        SKIPPED.fetch_add(1, Ordering::Relaxed);
        return;
    }
    let skipped = SKIPPED.swap(0, Ordering::Relaxed);
    let event = data.get("event").and_then(serde_json::Value::as_str).unwrap_or("");
    tracing::warn!(
        command,
        event,
        scopes = %scopes_text(data),
        conn = %ctx.conn,
        client_type = %ctx.client_type,
        skipped_since_last = skipped,
        "a subscription from a connection the host has not proven is the window's was refused; its output is not pushed to that window"
    );
}

#[cfg(test)]
#[path = "tests/dispatch_guard_tests.rs"]
mod dispatch_guard_tests;

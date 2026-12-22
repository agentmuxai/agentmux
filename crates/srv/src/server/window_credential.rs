// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The credentials the app's own clients connect with, besides the instance key (docs/specs/SPEC_WINDOW_OWN_CREDENTIAL_2026_11_25.md,
//! migration step 1: issue and accept).
//!
//! - The **window credential** is made by srv when it starts and given only to the host that proves itself with its registration
//!   secret (`host_ipc.Register` answers with it); the host gives it to the app's page. It is admitted on the service route and
//!   on the Move in pane's routes.
//! - The **client credential** is made by the launcher for its own notification client and handed to srv in its start-up
//!   environment, like the other start-up secrets. It is admitted on the websocket route.
//!
//! - A **ticket** opens one `/ws` connection: the window asks for one on the service route (`IssueWsTicket`) and its socket's URL
//!   carries the ticket alone. A ticket is used once and expires a few seconds after it is issued.
//!
//! None of them is placed in an environment or a file, and neither credential is in a URL. Step 1 admitted each credential on the one
//! route it is for, with the instance key still admitted there. Step 2 (`channel_policy`) refuses the instance key on both routes,
//! except for what its holders still need.

use crate::backend::service::{WebCallType, WebReturnType};
use agentmux_common::secret_eq::secret_eq;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// What the launcher puts in srv's environment for its notification client's credential.
const CLIENT_KEY_VAR: &str = "AGENTMUX_CLIENT_KEY";
/// The route the window credential is admitted on.
pub(crate) const SERVICE_ROUTE: &str = "/agentmux/service";
/// The Move in pane's own routes, which take the window credential too and no agent's key (`move_in_routes::panel_only`).
pub(crate) const MOVE_IN_PANEL_PREFIX: &str = "/api/v1/move-in/";
/// The route the client credential is admitted on.
const SOCKET_ROUTE: &str = "/ws";

/// How long a ticket can be used after it is issued.
const TICKET_LIFETIME: Duration = Duration::from_secs(10);
/// The most tickets waiting at once; past it the oldest is dropped.
const MAX_TICKETS: usize = 64;

/// Which credential admitted a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Credential {
    Window,
    Client,
    /// The host's registration secret, on the service route (`channel_policy`).
    Host,
    /// The instance key, which an agent's environment carries; `channel_policy` decides what it reaches.
    Instance,
}

struct Credentials {
    window: String,
    client: Option<String>,
}

static CREDENTIALS: OnceLock<Credentials> = OnceLock::new();

fn credentials() -> &'static Credentials {
    CREDENTIALS.get_or_init(|| {
        let client = agentmux_common::secret_env::take(CLIENT_KEY_VAR).filter(|key| !key.is_empty());
        // Two v4 UUIDs, as the other keys srv makes for itself.
        let window = format!("{}{}", uuid::Uuid::new_v4(), uuid::Uuid::new_v4());
        // Never written into a transcript.
        crate::backend::transcript::withhold::register_all(std::iter::once(window.as_str()).chain(client.as_deref()));
        Credentials { window, client }
    })
}

/// The window credential of this srv start, for the host that has proved itself (`host_ipc.Register`).
pub(crate) fn window_key() -> &'static str {
    &credentials().window
}

/// Which credential `presented` is on `path`, when it is one admitted there.
pub(crate) fn admits(presented: &str, path: &str) -> Option<Credential> {
    admits_with(credentials(), presented, path)
}

fn admits_with(held: &Credentials, presented: &str, path: &str) -> Option<Credential> {
    if (path == SERVICE_ROUTE || path.starts_with(MOVE_IN_PANEL_PREFIX)) && secret_eq(presented.as_bytes(), held.window.as_bytes()) {
        return Some(Credential::Window);
    }
    let client = held.client.as_deref()?;
    (path == SOCKET_ROUTE && secret_eq(presented.as_bytes(), client.as_bytes())).then_some(Credential::Client)
}

/// The version the registered host reported when it registered (`host_ipc.Register`'s optional fourth argument).
static HOST_VERSION: Mutex<Option<String>> = Mutex::new(None);

/// Keep the version a registration reported, or forget the last one when this registration reports none. Only a plain
/// version string is kept.
pub(crate) fn note_host_version(reported: Option<&serde_json::Value>) {
    note_version_in(&HOST_VERSION, reported);
}

/// The version the registered host reported, when it did.
#[allow(dead_code)] // kept as reported; nothing reads it yet
pub(crate) fn host_version() -> Option<String> {
    HOST_VERSION.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

fn note_version_in(slot: &Mutex<Option<String>>, reported: Option<&serde_json::Value>) {
    let plain = reported
        .and_then(|v| v.as_str())
        .filter(|v| !v.is_empty() && v.len() <= 64 && v.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+' | '_')))
        .map(str::to_string);
    *slot.lock().unwrap_or_else(|e| e.into_inner()) = plain;
}

/// The tickets waiting to be used.
struct Tickets {
    held: Vec<(String, Instant)>,
}

static TICKETS: Mutex<Tickets> = Mutex::new(Tickets { held: Vec::new() });

impl Tickets {
    /// A ticket good until `now` plus its lifetime; past [`MAX_TICKETS`] waiting, the oldest is dropped.
    fn issue(&mut self, now: Instant) -> String {
        let ticket = format!("{}{}", uuid::Uuid::new_v4(), uuid::Uuid::new_v4());
        self.held.retain(|(_, expires)| *expires > now);
        if self.held.len() >= MAX_TICKETS {
            self.held.remove(0);
        }
        self.held.push((ticket.clone(), now + TICKET_LIFETIME));
        ticket
    }

    /// Whether `presented` is a ticket that was issued and has not been used or expired; it is used up either way.
    fn redeem(&mut self, presented: &str, now: Instant) -> bool {
        self.held.retain(|(_, expires)| *expires > now);
        match self.held.iter().position(|(ticket, _)| secret_eq(presented.as_bytes(), ticket.as_bytes())) {
            Some(at) => {
                self.held.remove(at);
                true
            }
            None => false,
        }
    }
}

fn tickets() -> std::sync::MutexGuard<'static, Tickets> {
    TICKETS.lock().unwrap_or_else(|e| e.into_inner())
}

/// The `window_credential` service: the window's one call, for a ticket to open its socket with. `admitted_by` is the credential the
/// request was admitted with; only the window's gets a ticket.
pub(crate) fn handle_service(call: &WebCallType, admitted_by: Option<Credential>) -> WebReturnType {
    if admitted_by != Some(Credential::Window) {
        return WebReturnType::error("window_credential: a ticket is given to the window's own credential only");
    }
    match call.method.as_str() {
        "IssueWsTicket" => WebReturnType::success(serde_json::json!({
            "ticket": tickets().issue(Instant::now()),
            "lifetime_ms": TICKET_LIFETIME.as_millis() as u64,
        })),
        other => WebReturnType::error(format!("unknown window_credential method: {other}")),
    }
}

/// Whether `presented` is a ticket that was issued and has not been used or expired; it is used up either way.
pub(crate) fn redeem_ticket(presented: &str) -> bool {
    tickets().redeem(presented, Instant::now())
}

/// The ticket a `/ws` request carries in its query, if it carries one.
pub(crate) fn ticket_in(uri: &axum::http::Uri) -> Option<String> {
    if uri.path() != SOCKET_ROUTE {
        return None;
    }
    uri.query()?.split('&').filter_map(|pair| pair.split_once('=')).find(|(key, _)| *key == "ticket").map(|(_, value)| value.to_string())
}

#[cfg(test)]
#[path = "tests/window_credential_tests.rs"]
mod tests;

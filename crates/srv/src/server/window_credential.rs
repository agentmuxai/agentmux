// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The credentials the app's own clients connect with, besides the instance key (docs/specs/SPEC_WINDOW_OWN_CREDENTIAL_2026_11_25.md,
//! migration step 1: issue and accept).
//!
//! - The **window credential** is made by srv when it starts and given only to the host that proves itself with its registration
//!   secret (`host_ipc.Register` answers with it); the host gives it to the app's page. It is admitted on the service route.
//! - The **client credential** is made by the launcher for its own notification client and handed to srv in its start-up
//!   environment, like the other start-up secrets. It is admitted on the websocket route.
//!
//! Neither is placed in an environment, a file or a URL. In this step each is admitted exactly as the instance key is on the one
//! route it is for, and the instance key is still admitted there: no client is refused anything it could do before.

use agentmux_common::secret_eq::secret_eq;
use std::sync::OnceLock;

/// What the launcher puts in srv's environment for its notification client's credential.
const CLIENT_KEY_VAR: &str = "AGENTMUX_CLIENT_KEY";
/// The route the window credential is admitted on.
const SERVICE_ROUTE: &str = "/agentmux/service";
/// The route the client credential is admitted on.
const SOCKET_ROUTE: &str = "/ws";

/// Which credential admitted a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Credential {
    Window,
    Client,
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
    if path == SERVICE_ROUTE && secret_eq(presented.as_bytes(), held.window.as_bytes()) {
        return Some(Credential::Window);
    }
    let client = held.client.as_deref()?;
    (path == SOCKET_ROUTE && secret_eq(presented.as_bytes(), client.as_bytes())).then_some(Credential::Client)
}

#[cfg(test)]
#[path = "tests/window_credential_tests.rs"]
mod tests;

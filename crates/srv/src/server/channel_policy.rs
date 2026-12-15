// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Who may open `/ws` and who may call `/agentmux/service` (docs/specs/SPEC_WINDOW_OWN_CREDENTIAL_2026_11_25.md,
//! migration step 2: refuse).
//!
//! The instance key is in a native agent's environment, so holding it says nothing about who is calling. The two channels are the
//! window's, and each client reaches them with a credential of its own:
//!
//! - the window's credential reaches every method of the service route, and opens `/ws` by ticket;
//! - the host's registration secret reaches the methods the host calls ([`HOST_METHODS`]);
//! - the instance key reaches only the methods that prove their caller in their own arguments ([`SELF_PROVING_METHODS`]);
//! - a method listed nowhere is the window's alone, so a new one cannot be added open to an agent by accident.
//!
//! The websocket commands are decided per connection by `dispatch_guard` and `action_access`; this module decides who opens the
//! socket. A dev build started with `AGENTMUX_DEV_OPEN_RPC=1` (`dispatch_guard::Mode::dev_open`) keeps admitting the instance key
//! on both, for the harnesses in `tools/tests`.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::dispatch_guard::Mode;
use super::window_credential::Credential;

/// What a refused `/ws` upgrade is told: which tools to use instead.
pub(crate) const SOCKET_REFUSED: &str =
    "FORBIDDEN: this socket is the app's own: this key is not accepted on it; use your MuxAPI tools and the HTTP API";

/// What a refused service call is told.
pub(crate) const SERVICE_REFUSED: &str =
    "FORBIDDEN: this service is the app's own: this key is not accepted on it; use your MuxAPI tools and the HTTP API";

/// The service methods the host calls with its registration secret.
const HOST_METHODS: &[(&str, &str)] = &[
    ("window", "SetWindowOpacity"),
    ("window", "SetWindowPosAndSize"),
    ("window", "SetWindowTopology"),
    ("window", "GetWindow"),
    ("window", "FindWindowByLabel"),
    ("window", "CloseWindow"),
    ("window", "SaveSessionSnapshot"),
    ("client", "GetClientData"),
    ("object", "UpdateObjectMeta"),
];

/// The services whose every method checks the caller's own proof in its arguments (the host's registration secret), so the key it
/// is presented under does not matter: the host's registration, and the credential broker's calls.
const SELF_PROVING_SERVICES: &[&str] = &["host_ipc", "credential"];

/// Whether the instance key may open `/ws` on this srv. `carries_host_proof` is whether the upgrade carries the registered external
/// host's signed connection header.
pub(crate) fn socket_admits_instance_key(mode: Mode, carries_host_proof: bool) -> bool {
    if mode.dev_open {
        return true;
    }
    if !mode.headless {
        return false;
    }
    // A headless srv: a registered host's connection carries its proof; with no host and no sign-in nothing could vouch for a
    // connection, and the key is all there is.
    if mode.external_host {
        carries_host_proof
    } else {
        !mode.local_sign_in
    }
}

/// The reason a call of `service.method` is refused to `credential`, or `None` when it is admitted. `credential` is how the request
/// was admitted: `None` for a request admitted by a person's session or by another grant, which are not decided here.
pub(crate) fn refuse_service_call(credential: Option<Credential>, mode: Mode, service: &str, method: &str) -> Option<&'static str> {
    let self_proving = SELF_PROVING_SERVICES.iter().any(|known| *known == service);
    let admitted = match credential {
        None | Some(Credential::Window) => true,
        Some(Credential::Host) => self_proving || HOST_METHODS.iter().any(|(s, m)| *s == service && *m == method),
        Some(Credential::Instance) => mode.dev_open || self_proving || (mode.headless && !mode.external_host && !mode.local_sign_in),
        // The launcher's client credential is the websocket's; it reaches no service method.
        Some(Credential::Client) => false,
    };
    (!admitted).then_some(SERVICE_REFUSED)
}

/// How long refusals from one source for one reason are counted into a single record.
const RECORD_WINDOW: Duration = Duration::from_secs(60);

/// The refusals seen, per source and reason: one record a minute, with the number of refusals it stands for.
#[derive(Default)]
struct RefusalCounts {
    seen: HashMap<String, (Instant, u32)>,
}

impl RefusalCounts {
    /// Count one refusal. `Some(n)` when a record should be written now, standing for `n` refusals; `None` when it is counted into the
    /// next one.
    fn note(&mut self, key: &str, now: Instant) -> Option<u32> {
        match self.seen.get_mut(key) {
            None => {
                if self.seen.len() >= 64 {
                    self.seen.retain(|_, (at, _)| now.duration_since(*at) < RECORD_WINDOW);
                }
                self.seen.insert(key.to_string(), (now, 0));
                Some(1)
            }
            Some((last, pending)) => {
                *pending += 1;
                if now.duration_since(*last) < RECORD_WINDOW {
                    return None;
                }
                let stood_for = *pending;
                *last = now;
                *pending = 0;
                Some(stood_for)
            }
        }
    }
}

static REFUSALS: Mutex<Option<RefusalCounts>> = Mutex::new(None);

/// Write the record of a refusal: the credential's kind, the route and the names asked for, never the arguments. A source that is
/// refused over and over is recorded once a minute with the number of refusals it stood for.
pub(crate) fn record_refusal(kind: &str, route: &str, names: &str) {
    let key = format!("{kind}|{route}");
    let stood_for = REFUSALS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get_or_insert_with(RefusalCounts::default)
        .note(&key, Instant::now());
    if let Some(count) = stood_for {
        tracing::warn!(credential = kind, route, names, refusals = count, "refused a call on the app's own channel");
    }
}

#[cfg(test)]
#[path = "tests/channel_policy_tests.rs"]
mod tests;

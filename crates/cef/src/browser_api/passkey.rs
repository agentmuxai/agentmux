// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A passkey step in a browser pane, for the Vault (docs/specs/SPEC_VAULT_AUTHENTICATOR_CODES_AND_PASSKEYS_2026_12_16.md §5.2).
//!
//! Two routes, for srv only:
//! - `/agentmux/browser/passkey_arm`: puts a virtual authenticator in the pane for one step. A sign-in is handed the passkeys
//!   to answer with; a registration is handed none and keeps what the page makes. The call returns at once, and the agent
//!   then clicks the site's own button.
//! - `/agentmux/browser/passkey_wait`: waits for the step to end and says how: the site asked for a signature (and the new
//!   sign count), the site made a credential (which srv seals), or nothing happened before the time ran out.
//!
//! The step ends by itself: on the first credential asked for or made, or when its time runs out, or when the pane closes, the
//! authenticator is removed, so what a page finds between steps is nothing. A step that is armed on a pane is the only one
//! on it. The credentials are keys: they travel only srv to this host and back over the local channel, are never logged here,
//! and are dropped when the step ends.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;
use parking_lot::Mutex;
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::watch;

use super::act::fail;
use super::cdp::{self, CdpSession};
use super::passkey_cdp::{self as webauthn, Armed};
use super::types::ApiResponse;
use crate::state::AppState;

/// How long a step may be armed, in seconds: a sign-in is one click, a registration may have a form to fill first.
const MIN_SECONDS: u64 = 5;
const MAX_SECONDS: u64 = 120;
/// How long `passkey_wait` waits past the step's own time, for the teardown.
const WAIT_SLACK: Duration = Duration::from_secs(15);
/// How often a registration step asks its page for ES256 again: the document that asks may have loaded since it was armed.
const REAPPLY: Duration = Duration::from_millis(250);

/// How a step ended.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Outcome {
    /// The site asked for a signature: the credential's id and its sign count after.
    Asserted { sign_count: u32 },
    /// The site made a credential, as srv reads it. Holds a key.
    Registered(Value),
    /// The time ran out with nothing asked of the authenticator.
    TimedOut,
    /// The step could not go on (the pane closed).
    Failed(String),
}

impl Outcome {
    /// What ended it, for the log: never the credential.
    fn name(&self) -> &'static str {
        match self {
            Outcome::Asserted { .. } => "asserted",
            Outcome::Registered(_) => "registered",
            Outcome::TimedOut => "timeout",
            Outcome::Failed(_) => "failed",
        }
    }

    fn to_json(&self) -> Value {
        match self {
            Outcome::Asserted { sign_count } => json!({ "outcome": "asserted", "sign_count": sign_count }),
            Outcome::Registered(c) => json!({ "outcome": "registered", "credential": c }),
            Outcome::TimedOut => json!({ "outcome": "timeout" }),
            Outcome::Failed(why) => json!({ "outcome": "failed", "why": why }),
        }
    }
}

/// The steps armed or waiting to be collected, by pane.
static STEPS: LazyLock<Mutex<HashMap<String, watch::Receiver<Option<Outcome>>>>> = LazyLock::new(Default::default);

#[derive(Debug, Deserialize)]
pub struct ArmReq {
    pub block_id: String,
    /// `signin` or `register`.
    pub mode: String,
    /// For a sign-in: the credentials, as `WebAuthn.addCredential` takes them. None for a registration.
    #[serde(default)]
    pub credentials: Vec<Value>,
    pub seconds: u64,
}

#[derive(Debug, Deserialize)]
pub struct WaitReq {
    pub block_id: String,
}

type Reply = (StatusCode, Json<ApiResponse<Value>>);

fn done(data: Value) -> Reply {
    (StatusCode::OK, Json(ApiResponse::ok(data)))
}

/// Whether the pane has a step that has not ended.
fn busy(block_id: &str) -> bool {
    STEPS.lock().get(block_id).is_some_and(|rx| rx.borrow().is_none())
}

/// `POST /agentmux/browser/passkey_arm`.
pub async fn passkey_arm_route(State(state): State<Arc<AppState>>, Json(req): Json<ArmReq>) -> Reply {
    let register = match req.mode.as_str() {
        "signin" if !req.credentials.is_empty() => false,
        "register" if req.credentials.is_empty() => true,
        "signin" => return fail("a sign-in step needs the passkey to answer with".to_string()),
        "register" => return fail("a registration step holds no passkey".to_string()),
        other => return fail(format!("mode is signin or register, not {other:?}")),
    };
    let seconds = req.seconds.clamp(MIN_SECONDS, MAX_SECONDS);
    if busy(&req.block_id) {
        return fail("a passkey step is already armed on this pane: wait for it to end".to_string());
    }
    let mut cdp = match super::routes::open_dedicated_pane(&state, &req.block_id, "passkey").await {
        Ok(c) => c,
        Err(e) => return fail(e),
    };
    let Some(browser_id) = cdp.browser_id() else { return fail("this pane has no page yet".to_string()) };
    // Listening before the authenticator exists, so no event is missed.
    let events = (cdp::subscribe(browser_id, "WebAuthn.credentialAdded"), cdp::subscribe(browser_id, "WebAuthn.credentialAsserted"));
    let armed = match webauthn::set_up(&mut cdp, &req.credentials).await {
        Ok(a) => a,
        Err(e) => return fail(e),
    };
    // Before the step is answered as armed, so the click on the site's button can't come first.
    if register {
        if let Err(e) = webauthn::keep_to_es256(&mut cdp, &armed, true).await {
            webauthn::tear_down(&mut cdp, &armed).await;
            return fail(e);
        }
    }
    let frames = armed.parts.len().saturating_sub(1);
    let (tx, rx) = watch::channel(None);
    STEPS.lock().insert(req.block_id.clone(), rx);
    tokio::spawn(run(cdp, armed, events, register, Duration::from_secs(seconds), tx));
    done(json!({ "armed": true, "seconds": seconds, "frames": frames }))
}

/// The step: until a credential is made or asked for, or the time runs out; then the authenticators are removed.
async fn run(mut cdp: CdpSession, armed: Armed, mut events: (cdp::Subscription, cdp::Subscription), register: bool, within: Duration, tx: watch::Sender<Option<Outcome>>) {
    let deadline = tokio::time::sleep(within);
    tokio::pin!(deadline);
    let mut reapply = tokio::time::interval(REAPPLY);
    reapply.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let outcome = loop {
        tokio::select! {
            _ = &mut deadline => break Outcome::TimedOut,
            made = events.0.rx.recv() => break match (register, made) {
                (true, Some(e)) => webauthn::credential_of(&e).map(|c| Outcome::Registered(webauthn::report(c))).unwrap_or_else(|| Outcome::Failed("the browser reported a credential with nothing in it".into())),
                (true, None) => Outcome::Failed("the pane closed".into()),
                // A credential made during a sign-in step is not the step's: it is dropped with the authenticator.
                (false, _) => Outcome::Failed("the page made a new passkey while the step was for a sign-in: nothing was kept".into()),
            },
            asked = events.1.rx.recv() => break match (register, asked) {
                (false, Some(e)) => {
                    let id = webauthn::credential_of(&e).and_then(|c| c.get("credentialId")).and_then(Value::as_str).unwrap_or("").to_string();
                    let from_event = webauthn::credential_of(&e).map(webauthn::sign_count).unwrap_or(0);
                    // What the authenticator holds after the signature is the count to keep.
                    let held = webauthn::held(&mut cdp, &armed).await;
                    let after = held.iter().filter(|c| c.get("credentialId").and_then(Value::as_str) == Some(id.as_str())).map(webauthn::sign_count).max().unwrap_or(0);
                    Outcome::Asserted { sign_count: after.max(from_event) }
                }
                (false, None) => Outcome::Failed("the pane closed".into()),
                (true, _) => Outcome::Failed("the page asked for a signature while the step was for a registration: nothing was used".into()),
            },
            _ = reapply.tick(), if register => {
                let _ = webauthn::keep_to_es256(&mut cdp, &armed, true).await;
            }
        }
    };
    if register {
        let _ = webauthn::keep_to_es256(&mut cdp, &armed, false).await;
    }
    webauthn::tear_down(&mut cdp, &armed).await;
    drop(events);
    tracing::info!(outcome = outcome.name(), "[passkey] a step ended");
    let _ = tx.send(Some(outcome));
}

/// `POST /agentmux/browser/passkey_wait`.
pub async fn passkey_wait_route(State(_): State<Arc<AppState>>, Json(req): Json<WaitReq>) -> Reply {
    let Some(mut rx) = STEPS.lock().get(&req.block_id).cloned() else { return fail("no passkey step is armed on this pane".to_string()) };
    let waited = tokio::time::timeout(Duration::from_secs(MAX_SECONDS) + WAIT_SLACK, rx.wait_for(|o| o.is_some())).await;
    let outcome = match waited {
        Ok(Ok(o)) => o.clone().unwrap_or(Outcome::TimedOut),
        Ok(Err(_)) => Outcome::Failed("the step ended without a result".into()),
        Err(_) => Outcome::Failed("the step did not end in time".into()),
    };
    STEPS.lock().remove(&req.block_id);
    done(outcome.to_json())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_step_is_busy_until_it_has_an_outcome_and_a_finished_one_does_not_block_the_next() {
        let (tx, rx) = watch::channel(None);
        STEPS.lock().insert("pane-busy".into(), rx);
        assert!(busy("pane-busy"));
        tx.send(Some(Outcome::TimedOut)).unwrap();
        assert!(!busy("pane-busy"));
        assert!(!busy("pane-none"));
        STEPS.lock().remove("pane-busy");
    }

    #[test]
    fn an_outcome_is_told_with_a_registered_credential_and_a_sign_count_only_where_they_belong() {
        assert_eq!(Outcome::Asserted { sign_count: 4 }.to_json(), json!({ "outcome": "asserted", "sign_count": 4 }));
        assert_eq!(Outcome::TimedOut.to_json(), json!({ "outcome": "timeout" }));
        assert_eq!(Outcome::Failed("x".into()).to_json()["why"], "x");
        assert_eq!(Outcome::Registered(json!({ "rp_id": "a" })).to_json()["credential"]["rp_id"], "a");
    }
}

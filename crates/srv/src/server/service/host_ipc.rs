// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `host_ipc` service — the paired CEF host pushes its own CDP-automation
//! credentials (`ipc_port` + `ipc_token`, gating `/agentmux/browser/*` on
//! the host's own IPC server) here once, at the host's own startup, right
//! after it learns this srv instance's address. srv has no other way to
//! learn these values — the host generates `ipc_token` for itself and is
//! the sole source of truth.
//!
//! Backs the `/api/v1/ui/{screenshot,click,query}` proxy routes (agent-
//! facing UI automation). See `AppState::host_ipc`,
//! `crates/cef/src/client/helpers.rs::register_ipc_with_backend`, and
//! `docs/specs/SPEC_AGENT_UI_AUTOMATION_CLICK_SCREENSHOT_2026_08_18.md`.
//!
//! `Register` requires a third argument, a shared secret
//! (`AppState::host_reg_secret` / `AGENTMUX_HOST_REG_SECRET`) known only to
//! srv and the paired host — never to any agent — proving the caller is
//! really the host and not an agent process riding the same instance-wide
//! `X-AuthKey`. See `handle_register`'s doc comments for the full threat
//! model (reagent P0, PR #2662, 2026-08-19).

use agentmux_common::secret_eq::secret_eq;

use crate::backend::service::{WebCallType, WebReturnType};

use super::super::{AppState, HostIpc};

pub(super) async fn handle_host_ipc_service(state: &AppState, call: &WebCallType) -> WebReturnType {
    match call.method.as_str() {
        "Register" => handle_register(state, call).await,
        _ => WebReturnType::error(format!("unknown host_ipc method: {}", call.method)),
    }
}

/// Constant-time comparison of the caller-supplied secret against
/// `state.host_reg_secret`, via the same "HMAC then `Mac::verify_slice`"
/// idiom already used for the WhatsApp webhook signature check
/// (`messaging/whatsapp/webhook.rs`) rather than a manual `==`, so a
/// mismatch can't leak timing information about how many leading bytes
/// matched. Not signing anything meaningful — both sides already hold the
/// same static secret out-of-band (spawn-time env), so this is just a
/// constant-time equality check dressed as a one-shot MAC.
/// `pub(super)` so the `credential` service can reuse this exact check
/// rather than growing a second constant-time comparison — it gates on the
/// same `AGENTMUX_HOST_REG_SECRET` for the same reason (proving the caller
/// is the paired host, not an agent riding the shared `X-AuthKey`). The
/// NONCE below names host_ipc only because that was the first caller; it's
/// a locally-computed comparison salt on both sides of a single `==`, never
/// a wire format, so sharing it across callers is safe.
pub(super) fn secret_matches(known: &str, supplied: &str) -> bool {
    use hmac::{Hmac, Mac};
    use sha2::Sha256;

    const NONCE: &[u8] = b"agentmux-host-ipc-register-secret-compare-v1";
    let Ok(mut expected_mac) = Hmac::<Sha256>::new_from_slice(known.as_bytes()) else {
        return false;
    };
    expected_mac.update(NONCE);
    let expected = expected_mac.finalize().into_bytes();

    let Ok(mut supplied_mac) = Hmac::<Sha256>::new_from_slice(supplied.as_bytes()) else {
        return false;
    };
    supplied_mac.update(NONCE);
    supplied_mac.verify_slice(&expected).is_ok()
}

async fn handle_register(state: &AppState, call: &WebCallType) -> WebReturnType {
    let (port, token) = match registration_args(&call.args) {
        Ok(registration) => registration,
        Err(refusal) => return refusal,
    };
    if let Err(refusal) = check_host_secret(state, call.args.get(2).and_then(|v| v.as_str()).unwrap_or("")) {
        return refusal;
    }

    // The host reports its version here too (an optional fourth argument; an older host sends none).
    super::super::window_credential::note_host_version(call.args.get(3));

    // A conflicting re-registration is not rejected outright: srv survives a CEF host crash, and the relaunched
    // host legitimately gets a fresh ipc_port/ipc_token that must overwrite the dead registration. So the
    // registered host is probed on its own `/health`: alive, the claim is rejected (the hijack case);
    // unreachable, it is accepted (crash-restart recovery). An identical one is a no-op, with no probe.
    let mut guard = state.host_ipc.lock().await;
    if let Some(existing) = guard.as_ref() {
        if existing.port == port && secret_eq(existing.token.as_bytes(), token.as_bytes()) {
            return registered();
        }

        if registered_host_is_alive(state, existing.port).await {
            tracing::error!(
                existing_port = existing.port,
                attempted_port = port,
                "[host_ipc] REJECTED a conflicting Register call — the currently \
                 registered host is still alive and responding to /health. This is \
                 expected at most once as a benign startup race; if it recurs against a \
                 live host, something is attempting to hijack UI-automation credentials."
            );
            return WebReturnType::error(
                "host_ipc.Register: credentials already registered by a different, \
                 currently-live host",
            );
        }
        tracing::warn!(
            old_port = existing.port,
            new_port = port,
            "[host_ipc] previous registration's host is unreachable — accepting the new \
             registration (host crash-restart recovery)"
        );
    }

    *guard = Some(HostIpc { port, token });
    tracing::info!(port, "[host_ipc] registered CEF host CDP-automation credentials");
    drop(guard);
    reset_host_state(state);
    registered()
}

/// The answer to a registration that passed the host's secret: the window credential of this srv start, for the host to give the app's
/// page. Only a caller that proved the secret is answered with it.
fn registered() -> WebReturnType {
    WebReturnType::success(serde_json::json!({ "window_key": super::super::window_credential::window_key() }))
}

/// The port and token a Register call carries.
fn registration_args(args: &[serde_json::Value]) -> Result<(u16, String), WebReturnType> {
    let port = match args.first().and_then(|v| v.as_u64()) {
        Some(p) if p <= u16::MAX as u64 => p as u16,
        _ => return Err(WebReturnType::error("host_ipc.Register: args[0] must be a valid port number")),
    };
    let token = match args.get(1).and_then(|v| v.as_str()) {
        Some(t) if !t.is_empty() => t.to_string(),
        _ => return Err(WebReturnType::error("host_ipc.Register: args[1] must be a non-empty token string")),
    };
    Ok((port, token))
}

/// Whether the caller knows `AGENTMUX_HOST_REG_SECRET`, a credential known only to srv and the paired
/// host (never given to any agent).
///
/// `/agentmux/service` shares ONE instance-wide `X-AuthKey` across every caller, including agent-spawned
/// processes, and a spoofed re-registration would silently redirect every agent's
/// UIScreenshot/UIClick/UIQuery to an attacker-controlled endpoint for the rest of the session (#2662).
/// This is checked before the `state.host_ipc` None/Some branching in the caller: when it is `None` (every
/// srv startup, and after any `restart_backend` until the host re-registers) there is no existing
/// registration to probe liveness against, so without it ANY caller would win outright.
fn check_host_secret(state: &AppState, supplied_secret: &str) -> Result<(), WebReturnType> {
    match state.host_reg_secret.as_deref() {
        None => {
            tracing::error!(
                "[host_ipc] REJECTED a Register call — this srv instance has no \
                 AGENTMUX_HOST_REG_SECRET configured, so it cannot verify the caller \
                 is really the paired host. This should never happen in a normal \
                 launcher-managed or host-owned-spawn boot; check that whichever \
                 process spawned this srv instance set that env var."
            );
            Err(WebReturnType::error(
                "host_ipc.Register: srv has no host-registration secret configured — \
                 refusing to accept any registration",
            ))
        }
        Some(known) if secret_matches(known, supplied_secret) => Ok(()),
        Some(_) => {
            tracing::error!(
                "[host_ipc] REJECTED a Register call — args[2] did not match this srv \
                 instance's AGENTMUX_HOST_REG_SECRET. Either a caller without this \
                 credential (never an agent — always never given one) is attempting to \
                 spoof the host, or the caller is a genuine host that's out of sync with \
                 srv's current secret (e.g. after a srv recycle, which mints a fresh one)."
            );
            Err(WebReturnType::error(
                "host_ipc.Register: args[2] does not match this srv instance's \
                 host-registration secret",
            ))
        }
    }
}

/// Whether the host registered on `port` still answers its own `/health`.
async fn registered_host_is_alive(state: &AppState, port: u16) -> bool {
    state
        .local_http_client
        .get(format!("http://127.0.0.1:{}/health", port))
        .timeout(std::time::Duration::from_millis(750))
        .send()
        .await
        .map(|r| r.status().is_success())
        .unwrap_or(false)
}

/// A new (or restarted) host knows nothing of which panes agents own: send
/// it the whole set; and the popup windows srv knew of are gone or
/// unknown, so their records and strips go
/// (SPEC_BROWSER_PANE_NATIVE_POPUPS_AGENT_DRIVEN_2026_10_08.md §3–§4).
fn reset_host_state(state: &AppState) {
    crate::server::browser_owner::changed().notify_one();
    crate::server::ui_handoff_handlers::reset_popup_windows(state);
    // A bypass never outlives srv: clear a strip saved with a pane from before.
    crate::server::browser_bypass::reset_strips(state);
    // Nor does an action log or a pause: clear ones saved with a pane.
    crate::server::browser_actions::reset_strips(state);
    reset_signins(state);
}

/// Nor does a held sign-in, a page's list of saved ones, a strong password it
/// offered, or an agent's sign-in notice: clear the ones saved with a pane.
fn reset_signins(state: &AppState) {
    crate::server::browser_signin_offer::reset_bars(state);
    crate::server::browser_signin_fill::reset_lists(state);
    crate::server::browser_signup::reset_offers(state);
    crate::server::browser_signin_list::reset(state);
    crate::server::browser_signin::reset_notices(state);
    crate::server::vault_agent_grant::migrate_signin_names(state);
}

#[cfg(test)]
#[path = "host_ipc_tests.rs"]
mod tests;

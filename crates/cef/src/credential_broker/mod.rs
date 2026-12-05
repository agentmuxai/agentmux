// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Credential-isolated browser-pane auto-fill.
//!
//! Orchestrates `on_auth_credentials` (`client::crash_recovery`) against
//! the srv-side `credential` service (identity resolve → keychain lookup)
//! and, when a stored credential exists, a human-approval subwindow
//! (never a `<Modal>` — see [`approval`]'s doc comment and the plan's
//! "Why this shape" for why a `<Modal>` would leak the Approve control to
//! any agent's `UIQuery`/`UIClick`, not just the one whose credential is
//! being approved). See `docs/status/majestic-painting-minsky` plan.
//!
//! Every failure mode here — srv unreachable, keychain error, no stored
//! credential, window-creation failure — falls through to the existing,
//! unmodified `browser-pane-auth-required` prompt. This module can only
//! ever make auth *more* automatic, never break the baseline flow.

pub mod approval;

use agentmux_common::AUTH_KEY_HEADER;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde::Deserialize;
use tokio::runtime::Handle;

use crate::state::AppState;

/// Installed once from `main.rs`, alongside `browser_pane::auth`'s own
/// handle — CEF invokes `on_auth_credentials` on its IO thread, which has
/// no `Handle::current()`, so a bare `tokio::spawn` there would panic.
/// [`approval`]'s TTL timer shares this same handle via [`runtime_handle`]
/// rather than keeping a second copy.
static TOKIO_HANDLE: OnceLock<Handle> = OnceLock::new();

pub fn set_runtime_handle(h: Handle) {
    let _ = TOKIO_HANDLE.set(h);
}

pub(crate) fn runtime_handle() -> Option<Handle> {
    TOKIO_HANDLE.get().cloned()
}

/// Closes an approval subwindow by label. Installed once from `lib.rs`
/// alongside [`set_runtime_handle`], for the same reason a handle is: the
/// paths that need to close a window (notably [`approval`]'s TTL timer)
/// run on tasks that hold neither `AppState` nor a window handle.
///
/// A hook rather than a direct `commands::window` call from [`approval`] so
/// that module keeps its stated design property — it holds `window_id`
/// strings and nothing else, with no dependency on window management.
type WindowCloser = Box<dyn Fn(&str) + Send + Sync + 'static>;
static WINDOW_CLOSER: OnceLock<WindowCloser> = OnceLock::new();

pub fn set_window_closer(f: impl Fn(&str) + Send + Sync + 'static) {
    let _ = WINDOW_CLOSER.set(Box::new(f));
}

/// Best-effort — a failure (or a closer that was never installed) leaves a
/// dead window for the human to close, which is strictly better than the
/// previous behaviour of always leaving it. Never propagates: every caller
/// is on a cleanup path where there is nothing useful to do with an error.
pub(crate) fn close_approval_window(window_id: &str) {
    match WINDOW_CLOSER.get() {
        Some(f) => f(window_id),
        None => tracing::error!(
            "[credential-broker] no window closer installed; approval subwindow {} will \
             be left open. Did lib.rs call credential_broker::set_window_closer?",
            window_id
        ),
    }
}

/// srv is on the same machine (`127.0.0.1`) — a slow/unreachable srv must
/// never add a long stall to auth challenges that have no stored
/// credential at all (the overwhelming common case, now sitting in this
/// module's critical path for every challenge, not just ones this feature
/// actually helps). 3s comfortably covers a legitimately slow keychain
/// prompt (e.g. an OS consent dialog) without making a genuinely dead srv
/// feel like a hang.
const SRV_CALL_TIMEOUT: Duration = Duration::from_secs(3);

/// The origin a saved sign-in is matched against: the server that answered 401, the challenger, and never the page that
/// asked for the resource. CEF names the challenger twice, as `host` and `port` and inside `origin_url`; a first use
/// writes a realm onto a login for that origin, so the two must agree. When they do not (a page on one site whose
/// subresource on another raised the challenge, if `origin_url` names the page), the origin is rebuilt from the
/// challenger's own host and port (with the scheme `origin_url` has), so a login saved for the page's site is never
/// offered for another server's challenge. A proxy's challenge keeps what CEF gave (its sign-ins are never a first use).
pub(crate) fn challenger_origin(origin_url: &str, host: &str, port: i32, is_proxy: bool) -> String {
    if is_proxy {
        return origin_url.to_string();
    }
    let bare = |h: &str| h.trim_start_matches('[').trim_end_matches(']').to_ascii_lowercase();
    let Ok(u) = reqwest::Url::parse(origin_url) else { return String::new() };
    let same_host = u.host_str().is_some_and(|h| bare(h) == bare(host));
    let same_port = port <= 0 || u.port_or_known_default().map(i32::from) == Some(port);
    if same_host && same_port {
        return origin_url.to_string();
    }
    tracing::warn!("[credential-broker] the challenge's origin names another server than its host and port: the origin is the challenger's");
    let host = if host.contains(':') && !host.starts_with('[') { format!("[{host}]") } else { host.to_string() };
    let default = match u.scheme() {
        "https" => 443,
        "http" => 80,
        _ => -1,
    };
    if port <= 0 || port == default {
        format!("{}://{host}", u.scheme())
    } else {
        format!("{}://{host}:{port}", u.scheme())
    }
}

/// Entry point called from `on_auth_credentials` right after it parks the
/// CEF `AuthCallback` in `browser_pane::auth` (unchanged). Spawns the
/// async identity-resolve → keychain-lookup → (approval-window | fall
/// through) sequence; `on_auth_credentials` itself still returns
/// synchronously to CEF regardless of what this decides.
pub fn on_auth_challenge(
    state: Arc<AppState>,
    request_id: String,
    block_id: String,
    origin: String,
    host: String,
    port: i32,
    realm: String,
    is_proxy: bool,
) {
    match runtime_handle() {
        Some(handle) => {
            handle.spawn(run_challenge(state, request_id, block_id, origin, host, port, realm, is_proxy));
        }
        None => {
            tracing::error!(
                "[credential-broker] tokio handle not installed — falling through to the \
                 manual prompt for request_id {}. Did main.rs call \
                 credential_broker::set_runtime_handle?",
                request_id
            );
            fall_through_to(&state, &block_id, &request_id, &origin, &host, port, &realm, is_proxy);
        }
    }
}

/// No saved sign-in could answer: the prompt for the person, and an agent driving the pane is told so (the page stays
/// blank while the prompt waits, and there is nothing the agent can do to answer it). A person's pane is told nothing.
fn fall_through_noticed(state: &Arc<AppState>, block_id: &str, request_id: &str, origin: &str, host: &str, port: i32, realm: &str, is_proxy: bool) {
    crate::client::agent_notice::auth_notice(state, block_id, "auth_required", origin, host, port, realm, is_proxy);
    fall_through_to(state, block_id, request_id, origin, host, port, realm, is_proxy);
}

/// A re-challenge for the exact same protection space shortly after we auto-filled it means the stored credential was
/// wrong (CEF gives no "auth succeeded" signal to hook — this is the only observable proxy). In a pane the person uses,
/// delete it and fall through rather than looping the same bad credential forever. In a pane an agent drives, the entry is
/// the person's and nobody is there to retype it: it is NOT deleted on one refusal; the agent is told the site refused it
/// (a stale password), and the site's own 401 shows.
async fn refused_again(
    state: &Arc<AppState>,
    request_id: &str,
    block_id: &str,
    identity_id: &str,
    origin: &str,
    host: &str,
    port: i32,
    realm: &str,
    is_proxy: bool,
) {
    // The site asked again right after the answer: a first use at this prompt is not recorded (srv writes a realm only
    // when nothing asked again), in a pane an agent drives as in one the person uses.
    let _ = call_credential_service(
        state,
        "Rechallenged",
        serde_json::json!({ "identity_id": identity_id, "origin": origin, "realm": realm, "is_proxy": is_proxy }),
    )
    .await;
    if crate::client::agent_notice::drives(state, block_id) {
        crate::client::agent_notice::auth_notice(state, block_id, "auth_refused", origin, host, port, realm, is_proxy);
        if let Some(cb) = crate::browser_pane::auth::take(request_id) {
            use cef::ImplAuthCallback;
            cb.cancel();
        }
        return;
    }
    tracing::info!(
        "[credential-broker] re-challenge within {:?} of an auto-fill for origin={} — \
         treating the stored credential as wrong; deleting and falling through",
        recent_fill::WINDOW,
        origin,
    );
    let _ = call_credential_service(
        state,
        "Delete",
        serde_json::json!({
            "identity_id": identity_id, "origin": origin, "realm": realm, "is_proxy": is_proxy,
        }),
    )
    .await;
    fall_through_noticed(state, block_id, request_id, origin, host, port, realm, is_proxy);
}

/// Tell an agent driving the pane of one parked request what became of the saved sign-in the person was asked about.
pub(crate) fn tell_parked(state: &Arc<AppState>, p: &approval::ParkedRequest, kind: &'static str, r: &approval::ResolvedApproval) {
    crate::client::agent_notice::auth_notice(state, &p.block_id, kind, &r.origin, &r.host, r.port, &r.realm, r.is_proxy);
}

/// The approval could not be used (its secret could not be read): every parked request gets the ordinary prompt, one per
/// originating pane.
pub(crate) fn fall_through_resolved(state: &Arc<AppState>, r: &approval::ResolvedApproval) {
    for p in &r.auth_requests {
        fall_through_noticed(state, &p.block_id, &p.request_id, &r.origin, &r.host, r.port, &r.realm, r.is_proxy);
    }
}

/// The person said yes (in the approval window, or earlier by choosing "always" for this agent): read the secret, answer
/// every parked request riding the approval with it, and tell an agent driving a pane that it was answered.
pub(crate) async fn answer_approved(state: &Arc<AppState>, resolved: &approval::ResolvedApproval) {
    match fill_credential(state, &resolved.identity_id, &resolved.origin, &resolved.realm, resolved.is_proxy).await {
        Ok((username, password)) => {
            use cef::ImplAuthCallback;
            let u = cef::CefString::from(username.as_str());
            let p = cef::CefString::from(password.as_str());
            for parked in &resolved.auth_requests {
                if let Some(cb) = crate::browser_pane::auth::take(&parked.request_id) {
                    cb.cont(Some(&u), Some(&p));
                    tell_parked(state, parked, "auth_answered", resolved);
                }
            }
        }
        Err(e) => {
            // The secret could not be read after the yes (deleted meanwhile, keychain or srv failure). Cancelling would
            // leave a bare 401 with no way to type credentials, worse than before this feature (#2824). So keep every
            // callback parked and show the ordinary prompt once per originating pane; it resolves the same callbacks.
            tracing::warn!(
                "[credential-broker] Fill failed: {e} — falling {} parked auth request(s) through to the manual prompt",
                resolved.auth_requests.len(),
            );
            fall_through_resolved(state, resolved);
        }
    }
}

/// Whether the Vault's Lookup answer says the person already chose "always" for this agent and profile, so no per-use
/// approval window is shown. Anything other than the exact word `granted` (a missing field, `ask`, a typo) asks the
/// person as before.
///
/// Never for a first use ([`is_first_use`]): that answer is the person's "Allow once" or nothing, whatever an earlier
/// "Always" said, so a `granted` that comes with `first_use` is read as a question.
fn is_granted(lookup: &serde_json::Value) -> bool {
    lookup.get("approval").and_then(|v| v.as_str()) == Some("granted") && !is_first_use(lookup)
}

/// Whether the Vault's Lookup answer is the login that names no realm yet answering the first prompt it meets: the
/// approval window then says whose box this is, and offers "Allow once" and "Deny" only.
fn is_first_use(lookup: &serde_json::Value) -> bool {
    lookup.get("first_use").and_then(|v| v.as_bool()) == Some(true)
}

/// The person already chose "always" for this agent and profile: answer the prompt now, with no window. A request for a
/// protection space whose approval window is already open rides that window instead of racing it.
async fn answer_granted(
    state: &Arc<AppState>,
    identity_id: &str,
    origin: &str,
    host: &str,
    port: i32,
    realm: &str,
    is_proxy: bool,
    request_id: String,
    block_id: String,
) {
    match approval::reserve_or_join(identity_id, origin, host, port, realm, is_proxy, request_id, block_id) {
        approval::Reservation::Joined => {}
        approval::Reservation::New { approval_id } => {
            // Taken at once, so a challenge that joined in the meantime is answered with this one.
            if let Some(resolved) = approval::take(&approval_id) {
                answer_approved(state, &resolved).await;
            }
        }
    }
}

async fn run_challenge(
    state: Arc<AppState>,
    request_id: String,
    block_id: String,
    origin: String,
    host: String,
    port: i32,
    realm: String,
    is_proxy: bool,
) {
    let fall_through = || fall_through_noticed(&state, &block_id, &request_id, &origin, &host, port, &realm, is_proxy);

    let identity_id = match call_credential_service(
        &state,
        "ResolveIdentity",
        serde_json::json!({ "block_id": block_id }),
    )
    .await
    {
        Ok(data) => data
            .get("identity_id")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        Err(e) => {
            tracing::warn!("[credential-broker] ResolveIdentity failed: {e} — falling through");
            fall_through();
            return;
        }
    };
    if identity_id.is_empty() {
        // No identity bound to this pane's instance — nothing to look up.
        fall_through();
        return;
    }

    // A re-challenge for the exact same protection space shortly after we
    // auto-filled it means the stored credential was wrong (CEF gives no
    // "auth succeeded" signal to hook — this is the only observable
    // proxy). Delete it and fall through rather than looping the same bad
    // credential forever.
    let recent_key = recent_fill::key(&identity_id, &origin, &realm, is_proxy);
    if recent_fill::take_if_recent(&recent_key) {
        refused_again(&state, &request_id, &block_id, &identity_id, &origin, &host, port, &realm, is_proxy).await;
        return;
    }

    let lookup = match call_credential_service(
        &state,
        "Lookup",
        serde_json::json!({
            "identity_id": identity_id, "origin": origin, "realm": realm, "is_proxy": is_proxy,
        }),
    )
    .await
    {
        Ok(data) => data,
        Err(e) => {
            tracing::warn!("[credential-broker] Lookup failed: {e} — falling through");
            fall_through();
            return;
        }
    };
    let found = lookup.get("found").and_then(|v| v.as_bool()).unwrap_or(false);
    if !found {
        fall_through();
        return;
    }
    if is_granted(&lookup) {
        answer_granted(&state, &identity_id, &origin, &host, port, &realm, is_proxy, request_id.clone(), block_id.clone()).await;
        return;
    }
    let masked_username = lookup.get("username").and_then(|v| v.as_str()).unwrap_or("").to_string();
    // The person's yes is asked (below); an agent driving the pane is told that is what the page waits for.
    crate::client::agent_notice::auth_notice(&state, &block_id, "auth_waiting_approval", &origin, &host, port, &realm, is_proxy);

    match approval::reserve_or_join(
        &identity_id,
        &origin,
        &host,
        port,
        &realm,
        is_proxy,
        request_id.clone(),
        block_id.clone(),
    ) {
        approval::Reservation::Joined => {
            tracing::info!(
                "[credential-broker] request_id {} joined an already-pending approval for \
                 origin={}",
                request_id,
                origin,
            );
        }
        approval::Reservation::New { approval_id } => {
            match open_approval_window(&state, &block_id, &approval_id, &origin, &realm, is_proxy, &masked_username, is_first_use(&lookup))
            {
                Ok(window_id) => {
                    // The reservation can be cancelled (pane closed) or time
                    // out during `open_approval_window`'s synchronous gap —
                    // no lock is held across it. If that happened, the window
                    // now belongs to nothing: `cancel_for_window` can't match
                    // it, the decide-handler's `take` returns `None`, and the
                    // TTL entry is already gone — so nothing else will ever
                    // close it (reagent P1 on PR #2824). Close it here, and
                    // fall this request through to the manual prompt rather
                    // than leaving it parked for a decision that can no
                    // longer be made.
                    if !approval::finalize_window(&approval_id, window_id.clone()) {
                        close_approval_window(&window_id);
                        fall_through();
                    }
                }
                Err(e) => {
                    // Fall through EVERY request riding this reservation, not
                    // just our own. Another same-protection-space challenge can
                    // join on a different Tokio worker while
                    // `open_approval_window` runs (no lock is held across it),
                    // and it may belong to a different pane — so each needs a
                    // prompt addressed to its own `block_id`. Discarding
                    // `abandon`'s return value left those joined requests
                    // parked with no prompt until `browser_pane::auth`'s TTL
                    // fired (codex P2 / reagent P2 on PR #2824).
                    tracing::warn!(
                        "[credential-broker] failed to open approval window for origin={}: {e} \
                         — falling through",
                        origin,
                    );
                    let mut parked = approval::abandon(&approval_id);
                    // `abandon` returns nothing if the entry was already gone
                    // (pane closed / TTL) during the window-creation gap. Our
                    // own request still needs its prompt either way, and must
                    // not be prompted twice if it is in the list.
                    if !parked.iter().any(|p| p.request_id == request_id) {
                        parked.push(approval::ParkedRequest {
                            request_id: request_id.clone(),
                            block_id: block_id.clone(),
                        });
                    }
                    for p in &parked {
                        fall_through_to(&state, &p.block_id, &p.request_id, &origin, &host, port, &realm, is_proxy);
                    }
                }
            }
        }
    }
}

/// Emit the same `browser-pane-auth-required` event `on_auth_credentials`
/// emitted unconditionally before this feature existed — the unmodified
/// baseline path, reached from every early-return above.
pub(crate) fn fall_through_to(
    state: &Arc<AppState>,
    block_id: &str,
    request_id: &str,
    origin: &str,
    host: &str,
    port: i32,
    realm: &str,
    is_proxy: bool,
) {
    crate::events::emit_event_to_top_level_windows(
        state,
        "browser-pane-auth-required",
        &serde_json::json!({
            "block_id": block_id,
            "request_id": request_id,
            "origin": origin,
            "host": host,
            "port": port,
            "realm": realm,
            "is_proxy": is_proxy,
        }),
    );
}

/// Open the credential-approval subwindow, a genuinely separate top-level
/// CEF window/DOM (never a `<Modal>`) — see this module's own doc comment
/// for why. Parented to whichever top-level window currently owns
/// `block_id`, so it closes along with that window
/// (`client::lifecycle::on_before_close` → `approval::cancel_for_window`,
/// wired in a follow-up commit) if the human never decides.
fn open_approval_window(
    state: &Arc<AppState>,
    block_id: &str,
    approval_id: &str,
    origin: &str,
    realm: &str,
    is_proxy: bool,
    masked_username: &str,
    first_use: bool,
) -> Result<String, String> {
    let parent_label = state
        .browser_pane_window_label(block_id)
        .ok_or_else(|| format!("no owning window found for block {block_id}"))?;

    let meta = serde_json::json!({
        "approval_id": approval_id,
        "origin": origin,
        "realm": realm,
        "is_proxy": is_proxy,
        "masked_username": masked_username,
        "first_use": first_use,
    })
    .to_string();

    let result = crate::commands::window::open_subwindow(
        state,
        parent_label,
        Some(crate::commands::window::CREDENTIAL_APPROVAL_VIEW),
        Some(&meta),
    )?;
    result
        .as_str()
        .map(|s| s.to_string())
        .ok_or_else(|| "open_subwindow returned a non-string window label".to_string())
}

/// Called once a human approves in the subwindow, right before `cb.cont()`
/// — the ONE place a plaintext password crosses into this process. Marks
/// the protection space as "recently filled" so a fast re-challenge (a
/// wrong saved credential) is recognized by [`run_challenge`] above.
pub async fn fill_credential(
    state: &Arc<AppState>,
    identity_id: &str,
    origin: &str,
    realm: &str,
    is_proxy: bool,
) -> Result<(String, String), String> {
    let data = call_credential_service(
        state,
        "Fill",
        serde_json::json!({
            "identity_id": identity_id, "origin": origin, "realm": realm, "is_proxy": is_proxy,
        }),
    )
    .await?;
    let username = data
        .get("username")
        .and_then(|v| v.as_str())
        .ok_or("credential.Fill: response missing username")?
        .to_string();
    let password = data
        .get("password")
        .and_then(|v| v.as_str())
        .ok_or("credential.Fill: response missing password")?
        .to_string();
    recent_fill::mark(recent_fill::key(identity_id, origin, realm, is_proxy));
    Ok((username, password))
}

/// Called from the `browser_pane_auth_save` IPC handler after a human
/// manually submits credentials with the "save this credential" checkbox
/// checked (`frontend/app/view/browser/use-browser-auth.ts`). Resolves
/// `block_id` → `identity_id` itself rather than requiring the caller to
/// — the renderer never learns `identity_id`, only `block_id`.
pub async fn save_credential(
    state: &Arc<AppState>,
    block_id: &str,
    origin: &str,
    realm: &str,
    is_proxy: bool,
    username: &str,
    password: &str,
) -> Result<(), String> {
    let identity_id = call_credential_service(state, "ResolveIdentity", serde_json::json!({ "block_id": block_id }))
        .await?
        .get("identity_id")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if identity_id.is_empty() {
        return Err("no identity bound to this pane — nothing to save the credential under".to_string());
    }
    call_credential_service(
        state,
        "Save",
        serde_json::json!({
            "identity_id": identity_id, "origin": origin, "realm": realm, "is_proxy": is_proxy,
            "username": username, "password": password,
        }),
    )
    .await?;
    Ok(())
}

#[derive(Deserialize)]
struct WebReturn {
    success: bool,
    error: Option<String>,
    data: Option<serde_json::Value>,
}

fn http_client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(agentmux_common::local_http::client)
}

/// POST `{"service": "credential", "method": ..., "args": [args0, secret]}`
/// to `/agentmux/service`, same endpoint + `X-AuthKey` auth
/// `client::helpers::backend_close_window` already uses for this
/// direction — async via `reqwest` here rather than that raw-TCP style,
/// since this call site is already fully async (unlike
/// `backend_close_window`'s non-async caller).
///
/// `args[1]` is `AGENTMUX_HOST_REG_SECRET` — srv rejects every method on
/// this service without it. `X-AuthKey` alone is NOT sufficient and must
/// never be treated as such here: it's injected into every agent's own
/// environment, so gating on it alone let any agent `curl` the plaintext
/// password straight out of `credential.Fill` (reagent P0 on PR #2824).
/// See `crates/srv/src/server/service/credential.rs`'s module doc.
///
/// Sent as a positional arg rather than a header to match
/// `host_ipc.Register`'s existing shape (`args[2]` there), keeping both
/// host→srv host-proving calls in one idiom.
async fn call_credential_service(
    state: &Arc<AppState>,
    method: &str,
    args0: serde_json::Value,
) -> Result<serde_json::Value, String> {
    call_host_only_service(state, "credential", method, args0, SRV_CALL_TIMEOUT).await
}

/// srv's service URL. The launcher hands the host a bare `host:port` (`127.0.0.1:29705`), which is no URL for
/// an HTTP client: it needs the scheme in front.
fn service_url(web_endpoint: &str) -> String {
    let base = web_endpoint.trim_end_matches('/');
    if base.contains("://") {
        format!("{base}/agentmux/service")
    } else {
        format!("http://{base}/agentmux/service")
    }
}

/// POST `{"service": service, "method": ..., "args": [args0, secret]}` to
/// srv's `/agentmux/service` — for srv services gated on the host secret
/// (`credential`). See [`call_credential_service`] for why
/// the secret, not `X-AuthKey`, is what proves the caller is the host.
pub(crate) async fn call_host_only_service(
    state: &Arc<AppState>,
    service: &str,
    method: &str,
    args0: serde_json::Value,
    timeout: Duration,
) -> Result<serde_json::Value, String> {
    let web_endpoint = state.backend_endpoints.lock().web_endpoint.clone();
    if web_endpoint.is_empty() {
        return Err("backend web_endpoint not yet configured".to_string());
    }
    let auth_key = state.auth_key.lock().clone();
    let host_reg_secret = state.host_reg_secret.lock().clone();
    if host_reg_secret.is_empty() {
        // Every credential caller falls through to the manual prompt on
        // Err, so failing here degrades to "no auto-fill" rather than
        // breaking auth — the same posture as every other failure mode in
        // this feature.
        return Err(format!(
            "{service}.{method}: host has no AGENTMUX_HOST_REG_SECRET — cannot prove \
             host identity to srv"
        ));
    }
    let url = service_url(&web_endpoint);
    let body = serde_json::json!({
        "service": service,
        "method": method,
        "args": [args0, host_reg_secret],
        "uicontext": serde_json::Value::Null,
    });

    let resp = http_client()
        .post(&url)
        .header(AUTH_KEY_HEADER, auth_key)
        .json(&body)
        .timeout(timeout)
        .send()
        .await
        .map_err(|e| format!("{service}.{method}: request failed: {e}"))?;

    if !resp.status().is_success() {
        return Err(format!("{service}.{method}: HTTP {}", resp.status()));
    }

    let parsed: WebReturn = resp
        .json()
        .await
        .map_err(|e| format!("{service}.{method}: bad response body: {e}"))?;
    if !parsed.success {
        return Err(parsed.error.unwrap_or_else(|| format!("{service}.{method}: unknown error")));
    }
    Ok(parsed.data.unwrap_or(serde_json::Value::Null))
}

/// Short-TTL "this protection space was just auto-filled" marker, used
/// only to detect a wrong stored credential (see [`run_challenge`]'s use
/// of `take_if_recent`). Deliberately separate from [`approval`]'s
/// registry — different lifetime (survives past the approval itself,
/// which is already resolved and gone by the time this matters) and
/// different key shape (no request/window association at all, just a
/// timestamp per protection space).
mod recent_fill {
    use super::*;

    pub const WINDOW: Duration = Duration::from_secs(15);

    fn marks() -> &'static Mutex<HashMap<String, Instant>> {
        static CELL: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
        CELL.get_or_init(|| Mutex::new(HashMap::new()))
    }

    /// Not a cryptographic key — just a namespaced join of fields already
    /// scoped by identity_id (unlike `browser_credential_store::account_key`,
    /// this key never leaves the process, so delimiter-collision hardening
    /// isn't worth the extra complexity here; a false-positive collision
    /// only ever causes an extra fall-through prompt, never a credential
    /// leak).
    pub fn key(identity_id: &str, origin: &str, realm: &str, is_proxy: bool) -> String {
        format!("{identity_id}\u{0}{origin}\u{0}{realm}\u{0}{is_proxy}")
    }

    pub fn mark(key: String) {
        marks().lock().insert(key, Instant::now());
    }

    /// If `key` was marked within the last [`WINDOW`], consume the mark
    /// (so a THIRD challenge doesn't also read as "recent") and return
    /// true. Also opportunistically drops any other stale entries so this
    /// map can't grow unbounded across a long session.
    pub fn take_if_recent(key: &str) -> bool {
        let mut g = marks().lock();
        let now = Instant::now();
        g.retain(|_, t| now.duration_since(*t) < WINDOW);
        g.remove(key).is_some()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_service_url_has_a_scheme_whether_or_not_the_endpoint_does() {
        for endpoint in ["127.0.0.1:29705", "127.0.0.1:29705/", "http://127.0.0.1:29705", "http://127.0.0.1:29705/"] {
            let url = super::service_url(endpoint);
            assert_eq!(url, "http://127.0.0.1:29705/agentmux/service", "{endpoint}");
            assert!(reqwest::Url::parse(&url).is_ok(), "{url}");
        }
        assert!(reqwest::Url::parse("127.0.0.1:29705/agentmux/service").is_err(), "the bare form is what failed to build");
    }

    #[test]
    fn the_origin_matched_is_the_server_that_answered_401_and_never_the_page_that_asked() {
        use super::challenger_origin as c;
        assert_eq!(c("https://site-a.example.com", "site-a.example.com", 443, false), "https://site-a.example.com");
        assert_eq!(c("https://Site-A.example.com:443/login?x=1", "site-a.example.com", 443, false), "https://Site-A.example.com:443/login?x=1");
        assert_eq!(c("http://127.0.0.1:8080/", "127.0.0.1", 8080, false), "http://127.0.0.1:8080/");
        assert_eq!(c("http://[::1]:8080/", "::1", 8080, false), "http://[::1]:8080/");
        // A page on A whose subresource on B raised the challenge: whichever of the two CEF names, B's login is the only
        // one that could answer, and A's is never offered for it.
        assert_eq!(c("https://site-a.example.com/", "site-b.example.com", 443, false), "https://site-b.example.com");
        assert_eq!(c("https://site-a.example.com/", "site-b.example.com", 8443, false), "https://site-b.example.com:8443");
        assert_eq!(c("https://site-b.example.com:8443/", "site-b.example.com", 443, false), "https://site-b.example.com");
        assert_eq!(c("http://site-a.example.com/", "::1", 8080, false), "http://[::1]:8080");
        assert_eq!(c("https://site-a.example.com.site-b.example.com", "site-a.example.com", 443, false), "https://site-a.example.com");
        assert_eq!(c("not a url", "site-a.example.com", 443, false), "");
        assert_eq!(c("", "site-a.example.com", 443, false), "");
        // A proxy's challenge is passed on as it came.
        assert_eq!(c("https://site-a.example.com/", "proxy.example.net", 3128, true), "https://site-a.example.com/");
    }

    #[test]
    fn only_the_word_granted_skips_the_approval_window() {
        let a = |v: serde_json::Value| super::is_granted(&v);
        assert!(a(serde_json::json!({ "found": true, "approval": "granted" })));
        assert!(!a(serde_json::json!({ "found": true, "approval": "ask" })));
        assert!(!a(serde_json::json!({ "found": true })), "an older srv sends no field: the person is asked");
        assert!(!a(serde_json::json!({ "found": true, "approval": "Granted" })));
        assert!(!a(serde_json::json!({ "found": true, "approval": true })));
    }

    #[test]
    fn a_first_use_is_always_asked_about_even_when_srv_says_granted() {
        let a = |v: serde_json::Value| super::is_granted(&v);
        assert!(!a(serde_json::json!({ "found": true, "approval": "granted", "first_use": true })));
        assert!(a(serde_json::json!({ "found": true, "approval": "granted", "first_use": false })));
        assert!(super::is_first_use(&serde_json::json!({ "first_use": true })));
        for not in [serde_json::json!({}), serde_json::json!({ "first_use": false }), serde_json::json!({ "first_use": "true" }), serde_json::json!({ "first_use": 1 })] {
            assert!(!super::is_first_use(&not), "{not}");
        }
    }

    use super::recent_fill;

    #[test]
    fn recent_fill_marks_and_consumes_once() {
        let key = recent_fill::key("id", "https://a", "realm", false);
        assert!(!recent_fill::take_if_recent(&key), "unmarked key must not read as recent");
        recent_fill::mark(key.clone());
        assert!(recent_fill::take_if_recent(&key), "marked key must read as recent");
        assert!(!recent_fill::take_if_recent(&key), "take_if_recent must consume the mark");
    }

    #[test]
    fn recent_fill_key_distinguishes_protection_spaces() {
        let a = recent_fill::key("id", "https://a", "realm", false);
        let b = recent_fill::key("id", "https://b", "realm", false);
        assert_ne!(a, b);
    }
}

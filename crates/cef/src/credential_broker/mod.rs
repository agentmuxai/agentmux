// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Credential-isolated browser-pane auto-fill.
//!
//! Orchestrates `on_auth_credentials` (`client::crash_recovery`) against
//! the srv-side `credential` service (identity resolve → keychain lookup)
//! and, when a stored credential exists, a panel inside the browser pane
//! that asked (`data-operator-only`, so an agent's query cannot press
//! Approve). A remembered yes is a tag on that sign-in, not the password.
//! See `docs/status/majestic-painting-minsky` plan.
//!
//! Every failure mode here — srv unreachable, keychain error, no stored
//! credential, window-creation failure — falls through to the existing,
//! unmodified `browser-pane-auth-required` prompt. This module can only
//! ever make auth *more* automatic, never break the baseline flow.

pub mod approval;
pub(crate) mod challenge_kind;
mod ask;
mod remembered;
mod settle;

pub(crate) use ask::{clear_in, close_surface, decide, pending};
pub(crate) use settle::{boxes_settled, on_navigation, page_moved_on, submit_from_box};
pub(crate) use remembered::from_ipc as remembered_from_ipc;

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
/// async identity-resolve → keychain-lookup → (panel in the pane | fall
/// through) sequence; `on_auth_credentials` itself still returns
/// synchronously to CEF regardless of what this decides. `subresource`
/// was decided on the CEF thread, while the browser was still valid.
pub fn on_auth_challenge(
    state: Arc<AppState>,
    request_id: String,
    block_id: String,
    origin: String,
    host: String,
    port: i32,
    realm: String,
    is_proxy: bool,
    subresource: bool,
) {
    match runtime_handle() {
        Some(handle) => {
            handle.spawn(run_challenge(
                state, request_id, block_id, origin, host, port, realm, is_proxy, subresource, Instant::now(),
            ));
        }
        None => {
            tracing::error!(
                "[credential-broker] tokio handle not installed — falling through to the \
                 manual prompt for request_id {}. Did main.rs call \
                 credential_broker::set_runtime_handle?",
                request_id
            );
            if subresource {
                ask::quiet_cancel(&request_id, &origin);
            } else {
                fall_through_to(&state, &block_id, &request_id, &origin, &host, port, &realm, is_proxy);
            }
        }
    }
}

/// No saved sign-in could answer: the prompt for the person, and an agent driving the pane is told so (the page stays
/// blank while the prompt waits, and there is nothing the agent can do to answer it). A person's pane is told nothing.
fn fall_through_noticed(state: &Arc<AppState>, block_id: &str, request_id: &str, origin: &str, host: &str, port: i32, realm: &str, is_proxy: bool) {
    // The page moved on while the Vault was asked.
    if !crate::browser_pane::auth::is_parked(request_id) {
        return;
    }
    crate::client::agent_notice::auth_notice(state, block_id, "auth_required", origin, host, port, realm, is_proxy);
    fall_through_to(state, block_id, request_id, origin, host, port, realm, is_proxy);
}

/// A re-challenge for the exact same protection space shortly after we auto-filled it means the stored credential was
/// wrong (CEF gives no "auth succeeded" signal to hook — this is the only observable proxy). In a pane the person uses,
/// show the ordinary prompt rather than sending the same password forever. In a pane an agent drives, the entry is
/// the person's and nobody is there to retype it: it is NOT deleted on one refusal; the agent is told the site refused it
/// (a stale password), and the site's own 401 shows. In both, srv marks the sign-in refused (it stays in the Vault, not
/// offered again), so the question does not come back for the same bad password.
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
        "[credential-broker] origin={origin} asked again after its saved login was sent — \
         marking it refused (it stays in the Vault) and showing the ordinary prompt",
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

/// The panes of `requests` whose own request still waits for its answer.
fn panes_still_waiting(requests: &[approval::ParkedRequest], is_parked: impl Fn(&str) -> bool) -> Vec<&str> {
    requests.iter().filter(|p| is_parked(&p.request_id)).map(|p| p.block_id.as_str()).collect()
}

/// The person said yes (in the approval window, or earlier by choosing "always" for this agent): read the secret, answer
/// every parked request riding the approval with it, and tell an agent driving a pane that it was answered.
pub(crate) async fn answer_approved(state: &Arc<AppState>, resolved: &approval::ResolvedApproval) {
    match fill_credential(state, &resolved.identity_id, &resolved.origin, &resolved.realm, resolved.is_proxy).await {
        Ok((username, password)) => {
            use cef::ImplAuthCallback;
            let key = recent_fill::key(&resolved.identity_id, &resolved.origin, &resolved.realm, resolved.is_proxy);
            // A page loading says the answer was taken only where the page's own document asked for it: for anything
            // else on the page, the document loads whatever the password was.
            // A box already up for this site and realm in one of these panes takes the same answer and comes down. Only in a
            // pane whose own approved request still waits: one that went to another page meanwhile was not asked about this.
            let blocks = panes_still_waiting(&resolved.auth_requests, crate::browser_pane::auth::is_parked);
            let space = crate::browser_pane::auth::Space { origin: resolved.origin.clone(), realm: resolved.realm.clone(), is_proxy: resolved.is_proxy };
            let boxed: Vec<approval::ParkedRequest> = crate::browser_pane::auth::boxes(&blocks, &space).into_iter().map(|(request_id, block_id)| approval::ParkedRequest { request_id, block_id }).collect();
            let all = || resolved.auth_requests.iter().chain(&boxed);
            // Taken before the fill is noted: only what still waits is sent the password.
            let waiting: Vec<_> = all().filter_map(|p| crate::browser_pane::auth::take(&p.request_id).map(|cb| (p, cb))).collect();
            if let Some(panes) = panes_to_note(waiting.iter().map(|(p, _)| *p)) {
                recent_fill::mark(key, &resolved.origin, panes);
            }
            let u = cef::CefString::from(username.as_str());
            let p = cef::CefString::from(password.as_str());
            for (parked, cb) in waiting {
                cb.cont(Some(&u), Some(&p));
                tell_parked(state, parked, "auth_answered", resolved);
            }
            boxes_settled(state, &all().map(|p| p.request_id.clone()).collect::<Vec<_>>());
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

/// The panes a fill that answers `answered` is noted against ([`recent_fill::mark`]): those whose own page asked. `None`
/// when nothing was answered: the password was sent nowhere, so a later challenge says nothing about it.
fn panes_to_note<'a>(answered: impl Iterator<Item = &'a approval::ParkedRequest>) -> Option<Vec<String>> {
    let mut answered = answered.peekable();
    answered.peek()?;
    Some(answered.filter(|p| challenge_kind::is_page_challenge(&p.request_id)).map(|p| p.block_id.clone()).collect())
}

/// Whether the Vault's Lookup answer says this sign-in may be filled with no prompt. Anything other than the exact
/// word `granted` (a missing field, `ask`, a typo) asks the person as before.
///
/// Never for a first use ([`is_first_use`]): that answer is allow-once. A remembered yes is `granted`, and not a
/// first use.
fn is_granted(lookup: &serde_json::Value) -> bool {
    lookup.get("approval").and_then(|v| v.as_str()) == Some("granted") && !is_first_use(lookup)
}

/// Whether the Vault's Lookup answer is the login that names no realm yet answering the first prompt it meets: the
/// question then says whose box this is, and offers "Allow once" and "Deny" only.
fn is_first_use(lookup: &serde_json::Value) -> bool {
    lookup.get("first_use").and_then(|v| v.as_bool()) == Some(true)
}

/// The person already chose "always" for this agent and profile: answer the prompt now, with no window. A request for a
/// protection space whose question is already on screen rides it instead of racing it.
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
    subresource: bool,
    asked: Instant,
) {
    let miss = |request_id: &str| {
        if subresource {
            ask::quiet_cancel(request_id, &origin);
        } else {
            fall_through_noticed(&state, &block_id, request_id, &origin, &host, port, &realm, is_proxy);
        }
    };

    let identity_id = match call_credential_service(&state, "ResolveIdentity", serde_json::json!({ "block_id": block_id })).await {
        Ok(data) => data.get("identity_id").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        Err(e) => {
            tracing::warn!("[credential-broker] ResolveIdentity failed: {e}");
            miss(&request_id);
            return;
        }
    };
    if identity_id.is_empty() {
        miss(&request_id);
        return;
    }

    // A re-challenge right after a fill means the stored credential was wrong.
    // A subresource in that window, or of a site that was sent the login too often,
    // is cancelled and leaves the mark: the page's own challenge is the one that
    // records the refusal.
    let recent_key = recent_fill::key(&identity_id, &origin, &realm, is_proxy);
    if subresource && (recent_fill::still_recent(&recent_key) || recent_fill::sent_too_often(&recent_key)) {
        ask::quiet_cancel(&request_id, &origin);
        return;
    }
    match recent_fill::take_asked(&recent_key, asked) {
        recent_fill::Again::Refused => {
            refused_again(&state, &request_id, &block_id, &identity_id, &origin, &host, port, &realm, is_proxy).await;
            return;
        }
        // The site took this login: this 401 is about the page asked for, not the password. It isn't filled again
        // for it, and isn't marked refused.
        recent_fill::Again::Accepted => {
            miss(&request_id);
            return;
        }
        recent_fill::Again::No => {}
    }

    ask::finish(state, request_id, block_id, identity_id, origin, host, port, realm, is_proxy, subresource).await;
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
    let space = crate::browser_pane::auth::Space { origin: origin.to_string(), realm: realm.to_string(), is_proxy };
    if !crate::browser_pane::auth::show(request_id, space) {
        return;
    }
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

/// Called once a human approves in the pane, right before `cb.cont()`
/// — the ONE place a plaintext password crosses into this process.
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
    Ok((username, password))
}

/// The password the page sent. A missing field is a refusal, not a blank password.
fn password_arg(args: &serde_json::Value) -> Result<&str, String> {
    args.get("password").and_then(|v| v.as_str()).ok_or_else(|| "browser_pane_auth_save: no password".to_string())
}

/// The `browser_pane_auth_save` command. The page names the box and the
/// password it just typed. A call with no password is refused. The profile
/// is resolved from the pane.
pub async fn save_from_ipc(
    state: &Arc<AppState>,
    args: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    let block_id = args.get("block_id").and_then(|v| v.as_str()).unwrap_or("");
    let origin = args.get("origin").and_then(|v| v.as_str()).unwrap_or("");
    let realm = args.get("realm").and_then(|v| v.as_str()).unwrap_or("");
    let is_proxy = args.get("is_proxy").and_then(|v| v.as_bool()).unwrap_or(false);
    let username = args.get("username").and_then(|v| v.as_str()).unwrap_or("");
    let password = password_arg(args)?;
    match save_credential(state, block_id, origin, realm, is_proxy, username, password).await {
        Ok(()) => Ok(serde_json::json!(true)),
        Err(e) => {
            tracing::warn!("[credential-broker] browser_pane_auth_save failed: {e}");
            Err(e)
        }
    }
}

/// Called from [`save_from_ipc`] after a person submits credentials and asks
/// to save them. Resolves the pane to its profile: the page never learns it.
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
    // Whether the site takes this password isn't known yet.
    recent_fill::forget(&recent_fill::key(&identity_id, origin, realm, is_proxy));
    Ok(())
}

/// The main page of pane `block_id` finished loading with `http_status`: a sign-in just answered for that page's own
/// document, in that pane, was accepted.
pub(crate) fn page_loaded(block_id: &str, url: &str, http_status: i32) {
    recent_fill::page_loaded(block_id, url, http_status);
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

/// What was answered for each protection space, to tell a wrong stored password from a page the signed-in user may
/// not see. Deliberately separate from [`approval`]'s registry: different lifetime (it outlives the approval, which is
/// resolved and gone by the time this matters) and different key shape (no request or window). CEF gives no "sign-in
/// succeeded" signal, so two things are watched: a second challenge soon after an answer, and a page of the site loading.
mod recent_fill {
    use super::*;

    pub const WINDOW: Duration = Duration::from_secs(15);

    /// Answers in a row, with no page of the site loading, after which a 401 means the password: even one the site
    /// took before can have been changed there, and it isn't tried for ever.
    const UNLOADED_ANSWERS: u32 = 3;

    /// Answers further apart than this are not in a row: the count starts again.
    pub const FORGET_AFTER: Duration = Duration::from_secs(60 * 60);

    struct Space {
        origin: String,
        /// Answers since a page of the site last loaded. Read it with [`Space::in_a_row`].
        answers: u32,
        /// When the last answer was sent.
        answered: Instant,
        /// An answer no page has loaded after: when, and the panes whose own page it answered.
        tried: Option<(Instant, Vec<String>)>,
        /// When the site was last seen to take this login.
        accepted: Option<Instant>,
    }

    impl Space {
        /// Answers in a row with no page of the site loading; none once the last one is too long ago.
        fn in_a_row(&self) -> u32 {
            if since(self.answered) > FORGET_AFTER {
                return 0;
            }
            self.answers
        }
    }

    fn since(at: Instant) -> Duration {
        now().saturating_duration_since(at)
    }

    #[cfg(not(test))]
    fn now() -> Instant {
        Instant::now()
    }

    #[cfg(test)]
    thread_local!(static AHEAD: std::cell::Cell<Duration> = const { std::cell::Cell::new(Duration::ZERO) });

    #[cfg(test)]
    fn now() -> Instant {
        Instant::now() + AHEAD.get()
    }

    /// Moves this test's clock on by `by`.
    #[cfg(test)]
    pub fn later(by: Duration) {
        AHEAD.set(AHEAD.get() + by);
    }

    /// What a new challenge for a space means.
    #[derive(Debug, PartialEq, Eq)]
    pub enum Again {
        /// Asked again right after the answer, and the login was never accepted, or has been tried too often since a
        /// page last loaded: the password is wrong.
        Refused,
        /// The site takes this login: the 401 is about the page.
        Accepted,
        /// Nothing to go on: answer it as any challenge.
        No,
    }

    fn marks() -> &'static Mutex<HashMap<String, Space>> {
        static CELL: OnceLock<Mutex<HashMap<String, Space>>> = OnceLock::new();
        CELL.get_or_init(|| Mutex::new(HashMap::new()))
    }

    /// Not a cryptographic key — just a namespaced join of fields already
    /// scoped by identity_id (unlike `browser_credential_store::account_key`,
    /// this key never leaves the process, so delimiter-collision hardening
    /// isn't worth the extra complexity here; a false-positive collision
    /// only ever causes an extra fall-through prompt, never a credential
    /// leak).
    ///
    /// By site, whatever page of it asked: `origin` can carry that page's path. A proxy's names the page asked for, not
    /// the proxy, and is taken as it is.
    pub fn key(identity_id: &str, origin: &str, realm: &str, is_proxy: bool) -> String {
        let site = reqwest::Url::parse(origin).ok().map(|url| url.origin()).filter(|site| !is_proxy && site.is_tuple());
        let site = site.map_or_else(|| origin.to_string(), |site| site.ascii_serialization());
        format!("{identity_id}\u{0}{site}\u{0}{realm}\u{0}{is_proxy}")
    }

    /// The space `key` of `origin` was just answered; `panes` are those whose own document asked.
    pub fn mark(key: String, origin: &str, panes: Vec<String>) {
        let mut g = marks().lock();
        let at = now();
        let space = g.entry(key).or_insert_with(|| Space { origin: origin.to_string(), answers: 0, answered: at, tried: None, accepted: None });
        space.answers = space.in_a_row().saturating_add(1);
        space.answered = at;
        space.tried = Some((at, panes));
    }

    /// A main page loaded in `pane`. One that succeeded, of an answered site, starts its count of answers again, and
    /// says the answer was accepted if it was that pane's own page that asked.
    pub fn page_loaded(pane: &str, url: &str, http_status: i32) {
        if !(200..400).contains(&http_status) {
            return;
        }
        let Ok(page) = reqwest::Url::parse(url) else { return };
        for space in marks().lock().values_mut() {
            if !reqwest::Url::parse(&space.origin).is_ok_and(|site| site.origin() == page.origin()) {
                continue;
            }
            space.answers = 0;
            if space.tried.as_ref().is_some_and(|(at, panes)| since(*at) < WINDOW && panes.iter().any(|p| p == pane)) {
                space.tried = None;
                space.accepted = Some(now());
            }
        }
    }

    /// Whether `key` was answered within the last [`WINDOW`] and no page has loaded since, without consuming it.
    pub fn still_recent(key: &str) -> bool {
        marks().lock().get(key).and_then(|s| s.tried.as_ref()).is_some_and(|(at, _)| since(*at) < WINDOW)
    }

    /// Whether `key` has had its answers in a row with no page of the site loading, without consuming anything.
    pub fn sent_too_often(key: &str) -> bool {
        marks().lock().get(key).is_some_and(|s| s.in_a_row() >= UNLOADED_ANSWERS)
    }

    /// Reads a new challenge for `key`, consuming the unconfirmed answer (so a THIRD challenge doesn't also read as
    /// one right after it). One raised before that answer was sent, by another page of the site, says nothing of it.
    pub fn take_asked(key: &str, asked: Instant) -> Again {
        let mut g = marks().lock();
        let Some(space) = g.get_mut(key) else { return Again::No };
        if space.tried.as_ref().is_some_and(|(at, _)| asked < *at) {
            return Again::No;
        }
        let in_a_row = space.in_a_row();
        match space.tried.take() {
            // However long the site took to ask again: one slower than `WINDOW` would be sent the same login for ever.
            Some(_) if in_a_row >= UNLOADED_ANSWERS => {
                g.remove(key);
                Again::Refused
            }
            Some((at, _)) if since(at) < WINDOW => {
                if space.accepted.is_none() {
                    g.remove(key);
                    return Again::Refused;
                }
                space.accepted = Some(now());
                Again::Accepted
            }
            _ if space.accepted.is_some_and(|at| since(at) < WINDOW) => Again::Accepted,
            _ => Again::No,
        }
    }

    /// [`take_asked`] for a challenge raised now.
    #[cfg(test)]
    pub fn take(key: &str) -> Again {
        take_asked(key, now())
    }

    /// Drops what is known of `key`: its password was replaced.
    pub fn forget(key: &str) {
        marks().lock().remove(key);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_save_with_no_password_is_refused() {
        assert!(super::password_arg(&serde_json::json!({})).is_err());
        assert!(super::password_arg(&serde_json::json!({ "password": 1 })).is_err());
        assert!(super::password_arg(&serde_json::json!({ "username": "ada" })).is_err());
    }

    #[test]
    fn a_pane_that_went_to_another_page_gets_no_part_of_the_approval() {
        let parked = |request_id: &str, block_id: &str| super::approval::ParkedRequest { request_id: request_id.to_string(), block_id: block_id.to_string() };
        let requests = [parked("r1", "stayed"), parked("r2", "moved-on")];
        assert_eq!(super::panes_still_waiting(&requests, |id| id == "r1"), ["stayed"]);
    }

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

    #[test]
    fn a_fill_that_answered_nothing_is_not_noted() {
        let parked = |request_id: &str, block_id: &str| super::approval::ParkedRequest { request_id: request_id.into(), block_id: block_id.into() };
        assert_eq!(super::panes_to_note(std::iter::empty()), None, "every request left its page: nothing was sent");
        super::challenge_kind::note_page_challenge("noted-page");
        let both = [parked("noted-page", "pane-page"), parked("noted-part", "pane-part")];
        assert_eq!(super::panes_to_note(both.iter()), Some(vec!["pane-page".to_string()]));
        assert_eq!(super::panes_to_note(both[1..].iter()), Some(Vec::new()), "sent to a part of a page: noted, with no pane");
    }

    use super::recent_fill::{self, Again};

    /// A protection space of its own per test: the marks are one map for the process.
    fn answered(origin: &str, pane: &str) -> String {
        let key = recent_fill::key("id", origin, "realm", false);
        recent_fill::mark(key.clone(), origin, vec![pane.to_string()]);
        key
    }

    #[test]
    fn recent_fill_marks_and_consumes_once() {
        let key = recent_fill::key("id", "https://once.example", "realm", false);
        assert_eq!(recent_fill::take(&key), Again::No, "unmarked key must not read as answered");
        recent_fill::mark(key.clone(), "https://once.example", vec!["pane-once".to_string()]);
        assert!(recent_fill::still_recent(&key));
        assert!(recent_fill::still_recent(&key), "a look does not consume the mark");
        assert_eq!(recent_fill::take(&key), Again::Refused);
        assert_eq!(recent_fill::take(&key), Again::No, "take must consume the mark");
        assert!(!recent_fill::still_recent(&key));
    }

    #[test]
    fn a_401_after_a_page_of_the_site_loaded_does_not_refuse_the_login() {
        let origin = "https://accepted.example";
        let key = answered(origin, "pane-accepted");
        recent_fill::page_loaded("pane-accepted", "https://accepted.example/home", 200);
        assert_eq!(recent_fill::take(&key), Again::Accepted);
        assert_eq!(recent_fill::take(&key), Again::Accepted, "and it isn't filled again at once");
        // Filled again later, for a page that still answers 401: the site took this login before.
        recent_fill::mark(key.clone(), origin, vec!["pane-accepted".to_string()]);
        assert_eq!(recent_fill::take(&key), Again::Accepted);
    }

    #[test]
    fn only_a_page_of_that_site_that_loaded_in_that_pane_counts() {
        let key = answered("https://strict.example", "pane-strict");
        recent_fill::page_loaded("pane-other", "https://strict.example/", 200);
        recent_fill::page_loaded("pane-strict", "https://elsewhere.example/", 200);
        recent_fill::page_loaded("pane-strict", "http://strict.example/", 200);
        recent_fill::page_loaded("pane-strict", "https://strict.example/", 401);
        recent_fill::page_loaded("pane-strict", "https://strict.example/", 0);
        assert_eq!(recent_fill::take(&key), Again::Refused);
    }

    #[test]
    fn a_page_loading_says_nothing_of_an_answer_to_something_else_on_it() {
        let origin = "https://part.example";
        let key = recent_fill::key("id", origin, "realm", false);
        // No pane's own document asked: a subresource did.
        recent_fill::mark(key.clone(), origin, Vec::new());
        recent_fill::page_loaded("pane-part", origin, 200);
        assert_eq!(recent_fill::take(&key), Again::Refused);
    }

    #[test]
    fn an_accepted_login_is_refused_after_three_answers_with_no_page_loading() {
        let origin = "https://changed.example";
        let key = answered(origin, "pane-changed");
        recent_fill::page_loaded("pane-changed", origin, 200);
        let again = || {
            recent_fill::mark(key.clone(), origin, vec!["pane-changed".to_string()]);
            recent_fill::take(&key)
        };
        assert_eq!(again(), Again::Accepted);
        assert_eq!(again(), Again::Accepted);
        // Any page of the site that loads starts the count again.
        recent_fill::page_loaded("pane-changed", origin, 200);
        assert_eq!(again(), Again::Accepted);
        assert_eq!(again(), Again::Accepted);
        assert_eq!(again(), Again::Refused);
        assert_eq!(again(), Again::Refused, "and it starts over as a login never accepted");
    }

    #[test]
    fn a_site_slow_to_refuse_is_not_sent_the_same_login_for_ever() {
        let (origin, pane) = ("https://slow.example", "pane-slow");
        let key = recent_fill::key("id", origin, "realm", false);
        let late = || {
            recent_fill::mark(key.clone(), origin, vec![pane.to_string()]);
            recent_fill::later(recent_fill::WINDOW);
            recent_fill::take(&key)
        };
        assert_eq!(late(), Again::No, "one 401 long after an answer says nothing of the password");
        assert_eq!(late(), Again::No);
        // A page of the site that loads starts the count again.
        recent_fill::page_loaded(pane, origin, 200);
        assert_eq!([late(), late(), late()], [Again::No, Again::No, Again::Refused]);
        assert_eq!(late(), Again::No, "and it starts over once the person has been asked");
    }

    #[test]
    fn a_part_of_a_page_is_not_sent_the_login_too_often_and_leaves_the_verdict_to_the_page() {
        let (origin, pane) = ("https://slow-part.example", "pane-slow-part");
        let key = recent_fill::key("id", origin, "realm", false);
        for sent in 0..3 {
            assert!(!recent_fill::sent_too_often(&key), "{sent}");
            recent_fill::mark(key.clone(), origin, Vec::new());
            recent_fill::later(recent_fill::WINDOW);
        }
        assert!(recent_fill::sent_too_often(&key) && !recent_fill::still_recent(&key));
        assert_eq!(recent_fill::take(&key), Again::Refused, "the page's own challenge says the password is wrong");
        recent_fill::mark(key.clone(), origin, vec![pane.to_string()]);
        recent_fill::page_loaded(pane, origin, 200);
        assert!(!recent_fill::sent_too_often(&key));
    }

    #[test]
    fn answers_more_than_an_hour_apart_are_not_in_a_row() {
        let (origin, pane) = ("https://now-and-then.example", "pane-now-and-then");
        let key = recent_fill::key("id", origin, "realm", false);
        let asked_again_after = |wait| {
            recent_fill::mark(key.clone(), origin, vec![pane.to_string()]);
            recent_fill::later(wait);
            recent_fill::take(&key)
        };
        let (soon, long) = (recent_fill::WINDOW, recent_fill::FORGET_AFTER + recent_fill::WINDOW);
        // The third answer is long ago when the site asks again.
        assert_eq!([asked_again_after(soon), asked_again_after(soon), asked_again_after(long)], [Again::No, Again::No, Again::No]);
        // Two in a row, and the third long after the challenge that read the second.
        assert_eq!([asked_again_after(soon), asked_again_after(soon)], [Again::No, Again::No]);
        recent_fill::later(long);
        assert_eq!([asked_again_after(soon), asked_again_after(soon)], [Again::No, Again::No]);
        assert_eq!(asked_again_after(soon), Again::Refused, "three within the hour still are");
    }

    #[test]
    fn a_part_of_a_page_is_sent_the_login_again_an_hour_after_the_last_answer() {
        let origin = "https://part-now-and-then.example";
        let key = recent_fill::key("id", origin, "realm", false);
        for _ in 0..3 {
            recent_fill::mark(key.clone(), origin, Vec::new());
        }
        recent_fill::later(recent_fill::FORGET_AFTER - recent_fill::WINDOW);
        assert!(recent_fill::sent_too_often(&key), "not before the hour is over");
        recent_fill::later(recent_fill::WINDOW * 2);
        assert!(!recent_fill::sent_too_often(&key));
        recent_fill::mark(key.clone(), origin, Vec::new());
        assert!(!recent_fill::sent_too_often(&key), "and that answer is the first of a new count");
    }

    #[test]
    fn a_newly_saved_password_has_not_been_accepted_yet() {
        let origin = "https://renewed.example";
        let key = answered(origin, "pane-renewed");
        recent_fill::page_loaded("pane-renewed", origin, 200);
        recent_fill::forget(&key);
        recent_fill::mark(key.clone(), origin, vec!["pane-renewed".to_string()]);
        assert_eq!(recent_fill::take(&key), Again::Refused);
    }

    #[test]
    fn recent_fill_key_distinguishes_protection_spaces() {
        let a = recent_fill::key("id", "https://a", "realm", false);
        let b = recent_fill::key("id", "https://b", "realm", false);
        assert_ne!(a, b);
        assert_ne!(a, recent_fill::key("id", "https://a:8443", "realm", false));
        assert_ne!(a, recent_fill::key("id", "http://a", "realm", false));
    }

    #[test]
    fn a_page_that_asked_before_the_answer_was_sent_says_nothing_of_it() {
        let asked = std::time::Instant::now();
        recent_fill::later(std::time::Duration::from_millis(1));
        let key = answered("https://two-at-once.example/one", "pane-one");
        assert_eq!(recent_fill::take_asked(&key, asked), Again::No);
        assert!(recent_fill::still_recent(&key), "and the answer still stands for what is asked after it");
        assert_eq!(recent_fill::take(&key), Again::Refused);
    }

    #[test]
    fn the_answers_to_all_pages_of_a_site_are_counted_together() {
        let sent = |page: &str| {
            let url = format!("http://127.0.0.1:18488/{page}");
            let key = recent_fill::key("id", &url, "realm", false);
            recent_fill::mark(key.clone(), &url, vec!["pane-pages".to_string()]);
            recent_fill::later(recent_fill::WINDOW);
            recent_fill::take(&key)
        };
        assert_eq!([sent("one"), sent("two"), sent("three")], [Again::No, Again::No, Again::Refused]);
    }
}

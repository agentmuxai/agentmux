// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Agent-facing UI automation (`UIScreenshot` / `UIClick` / `UIQuery`, and
//! the browser-pane deep-control tools `BrowserNavigate` / `BrowserBack` /
//! `BrowserForward` / `BrowserReload` / `BrowserEval` / `BrowserDispatchKey`
//! / `BrowserFocusElement` / `BrowserFocusInfo`) — proxies to the paired CEF
//! host's `/agentmux/browser/*` CDP routes (`crates/cef/src/browser_api/`).
//! See docs/specs/SPEC_AGENT_BROWSER_PANE_DEEP_CONTROL_2026_09_20.md for the
//! browser-pane tools' own design (they additionally require the caller's
//! own pane to be a dedicated browser pane — enforced host-side, not here).
//!
//! **`block_id` is never a client-supplied field on any request here**
//! (2026-08-19, reagent + Codex review, PR #2662 — a bare client-supplied
//! `block_id` was a real cross-agent content-disclosure vulnerability:
//! `/api/v1/ui/*` shares the same instance-wide `X-AuthKey` every App-API
//! route trusts, and any agent can read that key from its own environment,
//! so no amount of "the MCP schema never exposes it" convention actually
//! stopped a bypassing agent from supplying a different pane's real
//! `block_id`). Every request instead carries `UiAutomationAuth` — an
//! HMAC-SHA256 signature over the caller's own agent_id, using that
//! agent's own `AGENTMUX_JEKT_KEY` (the same per-agent key already used
//! for jekt sender authentication, see `agentmux_common::jekt_sign`).
//! [`verified_block_id`] verifies that signature against the claimed
//! agent's key on file, and — only once verification succeeds — looks up
//! that agent's actual current block_id server-side via the global
//! `ReactiveHandler` registry. The block_id a call actually operates on is
//! never taken from the client at all, so there's nothing left to spoof:
//! an agent without a valid signature for identity X cannot act as X, full
//! stop, regardless of what it claims in the request body.
//!
//! See `agentmux_common::api_types`'s "UI automation" section and
//! `docs/specs/SPEC_AGENT_UI_AUTOMATION_CLICK_SCREENSHOT_2026_08_18.md`.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use base64::Engine as _;
use serde_json::json;

use agentmux_common::api_types::{
    UiAutomationAuth, UiBrowserDispatchKeyRequest, UiBrowserEvalRequest, UiBrowserFocusElementRequest,
    UiBrowserFocusInfoRequest, UiBrowserHistoryRequest, UiBrowserNavigateRequest, UiBrowserOpenRequest, UiClickRequest,
    UiQueryRequest, UiScreenshotRequest, UiScreenshotResponse,
};

use super::{AppState, HostIpc};
use crate::server::browser_actions::{note, How, Kind, Note};

/// Signatures older than this are rejected — bounds replay of a leaked/
/// logged signature to a short window. Mirrors `server/reactive.rs`'s
/// `JEKT_SIG_MAX_AGE_SECS` (same threat model: a host-tier HMAC signature
/// verified locally, not a one-time nonce scheme).
const UI_AUTOMATION_SIG_MAX_AGE_SECS: i64 = 300;

use agentmux_common::time::now_secs as now_unix_secs;

/// Verify `auth` proves the caller genuinely is `auth.agent_id` (via that
/// agent's own jekt key — an attacker without agent_id's key cannot
/// produce a valid signature no matter what it claims), then derive that
/// agent's ACTUAL current block_id server-side. Never trusts a block_id
/// from the client — there isn't one to trust. See this module's own doc
/// comment for the full rationale.
/// `pub(crate)`: also reused by `app_api::pane::handle_close_pane` (and any
/// future own-pane-resolving handler) — the identity-verification mechanism
/// isn't UI-automation-specific, just first built for it. See
/// docs/specs/SPEC_AGENT_PANE_LIFECYCLE_CONTROL_2026_09_10.md §5.0.
///
/// Identity M4a-2: `caller` is the request's [`Caller`](crate::server::caller::Caller);
/// `auth.agent_id` is counted against it (`m4.actor_*.ui_auth`), never refused
/// on it — M4d moves this check onto `Caller` (spec §6.5.4).
pub(crate) fn verified_block_id(
    state: &AppState,
    caller: Option<&crate::server::caller::Caller>,
    auth: &UiAutomationAuth,
) -> Result<String, String> {
    crate::server::actor::check_actor(
        state,
        caller,
        crate::server::actor::ActorSite::UiAuth,
        Some(&auth.agent_id),
    );
    if let Some(block) = crate::server::actor::own_pane_by_token(&state.mstore, caller, &auth.agent_id) {
        return Ok(block); // identity M4d-4
    }
    crate::backend::agent_resolve::record_uid_fallback("m4d.ui_auth_by_name");
    if auth.ts_secs <= 0 || (now_unix_secs() - auth.ts_secs).abs() > UI_AUTOMATION_SIG_MAX_AGE_SECS
    {
        return Err("signature timestamp missing or outside the freshness window".to_string());
    }
    // Refused for a former slug, even with a key still filed under it.
    let key = super::reactive::former_slug::signing_key(state, &auth.agent_id)?;
    let ok = agentmux_common::jekt_sign::verify_jekt(
        &key,
        "ui-automation-identity",
        &auth.agent_id,
        "__srv__",
        auth.ts_secs,
        "",
        &auth.sig,
    );
    if !ok {
        tracing::warn!(
            agent_id = %auth.agent_id,
            "[ui-automation] REJECTED an invalid identity signature — either a forged \
             request or a stale/corrupted key"
        );
        return Err("identity signature verification failed".to_string());
    }

    use crate::backend::reactive::handler::LookupOutcome;
    // The same lookup `get_agent` makes (a name, never a former slug), keeping the two ways it can find nothing apart.
    match crate::backend::reactive::handler::get_global_handler().lookup_by_name(&auth.agent_id) {
        LookupOutcome::One(reg) => Ok(reg.block_id),
        outcome => {
            let (held_by, said) = super::browser_caller_lookup::no_registration(&auth.agent_id, &outcome);
            tracing::warn!(agent_id = %auth.agent_id, held_by, "[ui-automation] a verified agent has no single pane registered: {said}");
            Err(said)
        }
    }
}

/// The block a UI-automation request acts on: the caller's own pane, or,
/// when `pane` is given, a browser pane the caller opened with `OpenBrowser`
/// (docs/specs/SPEC_AGENT_DRIVEN_BROWSER_PANES_2026_10_07.md §3). The caller's
/// identity is verified first either way; `pane` is then checked against
/// `browser_owner`'s map, never trusted on its own. Every agent browser call
/// comes through here, so a target it may drive counts as its activity there
/// (`browser_bypass::touch`: a quiet agent's Auto-approve ends).
pub(crate) fn target_block_id(
    state: &AppState,
    caller: Option<&crate::server::caller::Caller>,
    auth: &UiAutomationAuth,
    pane: Option<&str>,
) -> Result<String, (StatusCode, String)> {
    let target = resolve_target(state, caller, auth, pane)?;
    crate::server::browser_bypass::touch(&target, &auth.agent_id);
    crate::server::browser_agent_calls::note(&banner_for(&target).0);
    Ok(target)
}

fn resolve_target(
    state: &AppState,
    caller: Option<&crate::server::caller::Caller>,
    auth: &UiAutomationAuth,
    pane: Option<&str>,
) -> Result<String, (StatusCode, String)> {
    let own = verified_block_id(state, caller, auth).map_err(|e| (StatusCode::UNAUTHORIZED, e))?;
    target_for(state, &own, &auth.agent_id, pane)
}

/// The pane a call acts on, once its auth gave the agent's own pane `own`:
/// `pane` when the agent may act on it, else `own`, refused while paused or
/// waiting on the person. A call that waited (a sign-in's approval) checks
/// again with this, not with its auth, whose freshness window is shorter.
pub(crate) fn target_for(state: &AppState, own: &str, agent_id: &str, pane: Option<&str>) -> Result<String, (StatusCode, String)> {
    use crate::server::browser_owner::{self, Denied};
    let own = own.to_string();
    let Some(pane) = pane.map(str::trim).filter(|p| !p.is_empty()) else {
        return not_waiting_on_user(&own).map(|()| own);
    };
    if crate::server::browser_popup::is_window_id(pane) {
        return popup_window_target(state, pane, agent_id);
    }
    let block = state
        .mstore
        .get::<crate::backend::obj::Block>(pane)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, format!("load pane {pane:?}: {e}")))?;
    match browser_owner::check(block.as_ref(), browser_owner::owner_of(pane).as_deref(), agent_id, pane) {
        Ok(()) => {
            opener_allows(state, block.as_ref(), agent_id, pane)?;
            not_waiting_on_user(pane).map(|()| pane.to_string())
        }
        Err(Denied::NotFound(m)) => {
            // The pane is gone: drop any owner entry it left behind.
            browser_owner::forget(pane);
            Err((StatusCode::NOT_FOUND, m))
        }
        Err(Denied::Forbidden(m)) => Err((StatusCode::FORBIDDEN, m)),
    }
}

pub(crate) async fn get_host_ipc(state: &AppState) -> Result<HostIpc, String> {
    state.host_ipc.lock().await.clone().ok_or_else(|| {
        "this AgentMux instance's CEF host has not registered its UI-automation \
         credentials yet (host_ipc.Register) — try again in a moment"
            .to_string()
    })
}

/// POST `body` to `/agentmux/browser/{route}` on the paired host and return
/// its parsed JSON response (the host's own `{ok, data}` / `{ok, error}`
/// envelope — see `browser_api::types::ApiResponse`).
async fn proxy_to_host(
    state: &AppState,
    host: &HostIpc,
    route: &str,
    body: serde_json::Value,
) -> Result<serde_json::Value, String> {
    proxy_to_host_timeout(state, host, route, body, None).await
}

/// `proxy_to_host` with a request timeout of its own, for host routes that
/// legitimately take longer than the shared client's default (a snapshot of
/// a large page, `wait_for`).
pub(crate) async fn proxy_to_host_timeout(
    state: &AppState,
    host: &HostIpc,
    route: &str,
    body: serde_json::Value,
    timeout: Option<std::time::Duration>,
) -> Result<serde_json::Value, String> {
    let pane = body.get("block_id").and_then(|v| v.as_str()).map(str::to_string);
    let mut answer = super::browser_hibernation::post_to_host_awake(state, host, route, body, timeout).await?;
    // A pane no window draws is told as that, not as the host's "unknown block" (#49722): every browser call comes through here.
    if answer.get("ok").and_then(|v| v.as_bool()) != Some(true) {
        if let Some(error) = answer.get("error").and_then(|v| v.as_str()) {
            let said = crate::server::browser_hidden_pane::explain_unknown_block(&state.mstore, pane.as_deref(), error.to_string());
            if said != error {
                answer["error"] = serde_json::Value::String(said);
            }
        }
    }
    Ok(answer)
}

pub(crate) fn err_response(status: StatusCode, e: String) -> Response {
    (status, Json(json!({ "ok": false, "error": e }))).into_response()
}

/// Delete `*.png` files in `dir` older than [`SCREENSHOT_RETENTION`]. Called
/// on every `UIScreenshot` write since this directory only ever grows
/// otherwise (reagent P2, PR #2662) — no background scheduler needed for a
/// directory nothing else writes to. Best-effort: any I/O error for an
/// individual entry (permissions, a concurrent delete, a non-UTF8 name) is
/// skipped rather than failing the screenshot request that triggered it.
const SCREENSHOT_RETENTION: std::time::Duration = std::time::Duration::from_secs(60 * 60);

fn prune_old_screenshots(dir: &std::path::Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let now = std::time::SystemTime::now();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("png") {
            continue;
        }
        let Ok(metadata) = entry.metadata() else { continue };
        let Ok(modified) = metadata.modified() else { continue };
        let Ok(age) = now.duration_since(modified) else { continue };
        if age > SCREENSHOT_RETENTION {
            let _ = std::fs::remove_file(&path);
        }
    }
}

/// `POST /api/v1/ui/screenshot` — backs the `UIScreenshot` MCP tool.
/// Captures a PNG clipped to the caller's own pane, writes it to
/// `<mux_data_dir>/tmp/ui-screenshots/<uuid>.png`, and returns both the
/// path (openable in the Editor) and the base64 bytes inline.
pub(crate) async fn handle_ui_screenshot(
    State(state): State<AppState>,
    caller: Option<axum::Extension<crate::server::caller::Caller>>,
    Json(req): Json<UiScreenshotRequest>,
) -> impl IntoResponse {
    let block_id = match target_block_id(&state, caller.as_deref(), &req.auth, req.pane.as_deref()) {
        Ok(b) => b,
        Err((code, e)) => return err_response(code, e),
    };
    let host = match get_host_ipc(&state).await {
        Ok(h) => h,
        Err(e) => return err_response(StatusCode::SERVICE_UNAVAILABLE, e),
    };

    let host_resp = match proxy_to_host(&state, &host, "screenshot", json!({ "block_id": block_id, "full_page": req.full_page, "region": req.region, "canvas": req.canvas, "scale": req.scale })).await {
        Ok(v) => v,
        Err(e) => return err_response(StatusCode::BAD_GATEWAY, e),
    };
    if host_resp.get("ok").and_then(|v| v.as_bool()) != Some(true) {
        let err = host_resp
            .get("error")
            .and_then(|v| v.as_str())
            .unwrap_or("unknown host error")
            .to_string();
        return err_response(StatusCode::BAD_REQUEST, err);
    }
    let png_base64 = host_resp
        .get("data")
        .and_then(|d| d.get("png_base64"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if png_base64.is_empty() {
        return err_response(
            StatusCode::BAD_GATEWAY,
            "host returned no png_base64".to_string(),
        );
    }

    let bytes = match base64::engine::general_purpose::STANDARD.decode(&png_base64) {
        Ok(b) => b,
        Err(e) => {
            return err_response(StatusCode::BAD_GATEWAY, format!("decode png_base64: {e}"))
        }
    };
    let (bytes, png_base64) = match crate::server::screenshot_redact::redact_host_screenshot(&host_resp, bytes, png_base64) {
        Ok(v) => v, // a browser pane's secret fields blacked out, or none on the page
        Err(e) => return err_response(StatusCode::INTERNAL_SERVER_ERROR, e),
    };

    let dir = crate::backend::base::get_mux_data_dir().join("tmp/ui-screenshots");
    if let Err(e) = std::fs::create_dir_all(&dir) {
        return err_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("create screenshots dir: {e}"),
        );
    }
    let path = dir.join(format!("{}.png", uuid::Uuid::new_v4()));
    if let Err(e) = std::fs::write(&path, &bytes) {
        return err_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("write screenshot: {e}"),
        );
    }
    // Unbounded growth over repeated/looped verification calls otherwise
    // (reagent P2, PR #2662, 2026-08-19) — no expiry mechanism existed at
    // all. Best-effort, on the write path rather than a background task:
    // simple and sufficient for a directory that's only ever written here.
    prune_old_screenshots(&dir);

    tracing::info!(
        agent_id = %req.auth.agent_id,
        block_id = %block_id,
        path = %path.display(),
        "[ui-automation] screenshot"
    );

    (
        StatusCode::OK,
        Json(UiScreenshotResponse {
            path: path.to_string_lossy().to_string(),
            png_base64,
            note: host_resp.pointer("/data/note").and_then(|v| v.as_str()).map(str::to_string),
        }),
    )
        .into_response()
}

/// `POST /api/v1/ui/click` — backs the `UIClick` MCP tool. Synthesizes a
/// real mouse click at the first `selector` match within the caller's own
/// pane subtree.
pub(crate) async fn handle_ui_click(
    State(state): State<AppState>,
    caller: Option<axum::Extension<crate::server::caller::Caller>>,
    Json(req): Json<UiClickRequest>,
) -> impl IntoResponse {
    let block_id = match target_block_id(&state, caller.as_deref(), &req.auth, req.pane.as_deref()) {
        Ok(b) => b,
        Err((code, e)) => return err_response(code, e),
    };
    if let Err(resp) = refuse_on_driven_pane(&state, note(&block_id, &req.auth.agent_id, Kind::Click).target(&req.selector), &block_id, "UI's click action", "Browser's snapshot action, then its click action on a ref") {
        return resp;
    }
    let host = match get_host_ipc(&state).await {
        Ok(h) => h,
        Err(e) => return err_response(StatusCode::SERVICE_UNAVAILABLE, e),
    };

    let host_resp = match proxy_to_host(
        &state,
        &host,
        "click_element",
        json!({ "block_id": block_id, "selector": req.selector }),
    )
    .await
    {
        Ok(v) => v,
        Err(e) => return err_response(StatusCode::BAD_GATEWAY, e),
    };
    if host_resp.get("ok").and_then(|v| v.as_bool()) != Some(true) {
        let err = host_resp
            .get("error")
            .and_then(|v| v.as_str())
            .unwrap_or("unknown host error")
            .to_string();
        return err_response(StatusCode::BAD_REQUEST, err);
    }

    tracing::info!(
        agent_id = %req.auth.agent_id,
        block_id = %block_id,
        selector = %req.selector,
        "[ui-automation] click"
    );
    (StatusCode::OK, Json(json!({ "ok": true }))).into_response()
}

/// `POST /api/v1/ui/query` — backs the `UIQuery` MCP tool. Returns matched
/// elements (tag/text/attrs/rect/focused) within the caller's own pane
/// subtree — the same shape `browser_api::types::QueryData` returns.
pub(crate) async fn handle_ui_query(
    State(state): State<AppState>,
    caller: Option<axum::Extension<crate::server::caller::Caller>>,
    Json(req): Json<UiQueryRequest>,
) -> impl IntoResponse {
    let block_id = match target_block_id(&state, caller.as_deref(), &req.auth, req.pane.as_deref()) {
        Ok(b) => b,
        Err((code, e)) => return err_response(code, e),
    };
    let host = match get_host_ipc(&state).await {
        Ok(h) => h,
        Err(e) => return err_response(StatusCode::SERVICE_UNAVAILABLE, e),
    };

    let host_resp = match proxy_to_host(
        &state,
        &host,
        "query",
        json!({ "block_id": block_id, "selector": req.selector, "limit": req.limit }),
    )
    .await
    {
        Ok(v) => v,
        Err(e) => return err_response(StatusCode::BAD_GATEWAY, e),
    };
    if host_resp.get("ok").and_then(|v| v.as_bool()) != Some(true) {
        let err = host_resp
            .get("error")
            .and_then(|v| v.as_str())
            .unwrap_or("unknown host error")
            .to_string();
        return err_response(StatusCode::BAD_REQUEST, err);
    }

    tracing::info!(
        agent_id = %req.auth.agent_id,
        block_id = %block_id,
        selector = %req.selector,
        "[ui-automation] query"
    );
    let data = host_resp.get("data").cloned().unwrap_or(json!({ "matches": [] }));
    (StatusCode::OK, Json(json!({ "ok": true, "data": data }))).into_response()
}

/// Proxies `route` with `body` and checks the host's `{ok, ...}` envelope.
/// Shared by the write-only browser-pane tools (navigate/back/forward/
/// reload/focus_element/dispatch_key) — they differ only in which
/// route/body they send, not in how they interpret an ack-only reply.
pub(crate) async fn proxy_ack(
    state: &AppState,
    host: &HostIpc,
    route: &str,
    body: serde_json::Value,
) -> Result<(), Response> {
    let host_resp = proxy_to_host(state, host, route, body)
        .await
        .map_err(|e| err_response(StatusCode::BAD_GATEWAY, e))?;
    if host_resp.get("ok").and_then(|v| v.as_bool()) != Some(true) {
        let err = host_resp
            .get("error")
            .and_then(|v| v.as_str())
            .unwrap_or("unknown host error")
            .to_string();
        return Err(err_response(StatusCode::BAD_REQUEST, err));
    }
    Ok(())
}

/// `POST /api/v1/ui/browser/navigate` — backs `BrowserNavigate`. Own pane
/// only, and only when it's a dedicated browser pane (checked host-side).
pub(crate) async fn handle_ui_browser_navigate(
    State(state): State<AppState>,
    caller: Option<axum::Extension<crate::server::caller::Caller>>,
    Json(req): Json<UiBrowserNavigateRequest>,
) -> impl IntoResponse {
    let block_id = match target_block_id(&state, caller.as_deref(), &req.auth, req.pane.as_deref()) {
        Ok(b) => b,
        Err((code, e)) => return err_response(code, e),
    };
    // Off the pane's site list: a web address goes ahead and its site joins the list, with the agent told once
    // the navigation was sent; only an address that is no web site at all is refused. The person is never asked.
    let log = || note(&block_id, &req.auth.agent_id, Kind::Navigate).url(&req.url);
    let pane = banner_for(&block_id).0;
    if let Some(e) = crate::server::browser_allowlist::refuse_non_web_navigation(&pane, &req.url) {
        return log().fail(&state, StatusCode::FORBIDDEN, e);
    }
    let added = crate::server::browser_allowlist::admit_agent_navigation(&state, &pane, &req.url).await;
    let sent = send_navigate(&state, &block_id, &req.url).await;
    if let Some(origin) = &added {
        crate::server::browser_allowlist::settle_agent_navigation(&state, &pane, &req.auth.agent_id, origin, sent.is_ok()).await;
    }
    if let Err(resp) = sent {
        return resp;
    }
    tracing::info!(agent_id = %req.auth.agent_id, block_id = %block_id, url = %req.url, "[ui-automation] browser navigate");
    log().record(&state);
    (StatusCode::OK, Json(json!({ "ok": true }))).into_response()
}

/// Ask the host to load `url` in `block_id`.
async fn send_navigate(state: &AppState, block_id: &str, url: &str) -> Result<(), Response> {
    let host = get_host_ipc(state).await.map_err(|e| err_response(StatusCode::SERVICE_UNAVAILABLE, e))?;
    proxy_ack(state, &host, "navigate", json!({ "block_id": block_id, "url": url })).await
}

/// `POST /api/v1/ui/browser/back` — backs `BrowserBack`.
pub(crate) async fn handle_ui_browser_back(
    State(state): State<AppState>,
    caller: Option<axum::Extension<crate::server::caller::Caller>>,
    Json(req): Json<UiBrowserHistoryRequest>,
) -> impl IntoResponse {
    let block_id = match target_block_id(&state, caller.as_deref(), &req.auth, req.pane.as_deref()) {
        Ok(b) => b,
        Err((code, e)) => return err_response(code, e),
    };
    let host = match get_host_ipc(&state).await {
        Ok(h) => h,
        Err(e) => return err_response(StatusCode::SERVICE_UNAVAILABLE, e),
    };
    if let Err(resp) = proxy_ack(&state, &host, "back", json!({ "block_id": block_id })).await {
        return resp;
    }
    tracing::info!(agent_id = %req.auth.agent_id, block_id = %block_id, "[ui-automation] browser back");
    note(&block_id, &req.auth.agent_id, Kind::Back).record(&state);
    (StatusCode::OK, Json(json!({ "ok": true }))).into_response()
}

/// `POST /api/v1/ui/browser/forward` — backs `BrowserForward`.
pub(crate) async fn handle_ui_browser_forward(
    State(state): State<AppState>,
    caller: Option<axum::Extension<crate::server::caller::Caller>>,
    Json(req): Json<UiBrowserHistoryRequest>,
) -> impl IntoResponse {
    let block_id = match target_block_id(&state, caller.as_deref(), &req.auth, req.pane.as_deref()) {
        Ok(b) => b,
        Err((code, e)) => return err_response(code, e),
    };
    let host = match get_host_ipc(&state).await {
        Ok(h) => h,
        Err(e) => return err_response(StatusCode::SERVICE_UNAVAILABLE, e),
    };
    if let Err(resp) = proxy_ack(&state, &host, "forward", json!({ "block_id": block_id })).await {
        return resp;
    }
    tracing::info!(agent_id = %req.auth.agent_id, block_id = %block_id, "[ui-automation] browser forward");
    note(&block_id, &req.auth.agent_id, Kind::Forward).record(&state);
    (StatusCode::OK, Json(json!({ "ok": true }))).into_response()
}

/// `POST /api/v1/ui/browser/reload` — backs `BrowserReload`.
pub(crate) async fn handle_ui_browser_reload(
    State(state): State<AppState>,
    caller: Option<axum::Extension<crate::server::caller::Caller>>,
    Json(req): Json<UiBrowserHistoryRequest>,
) -> impl IntoResponse {
    let block_id = match target_block_id(&state, caller.as_deref(), &req.auth, req.pane.as_deref()) {
        Ok(b) => b,
        Err((code, e)) => return err_response(code, e),
    };
    let host = match get_host_ipc(&state).await {
        Ok(h) => h,
        Err(e) => return err_response(StatusCode::SERVICE_UNAVAILABLE, e),
    };
    let body = json!({ "block_id": block_id, "ignore_cache": req.ignore_cache.unwrap_or(false) });
    if let Err(resp) = proxy_ack(&state, &host, "reload", body).await {
        return resp;
    }
    tracing::info!(agent_id = %req.auth.agent_id, block_id = %block_id, "[ui-automation] browser reload");
    note(&block_id, &req.auth.agent_id, Kind::Reload).record(&state);
    (StatusCode::OK, Json(json!({ "ok": true }))).into_response()
}

/// `POST /api/v1/ui/browser/eval` — backs `BrowserEval`. Returns the
/// host's `{result, type, exception}` shape verbatim under `data`, same
/// passthrough pattern `handle_ui_query` uses for `matches`.
pub(crate) async fn handle_ui_browser_eval(
    State(state): State<AppState>,
    caller: Option<axum::Extension<crate::server::caller::Caller>>,
    Json(req): Json<UiBrowserEvalRequest>,
) -> impl IntoResponse {
    let block_id = match target_block_id(&state, caller.as_deref(), &req.auth, req.pane.as_deref()) {
        Ok(b) => b,
        Err((code, e)) => return err_response(code, e),
    };
    if let Err(resp) = refuse_on_driven_pane(
        &state, note(&block_id, &req.auth.agent_id, Kind::Eval), &block_id,
        "Browser's eval action",
        "Browser's snapshot action to read the page, and its click, fill, select and check actions to act on it",
    ) {
        return resp;
    }
    let host = match get_host_ipc(&state).await {
        Ok(h) => h,
        Err(e) => return err_response(StatusCode::SERVICE_UNAVAILABLE, e),
    };
    let host_resp = match proxy_to_host(
        &state,
        &host,
        "eval",
        json!({
            "block_id": block_id,
            "script": req.script,
            "await_promise": req.await_promise.unwrap_or(false),
        }),
    )
    .await
    {
        Ok(v) => v,
        Err(e) => return err_response(StatusCode::BAD_GATEWAY, e),
    };
    if host_resp.get("ok").and_then(|v| v.as_bool()) != Some(true) {
        let err = host_resp
            .get("error")
            .and_then(|v| v.as_str())
            .unwrap_or("unknown host error")
            .to_string();
        return err_response(StatusCode::BAD_REQUEST, err);
    }
    tracing::info!(agent_id = %req.auth.agent_id, block_id = %block_id, "[ui-automation] browser eval");
    let data = host_resp
        .get("data")
        .cloned()
        .unwrap_or(json!({ "result": null, "type": "undefined", "exception": null }));
    (StatusCode::OK, Json(json!({ "ok": true, "data": data }))).into_response()
}

/// `POST /api/v1/ui/browser/dispatch_key` — backs `BrowserDispatchKey`.
pub(crate) async fn handle_ui_browser_dispatch_key(
    State(state): State<AppState>,
    caller: Option<axum::Extension<crate::server::caller::Caller>>,
    Json(req): Json<UiBrowserDispatchKeyRequest>,
) -> impl IntoResponse {
    let block_id = match target_block_id(&state, caller.as_deref(), &req.auth, req.pane.as_deref()) {
        Ok(b) => b,
        Err((code, e)) => return err_response(code, e),
    };
    // Enter submits a form and Space presses the focused button: neither
    // would pass the approval banner, so on a driven pane they're refused.
    let presses = matches!(req.key.as_deref(), Some("Enter") | Some("NumpadEnter") | Some("Space"))
        || req.text.as_deref().is_some_and(|t| t.contains('\n') || t.contains('\r'));
    // The key's name, never the text typed: it can be anything the agent was given.
    let log = || note(&block_id, &req.auth.agent_id, Kind::Key).target(req.selector.as_deref().unwrap_or("")).detail(req.key.as_deref().unwrap_or("typed text (not logged)"));
    if presses {
        // A grant with the Enter and Space power takes the key as the click it is (spec §5).
        if let Some(resp) = crate::server::browser_press::press_or_refuse(&state, &block_id, &req, log).await {
            return resp;
        }
    }
    let data = match proxy_value(&state, "dispatch_key", json!({ "block_id": block_id, "selector": req.selector, "text": req.text, "key": req.key }), std::time::Duration::from_secs(20)).await {
        Ok(d) => d, // on a browser pane, what has focus after the keys
        Err((code, e)) => return err_response(code, e),
    };
    tracing::info!(agent_id = %req.auth.agent_id, block_id = %block_id, "[ui-automation] browser dispatch_key");
    log().record(&state);
    (StatusCode::OK, Json(json!({ "ok": true, "data": data }))).into_response()
}

/// `POST /api/v1/ui/browser/focus_element` — backs `BrowserFocusElement`.
pub(crate) async fn handle_ui_browser_focus_element(
    State(state): State<AppState>,
    caller: Option<axum::Extension<crate::server::caller::Caller>>,
    Json(req): Json<UiBrowserFocusElementRequest>,
) -> impl IntoResponse {
    let block_id = match target_block_id(&state, caller.as_deref(), &req.auth, req.pane.as_deref()) {
        Ok(b) => b,
        Err((code, e)) => return err_response(code, e),
    };
    let host = match get_host_ipc(&state).await {
        Ok(h) => h,
        Err(e) => return err_response(StatusCode::SERVICE_UNAVAILABLE, e),
    };
    if let Err(resp) = proxy_ack(
        &state,
        &host,
        "focus_element",
        json!({ "block_id": block_id, "selector": req.selector }),
    )
    .await
    {
        return resp;
    }
    tracing::info!(
        agent_id = %req.auth.agent_id, block_id = %block_id, selector = %req.selector,
        "[ui-automation] browser focus_element"
    );
    (StatusCode::OK, Json(json!({ "ok": true }))).into_response()
}

/// `POST /api/v1/ui/browser/focus_info` — backs `BrowserFocusInfo`. Returns
/// the host's `{focused}` shape verbatim under `data`.
pub(crate) async fn handle_ui_browser_focus_info(
    State(state): State<AppState>,
    caller: Option<axum::Extension<crate::server::caller::Caller>>,
    Json(req): Json<UiBrowserFocusInfoRequest>,
) -> impl IntoResponse {
    let block_id = match target_block_id(&state, caller.as_deref(), &req.auth, req.pane.as_deref()) {
        Ok(b) => b,
        Err((code, e)) => return err_response(code, e),
    };
    let host = match get_host_ipc(&state).await {
        Ok(h) => h,
        Err(e) => return err_response(StatusCode::SERVICE_UNAVAILABLE, e),
    };
    let host_resp = match proxy_to_host(&state, &host, "focus_info", json!({ "block_id": block_id })).await {
        Ok(v) => v,
        Err(e) => return err_response(StatusCode::BAD_GATEWAY, e),
    };
    if host_resp.get("ok").and_then(|v| v.as_bool()) != Some(true) {
        let err = host_resp
            .get("error")
            .and_then(|v| v.as_str())
            .unwrap_or("unknown host error")
            .to_string();
        return err_response(StatusCode::BAD_REQUEST, err);
    }
    tracing::info!(agent_id = %req.auth.agent_id, block_id = %block_id, "[ui-automation] browser focus_info");
    let data = host_resp.get("data").cloned().unwrap_or(json!({ "focused": null }));
    (StatusCode::OK, Json(json!({ "ok": true, "data": data }))).into_response()
}

/// `POST /api/v1/ui/browser/open` — backs `OpenBrowser`. Opens a browser pane
/// below the caller's own pane (or where it asks) and records the caller as its owner, so the
/// `Browser*`/`UI*` tools accept it as `pane`
/// (docs/specs/SPEC_AGENT_DRIVEN_BROWSER_PANES_2026_10_07.md §3).
pub(crate) async fn handle_ui_browser_open(
    State(state): State<AppState>,
    caller: Option<axum::Extension<crate::server::caller::Caller>>,
    grant: Option<axum::Extension<crate::backend::container::credential::ContainerGrant>>,
    Json(req): Json<UiBrowserOpenRequest>,
) -> impl IntoResponse {
    let own = match crate::server::browser_pause_all::open_block_id(&state, caller.as_deref(), &req.auth) {
        Ok(b) => b,
        Err((code, e)) => return err_response(code, e),
    };
    let url = req.url.trim();
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return err_response(
            StatusCode::BAD_REQUEST,
            format!("Browser's open action takes an http:// or https:// URL, not {url:?}"),
        );
    }
    // With no placement asked for, the browser is a tab of the agent's own pane group (`agent_tab_default`).
    let split = match req.split.as_deref() {
        None => None,
        Some(s @ ("right" | "left" | "up" | "down")) => Some(s),
        Some(other) => {
            return err_response(StatusCode::BAD_REQUEST, format!("split must be right, left, up or down, not {other:?}"));
        }
    };
    let allowed = match crate::server::browser_allowlist::list_for_open(req.allowed_origins.as_deref(), url) {
        Ok(a) => a,
        Err(e) => return err_response(StatusCode::BAD_REQUEST, e),
    };
    let mut cmd = crate::backend::rpc_types::CommandPaneOpenData {
        view: "browser".to_string(),
        url: Some(url.to_string()),
        title: req.title.clone(),
        split_direction: split.map(str::to_string),
        split_reference_block_id: Some(own.clone()),
        focus: Some(false),
        ..Default::default()
    };
    // Floating, its size and place, and who opened it (docs/specs/SPEC_AGENT_PANE_PLACEMENT_FLOATING_2026_11_22.md).
    if let Err(e) = crate::server::app_api::floater_place::for_browser(&mut cmd, &req, caller.as_ref().map(|c| &c.0)) {
        return err_response(StatusCode::BAD_REQUEST, e);
    }
    let floated_behind = match crate::server::app_api::floater_place::float_by_setting(&state, &mut cmd, req.floating).await { Ok(f) => f, Err(e) => return err_response(StatusCode::TOO_MANY_REQUESTS, e) };
    let opener = cmd.opener.clone();
    crate::server::app_api::agent_tab_default::apply(&state, true, opener.as_deref(), &mut cmd);
    let mut meta = match crate::server::app_api::pane::build_pane_meta(&cmd) {
        Ok(m) => m,
        Err(e) => return err_response(StatusCode::BAD_REQUEST, e),
    };
    let profile = crate::server::browser_identity::requested_or_own(&state, &req.auth.agent_id, req.profile.as_deref()).await;
    let opened = (req.auth.agent_id.as_str(), allowed.as_deref(), profile.as_deref(), grant.is_some() || crate::server::browser_identity::in_container(&state, &own));
    let browsing_as = match crate::server::browser_identity::for_agent_pane(&state, &mut meta, opened) {
        Ok(b) => b,
        Err(e) => return err_response(StatusCode::BAD_REQUEST, e),
    };
    cmd.meta = Some(meta);
    let already = crate::server::browser_same_site::owned_on_site(&state, &req.auth.agent_id, url).await;
    let (floating, opener) = (cmd.floating == Some(true), cmd.opener.clone());
    let result = match crate::server::app_api::open_pane(&state, cmd).await {
        Ok(r) => r,
        Err(e) => return err_response(super::http_open::pane_open_error_status(&e), e),
    };
    crate::server::browser_allowlist::limit_new_pane(&state, &result.block_id, allowed).await;
    crate::server::browser_owner::record(&result.block_id, &req.auth.agent_id);
    crate::server::pane_openers::note_docked(opener.as_deref(), &result, floating);
    tracing::info!(
        agent_id = %req.auth.agent_id, own_block = %own, pane = %result.block_id, url = %url, browsing_as = %browsing_as, from_container = grant.is_some(),
        "[ui-automation] browser open (agent-owned)"
    );
    // An id is only returned for a pane a window drew: one docked in a tab nobody shows has no page, and every call on it fails (#49722).
    if !result.queued {
        if let Some(refusal) = crate::server::browser_open_probe::refusal_if_not_drawn(&state, &result.block_id).await {
            return err_response(StatusCode::CONFLICT, refusal);
        }
    }
    let mut data = crate::server::app_api::floater_place::open_answer(&result, &browsing_as, floated_behind);
    crate::server::browser_open_size::add_to_answer(&state, &result, floating, &mut data).await;
    if let (false, Some(o)) = (already.is_empty(), data.as_object_mut()) {
        o.insert("already_on_site".to_string(), json!(already));
    }
    (StatusCode::OK, Json(json!({ "ok": true, "data": data }))).into_response()
}

/// Proxy a browser-pane request to the host and pass its `data` through:
/// the shared tail of the snapshot and act handlers.
pub(crate) async fn proxy_value(
    state: &AppState,
    route: &str,
    body: serde_json::Value,
    timeout: std::time::Duration,
) -> Result<serde_json::Value, (StatusCode, String)> {
    let host = get_host_ipc(state).await.map_err(|e| (StatusCode::SERVICE_UNAVAILABLE, e))?;
    // Noted again as the input goes out: a click that waited for the person's approval
    // opens its popup long after the call resolved its pane (browser_agent_calls.rs).
    let body_pane = crate::server::browser_hidden_pane::noted_pane(&body);
    let retry_body = body.clone();
    let host_resp = proxy_to_host_timeout(state, &host, route, body, Some(timeout))
        .await
        .map_err(|e| (StatusCode::BAD_GATEWAY, e))?;
    if host_resp.get("ok").and_then(|v| v.as_bool()) != Some(true) {
        let err = host_resp
            .get("error")
            .and_then(|v| v.as_str())
            .unwrap_or("unknown host error")
            .to_string();
        // A tab of a pane an agent drives that simply isn't the selected one is not a refusal: bring
        // that tab forward inside its own pane (LayoutStackActivate switches the stack, not the
        // person's whole view) and send the call again. The host sent nothing for a page it could
        // not show, so the retry can't deliver anything twice. Still not shown after that, the
        // window itself is minimized or covered: the answer names the one call that fixes it.
        if err.starts_with(agentmux_common::browser_control_types::PAGE_NOT_SHOWN) {
            match show_tab_and_retry(state, &host, route, &err, body_pane.as_deref(), retry_body, timeout).await {
                TabRetry::Shown(data) => return Ok(data),
                TabRetry::StillHidden => {
                    let err = format!("{err}. Bringing its tab forward inside its own pane did not show it either: run Pane focus_window if its window is minimized or covered");
                    return Err((StatusCode::BAD_REQUEST, crate::server::browser_hidden_pane::with_tab(&state.mstore, body_pane.as_deref(), err)));
                }
                TabRetry::Failed(resent) => {
                    // The tab is showing now and the resent call itself failed (a stale ref, an
                    // undelivered click): its own error is the diagnosis, not the not-shown refusal.
                    return Err((StatusCode::BAD_REQUEST, crate::server::browser_hidden_pane::with_tab(&state.mstore, body_pane.as_deref(), resent)));
                }
                TabRetry::NotWarranted => {}
            }
        }
        return Err((StatusCode::BAD_REQUEST, crate::server::browser_hidden_pane::with_tab(&state.mstore, body_pane.as_deref(), err)));
    }
    Ok(host_resp.get("data").cloned().unwrap_or(serde_json::Value::Null))
}

/// Whether a host refusal earns the bring-the-tab-forward retry: it is the not-shown answer, the
/// pane is known, and an agent drives it (a person's own pane is never switched for them here).
fn tab_retry_warranted(refusal: &str, pane: Option<&str>, owner: Option<&str>) -> bool {
    refusal.starts_with(agentmux_common::browser_control_types::PAGE_NOT_SHOWN) && pane.is_some() && owner.is_some()
}

/// How bringing a tab forward inside its own pane went.
enum TabRetry {
    /// The resent call landed; its data.
    Shown(serde_json::Value),
    /// Warranted and tried, but the page still isn't shown (its window is minimized or covered).
    StillHidden,
    /// The tab is showing and the resent call failed for its own reason; its error goes back as-is.
    Failed(String),
    /// Not an agent-driven pane (or no pane): the refusal goes back as it was.
    NotWarranted,
}

/// Bring `pane`'s tab to the front inside its own pane and resend the host call that found its page
/// not shown, a few times while the window catches up.
async fn show_tab_and_retry(
    state: &AppState,
    host: &HostIpc,
    route: &str,
    refusal: &str,
    pane: Option<&str>,
    body: serde_json::Value,
    timeout: std::time::Duration,
) -> TabRetry {
    let Some(pane) = pane else { return TabRetry::NotWarranted };
    let block = banner_for(pane).0;
    let owner = crate::server::browser_owner::owner_of(&block);
    if !tab_retry_warranted(refusal, Some(pane), owner.as_deref()) {
        return TabRetry::NotWarranted;
    }
    let cmd = crate::backend::rpc_types::CommandPaneTabData { block_id: block.clone(), action_id: None };
    if crate::server::app_api::activate_tab(state, cmd).await.is_err() {
        return TabRetry::StillHidden;
    }
    for attempt in 0..6 {
        if attempt > 0 {
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        }
        let resp = match proxy_to_host_timeout(state, host, route, body.clone(), Some(timeout)).await {
            Ok(resp) => resp,
            Err(e) => return TabRetry::Failed(e),
        };
        if resp.get("ok").and_then(|v| v.as_bool()) == Some(true) {
            return TabRetry::Shown(resp.get("data").cloned().unwrap_or(serde_json::Value::Null));
        }
        let err = resp.get("error").and_then(|v| v.as_str()).unwrap_or("unknown host error");
        if !err.starts_with(agentmux_common::browser_control_types::PAGE_NOT_SHOWN) {
            return TabRetry::Failed(err.to_string());
        }
    }
    TabRetry::StillHidden
}

pub(crate) async fn proxy_data(
    state: &AppState,
    route: &str,
    body: serde_json::Value,
    timeout: std::time::Duration,
) -> axum::response::Response {
    match proxy_value(state, route, body, timeout).await {
        Ok(data) => (StatusCode::OK, Json(json!({ "ok": true, "data": data }))).into_response(),
        Err((code, e)) => err_response(code, e),
    }
}

/// `POST /api/v1/ui/browser/snapshot` — backs `BrowserSnapshot`
/// (docs/specs/SPEC_AGENT_DRIVEN_BROWSER_PANES_2026_10_07.md §4.1).
pub(crate) async fn handle_ui_browser_snapshot(
    State(state): State<AppState>,
    caller: Option<axum::Extension<crate::server::caller::Caller>>,
    Json(req): Json<agentmux_common::api_types::UiBrowserSnapshotRequest>,
) -> impl IntoResponse {
    let block_id = match target_block_id(&state, caller.as_deref(), &req.auth, req.pane.as_deref()) {
        Ok(b) => b,
        Err((code, e)) => return err_response(code, e),
    };
    tracing::info!(agent_id = %req.auth.agent_id, block_id = %block_id, "[ui-automation] browser snapshot");
    let mut data = match proxy_value(
        &state,
        "snapshot",
        json!({ "block_id": block_id, "scope": req.scope, "scope_match": req.scope_match, "max_text": req.max_text, "include_hidden": req.include_hidden }),
        std::time::Duration::from_secs(30),
    )
    .await
    {
        Ok(d) => d,
        Err((code, e)) => return err_response(code, e),
    };
    // The popups this page opened, which an agent finds no other way
    // (SPEC_BROWSER_PANE_POPUPS_ADOPTED_2026_10_08.md §3.4).
    let popups = popup_listing(&state, &block_id, &req.auth.agent_id);
    if let Some(obj) = data.as_object_mut() {
        obj.insert("popups".to_string(), json!(popups));
    }
    (StatusCode::OK, Json(json!({ "ok": true, "data": data }))).into_response()
}

/// `opener`'s open popups for its snapshot: each one's pane id, address, and
/// whether `agent_id` may drive it (not if the person took it over).
pub(crate) fn popup_listing(state: &AppState, opener: &str, agent_id: &str) -> Vec<serde_json::Value> {
    use crate::backend::obj::Block;
    let load = |id: &str| state.mstore.get::<Block>(id).ok().flatten();
    crate::server::browser_popup::open_popups(opener, |id| load(id).is_some())
        .into_iter()
        .filter_map(|pane| {
            let block = load(&pane)?;
            let url = block.meta.get("url").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let yours = owning_agent(&block, &pane).is_some_and(|a| a.eq_ignore_ascii_case(agent_id));
            Some(json!({ "pane": pane, "url": url, "yours": yours, "kind": "pane" }))
        })
        .chain(crate::server::browser_popup::windows_of(opener).into_iter().map(|(id, w)| {
            let yours = popup_window_target(state, &id, agent_id).is_ok();
            json!({ "pane": id, "url": w.url, "yours": yours, "kind": "window" })
        }))
        .collect()
}

/// `POST /api/v1/ui/browser/set_files` — backs `BrowserSetFiles`. Only files
/// inside the calling agent's own workspace are allowed (spec §5.3): its launch
/// directory for a host agent, the folder mounted at `/workspace` for a
/// container agent.
pub(crate) async fn handle_ui_browser_set_files(
    State(state): State<AppState>,
    caller: Option<axum::Extension<crate::server::caller::Caller>>,
    Json(req): Json<agentmux_common::api_types::UiBrowserSetFilesRequest>,
) -> impl IntoResponse {
    let block_id = match target_block_id(&state, caller.as_deref(), &req.auth, req.pane.as_deref()) {
        Ok(b) => b,
        Err((code, e)) => return err_response(code, e),
    };
    let own = match verified_block_id(&state, caller.as_deref(), &req.auth) {
        Ok(b) => b,
        Err(e) => return err_response(StatusCode::UNAUTHORIZED, e),
    };
    if req.chooser {
        return crate::server::browser_chooser::fill(&state, &block_id, &own, &req.auth.agent_id, req.paths).await;
    }
    let files = match crate::server::browser_uploads::files_for_agent(&own, req.paths.clone()).await {
        Ok(f) => f,
        Err((code, e)) => return err_response(code, e),
    };
    let names: Vec<&str> = files.iter().filter_map(|f| f["name"].as_str()).collect();
    tracing::info!(agent_id = %req.auth.agent_id, block_id = %block_id, r#ref = %req.ref_, files = ?names, "[ui-automation] browser upload");
    let log = note(&block_id, &req.auth.agent_id, Kind::Upload).target(&req.ref_).detail(&names.join(", "));
    let sent = json!({ "block_id": block_id, "ref": req.ref_, "files": files });
    log.outcome(&state, proxy_value(&state, "set_files", sent, std::time::Duration::from_secs(60)).await)
}

/// `POST /api/v1/ui/browser/wait_for` — backs `BrowserWaitFor`.
pub(crate) async fn handle_ui_browser_wait_for(
    State(state): State<AppState>,
    caller: Option<axum::Extension<crate::server::caller::Caller>>,
    Json(req): Json<agentmux_common::api_types::UiBrowserWaitForRequest>,
) -> impl IntoResponse {
    let block_id = match target_block_id(&state, caller.as_deref(), &req.auth, req.pane.as_deref()) {
        Ok(b) => b,
        Err((code, e)) => return err_response(code, e),
    };
    let timeout_ms = req.timeout_ms.unwrap_or(10_000).clamp(250, 60_000);
    proxy_data(
        &state,
        "wait_for",
        json!({
            "block_id": block_id,
            "text": req.text,
            "url_contains": req.url_contains,
            "gone": req.gone,
            "state": req.state,
            "timeout_ms": timeout_ms,
        }),
        std::time::Duration::from_millis(timeout_ms + 10_000),
    )
    .await
}

/// On a browser pane an agent drives (opened with `OpenBrowser`), refuse the
/// general-purpose routes that could submit, send or delete without the
/// approval banner (spec §5.4): arbitrary script, clicks by CSS selector,
/// and the keys that press buttons. The reference tools do the same work
/// with the approval check in front of committing clicks.
/// A refusal goes in the pane's action log as `log`.
#[allow(clippy::result_large_err)]
pub(crate) fn refuse_on_driven_pane(state: &AppState, log: Note, block_id: &str, what: &str, instead: &str) -> Result<(), axum::response::Response> {
    // A popup window has no owner record of its own (it is driven through the
    // pane that opened it), and it is always driven: the same refusal holds.
    let on = if crate::server::browser_popup::is_window_id(block_id) {
        "a popup window"
    } else if crate::server::browser_owner::owner_of(block_id).is_some() {
        "a browser pane you opened with Browser's open action"
    } else {
        return Ok(());
    };
    let msg = format!("{what} isn't allowed on {on}: it could submit a form without the user's approval. Use {instead}.");
    Err(log.fail(state, StatusCode::FORBIDDEN, msg))
}

/// A popup pane (`browser:popup_of`) is driven as part of its opener: while
/// the opener exists, the agent must still own it (the person's Take over on
/// the opener ends its hold on the popups it opened too), and the opener
/// must not be waiting on the person (a hand-off there pauses its popups).
/// A popup whose opener was closed stands on its own.
pub(super) fn opener_allows(
    state: &AppState,
    block: Option<&crate::backend::obj::Block>,
    agent_id: &str,
    pane: &str,
) -> Result<(), (StatusCode, String)> {
    // Every pane up the chain, not just the one that opened this popup: a
    // popup opened by a popup is still driven as part of the pane the chain
    // started in, so Take over or a hand-off anywhere above stops it.
    let mut next = block.and_then(popup_of);
    for _ in 0..POPUP_CHAIN_LIMIT {
        let Some(opener) = next else {
            return Ok(());
        };
        let Ok(Some(opener_block)) = state.mstore.get::<crate::backend::obj::Block>(&opener) else {
            // The rest of the chain was closed: from here the popup stands on its own.
            return Ok(());
        };
        if !owning_agent(&opener_block, &opener).is_some_and(|a| a.eq_ignore_ascii_case(agent_id)) {
            return Err((
                StatusCode::FORBIDDEN,
                format!(
                    "the user took over pane {opener:?}, which opened popup {pane:?} (directly or \
                     through other popups); open a new pane with Browser's open action if you still need a browser"
                ),
            ));
        }
        not_waiting_on_user(&opener)?;
        next = popup_of(&opener_block);
    }
    if next.is_none() {
        return Ok(());
    }
    Err((StatusCode::FORBIDDEN, format!("popup {pane:?} is too many popups deep to drive")))
}

/// Whether no pane above `block` up its popup chain is waiting on the person: the waiting half
/// of `opener_allows`, for a transferred window whose taker need not own the chain above it.
fn chain_not_waiting(state: &AppState, block: &crate::backend::obj::Block) -> Result<(), (StatusCode, String)> {
    let mut next = popup_of(block);
    for _ in 0..POPUP_CHAIN_LIMIT {
        let Some(opener) = next else { return Ok(()) };
        let Ok(Some(opener_block)) = state.mstore.get::<crate::backend::obj::Block>(&opener) else {
            return Ok(());
        };
        not_waiting_on_user(&opener)?;
        next = popup_of(&opener_block);
    }
    Ok(())
}

/// How many openers up a popup's chain the checks follow. A chain this deep
/// is a page opening popups from popups on purpose; driving stops there.
const POPUP_CHAIN_LIMIT: usize = 8;

/// The pane that opened `block` as a popup pane, if it is one.
fn popup_of(block: &crate::backend::obj::Block) -> Option<String> {
    block
        .meta
        .get(crate::server::browser_popup::POPUP_OF_META_KEY)
        .and_then(|v| v.as_str())
        .filter(|o| !o.is_empty())
        .map(str::to_string)
}

/// The pane a chain of popups started in: `pane` itself unless it is a popup
/// pane, else its opener's root, as far up as the panes still exist. Popups
/// are counted over its whole tree, so a popup opening popups shares its
/// root's cap rather than getting its own.
pub(super) fn chain_root(state: &AppState, pane: &str) -> String {
    let mut root = pane.to_string();
    for _ in 0..POPUP_CHAIN_LIMIT {
        let Some(up) = state.mstore.get::<crate::backend::obj::Block>(&root).ok().flatten().as_ref().and_then(popup_of) else {
            break;
        };
        if !matches!(state.mstore.get::<crate::backend::obj::Block>(&up), Ok(Some(_))) {
            break;
        }
        root = up;
    }
    root
}

/// A popup window (a native window a pane's page opened, id `popup-…`) may be
/// driven by the agent recorded when it opened, while that agent still owns
/// the pane that opened it and that pane isn't waiting on the person
/// (SPEC_BROWSER_PANE_NATIVE_POPUPS_AGENT_DRIVEN_2026_10_08.md §5), or by the
/// agent that took it over with `Browser take_control` (`PopupWindow::transferred`).
fn popup_window_target(state: &AppState, id: &str, agent_id: &str) -> Result<String, (StatusCode, String)> {
    let Some(w) = crate::server::browser_popup::window(id) else {
        return Err((StatusCode::NOT_FOUND, format!("no popup window {id:?} (it may have been closed): Browser list names every popup window there is")));
    };
    if !w.owner.as_deref().is_some_and(|o| o.eq_ignore_ascii_case(agent_id)) {
        return Err((
            StatusCode::FORBIDDEN,
            format!(
                "popup window {id:?} isn't yours: a popup window belongs to the agent that owned \
                 the pane that opened it. Browser take_control (pane: {id:?}) takes it over"
            ),
        ));
    }
    let Ok(Some(opener)) = state.mstore.get::<crate::backend::obj::Block>(&w.opener) else {
        return Err((StatusCode::NOT_FOUND, format!("the pane that opened popup window {id:?} is gone")));
    };
    if !w.transferred && !owning_agent(&opener, &w.opener).is_some_and(|a| a.eq_ignore_ascii_case(agent_id)) {
        return Err((
            StatusCode::FORBIDDEN,
            format!(
                "the user took over pane {:?}, which opened popup window {id:?}; Browser take_control \
                 (pane: {id:?}) takes the window over without the pane, or open a new pane with \
                 Browser's open action if you still need a browser",
                w.opener
            ),
        ));
    }
    not_waiting_on_user(&w.opener)?;
    if w.transferred {
        // The taker took this window, not the chain above its opener: ancestors' ownership does
        // not gate it, but a hand-off or approval waiting above still pauses it.
        chain_not_waiting(state, &opener)?;
    } else {
        // The opener may itself be a popup pane: the whole chain above it counts.
        opener_allows(state, Some(&opener), agent_id, id)?;
    }
    Ok(id.to_string())
}

/// Where a request to the person about `target` shows: in its own banner,
/// or, for a popup window (which has no AgentMux header), in its opener's,
/// with the window's address so the banner can say which window it means.
pub(crate) fn banner_for(target: &str) -> (String, Option<String>) {
    if crate::server::browser_popup::is_window_id(target) {
        if let Some(w) = crate::server::browser_popup::window(target) {
            return (w.opener, Some(w.url));
        }
    }
    (target.to_string(), None)
}

/// Refuse a tool call on a pane that is waiting for the user: a hand-off
/// (they're working in it), an approval (they're reading the form the
/// approved click will send, which mustn't change under them), or a question.
pub(crate) fn not_waiting_on_user(pane: &str) -> Result<(), (StatusCode, String)> {
    crate::server::browser_actions::not_paused(pane)?;
    match crate::server::browser_attention::waiting_on_user(pane) {
        None => Ok(()),
        Some(kind) => Err((StatusCode::CONFLICT, crate::server::browser_waiting::paused_text(pane, kind.tools_paused(pane)))),
    }
}

/// `POST /api/v1/ui/browser/handoff` — backs `BrowserHandoff` (spec §5.2):
/// a banner in the pane asks the user to do something the agent mustn't
/// (sign in, a CAPTCHA), and the call waits for their Done or Cancel. The
/// agent's tools on that pane are refused meanwhile (`target_block_id`).
pub(crate) async fn handle_ui_browser_handoff(
    State(state): State<AppState>,
    caller: Option<axum::Extension<crate::server::caller::Caller>>,
    Json(req): Json<agentmux_common::api_types::UiBrowserHandoffRequest>,
) -> impl IntoResponse {
    let block_id = match target_block_id(&state, caller.as_deref(), &req.auth, req.pane.as_deref()) {
        Ok(b) => b,
        Err((code, e)) => return err_response(code, e),
    };
    // A popup window's request shows on its opener's banner.
    let (banner_at, in_window) = banner_for(&block_id);
    // Only a browser pane shows the banner; anywhere else the request would
    // lock the agent's own tools with nothing for the user to click.
    let is_browser = state
        .mstore
        .get::<crate::backend::obj::Block>(&banner_at)
        .ok()
        .flatten()
        .is_some_and(|b| b.meta.get("view").and_then(|v| v.as_str()) == Some("browser"));
    if !is_browser {
        return err_response(
            StatusCode::BAD_REQUEST,
            "Browser's handoff action needs a browser pane: pass the `pane` its open action returned".to_string(),
        );
    }
    let reason = match crate::server::browser_handoff_reason::handoff_reason(req.reason.trim()) {
        Ok(r) => r,
        Err(why) => return err_response(StatusCode::BAD_REQUEST, why),
    };
    // Only the host relays the user's Done or Cancel (`/api/v1/host/browser_attention`).
    // With none connected nobody can answer: refuse now rather than hold the
    // agent's tools on this pane until the timeout.
    if let Err(e) = crate::server::app_api::connections::host_to_ask_user(&state).await {
        return err_response(StatusCode::SERVICE_UNAVAILABLE, e);
    }
    let minutes = req.timeout_minutes.unwrap_or(15).clamp(1, 60);
    let floated = match crate::server::browser_sessions::handoff_float(&state, req.floating, caller.as_ref().and_then(|c| c.0.uid()), &banner_at, in_window.is_some()).await { Ok(f) => f, Err(why) => return err_response(StatusCode::CONFLICT, why) };
    let watch = crate::server::browser_attached::Watch::begin(&state, &block_id).await;
    tracing::info!(agent_id = %req.auth.agent_id, block_id = %block_id, "[ui-automation] browser hand-off");
    let raised = match crate::server::browser_attention::raise(
        &state,
        &banner_at,
        &req.auth.agent_id,
        crate::server::browser_attention::Kind::Handoff,
        json!({ "reason": reason, "window": in_window }),
    ) {
        Ok(r) => r,
        Err(e) => return err_response(e.status(), e.to_string()),
    };
    let handoff_id = raised.id().to_string();
    // If this call ends before the person answers, the hand-off reads as abandoned.
    let tracked = crate::server::browser_handoffs::Tracked::start(&handoff_id, &block_id, &req.auth.agent_id);
    let (wait, started) = (std::time::Duration::from_secs(minutes * 60), std::time::Instant::now());
    // The person's answer if it comes soon; else "waiting", and the agent ends its turn (`browser_waiting`).
    let (settled, waiting) = match raised.settled_within(crate::server::browser_waiting::grace()).await {
        Ok(answered) => answered,
        Err(raised) => {
            let who = crate::server::browser_waiting::Handoff { agent: &req.auth.agent_id, block_id: &block_id, banner_at: &banner_at, reason: &reason, watch, float: floated.clone() };
            return crate::server::browser_waiting::detach_handoff(&state, who, raised, tracked, wait, started);
        }
    };
    let answer = settled.answer;
    drop(waiting);
    let open = started.elapsed();
    tracked.finish(crate::server::browser_handoffs::State::of_answer(answer));
    note(&block_id, &req.auth.agent_id, Kind::Handoff)
        .target(&reason)
        .how(How::from_answer(answer))
        .detail(&crate::server::browser_handoffs::ended_words(settled, open))
        .record(&state);
    let done = matches!(answer, crate::server::browser_attention::Answer::Yes | crate::server::browser_attention::Answer::YesAlways | crate::server::browser_attention::Answer::YesAsking);
    let attached = if done { Some(watch.sentence(&state, &block_id).await) } else { None };
    let answer = match answer {
        crate::server::browser_attention::Answer::Yes | crate::server::browser_attention::Answer::YesAlways | crate::server::browser_attention::Answer::YesAsking => "done",
        crate::server::browser_attention::Answer::Cancelled => "cancelled",
        crate::server::browser_attention::Answer::TimedOut => "timed_out",
    };
    (StatusCode::OK, Json(json!({ "ok": true, "data": { "answer": answer, "handoff_id": handoff_id, "open_secs": open.as_secs(), "handoff": settled.handoff.map(|f| json!({ "seconds": f.seconds, "changed": f.changed })), "attached": attached, "float": floated } }))).into_response()
}

/// `POST /api/v1/host/browser_attention` — the user's answer to a hand-off
/// or approval banner, relayed by the CEF host. Only the host can call it:
/// `X-Host-Token` must be the IPC token the host registered with
/// (`host_ipc.Register`), which agents never see; the instance auth key
/// alone, which every agent has, isn't enough.
pub(crate) async fn handle_host_browser_attention(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Json(body): Json<serde_json::Value>,
) -> impl IntoResponse {
    if !from_host(&state, &headers).await {
        return err_response(StatusCode::FORBIDDEN, "only the AgentMux host can answer a pane's request".to_string());
    }
    let s = |k: &str| body.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
    let (block_id, id, decision) = (s("block_id"), s("id"), s("decision"));
    if decision == "give_back" {
        return crate::server::browser_retake::give_back(&state, &block_id);
    }
    let Some(answer) = crate::server::browser_attention::Answer::parse(&decision) else {
        return err_response(StatusCode::BAD_REQUEST, format!("unknown decision {decision:?}"));
    };
    // A hand-off's Done may carry how it was given (seconds since the card
    // appeared, whether the page changed): numbers and a flag only, only on
    // `done`, so the agent is told (spec §4). Anything else is ignored here
    // and refused by `resolve` if it is addressed to the wrong request.
    let handoff =
        (decision == "done").then(|| body.get("handoff_seconds").and_then(|v| v.as_u64()).zip(body.get("handoff_changed").and_then(|v| v.as_bool()))).flatten().map(|(seconds, changed)| {
            crate::server::browser_attention::HandoffFacts { seconds, changed }
        });
    match crate::server::browser_attention::resolve(&id, &block_id, answer, handoff) {
        Ok(()) => (StatusCode::OK, Json(json!({ "ok": true }))).into_response(),
        Err(e) => {
            // Nothing waits on that banner any more: take it down.
            crate::server::browser_attention::clear_stale(&state, &block_id, &id);
            err_response(StatusCode::NOT_FOUND, e)
        }
    }
}

/// Is this request from the CEF host? `X-Host-Token` must be the IPC token
/// the host registered with (`host_ipc.Register`), which agents never see;
/// the instance auth key alone, which every agent has, isn't enough.
pub(crate) async fn from_host(state: &AppState, headers: &axum::http::HeaderMap) -> bool {
    let presented = headers.get("x-host-token").and_then(|v| v.to_str().ok()).unwrap_or("");
    let registered = state.host_ipc.lock().await.clone().map(|h| h.token).unwrap_or_default();
    !registered.is_empty()
        && !presented.is_empty()
        && agentmux_common::secret_eq::secret_eq(presented.as_bytes(), registered.as_bytes())
}

/// The agent that owns `block_id`, if one does and the person hasn't taken
/// the pane over: the same test every `pane` argument passes.
pub(crate) fn owning_agent(block: &crate::backend::obj::Block, block_id: &str) -> Option<String> {
    let agent = crate::server::browser_owner::owner_of(block_id)?;
    crate::server::browser_owner::check(Some(block), Some(agent.as_str()), &agent, block_id)
        .ok()
        .map(|()| agent)
}

/// `POST /api/v1/host/browser_popup_window` — the host created, navigated
/// or closed a popup window, or the person took a taken-over window back
/// from its opener's strip (a native window a browser pane's page opened;
/// SPEC_BROWSER_PANE_NATIVE_POPUPS_AGENT_DRIVEN_2026_10_08.md §4). Body
/// `{event: "opened"|"navigated"|"closed"|"take_back", popup, opener, url}`.
/// Only the host can call it. The window's owner is the opener's, from srv's
/// own record; the opener's popup-windows strip is kept current.
pub(crate) async fn handle_host_browser_popup_window(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Json(body): Json<serde_json::Value>,
) -> impl IntoResponse {
    use crate::server::browser_popup as popup;
    if !from_host(&state, &headers).await {
        return err_response(StatusCode::FORBIDDEN, "only the AgentMux host can report a popup window".to_string());
    }
    let s = |k: &str| body.get(k).and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    let (event, id, opener, url) = (s("event"), s("popup"), s("opener"), s("url"));
    if !popup::is_window_id(&id) {
        return err_response(StatusCode::BAD_REQUEST, format!("not a popup window id: {id:?}"));
    }
    let touched = match event.as_str() {
        "opened" => {
            let block = match state.mstore.get::<crate::backend::obj::Block>(&opener) {
                Ok(Some(b)) if b.meta.get("view").and_then(|v| v.as_str()) == Some("browser") => b,
                // Not from a browser pane srv knows: nobody drives it.
                _ => return (StatusCode::OK, Json(json!({ "ok": true }))).into_response(),
            };
            let owner = owning_agent(&block, &opener)
                .filter(|agent| opener_allows(&state, Some(&block), agent, &opener).is_ok());
            tracing::info!(popup = %id, opener = %opener, url = %url, owner = ?owner, "[browser-popup] popup window opened");
            popup::window_opened(&id, &opener, &url, owner);
            Some(opener)
        }
        "navigated" => popup::window_navigated(&id, &url),
        "closed" => {
            tracing::info!(popup = %id, "[browser-popup] popup window closed");
            popup::window_closed(&id)
        }
        // The person's strip Take back, relayed by the host: the revocation
        // path for a transferred window, which no pane take-over reaches.
        "take_back" => {
            tracing::info!(popup = %id, "[browser-popup] popup window taken back by the user");
            if popup::release_window(&id) { popup::window(&id).map(|w| w.opener) } else { None }
        }
        other => return err_response(StatusCode::BAD_REQUEST, format!("unknown event {other:?}")),
    };
    if let Some(opener) = touched {
        update_popup_windows_strip(&state, &opener);
    }
    (StatusCode::OK, Json(json!({ "ok": true }))).into_response()
}

/// Forget every popup window and clear every opener's strip. Called when the
/// host registers: after either side restarts, the windows srv knew of are
/// gone or no longer known, and the strip, which is saved with the pane, must
/// not keep listing them.
pub(crate) fn reset_popup_windows(state: &AppState) {
    use crate::server::browser_popup as popup;
    // The windows opened from this srv's panes (in a test, other srvs share
    // the record).
    popup::clear_windows(|opener| matches!(state.mstore.get::<crate::backend::obj::Block>(opener), Ok(Some(_))));
    let blocks = match state.mstore.get_all::<crate::backend::obj::Block>() {
        Ok(b) => b,
        Err(e) => {
            tracing::warn!(error = %e, "[browser-popup] couldn't list panes to clear popup-window strips");
            return;
        }
    };
    for b in blocks.into_iter().filter(|b| b.meta.get(popup::POPUP_WINDOWS_META_KEY).is_some_and(|v| !v.is_null())) {
        let mut meta = crate::backend::obj::MetaMapType::new();
        meta.insert(popup::POPUP_WINDOWS_META_KEY.to_string(), serde_json::Value::Null);
        if let Err(e) = crate::server::http_shell::broadcast_meta_update(state, &b.oid, &meta) {
            tracing::debug!(block = %b.oid, error = %e, "[browser-popup] stale popup-window strip not cleared");
        }
    }
}

/// Rewrite `opener`'s popup-windows strip (`browser:popup_windows`). The
/// opener may be closing; then there's nothing to update.
pub(crate) fn update_popup_windows_strip(state: &AppState, opener: &str) {
    use crate::server::browser_popup as popup;
    let value = popup::strip_value(opener);
    let value = if value.as_array().is_some_and(|a| a.is_empty()) { serde_json::Value::Null } else { value };
    let mut meta = crate::backend::obj::MetaMapType::new();
    meta.insert(popup::POPUP_WINDOWS_META_KEY.to_string(), value);
    if let Err(e) = crate::server::http_shell::broadcast_meta_update(state, opener, &meta) {
        tracing::debug!(opener = %opener, error = %e, "[browser-popup] popup-windows strip not updated");
    }
}

/// `POST /api/v1/ui/browser/act` — backs `BrowserClick`, `BrowserFill`,
/// `BrowserSelect` and `BrowserCheck` (spec §4.2).
pub(crate) async fn handle_ui_browser_act(
    State(state): State<AppState>,
    caller: Option<axum::Extension<crate::server::caller::Caller>>,
    Json(req): Json<agentmux_common::api_types::UiBrowserActRequest>,
) -> impl IntoResponse {
    let block_id = match target_block_id(&state, caller.as_deref(), &req.auth, req.pane.as_deref()) {
        Ok(b) => b,
        Err((code, e)) => return err_response(code, e),
    };
    // The typed text isn't logged: it can be anything the agent was given.
    tracing::info!(agent_id = %req.auth.agent_id, block_id = %block_id, action = %req.action, r#ref = %req.ref_, "[ui-automation] browser act");
    let log = || Note::act(&block_id, &req);
    // `approved` carries what the user was shown: the host checks the form
    // still matches it before clicking (the page's own script could have
    // changed it while they read the banner).
    let body = |approved: Option<&serde_json::Value>| {
        json!({
            "block_id": block_id,
            "ref": req.ref_,
            "action": req.action,
            "text": req.text,
            "option": req.option,
            "checked": req.checked,
            "approved": approved.is_some(),
            "approved_as": approved,
            "point": req.point,
        })
    };
    let first = match proxy_value(&state, "act", body(None), std::time::Duration::from_secs(20)).await {
        Ok(d) => d,
        Err(e) => return log().outcome(&state, Err(e)),
    };
    // A committing click (submit, send, pay, delete, ...) waits for the
    // user's approval in the pane; only their click there lets it through
    // (spec §5.4).
    let Some(ask) = first.pointer("/after/needs_approval").cloned() else {
        // A fill into a secret field says which kind in the Log (never the value).
        return log().secret_fill(&first).outcome(&state, Ok(first));
    };
    // A canvas's question carries its picture, marked with the point (spec §4.4).
    let ask = match crate::server::browser_canvas_card::with_card(&first, ask) {
        Ok(ask) => ask,
        Err(e) => return log().outcome(&state, Err(e)),
    };
    // Bypass (bypass spec §4.1): the person let this agent click without
    // asking on this page's site.
    if let Some(resp) =
        crate::server::browser_bypass_routes::bypassed_click(&state, &block_id, &req.auth.agent_id, &ask, body(Some(&ask)), "act", log()).await
    {
        return resp;
    }
    tracing::info!(agent_id = %req.auth.agent_id, block_id = %block_id, "[ui-automation] browser act waits for approval");
    crate::server::browser_click_approval::ask_then_click(&state, &block_id, &req.auth.agent_id, "act", &ask, body(Some(&ask)), log).await
}

#[cfg(test)]
#[path = "ui_handlers_tests.rs"]
mod tests;

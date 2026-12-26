// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Small helper functions extracted from client/mod.rs in
//! task #182 PR-G for navigability.

/// Quote a string as a JavaScript string literal — escape backslashes,
/// quotes, and newlines so it's safe to embed inside `<script>` via
/// `format!`. Used by the recovery page to inject the app URL for the
/// Reload button's navigation target.
use super::srv_failure;
use super::dlog;
use super::service_call::{service_body, service_call, ServiceCallError};
use agentmux_common::AUTH_KEY_HEADER;

pub(crate) fn js_string_literal(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '<' => out.push_str("\\u003c"), // defense against </script> injection
            '>' => out.push_str("\\u003e"),
            '&' => out.push_str("\\u0026"),
            c if (c as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Minimal HTML escape for the recovery page. Only the characters that
/// would break the `format!`-templated string need attention; the input
/// (CEF status enum + cef-provided error string) is trusted but may
/// contain `&` / `<` / `>` in some failure modes.
pub(crate) fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

impl crate::state::AppState {
    /// `backend_close_window`'s `stays_running` for a window closing now.
    pub(crate) fn stays_running_after_close(&self) -> bool {
        self.host_state.lock().stays_running_after_close()
    }
}

/// Tell the backend to close a window's workspace/tabs/shells.
///
/// `stays_running`: AgentMux goes on after this close (`HostState::stays_running_after_close`), so the backend
/// keeps the last window's agents going. `false` for a row that never was a window on screen.
///
/// Uses a raw TCP connection so no async runtime or extra crate is needed.
/// Called from a background thread in `on_before_close` so the CEF UI thread
/// is not blocked. No longer fire-and-forget as of
/// docs/specs/SPEC_WINDOW_LIFECYCLE_CLOSE_RELIABILITY_2026_07_04.md: the
/// response is read and a non-200 status, write failure, or connect
/// failure is logged via `tracing::error!` — still asynchronous from the
/// caller's perspective (this whole function runs off the UI thread), but
/// failures are no longer silently swallowed.
pub(crate) fn backend_close_window(web_endpoint: &str, window_id: &str, stays_running: bool) {
    use std::io::Write;

    // Parse host:port from "http://127.0.0.1:PORT"
    let addr_str = web_endpoint
        .trim_start_matches("http://")
        .trim_start_matches("https://");
    let addr: std::net::SocketAddr = match addr_str.parse() {
        Ok(a) => a,
        Err(e) => {
            tracing::warn!("[backend_close_window] cannot parse endpoint '{}': {}", web_endpoint, e);
            return;
        }
    };

    let body = serde_json::json!({
        "service": "window",
        "method": "CloseWindow",
        "args": [window_id, stays_running],
        "uicontext": null,
    }).to_string();
    // Auth via the X-AuthKey HEADER. The legacy `?authkey=` query param was
    // deliberately disabled for HTTP routes in the 2026-05-11 security audit
    // (C3 — see srv test `auth_rejects_query_param_on_http_routes`; only /ws
    // still honors it), which silently broke this request with a 401 ever
    // since — unnoticed because `on_before_close` (the only caller) never
    // fires for parked pool-window browsers, and pre-#1965 the response was
    // never read. First observed live via the round-6 demote path
    // (retro-window-lifecycle-leak-2026-07-04).
    let request = format!(
        "POST /agentmux/service HTTP/1.1\r\n\
         Host: 127.0.0.1\r\n\
         {AUTH_KEY_HEADER}: {}\r\n\
         Content-Type: application/json\r\n\
         Content-Length: {}\r\n\
         Connection: close\r\n\
         \r\n\
         {}",
        super::service_call::host_credential(), body.len(), body
    );

    dlog(&format!("backend_close_window: connecting to {} for window_id={}", addr, window_id));
    let timeout = std::time::Duration::from_millis(2000);
    match std::net::TcpStream::connect_timeout(&addr, timeout) {
        Ok(mut stream) => {
            stream.set_write_timeout(Some(timeout)).ok();
            stream.set_read_timeout(Some(timeout)).ok();
            match stream.write_all(request.as_bytes()) {
                Ok(_) => {
                    dlog(&format!("backend_close_window: sent request for window_id={}", window_id));
                    // Read the response so a failed/rejected CloseWindow call
                    // is actually visible instead of silently dropped — this
                    // was previously "fire-and-forget: we write the request
                    // and don't read the response" (see
                    // docs/retro/retro-window-lifecycle-leak-2026-07-04.md,
                    // docs/specs/SPEC_WINDOW_LIFECYCLE_CLOSE_RELIABILITY_2026_07_04.md
                    // §2.2). Not fully synchronous from the caller's
                    // perspective — this still runs on its own background
                    // thread — but the outcome is no longer swallowed.
                    use std::io::Read;
                    let mut resp = String::new();
                    let _ = stream.read_to_string(&mut resp);
                    let first_line = resp.lines().next().unwrap_or("(empty)").to_string();
                    dlog(&format!("backend_close_window: response first line: {}", first_line));
                    if !first_line.contains(" 200 ") && !first_line.starts_with("HTTP/1.1 200") {
                        tracing::error!(
                            window_id = %window_id,
                            response = %first_line,
                            "[backend_close_window] CloseWindow request did not succeed — \
                             window_id will remain orphaned in the reducer's state.windows"
                        );
                    }
                }
                Err(e) => {
                    dlog(&format!("backend_close_window: write failed: {}", e));
                    tracing::error!(
                        window_id = %window_id,
                        error = %e,
                        "[backend_close_window] write failed — CloseWindow never reached the backend"
                    );
                }
            }
        }
        Err(e) => {
            dlog(&format!("backend_close_window: connect failed to {}: {}", addr, e));
            tracing::error!(
                window_id = %window_id,
                addr = %addr,
                error = %e,
                "[backend_close_window] connect failed — CloseWindow never reached the backend"
            );
        }
    }
}

/// Parse "http://host:port" / "https://host:port" into a `SocketAddr`, or
/// `None` (logged) if it doesn't parse. Shared by the two SPEC_PILLAR1_STEP2
/// helpers below — factored out rather than duplicating
/// `backend_close_window`'s inline parse.
fn parse_web_endpoint(web_endpoint: &str, caller: &str) -> Option<std::net::SocketAddr> {
    let addr_str = web_endpoint
        .trim_start_matches("http://")
        .trim_start_matches("https://");
    match addr_str.parse() {
        Ok(a) => Some(a),
        Err(e) => {
            tracing::warn!("[{caller}] cannot parse endpoint '{}': {}", web_endpoint, e);
            None
        }
    }
}

/// Relay the user's answer to an agent's browser-pane request (a hand-off
/// or an approval banner) to srv, as the host: `X-Host-Token` carries this
/// host's IPC token, which srv checks against the one we registered and
/// agents never see (SPEC_AGENT_DRIVEN_BROWSER_PANES_2026_10_07.md §5.2, §5.4).
pub(crate) fn backend_browser_attention(
    web_endpoint: &str,
    auth_key: &str,
    ipc_token: &str,
    body: &serde_json::Value,
) -> Result<(), String> {
    post_as_host(web_endpoint, auth_key, ipc_token, "/api/v1/host/browser_attention", body)
        .map(|_| ())
        .map_err(|e| match srv_failure::reach_of(&e) {
            Some(_) => srv_failure::plain_once("send your answer", e),
            None => format!("srv refused the answer: {e}"),
        })
}

/// Relay the person's Bypass or End bypass to srv, as the host
/// (SPEC_BROWSER_PANE_BYPASS_2026_10_16.md §5). Returns srv's `data`; srv's
/// refusal (the page moved, the owner changed) comes back as the error, for
/// the confirmation to show.
pub(crate) fn backend_browser_bypass(
    web_endpoint: &str,
    auth_key: &str,
    ipc_token: &str,
    body: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    // Setting it is the same each time, so a call that doesn't reach srv is tried again,
    // unless the person has asked the opposite since (the ticket).
    // srv's own reason, not the status line, is what the person should read.
    let what = if body.get("on").and_then(|v| v.as_bool()) == Some(false) { "stop auto-approve" } else { "turn on auto-approve" };
    let ticket = srv_failure::Ticket::take(format!("bypass:{}", body.get("block_id").and_then(|v| v.as_str()).unwrap_or("")));
    let raw = srv_failure::retrying(&srv_failure::RETRY_PAUSES, || ticket.is_latest(), || {
        post_as_host_within(web_endpoint, auth_key, ipc_token, "/api/v1/host/browser_bypass", body, srv_failure::TRY_WITHIN)
    })
    .map_err(|e| srv_failure::plain(what, srv_error(&e)))?;
    let parsed: serde_json::Value =
        serde_json::from_str(&raw).map_err(|e| format!("srv answered something that isn't JSON: {e}"))?;
    Ok(parsed.get("data").cloned().unwrap_or(serde_json::Value::Null))
}

/// Relay the person's Pause or Resume in an agent-driven browser pane's
/// header to srv, as the host, so no agent can resume itself. Returns srv's
/// `data`; its refusal comes back as the error, for the header to show.
pub(crate) fn backend_browser_pause(
    web_endpoint: &str,
    auth_key: &str,
    ipc_token: &str,
    body: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    // Pause and Resume set a state, so a call that doesn't reach srv is tried again.
    let what = if body.get("paused").and_then(|v| v.as_bool()) == Some(false) { "resume the agent" } else { "pause the agent" };
    let ticket = srv_failure::Ticket::take(format!("pause:{}", body.get("block_id").and_then(|v| v.as_str()).unwrap_or("")));
    let raw = srv_failure::retrying(&srv_failure::RETRY_PAUSES, || ticket.is_latest(), || {
        post_as_host_within(web_endpoint, auth_key, ipc_token, "/api/v1/host/browser_pause", body, srv_failure::TRY_WITHIN)
    })
    .map_err(|e| srv_failure::plain(what, srv_error(&e)))?;
    let parsed: serde_json::Value =
        serde_json::from_str(&raw).map_err(|e| format!("srv answered something that isn't JSON: {e}"))?;
    Ok(parsed.get("data").cloned().unwrap_or(serde_json::Value::Null))
}

/// Relay the user's answer to a widget install prompt to srv, as the host:
/// srv accepts an approval only with this host's IPC token, which agents never
/// see (SPEC_USER_WIDGETS_AND_WIDGET_API_2026_10_09.md §8.3).
pub(crate) fn backend_widget_approval(
    web_endpoint: &str,
    auth_key: &str,
    ipc_token: &str,
    body: &serde_json::Value,
) -> Result<(), String> {
    post_as_host(web_endpoint, auth_key, ipc_token, "/api/v1/host/widget_approval", body)
        .map(|_| ())
        .map_err(|e| format!("srv refused the approval: {e}"))
}

/// Relay the person's answer about a pack to srv, as the host, for the same reason as a widget's.
pub(crate) fn backend_pack_approval(web_endpoint: &str, auth_key: &str, ipc_token: &str, body: &serde_json::Value) -> Result<(), String> {
    post_as_host(web_endpoint, auth_key, ipc_token, "/api/v1/host/pack_approval", body)
        .map(|_| ())
        .map_err(|e| format!("srv refused it: {e}"))
}

/// Relay one of the Vault pane's operations to srv, as the host: srv takes
/// Vault operations only with this host's IPC token, which agents never see
/// (SPEC_VAULT_PANE_AGENTS_USE_SECRETS_UNSEEN_2026_10_19.md §5.4). Returns
/// srv's `data`, or its error message. Up to a minute: the first operation
/// may wait on the keychain asking the person. Blocking: run it off the UI
/// thread.
pub(crate) fn backend_vault(
    web_endpoint: &str,
    auth_key: &str,
    ipc_token: &str,
    body: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    host_data_op(web_endpoint, auth_key, ipc_token, "/api/v1/host/vault", body)
}

/// Relay one of a Google account panel's operations (who may use which
/// service) to srv, as the host: srv takes them only with this host's IPC
/// token, so an agent can't grant itself access (connectors spec D4).
/// Blocking: run it off the UI thread.
pub(crate) fn backend_google(
    web_endpoint: &str,
    auth_key: &str,
    ipc_token: &str,
    body: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    host_data_op(web_endpoint, auth_key, ipc_token, "/api/v1/host/google", body)
}

/// Relay one of the pairing panels' actions (ask, accept, type the code, share, unpair, ...) to srv, as the host: srv takes them only
/// with this host's IPC token, so an agent can't pair a machine (`docs/specs/SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE_2026_12_07.md` 4.4).
/// Blocking: run it off the UI thread.
pub(crate) fn backend_lan_pairing(
    web_endpoint: &str,
    auth_key: &str,
    ipc_token: &str,
    body: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    host_data_op(web_endpoint, auth_key, ipc_token, "/api/v1/host/lan_pairing", body)
}

/// POST `body` to a host route that answers `{ data }` or `{ error }`.
fn host_data_op(
    web_endpoint: &str,
    auth_key: &str,
    ipc_token: &str,
    path: &str,
    body: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    let raw = post_as_host_within(web_endpoint, auth_key, ipc_token, path, body, std::time::Duration::from_secs(60))
        .map_err(|e| {
            e.find('{')
                .and_then(|i| serde_json::from_str::<serde_json::Value>(&e[i..]).ok())
                .and_then(|v| v.get("error").and_then(|m| m.as_str()).map(str::to_string))
                .unwrap_or(e)
        })?;
    let parsed: serde_json::Value =
        serde_json::from_str(&raw).map_err(|e| format!("srv answered something that isn't JSON: {e}"))?;
    Ok(parsed.get("data").cloned().unwrap_or(serde_json::Value::Null))
}

/// Relay the user's answer to an agent's upgrade request, as the host.
/// Blocking: run it off the UI thread.
pub(crate) fn backend_upgrade_request(
    web_endpoint: &str,
    auth_key: &str,
    ipc_token: &str,
    body: &serde_json::Value,
) -> Result<(), String> {
    if body["accept"] == true {
        // The launcher's confirmation follows; let it come to the front.
        crate::parent_process::allow_launcher_foreground();
    }
    post_as_host(web_endpoint, auth_key, ipc_token, "/api/v1/host/upgrade_request", body)
        .map(|_| ())
        .map_err(|e| format!("srv refused the answer: {e}"))
}

/// Relay the user's answer to an agent's request to drive a native app, as
/// the host. Blocking: run it off the UI thread.
pub(crate) fn backend_desktop_request(
    web_endpoint: &str,
    auth_key: &str,
    ipc_token: &str,
    body: &serde_json::Value,
) -> Result<(), String> {
    post_as_host(web_endpoint, auth_key, ipc_token, "/api/v1/host/desktop_request", body)
        .map(|_| ())
        .map_err(|e| format!("srv refused the answer: {e}"))
}

/// Relay the user's Stop for an agent driving a native app, as the host.
/// Blocking: run it off the UI thread.
pub(crate) fn backend_desktop_stop(
    web_endpoint: &str,
    auth_key: &str,
    ipc_token: &str,
    body: &serde_json::Value,
) -> Result<(), String> {
    post_as_host(web_endpoint, auth_key, ipc_token, "/api/v1/host/desktop_stop", body)
        .map(|_| ())
        .map_err(|e| format!("srv refused the stop: {e}"))
}

/// Vouch to srv, as the host, for the window connection a challenge was
/// issued to (`{nonce}`): operator-only actions need this proof, which an
/// agent holding the instance key can't give. Blocking: run it off the UI
/// thread.
pub(crate) fn backend_operator_attest(
    web_endpoint: &str,
    auth_key: &str,
    ipc_token: &str,
    body: &serde_json::Value,
) -> Result<(), String> {
    post_as_host(web_endpoint, auth_key, ipc_token, "/api/v1/host/operator_attest", body)
        .map(|_| ())
        .map_err(|e| format!("srv refused the proof: {}", srv_error(&e)))
}

/// Relay a click in the version panel (`download`, `restart`, `cancel`), as
/// the host, and return srv's status after it. Blocking: run it off the UI
/// thread.
pub(crate) fn backend_app_update(
    web_endpoint: &str,
    auth_key: &str,
    ipc_token: &str,
    body: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    if body["action"] == "restart" {
        // The launcher's confirmation follows; let it come to the front.
        crate::parent_process::allow_launcher_foreground();
    }
    let raw = post_as_host(web_endpoint, auth_key, ipc_token, "/api/v1/host/app_update", body).map_err(|e| srv_error(&e))?;
    let parsed: serde_json::Value =
        serde_json::from_str(&raw).map_err(|e| format!("srv answered something that isn't JSON: {e}"))?;
    Ok(parsed.get("data").cloned().unwrap_or(serde_json::Value::Null))
}

/// srv's own `error` from a refusal [`post_as_host`] passed on (status line,
/// then the JSON body), which the version panel shows as it is; anything else
/// unchanged.
fn srv_error(err: &str) -> String {
    err.find('{')
        .and_then(|i| serde_json::from_str::<serde_json::Value>(&err[i..]).ok())
        .and_then(|v| v.get("error").and_then(|e| e.as_str()).map(str::to_string))
        .unwrap_or_else(|| err.to_string())
}

/// Report a popup a browser pane's page opened, as the host, and return
/// srv's `data`: `{admitted: true, pane}` when srv opened it as a pane tab (a
/// window: beside its opener), `{admitted: false, reason}` when the caller should open it in
/// the system browser (SPEC_BROWSER_PANE_POPUPS_ADOPTED_2026_10_08.md).
/// Blocking: run it off the UI thread.
pub(crate) fn backend_browser_popup(
    web_endpoint: &str,
    auth_key: &str,
    ipc_token: &str,
    body: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    let raw = post_as_host(web_endpoint, auth_key, ipc_token, "/api/v1/host/browser_popup", body)?;
    let parsed: serde_json::Value =
        serde_json::from_str(&raw).map_err(|e| format!("srv answered something that isn't JSON: {e}"))?;
    Ok(parsed.get("data").cloned().unwrap_or(serde_json::Value::Null))
}

/// Report a popup window a browser pane's page opened (`opened`, `navigated`,
/// `closed`), as the host
/// (SPEC_BROWSER_PANE_NATIVE_POPUPS_AGENT_DRIVEN_2026_10_08.md §4).
/// Blocking: run it off the UI thread.
pub(crate) fn backend_browser_popup_window(
    web_endpoint: &str,
    auth_key: &str,
    ipc_token: &str,
    body: &serde_json::Value,
) -> Result<(), String> {
    post_as_host(web_endpoint, auth_key, ipc_token, "/api/v1/host/browser_popup_window", body).map(|_| ())
}

/// Report a navigation stopped because it left its pane's site list
/// (SPEC_BROWSER_PANE_ALLOWED_ORIGINS_2026_10_09.md §6), as the host. srv
/// asks the person, loads it, or shows why it stopped. Returns srv's `data`:
/// `{asked, settled, reason}`. Blocking: run it off the UI thread.
pub(crate) fn backend_browser_navigation(
    web_endpoint: &str,
    auth_key: &str,
    ipc_token: &str,
    body: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    let raw = post_as_host(web_endpoint, auth_key, ipc_token, "/api/v1/host/browser_navigation", body)?;
    let parsed: serde_json::Value =
        serde_json::from_str(&raw).map_err(|e| format!("srv answered something that isn't JSON: {e}"))?;
    Ok(parsed.get("data").cloned().unwrap_or(serde_json::Value::Null))
}

/// Ask srv what to do with a page's dialog in an agent-driven pane
/// (SPEC_BROWSER_PANE_NATIVE_DIALOGS_2026_10_17.md §4.1), or tell it one
/// ended. Returns srv's `decision`: `accept`, `cancel`, `parked` or (for a file chooser) `hold`. Blocking:
/// run it off the UI thread.
pub(crate) fn backend_browser_dialog(
    web_endpoint: &str,
    auth_key: &str,
    ipc_token: &str,
    body: &serde_json::Value,
) -> Result<String, String> {
    let raw = post_as_host(web_endpoint, auth_key, ipc_token, "/api/v1/host/browser_dialog", body)?;
    let parsed: serde_json::Value =
        serde_json::from_str(&raw).map_err(|e| format!("srv answered something that isn't JSON: {e}"))?;
    parsed
        .pointer("/data/decision")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .ok_or_else(|| "srv's answer has no decision".to_string())
}

/// Ask srv what to do with a page's camera or microphone request in an agent-driven pane. Returns
/// srv's `decision`: `allow` or `deny`. Blocking: run it off the UI thread.
pub(crate) fn backend_browser_permission(
    web_endpoint: &str,
    auth_key: &str,
    ipc_token: &str,
    body: &serde_json::Value,
) -> Result<String, String> {
    let raw = post_as_host(web_endpoint, auth_key, ipc_token, "/api/v1/host/browser_permission", body)?;
    let parsed: serde_json::Value =
        serde_json::from_str(&raw).map_err(|e| format!("srv answered something that isn't JSON: {e}"))?;
    parsed
        .pointer("/data/decision")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .ok_or_else(|| "srv's answer has no decision".to_string())
}

/// Hand srv a deep link another program opened (docs/specs/SPEC_DEEP_LINKS_ONE_FRAMEWORK_2026_11_20.md R18, G4e):
/// `POST /api/v1/host/deeplink_open`, in `window_id` when given (else srv picks the window the person used last). srv
/// waits up to 13 s for the window to carry it out, so this waits 20. Returns srv's answer: the outcome, and the
/// `window_id` it opened in. Blocking: run it off the UI thread.
pub(crate) fn backend_deeplink_open(web_endpoint: &str, auth_key: &str, ipc_token: &str, link: &str, window_id: Option<&str>) -> Result<serde_json::Value, String> {
    let body = match window_id {
        Some(w) => serde_json::json!({ "link": link, "window_id": w }),
        None => serde_json::json!({ "link": link }),
    };
    let raw = post_as_host_within(web_endpoint, auth_key, ipc_token, "/api/v1/host/deeplink_open", &body, std::time::Duration::from_secs(20))?;
    serde_json::from_str(&raw).map_err(|e| format!("srv answered something that isn't JSON: {e}"))
}

/// POST `body` to srv's `path` as the host: `X-Host-Token` carries this
/// host's IPC token, which srv checks against the one we registered and
/// agents never see. Returns the response body on a 200, else an error with
/// the status line and body.
fn post_as_host(
    web_endpoint: &str,
    auth_key: &str,
    ipc_token: &str,
    path: &str,
    body: &serde_json::Value,
) -> Result<String, String> {
    post_as_host_within(web_endpoint, auth_key, ipc_token, path, body, std::time::Duration::from_secs(10))
}

/// [`post_as_host`], waiting up to `timeout` for srv's answer.
fn post_as_host_within(
    web_endpoint: &str,
    auth_key: &str,
    ipc_token: &str,
    path: &str,
    body: &serde_json::Value,
    timeout: std::time::Duration,
) -> Result<String, String> {
    use std::io::{Read, Write};
    let addr = parse_web_endpoint(web_endpoint, path).ok_or("no srv endpoint")?;
    let body = body.to_string();
    let request = format!(
        "POST {path} HTTP/1.1\r\n\
         Host: 127.0.0.1\r\n\
         {AUTH_KEY_HEADER}: {auth_key}\r\n\
         X-Host-Token: {ipc_token}\r\n\
         Content-Type: application/json\r\n\
         Content-Length: {}\r\n\
         Connection: close\r\n\
         \r\n\
         {body}",
        body.len()
    );
    let mut stream = std::net::TcpStream::connect_timeout(&addr, timeout).map_err(|e| format!("connect to srv: {e}"))?;
    stream.set_read_timeout(Some(timeout)).ok();
    stream.set_write_timeout(Some(timeout)).ok();
    stream.write_all(request.as_bytes()).map_err(|e| format!("write to srv: {e}"))?;
    let mut raw = String::new();
    stream.read_to_string(&mut raw).map_err(|e| format!("read from srv: {e}"))?;
    let first = raw.lines().next().unwrap_or("");
    let detail = raw.split("\r\n\r\n").nth(1).unwrap_or("").trim().to_string();
    if first.contains(" 200 ") {
        Ok(detail)
    } else {
        Err(format!("{first} {detail}"))
    }
}

/// SPEC_PILLAR1_STEP2 Slice A Phase 2 — write-through the host's per-window
/// opacity to srv's `Window.opacity` so a crashed/restarted host can restore
/// it (via `backend_get_window_opacity` below). Fire-and-forget, same shape
/// as `backend_close_window`: raw TCP, no async runtime needed, always
/// called from its own background thread (see `set_window_opacity` in
/// `commands/window/transparency.rs`) so a slow/failed srv round-trip never
/// stalls the opacity change the user is actively making. Failures are
/// logged, not surfaced — a missed write-through only affects crash
/// recovery, not the live opacity the user just set (which already applied
/// via the local Win32/AppKit/X11 side-effect before this is even called).
///
/// `opacity: None` sends a real JSON `null` — srv's `SetWindowOpacity` RPC
/// treats that as an explicit clear (`Window.opacity = None`), distinct
/// from `Some(1.0)` ("set to fully opaque"). Mirrors the reducer's own
/// `WindowOpacityApplied`/`WindowOpacityCleared` distinction (the caller in
/// `transparency.rs` maps `Cleared` to `None`, not `Some(1.0)`).
pub(crate) fn backend_set_window_opacity(web_endpoint: &str, auth_key: &str, window_id: &str, opacity: Option<f32>) {
    let Some(addr) = parse_web_endpoint(web_endpoint, "backend_set_window_opacity") else {
        return;
    };
    let body = service_body("window", "SetWindowOpacity", serde_json::json!([window_id, opacity]));
    match service_call(addr, auth_key, &body) {
        Ok(r) if r.status_ok() => {}
        Ok(r) => tracing::warn!(
            window_id = %window_id,
            response = %r.first_line(),
            "[backend_set_window_opacity] SetWindowOpacity did not succeed — opacity mirror not persisted"
        ),
        // A read failure used to fall through to the "(empty)" status line.
        Err(ServiceCallError::Read(_)) => tracing::warn!(
            window_id = %window_id,
            response = "(empty)",
            "[backend_set_window_opacity] SetWindowOpacity did not succeed — opacity mirror not persisted"
        ),
        Err(ServiceCallError::Write(e)) => tracing::warn!(
            window_id = %window_id,
            error = %e,
            "[backend_set_window_opacity] write failed — opacity mirror not persisted"
        ),
        Err(ServiceCallError::Connect(e)) => tracing::warn!(
            window_id = %window_id,
            addr = %addr,
            error = %e,
            "[backend_set_window_opacity] connect failed — opacity mirror not persisted"
        ),
    }
}

/// Write-through a window's position/size to srv's `Window.pos`/`winsize`
/// mirror (via `backend_get_window_pos_and_size` below) so a full
/// process-tree restart — where the launcher's live in-memory
/// `WindowMirror.last_rect` is also gone, not just the main window — can
/// still recreate secondary windows at their exact last geometry instead of
/// a default placement. Fire-and-forget, same shape as
/// `backend_set_window_opacity`: raw TCP, always called from its own
/// background thread (see `report_position_for_srv_writethrough` in
/// `commands/window/position_persist.rs`) so a slow/failed srv round-trip
/// never stalls the live window move the user is actively making.
///
/// `rect` is Win32 screen-coordinate `left/top/right/bottom`
/// (`agentmux_common::ipc::Rect`); converted here to srv's `pos: {x, y}` /
/// `size: {width, height}` shape (`crates/srv-core/src/backend/obj.rs`'s
/// `Point`/`WinSize`) since the two crates don't share these types directly
/// — the wire format is plain JSON either way.
#[cfg(any(target_os = "windows", target_os = "macos"))]
pub(crate) fn backend_set_window_pos_and_size(web_endpoint: &str, auth_key: &str, window_id: &str, rect: agentmux_common::ipc::Rect) {
    let Some(addr) = parse_web_endpoint(web_endpoint, "backend_set_window_pos_and_size") else {
        return;
    };
    let body = service_body("window", "SetWindowPosAndSize", serde_json::json!([
        window_id,
        { "x": rect.left, "y": rect.top },
        { "width": rect.right - rect.left, "height": rect.bottom - rect.top },
    ]));
    match service_call(addr, auth_key, &body) {
        Ok(r) if r.status_ok() => {}
        Ok(r) => tracing::warn!(
            window_id = %window_id,
            response = %r.first_line(),
            "[backend_set_window_pos_and_size] SetWindowPosAndSize did not succeed — position mirror not persisted"
        ),
        // A read failure used to fall through to the "(empty)" status line.
        Err(ServiceCallError::Read(_)) => tracing::warn!(
            window_id = %window_id,
            response = "(empty)",
            "[backend_set_window_pos_and_size] SetWindowPosAndSize did not succeed — position mirror not persisted"
        ),
        Err(ServiceCallError::Write(e)) => tracing::warn!(
            window_id = %window_id,
            error = %e,
            "[backend_set_window_pos_and_size] write failed — position mirror not persisted"
        ),
        Err(ServiceCallError::Connect(e)) => tracing::warn!(
            window_id = %window_id,
            addr = %addr,
            error = %e,
            "[backend_set_window_pos_and_size] connect failed — position mirror not persisted"
        ),
    }
}

/// SPEC_PILLAR1_STEP3 Phase 2 — write-through a window's `kind` +
/// `parent_window_id` to srv, so a future reproject can tell which
/// native-window creation path to drive for each window. Fire-and-forget,
/// same shape as `backend_set_window_opacity`: raw TCP, called from its own
/// background thread (see `register_backend_window` in
/// `commands/window/meta.rs`) so a slow/failed srv round-trip never stalls
/// the registration the frontend is actively completing.
///
/// `parent_window_id` must already be resolved to a srv `Window.oid` by the
/// caller — `WindowMeta.parent_instance_id` (the host-side source of this
/// value) is a window LABEL, not a srv id; the caller resolves it via
/// `AppState::backend_window_id` before calling this.
pub(crate) fn backend_set_window_topology(
    web_endpoint: &str,
    auth_key: &str,
    window_id: &str,
    kind: &str,
    parent_window_id: Option<&str>,
) {
    let Some(addr) = parse_web_endpoint(web_endpoint, "backend_set_window_topology") else {
        return;
    };
    let body = service_body("window", "SetWindowTopology", serde_json::json!([window_id, kind, parent_window_id]));
    match service_call(addr, auth_key, &body) {
        Ok(r) if r.status_ok() => {}
        Ok(r) => tracing::warn!(
            window_id = %window_id,
            response = %r.first_line(),
            "[backend_set_window_topology] SetWindowTopology did not succeed — topology mirror not persisted"
        ),
        // A read failure used to fall through to the "(empty)" status line.
        Err(ServiceCallError::Read(_)) => tracing::warn!(
            window_id = %window_id,
            response = "(empty)",
            "[backend_set_window_topology] SetWindowTopology did not succeed — topology mirror not persisted"
        ),
        Err(ServiceCallError::Write(e)) => tracing::warn!(
            window_id = %window_id,
            error = %e,
            "[backend_set_window_topology] write failed — topology mirror not persisted"
        ),
        Err(ServiceCallError::Connect(e)) => tracing::warn!(
            window_id = %window_id,
            addr = %addr,
            error = %e,
            "[backend_set_window_topology] connect failed — topology mirror not persisted"
        ),
    }
}

/// SPEC_PILLAR1_STEP2 Slice A Phase 2 — read back the last-persisted opacity
/// for `window_id` from srv (the crash-recovery path: the host's in-memory
/// `window_opacities` map is empty on a fresh process, so a restart falls
/// back to this instead of defaulting to fully opaque). Blocking — callers
/// run it via `tokio::task::spawn_blocking` (see `get_window_opacity` in
/// `commands/window/transparency.rs`), not inline on an async task, since
/// this does a real network round-trip.
///
/// Returns `None` on any failure (parse/connect/non-200/missing field) —
/// the caller's existing `unwrap_or(1.0)` fallback covers all of those
/// identically, so there's no need to distinguish "srv has no value" from
/// "couldn't reach srv" here.
pub(crate) fn backend_get_window_opacity(web_endpoint: &str, auth_key: &str, window_id: &str) -> Option<f32> {
    let addr = parse_web_endpoint(web_endpoint, "backend_get_window_opacity")?;
    let body = service_body("window", "GetWindow", serde_json::json!([window_id]));
    let data = match service_call(addr, auth_key, &body) {
        Ok(r) => r.data_if_success()?,
        Err(ServiceCallError::Connect(e)) => {
            tracing::warn!(window_id = %window_id, error = %e, "[backend_get_window_opacity] connect failed");
            return None;
        }
        Err(ServiceCallError::Write(e)) => {
            tracing::warn!(window_id = %window_id, error = %e, "[backend_get_window_opacity] write failed");
            return None;
        }
        // A read failure returned None silently before, too.
        Err(ServiceCallError::Read(_)) => return None,
    };
    data.get("opacity")?.as_f64().map(|o| o as f32)
}

/// Read back the last-persisted position/size for `window_id` from srv —
/// the slow-path reproject counterpart to `backend_get_window_opacity`
/// above. Used only by `reproject_from_srv`
/// (`commands/window/creation.rs`), the full-process-tree-restart path
/// where the launcher's in-memory `WindowMirror.last_rect` is also gone,
/// unlike the fast path (`reproject_from_snapshot`) which already has it.
/// Same raw-TCP/blocking shape and same caller obligation (off the UI
/// thread — `reproject_from_srv` already runs on its own `std::thread`).
///
/// Returns `None` on any failure (parse/connect/non-200/missing field) —
/// the caller already treats "no rect available" as a valid fallback case
/// (falls through to the existing default-placement heuristic in
/// `open_window_with_kind`), same as it does today when this function
/// doesn't exist at all.
pub(crate) fn backend_get_window_pos_and_size(web_endpoint: &str, auth_key: &str, window_id: &str) -> Option<agentmux_common::ipc::Rect> {
    let addr = parse_web_endpoint(web_endpoint, "backend_get_window_pos_and_size")?;
    let body = service_body("window", "GetWindow", serde_json::json!([window_id]));
    let data = match service_call(addr, auth_key, &body) {
        Ok(r) => r.data_if_success()?,
        Err(ServiceCallError::Connect(e)) => {
            tracing::warn!(window_id = %window_id, error = %e, "[backend_get_window_pos_and_size] connect failed");
            return None;
        }
        Err(ServiceCallError::Write(e)) => {
            tracing::warn!(window_id = %window_id, error = %e, "[backend_get_window_pos_and_size] write failed");
            return None;
        }
        // A read failure returned None silently before, too.
        Err(ServiceCallError::Read(_)) => return None,
    };
    let x = data.get("pos")?.get("x")?.as_i64()?;
    let y = data.get("pos")?.get("y")?.as_i64()?;
    let width = data.get("winsize")?.get("width")?.as_i64()?;
    let height = data.get("winsize")?.get("height")?.as_i64()?;
    if width <= 0 || height <= 0 {
        // Never-written Window.pos/winsize default to zero (Point/WinSize's
        // #[derive(Default)]), which is indistinguishable from "this row
        // predates the write-through" — treat a zero-or-negative size as
        // "no real geometry persisted" rather than recreating a
        // zero-sized window.
        return None;
    }
    Some(agentmux_common::ipc::Rect {
        left: x as i32,
        top: y as i32,
        right: (x + width) as i32,
        bottom: (y + height) as i32,
    })
}

/// SPEC_PILLAR1_STEP4 Phase 3 — slow-path reproject: read srv's durable
/// `Client.windowids` (the single source of window identity that survives
/// even a full process-tree kill, unlike the launcher's in-memory snapshot).
/// Same raw-TCP/blocking shape as `backend_get_window_opacity` — callers
/// MUST invoke this off the UI thread (`reproject_from_srv` spawns a
/// `std::thread`, mirroring `register_backend_window`'s write-through).
pub(crate) fn backend_get_client_window_ids(web_endpoint: &str, auth_key: &str) -> Option<Vec<String>> {
    let addr = parse_web_endpoint(web_endpoint, "backend_get_client_window_ids")?;
    let body = service_body("client", "GetClientData", serde_json::json!([]));
    let data = match service_call(addr, auth_key, &body) {
        Ok(r) => r.data_if_success()?,
        Err(ServiceCallError::Connect(e)) => {
            tracing::warn!(error = %e, "[backend_get_client_window_ids] connect failed");
            return None;
        }
        Err(ServiceCallError::Write(e)) => {
            tracing::warn!(error = %e, "[backend_get_client_window_ids] write failed");
            return None;
        }
        // A read failure returned None silently before, too.
        Err(ServiceCallError::Read(_)) => return None,
    };
    let ids = data.get("windowids")?.as_array()?;
    Some(
        ids.iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect(),
    )
}

/// SPEC_POOL_ADOPTION_AND_WINDOW_ROW_CRUMB_2026_07_11 Residual 2 — resolve
/// srv Window rows by the `host:label` meta crumb persisted at CreateWindow
/// time. Returns ALL matching window ids (the crumb is a hint, not an
/// identity — labels can recur across host restarts); `None` on transport
/// failure, `Some(vec![])` on a clean no-match. Same wire shape / blocking
/// thread contract as `backend_get_client_window_ids` above.
#[cfg(target_os = "windows")]
pub(crate) fn backend_find_window_by_label(
    web_endpoint: &str,
    auth_key: &str,
    label: &str,
) -> Option<Vec<String>> {
    let addr = parse_web_endpoint(web_endpoint, "backend_find_window_by_label")?;
    let body = service_body("window", "FindWindowByLabel", serde_json::json!([label]));
    let data = match service_call(addr, auth_key, &body) {
        Ok(r) => r.data_if_success()?,
        Err(ServiceCallError::Connect(e)) => {
            tracing::warn!(error = %e, "[backend_find_window_by_label] connect failed");
            return None;
        }
        Err(ServiceCallError::Write(e)) => {
            tracing::warn!(error = %e, "[backend_find_window_by_label] write failed");
            return None;
        }
        // A read failure returned None silently before, too.
        Err(ServiceCallError::Read(_)) => return None,
    };
    let ids = data.as_array()?;
    Some(
        ids.iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect(),
    )
}

/// SPEC_PILLAR1_STEP4 Phase 3 — read one window's persisted `kind` /
/// `parent_window_id` (Step 3's fields) for the slow-path reproject driver.
/// Same shape/thread contract as `backend_get_client_window_ids` above.
pub(crate) fn backend_get_window_topology(
    web_endpoint: &str,
    auth_key: &str,
    window_id: &str,
) -> Option<(Option<String>, Option<String>)> {
    let addr = parse_web_endpoint(web_endpoint, "backend_get_window_topology")?;
    let body = service_body("window", "GetWindow", serde_json::json!([window_id]));
    let data = match service_call(addr, auth_key, &body) {
        Ok(r) => r.data_if_success()?,
        Err(ServiceCallError::Connect(e)) => {
            tracing::warn!(window_id = %window_id, error = %e, "[backend_get_window_topology] connect failed");
            return None;
        }
        Err(ServiceCallError::Write(e)) => {
            tracing::warn!(window_id = %window_id, error = %e, "[backend_get_window_topology] write failed");
            return None;
        }
        // A read failure returned None silently before, too.
        Err(ServiceCallError::Read(_)) => return None,
    };
    let kind = data.get("kind").and_then(|v| v.as_str()).map(str::to_string);
    let parent_window_id = data.get("parent_window_id").and_then(|v| v.as_str()).map(str::to_string);
    Some((kind, parent_window_id))
}

/// SPEC_PILLAR1_STEP2 Slice B Phase 4 — write-through a floating pane's
/// OS-window placement to its block's `meta` map, via the existing generic
/// `object.UpdateObjectMeta` RPC (Phase E.5.3 — `Command::UpdateBlockMeta`
/// already does a shallow merge against `block.meta`, so no new srv-side RPC
/// was needed for this phase, unlike opacity's Phase 1). `meta_patch` is
/// merged as-is — pass only the keys that changed (e.g. omit
/// `pane:floating_normal_rect` on a restore that only changes placement).
///
/// Fire-and-forget, same shape as `backend_set_window_opacity`: raw TCP, no
/// async runtime needed, called from `toggle_floating_maximize`
/// (`commands/window/chrome.rs`) off the calling thread so a slow/failed srv
/// round-trip never stalls the maximize/restore the user is actively
/// triggering. No debounce (unlike opacity): this fires once per button
/// click, not once per drag tick, so there's no burst to collapse.
pub(crate) fn backend_update_block_meta(web_endpoint: &str, auth_key: &str, block_id: &str, meta_patch: serde_json::Value) {
    let Some(addr) = parse_web_endpoint(web_endpoint, "backend_update_block_meta") else {
        return;
    };
    let oref = format!("block:{block_id}");
    let body = service_body("object", "UpdateObjectMeta", serde_json::json!([oref, meta_patch]));
    match service_call(addr, auth_key, &body) {
        Ok(r) if r.status_ok() => {}
        Ok(r) => tracing::warn!(
            block_id = %block_id,
            response = %r.first_line(),
            "[backend_update_block_meta] UpdateObjectMeta did not succeed — floating-pane placement not persisted"
        ),
        // A read failure used to fall through to the "(empty)" status line.
        Err(ServiceCallError::Read(_)) => tracing::warn!(
            block_id = %block_id,
            response = "(empty)",
            "[backend_update_block_meta] UpdateObjectMeta did not succeed — floating-pane placement not persisted"
        ),
        Err(ServiceCallError::Write(e)) => tracing::warn!(
            block_id = %block_id,
            error = %e,
            "[backend_update_block_meta] write failed — floating-pane placement not persisted"
        ),
        Err(ServiceCallError::Connect(e)) => tracing::warn!(
            block_id = %block_id,
            addr = %addr,
            error = %e,
            "[backend_update_block_meta] connect failed — floating-pane placement not persisted"
        ),
    }
}

/// One-time push of this host process's own CDP-automation credentials
/// (`ipc_port`, `ipc_token` — see `crates/cef/src/browser_api/mod.rs`)
/// to srv, so srv can proxy `/api/v1/ui/*` (agent-facing screenshot/click/
/// query tools) through to `/agentmux/browser/*` on this host's IPC server.
/// srv never generates or otherwise learns these values itself — the host
/// is the source of truth (same asymmetry as `auth_key`, just reversed:
/// here the HOST pushes a credential IT owns to srv, mirroring how srv's
/// own `auth_key` is already pushed the other way at spawn time via
/// `sidecar.rs`'s `.env("AGENTMUX_AUTH_KEY", ...)`).
///
/// Called once from `lib.rs`, after `backend_endpoints.web_endpoint` is
/// known (srv's address isn't resolved until then) — see
/// `SPEC_AGENT_UI_AUTOMATION_CLICK_SCREENSHOT_2026_08_18.md` §"Architecture".
/// Fire-and-forget in the sense that a failure here doesn't block startup
/// (UI automation just won't work until the next successful call — there
/// is currently no retry), but failures ARE logged loudly since a silent
/// failure here would look like every future `UIScreenshot`/`UIClick`/
/// `UIQuery` call mysteriously erroring with "host has not registered".
pub(crate) fn register_ipc_with_backend(
    web_endpoint: &str,
    auth_key: &str,
    ipc_port: u16,
    ipc_token: &str,
    host_reg_secret: &str,
) -> Option<String> {
    let addr = parse_web_endpoint(web_endpoint, "register_ipc_with_backend")?;
    let body = service_body("host_ipc", "Register", serde_json::json!([ipc_port, ipc_token, host_reg_secret, env!("CARGO_PKG_VERSION")]));
    match service_call(addr, auth_key, &body) {
        Ok(r) if r.status_ok() => {
            dlog("register_ipc_with_backend: srv acknowledged host_ipc.Register");
            // srv cleared the sign-in forms it knew of when it took the registration.
            crate::browser_pane::signin_notice::resend_forms();
            // Its answer carries the window credential of this srv start.
            return r.data_string("window_key");
        }
        Ok(r) => tracing::error!(
            response = %r.first_line(),
            "[register_ipc_with_backend] host_ipc.Register did not succeed — srv will not be able to proxy UI-automation calls to this host"
        ),
        // A read failure used to fall through to the "(empty)" status line.
        Err(ServiceCallError::Read(_)) => tracing::error!(
            response = "(empty)",
            "[register_ipc_with_backend] host_ipc.Register did not succeed — srv will not be able to proxy UI-automation calls to this host"
        ),
        Err(ServiceCallError::Write(e)) => tracing::error!(
            error = %e,
            "[register_ipc_with_backend] write failed — srv will not be able to proxy UI-automation calls to this host until a future retry succeeds"
        ),
        Err(ServiceCallError::Connect(e)) => tracing::error!(
            addr = %addr,
            error = %e,
            "[register_ipc_with_backend] connect failed — srv will not be able to proxy UI-automation calls to this host until a future retry succeeds"
        ),
    }
    None
}

/// Flush the session snapshot to srv, synchronously, for an OS shutdown.
///
/// `SPEC_CONTINUOUS_SESSION_PERSISTENCE_2026_09_08.md` Phase 0. Windows sends
/// `WM_QUERYENDSESSION`/`WM_ENDSESSION` to give an application its one chance
/// to persist before the OS terminates it; AgentMux handled neither, so a
/// restart never reached `CloseWindow` and the session snapshot was never
/// taken. This is that missing write.
///
/// Deliberately different from `backend_close_window` in three ways:
///
/// 1. **Snapshot-only.** Calls `window.SaveSessionSnapshot`, which never runs
///    `delete_workspace`. Tearing down during an OS shutdown would be both
///    pointless (the OS reclaims everything) and harmful (that saga's
///    5s-per-shell grace does not fit the shutdown budget).
/// 2. **Runs inline on the wndproc thread, not a background thread.** The
///    caller is inside `WM_ENDSESSION`, and the process may be terminated the
///    moment that returns — handing the work to another thread would race the
///    kill and usually lose. Blocking here is the point.
/// 3. **Shorter timeout.** Windows gives a shutting-down app a bounded window
///    (historically ~5s) and kills apps that overstay it. 1500ms leaves room
///    for the rest of teardown while still being ample for one local
///    loopback write — this is srv on 127.0.0.1, not a network call.
///
/// Best-effort by design: every failure path logs and returns rather than
/// propagating. A snapshot that cannot be written must never be able to wedge
/// the shutdown it exists to protect.
/// Returns whether the snapshot actually persisted. The caller (the
/// session-end wndproc hook) uses this to decide whether it is safe to leave
/// the once-per-attempt flush latch set, or whether it must re-arm it so a
/// later trigger in the same shutdown attempt gets another chance.
///
/// `quit_app` calls it too, with `for_quit`, before it closes any window: srv
/// saves every window then, and keeps that record through the closes that
/// follow (`session_windows.rs` in srv).
pub(crate) fn backend_save_session_snapshot(web_endpoint: &str, auth_key: &str, for_quit: bool, open: Option<&[String]>) -> bool {
    save_session_snapshot_with(web_endpoint, auth_key, for_quit, true, open)
}

/// The arguments of `window.SaveSessionSnapshot`: whether it is a quit's, whether a quit's also records the agents'
/// background work, and the srv ids of the windows this host has open (`null` when it cannot say, and srv then saves every
/// row it has), which srv leaves a row out of the record for when it is not among them (#50374).
fn snapshot_args(for_quit: bool, run_at_quit: bool, open: Option<&[String]>) -> serde_json::Value {
    serde_json::json!([for_quit, run_at_quit, open])
}

/// The same, with `run_at_quit` false for a save marked as a quit's (its closes keep the record) that is
/// not a quit yet and records no background work: a Store update's, before the Store closes the app.
pub(crate) fn save_session_snapshot_with(web_endpoint: &str, _instance_key: &str, for_quit: bool, run_at_quit: bool, open: Option<&[String]>) -> bool {
    use std::io::{Read, Write};

    let Some(addr) = parse_web_endpoint(web_endpoint, "session-flush") else {
        return false;
    };

    let body = serde_json::json!({
        "service": "window",
        "method": "SaveSessionSnapshot",
        "args": snapshot_args(for_quit, run_at_quit, open),
        "uicontext": null,
    })
    .to_string();

    let request = format!(
        "POST /agentmux/service HTTP/1.1\r\n\
         Host: 127.0.0.1\r\n\
         {AUTH_KEY_HEADER}: {}\r\n\
         Content-Type: application/json\r\n\
         Content-Length: {}\r\n\
         Connection: close\r\n\
         \r\n\
         {}",
        super::service_call::host_credential(),
        body.len(),
        body
    );

    let why = if for_quit { "quit" } else { "OS shutdown" };
    let timeout = std::time::Duration::from_millis(1500);
    match std::net::TcpStream::connect_timeout(&addr, timeout) {
        Ok(mut stream) => {
            stream.set_write_timeout(Some(timeout)).ok();
            stream.set_read_timeout(Some(timeout)).ok();
            if let Err(e) = stream.write_all(request.as_bytes()) {
                tracing::error!(
                    error = %e,
                    "[session-flush] write failed — session snapshot NOT saved"
                );
                return false;
            }
            // Read the response rather than fire-and-forget: this is the last
            // chance to know whether the session survived, and a silent
            // failure here is exactly the class of bug this whole spec exists
            // to remove (the existing close-path write warns and is swallowed).
            //
            // A 200 status line only means the HTTP transaction completed —
            // `service::handle_service` returns 200 with a JSON `success:
            // false` body for a request that failed inside the handler (e.g.
            // `snapshot_workspace` returning `None`, or the store write
            // failing). Parse the body's own `success` field rather than
            // trusting the status line, or a transport-level 200 gets
            // reported as a saved session that was never actually written.
            let mut resp = String::new();
            let _ = stream.read_to_string(&mut resp);
            let first_line = resp.lines().next().unwrap_or("(empty)").to_string();
            let resp_body = resp.split_once("\r\n\r\n").map(|(_, b)| b).unwrap_or("");
            let success = serde_json::from_str::<serde_json::Value>(resp_body)
                .ok()
                .and_then(|v| v.get("success").and_then(serde_json::Value::as_bool))
                .unwrap_or(false);
            if success {
                tracing::info!("[session-flush] session snapshot saved before {why}");
            } else {
                tracing::error!(
                    response = %first_line,
                    body = %resp_body,
                    "[session-flush] SaveSessionSnapshot did not succeed — \
                     this session will not be restored on next launch"
                );
            }
            success
        }
        Err(e) => {
            tracing::error!(
                error = %e,
                "[session-flush] could not reach srv — session snapshot NOT saved"
            );
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{snapshot_args, srv_error};

    #[test]
    fn the_snapshot_call_carries_the_open_windows_or_null() {
        let open = vec!["w1".to_string(), "w2".to_string()];
        assert_eq!(snapshot_args(true, false, Some(&open)), serde_json::json!([true, false, ["w1", "w2"]]));
        // A host that cannot say sends null in the same place, which srv reads as "save every row".
        assert_eq!(snapshot_args(false, true, None), serde_json::json!([false, true, null]));
    }

    #[test]
    fn a_refusal_shows_srvs_own_message() {
        let refused = r#"HTTP/1.1 409 Conflict {"ok":false,"error":"download the new version first"}"#;
        assert_eq!(srv_error(refused), "download the new version first");
        assert_eq!(srv_error("connect to srv: refused"), "connect to srv: refused");
        assert_eq!(srv_error("HTTP/1.1 500 Internal Server Error {not json"), "HTTP/1.1 500 Internal Server Error {not json");
    }
}

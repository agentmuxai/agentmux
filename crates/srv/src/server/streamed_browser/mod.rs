// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A Browser pane for the web UI of a headless srv: a Chromium on the server, its page streamed to the
//! pane as JPEG frames over a WebSocket, input sent back. Opt-in (`AGENTMUX_STREAMED_BROWSER=1`,
//! headless only); see docs/specs/SPEC_STREAMED_BROWSER_PANE_DEMO_2026_11_15.md for the conditions it runs
//! under (our own hosts, behind the sign-in, its own profile, `--no-sandbox` for the demo only).
//!
//! The route is behind the same layers as `/ws`: the key, or a signed-in browser's cookie and token.

mod address_policy;
#[cfg_attr(not(unix), allow(dead_code))]
mod address_proxy;
#[cfg_attr(not(unix), allow(dead_code))]
mod cdp;
#[cfg_attr(not(unix), allow(dead_code))]
mod chromium;
#[cfg(test)]
mod fake_browser;
mod host;
mod lease_token;
mod nav;
#[cfg_attr(not(unix), allow(dead_code))]
mod pane;
#[cfg_attr(not(unix), allow(dead_code))]
mod popups;
mod protocol;
#[cfg(target_os = "linux")]
mod screen;
#[cfg_attr(not(unix), allow(dead_code))]
mod windows;

use axum::extract::ws::rejection::WebSocketUpgradeRejection;
use axum::extract::{Extension, Query, WebSocketUpgrade};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;

use super::local_session::SessionId;
use super::local_session_routes::{session_ended, WS_PROTOCOL};

pub(crate) use host::exit_if_requested as exit_if_browser_host;

/// Note a port this server listens on: a page in the browser may never connect to it (`address_policy`).
pub fn note_own_port(port: u16) {
    address_policy::note_own_port(port);
}

/// Forget a port this server no longer listens on: a test that reuses the port is no longer refused (`address_policy`).
#[cfg(test)]
pub fn forget_own_port(port: u16) {
    address_policy::forget_own_port(port);
}

/// Note a port this server listens on for as long as the returned guard is held (`address_policy`).
#[cfg(test)]
pub fn note_own_port_scoped(port: u16) -> address_policy::OwnPortGuard {
    address_policy::note_own_port_scoped(port)
}

/// The route (the same literal is registered in `routes.rs`; a test holds them together).
pub const ROUTE: &str = "/agentmux/streamed-browser";
/// `1` in the environment turns the streamed browser on.
pub const ENABLE_ENV: &str = "AGENTMUX_STREAMED_BROWSER";
/// Is the streamed browser on? Only a server with no real browser panes of its own (`browser.panes`), only when asked, only on Unix.
pub fn enabled() -> bool {
    use agentmux_common::server_kind::{caps, BrowserPanes};
    cfg!(unix) && caps().browser_panes != BrowserPanes::RealPanes && enabled_by(std::env::var(ENABLE_ENV).ok().as_deref())
}

fn enabled_by(value: Option<&str>) -> bool {
    value == Some("1")
}

#[derive(Deserialize)]
pub(in crate::server) struct Params {
    url: Option<String>,
    w: Option<u32>,
    h: Option<u32>,
    /// `screen`: an ordinary Chrome on a virtual screen, with nothing attached (`screen`, on when `AGENTMUX_STREAMED_BROWSER_SCREEN=1`).
    mode: Option<String>,
}

/// The pane's start: a web address (or none) and a size within the limits.
fn start_from(p: &Params) -> Result<pane::Start, String> {
    let (w, h) = (p.w.unwrap_or(1024), p.h.unwrap_or(640));
    let range = protocol::MIN_SIDE..=protocol::MAX_SIDE;
    if !range.contains(&w) || !range.contains(&h) {
        return Err(format!("the pane's size must be between {} and {}", protocol::MIN_SIDE, protocol::MAX_SIDE));
    }
    let url = match p.url.as_deref().filter(|u| !u.trim().is_empty()) {
        Some(u) => protocol::check_url(u)?,
        None => "about:blank".to_string(),
    };
    Ok(pane::Start { url, w, h })
}

/// `GET /agentmux/streamed-browser?url=&w=&h=`, upgraded to a WebSocket.
pub(in crate::server) async fn handle(
    session: Option<Extension<SessionId>>,
    Query(params): Query<Params>,
    ws: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
) -> Response {
    // A plain request is the web UI asking whether the pane exists here. It is answered 200 either way, with the answer in the body: a 404 would
    // be logged by the browser as a failed load on every page of a server without the feature.
    let Ok(ws) = ws else {
        return offer(enabled());
    };
    // The route table is static: the opt-in is answered here, so the route is always registered.
    if !enabled() {
        return (StatusCode::NOT_FOUND, "the streamed browser is not on in this server").into_response();
    }
    let start = match start_from(&params) {
        Ok(s) => s,
        Err(e) => return (StatusCode::BAD_REQUEST, e).into_response(),
    };
    let session = session.map(|Extension(s)| s);
    open_pane(params.mode.as_deref(), ws, start, session_ended(session))
}

/// What a plain `GET` to the route is told: whether this server offers streamed Browser panes.
fn offer(on: bool) -> Response {
    axum::Json(serde_json::json!({ "streamed_browser": on })).into_response()
}

/// Open the pane's browser for the mode asked for: the full browser a person drives (`screen`), or the streamed browser. One dispatch for every
/// route that opens a pane (this server's and the dedicated browser host's), so each honours the mode.
pub(in crate::server) fn open_pane(
    mode: Option<&str>,
    ws: WebSocketUpgrade,
    start: pane::Start,
    ended: impl std::future::Future<Output = ()> + Send + 'static,
) -> Response {
    if mode == Some("screen") {
        return screen_pane(ws, start, ended);
    }
    // A server with screen mode on (its policy file is the container's own) serves no streamed browser: the two would share one policy file.
    if streamed_closed() {
        return (StatusCode::NOT_FOUND, "this server's browser is the full browser only").into_response();
    }
    upgrade(ws, start, ended)
}

#[cfg(target_os = "linux")]
fn streamed_closed() -> bool {
    screen::enabled()
}

#[cfg(not(target_os = "linux"))]
fn streamed_closed() -> bool {
    false
}

/// A screen-mode pane, when this server has that mode on.
#[cfg(target_os = "linux")]
fn screen_pane(ws: WebSocketUpgrade, start: pane::Start, ended: impl std::future::Future<Output = ()> + Send + 'static) -> Response {
    if !screen::enabled() {
        return (StatusCode::NOT_FOUND, "screen mode is not on in this server").into_response();
    }
    screen::upgrade(ws, start, ended)
}

#[cfg(not(target_os = "linux"))]
fn screen_pane(_ws: WebSocketUpgrade, _start: pane::Start, _ended: impl std::future::Future<Output = ()> + Send + 'static) -> Response {
    (StatusCode::NOT_FOUND, "screen mode needs a Linux server").into_response()
}

/// Upgrade to the pane's WebSocket and run the pane until it ends (or `ended` does).
fn upgrade(ws: WebSocketUpgrade, start: pane::Start, ended: impl std::future::Future<Output = ()> + Send + 'static) -> Response {
    ws.protocols([WS_PROTOCOL]).on_upgrade(move |mut socket| async move {
        match chromium::lease().await {
            Ok(lease) => pane::run(socket, lease, start, ended).await,
            Err(e) => {
                tracing::warn!(error = %e, "streamed browser: no browser for a pane");
                let _ = socket.send(axum::extract::ws::Message::Text(serde_json::json!({ "t": "error", "message": e }).to_string().into())).await;
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_on_only_when_asked_with_a_one() {
        assert!(enabled_by(Some("1")));
        for off in [None, Some("0"), Some("true"), Some("")] {
            assert!(!enabled_by(off));
        }
        // A server that is not headless never has it, whatever its environment says.
        assert!(!enabled());
    }

    #[tokio::test]
    async fn a_plain_request_is_answered_200_with_whether_the_pane_is_offered() {
        use axum::body::to_bytes;
        use axum::http::Request;
        use tower::ServiceExt;
        let app = axum::Router::new().route(ROUTE, axum::routing::get(handle));
        // Off (this test process has no opt-in): a plain request is no error to the browser, and says so. (A real WebSocket upgrade
        // needs a live connection, which a one-shot request is not; that branch, a 404 when off, is unchanged.)
        let plain = app.oneshot(Request::builder().uri(ROUTE).body(axum::body::Body::empty()).unwrap()).await.unwrap();
        assert_eq!(plain.status(), StatusCode::OK);
        let body = to_bytes(plain.into_body(), 1024).await.unwrap();
        assert_eq!(serde_json::from_slice::<serde_json::Value>(&body).unwrap(), serde_json::json!({ "streamed_browser": false }));
        // On: the same route says so.
        let on = offer(true);
        assert_eq!(on.status(), StatusCode::OK);
        let body = to_bytes(on.into_body(), 1024).await.unwrap();
        assert_eq!(serde_json::from_slice::<serde_json::Value>(&body).unwrap(), serde_json::json!({ "streamed_browser": true }));
    }

    #[test]
    fn a_pane_starts_with_a_web_address_or_a_blank_page_and_a_size_in_range() {
        let p = |url: Option<&str>, w, h| Params { url: url.map(str::to_string), w, h, mode: None };
        let s = start_from(&p(None, None, None)).unwrap();
        assert_eq!((s.url.as_str(), s.w, s.h), ("about:blank", 1024, 640));
        assert_eq!(start_from(&p(Some("https://example.com"), Some(800), Some(600))).unwrap().url, "https://example.com/");
        assert!(start_from(&p(Some("file:///etc/passwd"), None, None)).is_err());
        assert!(start_from(&p(None, Some(50), None)).is_err());
        assert!(start_from(&p(None, None, Some(5000))).is_err());
    }
}

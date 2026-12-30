// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The browser sign-in of a headless srv that serves its own UI (`--frontend-dir`) on loopback:
//! the `/auth/*` routes, the check that admits a browser's session in [`auth_middleware`], and the
//! headers of the served UI. The sessions themselves are in [`super::local_session`].
//!
//! Every answer to a failed sign-in route is the same 403 `not accepted`, after the same short wait,
//! whatever was wrong; the reason goes to the log only, never the secret.
//! The routes are registered here, not in `routes.rs`: they authenticate themselves (a container
//! token never reaches them: its listener refuses a path with no audience).

use std::sync::OnceLock;
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::extract::{ConnectInfo, DefaultBodyLimit};
use axum::http::{HeaderMap, HeaderValue};
use serde::Deserialize;

use super::local_proof::{self, Admitted, Channels};
use super::local_session::{CodeState, Collected, ConfirmHow, RouteClass, SessionId, SessionStore, LOGGED_FAILURES};
use super::*;

/// The cookie's name is this, then the port srv listens on: two servers on one address keep their own, and an update
/// keeps the name, as it keeps the address.
const COOKIE_PREFIX: &str = "amx-s-";
/// Releases up to 0.60.103 named the cookie for the version (`amx-s-v0-60-103`), so a browser signed in before an update
/// to this one holds its session under such a name.
const VERSION_NAMED_PREFIX: &str = "amx-s-v";
/// The per-tab token on a fetch.
pub(crate) const TOKEN_HEADER: &str = "x-am-session";
/// The protocol srv selects on `/ws`; the other protocol the page offers is the token.
pub(crate) const WS_PROTOCOL: &str = "amx-session";
/// A refused sign-in waits this long before it answers, in an async sleep.
const FAILURE_DELAY: Duration = Duration::from_millis(250);
/// At most this many refusals wait at once; beyond it a refusal answers at once.
const MAX_DELAYED: usize = 64;
/// How long a waiting page's request is held before it asks again.
const WAIT_HOLD: Duration = Duration::from_secs(20);
/// Routes that take the cookie alone: GETs that change nothing and that an element loads by URL.
/// The UI fetches every file with its headers, so none needs it; each entry added here is a
/// reviewed decision, and the test in `tests/local_session_route_tests.rs` holds it to a GET route.
pub(crate) const COOKIE_ONLY_GET: &[&str] = &[];
/// Routes that are the person's alone: a POST that takes the session pair and `Sec-Fetch-Site: same-origin`, and that the
/// instance key does not open. Each entry is a reviewed decision; the test in `tests/local_session_route_tests.rs` holds each
/// to a declared POST route and shows every other way of asking refused.
pub(crate) const PERSON_SESSION_POST: &[&str] =
    &["/api/v1/person/app_update", "/api/v1/person/upgrade_request", "/api/v1/person/lan_pairing", "/api/v1/person/vault_key"];

/// What the running server accepts: set once the web listener is bound.
struct Shape {
    cookie_name: String,
    /// Exactly the origins a page may have: `http://127.0.0.1:<port>`, and the declared one.
    origins: Vec<String>,
}

impl Shape {
    fn new(port: u16, declared: Option<&str>) -> Shape {
        let mut origins = vec![format!("http://127.0.0.1:{port}")];
        origins.extend(declared.map(str::to_string).filter(|o| *o != origins[0]));
        Shape { cookie_name: format!("{COOKIE_PREFIX}{port}"), origins }
    }

    fn host_ok(&self, host: &str) -> bool {
        self.origins.iter().any(|o| o.strip_prefix("http://") == Some(host))
    }

    /// The address srv is bound to, as `host:port`: what its proof to `open` covers.
    fn bound(&self) -> &str {
        self.origins[0].strip_prefix("http://").unwrap_or(&self.origins[0])
    }

    /// The other origin it accepts, or empty.
    fn declared(&self) -> &str {
        self.origins.get(1).map_or("", String::as_str)
    }
}

static SHAPE: OnceLock<Shape> = OnceLock::new();
static STORE: OnceLock<SessionStore> = OnceLock::new();
static CHANNELS: OnceLock<Channels> = OnceLock::new();
/// What ends the server: the token the signal handlers cancel. `agentmux stop` on Windows, which has no signal to
/// send, asks for it through `/auth/shutdown`.
static SHUTDOWN: std::sync::Mutex<Option<tokio_util::sync::CancellationToken>> = std::sync::Mutex::new(None);

fn store() -> &'static SessionStore {
    STORE.get_or_init(SessionStore::default)
}

/// Whether something here can vouch for a browser's connection as the person's: this srv serves its own
/// sign-in, or a browser has signed in.
pub(crate) fn sign_in_exists() -> bool {
    crate::headless::local_sign_in() || store().session_count(std::time::Instant::now()) > 0
}

fn channels() -> &'static Channels {
    CHANNELS.get_or_init(Channels::default)
}

/// Turn the sign-in on, once the web listener has its port. Only for a headless srv that serves a UI.
pub(crate) fn enable(port: u16) {
    if crate::headless::local_sign_in() {
        let _ = SHAPE.set(Shape::new(port, crate::headless::public_origin()));
        crate::headless::publish_port(port);
        if let Some((path, binding)) = crate::headless::session_file() {
            store().keep_in(path, binding, Instant::now(), agentmux_common::time::now_secs_u64());
        }
    }
}

/// Give the shutdown route the token that ends the server.
pub(crate) fn set_shutdown(token: tokio_util::sync::CancellationToken) {
    *SHUTDOWN.lock().unwrap_or_else(|e| e.into_inner()) = Some(token);
}

pub(crate) fn enabled() -> bool {
    SHAPE.get().is_some()
}

/// The `/auth/*` routes.
pub(crate) fn routes() -> Router<AppState> {
    Router::new()
        .route("/auth/hello", post(handle_hello))
        .route("/auth/code", post(handle_code))
        .route("/auth/pending", post(handle_pending))
        .route("/auth/confirm", post(handle_confirm))
        .route("/auth/logout", post(handle_logout))
        .route("/auth/sessions", post(handle_sessions))
        .route("/auth/sessions/end", post(handle_session_end))
        .route("/auth/shutdown", post(handle_shutdown))
        .route("/auth/restart", post(handle_restart))
        .route("/auth/health", post(super::local_session_health::handle_health))
        .route("/auth/update-status", post(super::local_session_update::handle_update_status))
        .route("/auth/update", post(super::local_session_update::handle_update))
        .route("/auth/account", post(super::local_session_account::handle_account))
        .route("/auth/enter", get(handle_page).post(handle_enter))
        .route("/auth/enter.js", get(handle_script))
        .route("/auth/enter.css", get(handle_style))
        .route("/auth/wait", post(handle_wait))
        .route("/auth/signout", post(handle_signout))
        .route("/auth/signout-all", post(handle_signout_all))
        .layer(DefaultBodyLimit::max(1024))
}

// ---- Who may ask ----

/// Why a request was refused. For the log; the answer never says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Reason {
    Code,
    Host,
    Origin,
    FetchSite,
    Proof,
    Session,
}

impl Reason {
    fn name(self) -> &'static str {
        match self {
            Reason::Code => "code",
            Reason::Host => "host",
            Reason::Origin => "origin",
            Reason::FetchSite => "fetch-site",
            Reason::Proof => "proof",
            Reason::Session => "session",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// `agentmux-srv open`: no browser headers at all.
    Client,
    /// The sign-in page's own requests: same-origin.
    Browser,
    /// A page load or a session's request: only Host and Origin are held to.
    Any,
}

fn hval<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name).and_then(|v| v.to_str().ok())
}

/// `Host` is exactly an allowed one, `Origin` (where sent) is exactly an allowed origin, and
/// `Sec-Fetch-Site` suits the kind. A missing or unreadable header counts as wrong.
fn check_shape(shape: &Shape, headers: &HeaderMap, kind: Kind) -> Result<(), Reason> {
    if !hval(headers, "host").is_some_and(|h| shape.host_ok(h)) {
        return Err(Reason::Host);
    }
    if let Some(origin) = headers.get(header::ORIGIN) {
        if !origin.to_str().is_ok_and(|o| shape.origins.iter().any(|x| x == o)) {
            return Err(Reason::Origin);
        }
    }
    let site = headers.get("sec-fetch-site");
    let site_ok = match kind {
        Kind::Client => site.is_none(),
        Kind::Browser => site.is_some_and(|s| s == "same-origin"),
        Kind::Any => true,
    };
    if site_ok { Ok(()) } else { Err(Reason::FetchSite) }
}

/// The same 403 for every refusal, in the same time: the wait is the same for every reason.
pub(super) async fn refuse(route: &'static str, reason: Reason) -> Response {
    static DELAYED: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(MAX_DELAYED);
    let recent = store().note_failure(Instant::now());
    match recent {
        n if n <= LOGGED_FAILURES => tracing::warn!(route, reason = reason.name(), failures_last_minute = n, "local sign-in refused"),
        n if n == LOGGED_FAILURES + 1 => tracing::warn!(failures_last_minute = n, "local sign-in refused again and again: more this minute are counted, not logged"),
        _ => {}
    }
    if let Ok(_slot) = DELAYED.try_acquire() {
        tokio::time::sleep(FAILURE_DELAY).await;
    }
    refusal()
}

fn refusal() -> Response {
    let mut r = (StatusCode::FORBIDDEN, "not accepted").into_response();
    r.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("text/plain; charset=utf-8"));
    r.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    r
}

fn no_store(mut r: Response) -> Response {
    r.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    r
}

/// `open` and the other commands: the shape of a non-browser caller, and a request that proves the
/// caller holds the key on a channel it began with [`handle_hello`]. The key itself is never sent,
/// and is not accepted on these routes.
pub(super) async fn channel_gate(headers: &HeaderMap, route: &'static str, body: &[u8]) -> Result<Admitted, Response> {
    let Some(shape) = SHAPE.get() else { return Err(refusal()) };
    if let Err(reason) = check_shape(shape, headers, Kind::Client) {
        return Err(refuse(route, reason).await);
    }
    let seq = hval(headers, local_proof::SEQ_HEADER).and_then(|s| s.parse::<u64>().ok());
    let admitted = match (hval(headers, local_proof::CHANNEL_HEADER), seq, hval(headers, local_proof::PROOF_HEADER)) {
        (Some(channel), Some(seq), Some(proof)) => channels().admit(channel, seq, "POST", route, body, proof, Instant::now()),
        _ => None,
    };
    match admitted {
        Some(a) => Ok(a),
        None => Err(refuse(route, Reason::Proof).await),
    }
}

/// A 200 answer that carries the proof of the channel for the request it answers.
pub(super) fn proved(admitted: &Admitted, value: serde_json::Value) -> Response {
    let body = serde_json::to_vec(&value).unwrap_or_default();
    let proof = local_proof::response_proof(&admitted.key, admitted.seq, 200, &body);
    let mut r = (StatusCode::OK, body).into_response();
    r.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
    if let Ok(v) = HeaderValue::from_str(&proof) {
        r.headers_mut().insert(local_proof::PROOF_HEADER, v);
    }
    no_store(r)
}

#[derive(Deserialize)]
struct HelloBody {
    nonce: String,
}

#[derive(Deserialize)]
struct CodeBody {
    code: String,
}

#[derive(Deserialize)]
struct ConfirmBody {
    code: String,
    accept: bool,
}

#[derive(Deserialize)]
struct HandleBody {
    handle: String,
}

#[derive(Deserialize)]
struct SessionEndBody {
    session: String,
}

// ---- The commands' routes (a proof of the key) ----

/// `POST /auth/hello {nonce}`: srv proves to `open` that it holds the key and which address it is
/// bound to, before `open` sends anything else. It asks for no secret, so anyone may call it; what it
/// returns proves only what srv holds, and is made for this caller's nonce alone.
async fn handle_hello(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    let Some(shape) = SHAPE.get() else { return refusal() };
    if let Err(reason) = check_shape(shape, &headers, Kind::Client) {
        return refuse("/auth/hello", reason).await;
    }
    let Ok(HelloBody { nonce }) = serde_json::from_slice(&body) else { return refuse("/auth/hello", Reason::Code).await };
    let Some(hello) = channels().hello(state.auth_key.as_bytes(), &nonce, shape.bound(), shape.declared(), Instant::now()) else {
        return refuse("/auth/hello", Reason::Code).await;
    };
    no_store(Json(json!({ "channel": hello.channel, "nonce": hello.nonce, "declared": shape.declared(), "proof": hello.proof })).into_response())
}

/// `POST /auth/code`: a new one-time code.
async fn handle_code(headers: HeaderMap, body: Bytes) -> Response {
    let admitted = match channel_gate(&headers, "/auth/code", &body).await {
        Ok(a) => a,
        Err(r) => return r,
    };
    proved(&admitted, json!({ "code": store().mint_code(Instant::now()) }))
}

/// `POST /auth/pending {code}`: what became of the code `open` minted.
async fn handle_pending(headers: HeaderMap, body: Bytes) -> Response {
    let admitted = match channel_gate(&headers, "/auth/pending", &body).await {
        Ok(a) => a,
        Err(r) => return r,
    };
    let Ok(CodeBody { code }) = serde_json::from_slice(&body) else { return refuse("/auth/pending", Reason::Code).await };
    let state = match store().code_state(&code, Instant::now()) {
        CodeState::Unused => json!({ "state": "unused" }),
        CodeState::Entered { phrase } => json!({ "state": "entered", "phrase": phrase }),
        CodeState::Gone => json!({ "state": "gone" }),
    };
    proved(&admitted, state)
}

/// `POST /auth/confirm {code, accept}`: the person's answer for the session that code made. An accept is taken only from a
/// process shown to be the person's; one from an agent, from a process that cannot be found or placed, or through a proxy is not
/// taken (the answer says what works). Every accept, taken or not, is recorded with how it arrived
/// ([`super::confirm_peer`]).
async fn handle_confirm(
    State(state): State<AppState>,
    conn: Option<ConnectInfo<super::confirm_peer::Conn>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let admitted = match channel_gate(&headers, "/auth/confirm", &body).await {
        Ok(a) => a,
        Err(r) => return r,
    };
    let Ok(ConfirmBody { code, accept }) = serde_json::from_slice(&body) else { return refuse("/auth/confirm", Reason::Code).await };
    if accept {
        let how = match conn {
            Some(ConnectInfo(conn)) => super::confirm_peer::classify(&state, conn, super::confirm_peer::is_forwarded(&headers)).await,
            None => ConfirmHow::Unknown,
        };
        let found = store().note_confirm(&code, how.clone(), Instant::now());
        if !how.is_taken() {
            tracing::warn!(found, how = %how.label(), "local sign-in confirm not taken");
            return proved(&admitted, json!({ "found": false, "refused": super::confirm_peer::refusal_text(&how) }));
        }
    }
    let found = store().decide(&code, accept, Instant::now());
    tracing::info!(accepted = accept && found, found, "local sign-in answered");
    proved(&admitted, json!({ "found": found }))
}

/// `POST /auth/logout`: end every browser session.
async fn handle_logout(headers: HeaderMap, body: Bytes) -> Response {
    let admitted = match channel_gate(&headers, "/auth/logout", &body).await {
        Ok(a) => a,
        Err(r) => return r,
    };
    let revoked = store().revoke_all();
    tracing::info!(revoked, "local sign-in sessions revoked");
    proved(&admitted, json!({ "revoked": revoked }))
}

/// `POST /auth/sessions`: how many browsers are signed in now, one entry per live session (a label that reaches nothing, and
/// when it ends, so the person can end the ones they are done with), and how each recent confirm arrived (when, the session's
/// check phrase, how). The label is eight hex characters of the session's cookie digest: it names a session to `--end` and
/// cannot be turned into the cookie or the token, so nothing here reaches a session.
async fn handle_sessions(headers: HeaderMap, body: Bytes) -> Response {
    let admitted = match channel_gate(&headers, "/auth/sessions", &body).await {
        Ok(a) => a,
        Err(r) => return r,
    };
    let live: Vec<_> = store()
        .live_sessions(Instant::now())
        .into_iter()
        .map(|s| {
            json!({
                "id": s.label,
                "confirmed_unix": s.confirmed_unix_s,
                "last_used_unix": s.last_used_unix_s,
                "ends_unix": s.ends_unix_s,
            })
        })
        .collect();
    let confirms: Vec<_> = store()
        .confirms()
        .iter()
        .map(|c| json!({ "at_unix_ms": c.at_unix_ms, "session": c.session, "how": c.how.label() }))
        .collect();
    let count = live.len();
    proved(&admitted, json!({ "sessions": count, "live": live, "confirms": confirms }))
}

/// `POST /auth/sessions/end {session}`: end the one browser session that label names (from `/auth/sessions`), the way
/// `/auth/logout` ends every one. `ended` is false when no live session has that label, so a typo ends nothing.
async fn handle_session_end(headers: HeaderMap, body: Bytes) -> Response {
    let admitted = match channel_gate(&headers, "/auth/sessions/end", &body).await {
        Ok(a) => a,
        Err(r) => return r,
    };
    let Ok(SessionEndBody { session }) = serde_json::from_slice(&body) else {
        return refuse("/auth/sessions/end", Reason::Code).await;
    };
    let ended = store().revoke_labelled(&session, Instant::now());
    tracing::info!(ended, "local sign-in session ended by its label");
    proved(&admitted, json!({ "ended": ended }))
}

/// `POST /auth/shutdown`: end the server, as a termination signal does. The answer is sent first; the server leaves a
/// moment later, by the same path as the signal (every request in flight and every agent is closed as it is then).
async fn handle_shutdown(headers: HeaderMap, body: Bytes) -> Response {
    let admitted = match channel_gate(&headers, "/auth/shutdown", &body).await {
        Ok(a) => a,
        Err(r) => return r,
    };
    let token = SHUTDOWN.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let known = token.is_some();
    if let Some(token) = token {
        // The request is made first and the line written after, so a log that blocks cannot hold the shutdown back.
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(300)).await;
            token.cancel();
        });
        tracing::info!("shutdown asked for by `agentmux stop`");
    }
    proved(&admitted, json!({ "stopping": known }))
}

/// `POST /auth/restart`: start `agentmux restart` outside this server's panes, for whoever ran it inside one. The
/// restart stops this server the usual way, so nothing is stopped here.
async fn handle_restart(headers: HeaderMap, body: Bytes) -> Response {
    let admitted = match channel_gate(&headers, "/auth/restart", &body).await {
        Ok(a) => a,
        Err(r) => return r,
    };
    let started = crate::backend::update::handover::start_restart_outside();
    match &started {
        Ok(()) => tracing::info!("restart asked for from inside a pane: started outside"),
        Err(e) => tracing::warn!("restart asked for from inside a pane could not be started: {e}"),
    }
    proved(&admitted, json!({ "restarting": started.is_ok() }))
}

// ---- The browser's routes (the code) ----

/// `GET /auth/enter`: the page. It holds no secret; the code is in the fragment, which is never sent.
async fn handle_page(headers: HeaderMap) -> Response {
    let Some(shape) = SHAPE.get() else { return refusal() };
    if let Err(reason) = check_shape(shape, &headers, Kind::Any) {
        return refuse("/auth/enter", reason).await;
    }
    with_ui_headers(shape, no_store(([(header::CONTENT_TYPE, "text/html; charset=utf-8")], ENTER_HTML).into_response()))
}

async fn handle_script() -> Response {
    let Some(shape) = SHAPE.get() else { return refusal() };
    with_ui_headers(shape, no_store(([(header::CONTENT_TYPE, "text/javascript; charset=utf-8")], ENTER_JS).into_response()))
}

async fn handle_style() -> Response {
    let Some(shape) = SHAPE.get() else { return refusal() };
    with_ui_headers(shape, no_store(([(header::CONTENT_TYPE, "text/css; charset=utf-8")], ENTER_CSS).into_response()))
}

/// `POST /auth/enter {code}`: spends the code and makes a pending session; the answer is the
/// handle to wait on and the check phrase to show. The session has no access yet.
async fn handle_enter(headers: HeaderMap, body: Bytes) -> Response {
    let Some(shape) = SHAPE.get() else { return refusal() };
    if let Err(reason) = check_shape(shape, &headers, Kind::Browser) {
        return refuse("/auth/enter", reason).await;
    }
    let entered = serde_json::from_slice::<CodeBody>(&body).ok().and_then(|b| store().enter(&b.code, Instant::now()));
    match entered {
        Some(e) => no_store(Json(json!({ "handle": e.handle, "phrase": e.phrase })).into_response()),
        None => refuse("/auth/enter", Reason::Code).await,
    }
}

/// `POST /auth/wait {handle}`: held until the person answers in the terminal. A confirmed session
/// is handed over once, here: the cookie in `Set-Cookie` and the token in the body.
async fn handle_wait(headers: HeaderMap, body: Bytes) -> Response {
    let Some(shape) = SHAPE.get() else { return refusal() };
    if let Err(reason) = check_shape(shape, &headers, Kind::Browser) {
        return refuse("/auth/wait", reason).await;
    }
    let Ok(HandleBody { handle }) = serde_json::from_slice(&body) else { return refuse("/auth/wait", Reason::Code).await };
    let until = Instant::now() + WAIT_HOLD;
    loop {
        match store().collect(&handle, Instant::now()) {
            Collected::Granted(grant) => {
                let cookie = format!("{}={}; HttpOnly; SameSite=Strict; Path=/", shape.cookie_name, grant.cookie);
                let mut r = no_store(Json(json!({ "token": grant.token })).into_response());
                if let Ok(v) = HeaderValue::from_str(&cookie) {
                    r.headers_mut().insert(header::SET_COOKIE, v);
                }
                return r;
            }
            Collected::Refused => return refuse("/auth/wait", Reason::Code).await,
            Collected::Waiting if Instant::now() >= until => return no_store((StatusCode::ACCEPTED, Json(json!({ "waiting": true }))).into_response()),
            Collected::Waiting => tokio::time::sleep(Duration::from_millis(200)).await,
        }
    }
}

/// `POST /auth/signout`: end this browser's session, and no other. It takes the session pair like any
/// route of the UI, from a same-origin fetch of the page; srv also tells the browser to drop the cookie.
async fn handle_signout(req: Request<Body>) -> Response {
    let Some(shape) = SHAPE.get() else { return refusal() };
    if let Err(reason) = check_shape(shape, req.headers(), Kind::Browser) {
        return refuse("/auth/signout", reason).await;
    }
    let Some(session) = admit_session(&req) else { return refuse("/auth/signout", Reason::Session).await };
    let ended = store().revoke(session, Instant::now());
    tracing::info!(ended, "local sign-in session signed out");
    let mut r = no_store(Json(json!({ "signedOut": ended })).into_response());
    let cleared = format!("{}=; Max-Age=0; HttpOnly; SameSite=Strict; Path=/", shape.cookie_name);
    if let Ok(v) = HeaderValue::from_str(&cleared) {
        r.headers_mut().insert(header::SET_COOKIE, v);
    }
    r
}

/// `POST /auth/signout-all`: end every browser session, this one included, and clear the file that keeps them across a restart. It
/// takes the session pair like any route of the UI, so a signed-in person can end every sign-in without a shell on the machine.
async fn handle_signout_all(req: Request<Body>) -> Response {
    let Some(shape) = SHAPE.get() else { return refusal() };
    if let Err(reason) = check_shape(shape, req.headers(), Kind::Browser) {
        return refuse("/auth/signout-all", reason).await;
    }
    if admit_session(&req).is_none() {
        return refuse("/auth/signout-all", Reason::Session).await;
    }
    let ended = store().revoke_all();
    tracing::info!(ended, "every local sign-in session signed out from a browser");
    let mut r = no_store(Json(json!({ "signedOut": ended })).into_response());
    let cleared = format!("{}=; Max-Age=0; HttpOnly; SameSite=Strict; Path=/", shape.cookie_name);
    if let Ok(v) = HeaderValue::from_str(&cleared) {
        r.headers_mut().insert(header::SET_COOKIE, v);
    }
    r
}

// ---- A browser's session on any other route ----

/// How a route takes a session. Every route needs the cookie and the token, except the GETs named
/// in [`COOKIE_ONLY_GET`], and the POSTs named in [`PERSON_SESSION_POST`], which are the person's alone.
pub(crate) fn route_class(method: &Method, path: &str) -> RouteClass {
    use crate::backend::route_audience::Match;
    if *method == Method::GET && COOKIE_ONLY_GET.iter().any(|pattern| Match::Route(*pattern).matches(path)) {
        RouteClass::CookieOnly
    } else if *method == Method::POST && PERSON_SESSION_POST.contains(&path) {
        RouteClass::PersonSession
    } else {
        RouteClass::Both
    }
}

/// The answer of a person-only route to a request that did not come in as a confirmed browser session: the instance key (which
/// every agent holds) is not the person.
pub(crate) fn require_person(session: Option<&SessionId>) -> Result<(), Response> {
    match session {
        Some(_) => Ok(()),
        None => Err((StatusCode::FORBIDDEN, Json(json!({ "ok": false, "error": "only the person, in their own browser, can do that" }))).into_response()),
    }
}

/// The request's cookies, name and value.
fn cookies(headers: &HeaderMap) -> impl Iterator<Item = (&str, &str)> {
    hval(headers, "cookie").into_iter().flat_map(|h| h.split(';')).filter_map(|c| c.trim().split_once('='))
}

fn cookie_value<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    cookies(headers).find(|(n, _)| *n == name).map(|(_, v)| v)
}

/// The values that may be this browser's session: the cookie under this server's name, then any named for a version. The
/// name only keeps servers apart; a session is found by the value's digest and needs its token.
fn session_cookies<'a>(headers: &'a HeaderMap, name: &'a str) -> impl Iterator<Item = &'a str> {
    let version_named = cookies(headers).filter(|(n, _)| n.starts_with(VERSION_NAMED_PREFIX)).map(|(_, v)| v);
    cookie_value(headers, name).into_iter().chain(version_named)
}

/// What to tell a browser that `session` admitted by a version-named cookie: keep the same value under this server's name,
/// and drop the old one, so the old name is taken once. Only the name that holds this session is dropped: any other is
/// another server's on this address, or nobody's. Nothing while this server's own name holds a live session.
pub(crate) fn renamed_cookie(headers: &HeaderMap, session: SessionId) -> Option<[HeaderValue; 2]> {
    let shape = SHAPE.get()?;
    let own = cookie_value(headers, &shape.cookie_name);
    if own.is_some_and(|c| store().is_live(SessionId::of_cookie(c), Instant::now())) {
        return None;
    }
    let (old, value) = cookies(headers).find(|(n, v)| n.starts_with(VERSION_NAMED_PREFIX) && SessionId::of_cookie(v) == session)?;
    let kept = format!("{}={value}; HttpOnly; SameSite=Strict; Path=/", shape.cookie_name);
    let dropped = format!("{old}=; Max-Age=0; HttpOnly; SameSite=Strict; Path=/");
    Some([HeaderValue::from_str(&kept).ok()?, HeaderValue::from_str(&dropped).ok()?])
}

/// The routes a browser opens as a WebSocket, which can carry no header: the token travels as a protocol.
fn is_websocket_route(path: &str) -> bool {
    path == "/ws" || path == super::streamed_browser::ROUTE
}

/// The token a request carries: `X-AM-Session`, or on a WebSocket route the protocol offered beside [`WS_PROTOCOL`].
fn session_token<'a>(headers: &'a HeaderMap, path: &str) -> Option<&'a str> {
    if let Some(t) = hval(headers, TOKEN_HEADER) {
        return Some(t);
    }
    if !is_websocket_route(path) {
        return None;
    }
    hval(headers, "sec-websocket-protocol")?.split(',').map(str::trim).find(|p| !p.is_empty() && *p != WS_PROTOCOL)
}

/// Does this request come from a live browser session? `Host` and `Origin` exact, and the cookie
/// and token (or the cookie alone where listed, with `Sec-Fetch-Site: same-origin`).
pub(crate) fn admit_session(req: &Request<Body>) -> Option<SessionId> {
    let shape = SHAPE.get()?;
    let headers = req.headers();
    check_shape(shape, headers, Kind::Any).ok()?;
    let class = route_class(req.method(), req.uri().path());
    if class != RouteClass::Both && hval(headers, "sec-fetch-site") != Some("same-origin") {
        return None;
    }
    let token = session_token(headers, req.uri().path());
    let cookie = session_cookies(headers, &shape.cookie_name).find(|&c| store().admit(Some(c), token, class, Instant::now()))?;
    Some(SessionId::of_cookie(cookie))
}

/// Completes when the browser session behind a WebSocket ends; never for a connection that came
/// with the key.
pub(crate) async fn session_ended(session: Option<SessionId>) {
    match session {
        Some(id) => store().ended(id).await,
        None => std::future::pending().await,
    }
}

/// The connection of session `id` (the one its upgrade was admitted with) is open and in use: refresh its last use.
/// Only that session is touched; a keepalive frame carries no session of its own.
pub(crate) fn note_session_use(id: SessionId) {
    store().keep_alive(id, Instant::now());
}

// ---- The served UI ----

/// The policy of the served UI and the sign-in page. `'unsafe-inline'` for styles only: the
/// terminal and layout set inline styles.
/// `'wasm-unsafe-eval'` lets the code highlighter's WebAssembly engine (Oniguruma, in shiki) compile and
/// nothing else: scripts still come from this origin only, and `eval` of text stays refused. `base-uri
/// 'self'` lets a library resolve a relative address against a base on this origin (the drag-preview
/// picture does, for the fonts) and no other. `media-src 'self' blob:` is for the Editor's audio and video viewer, which plays a
/// file from a `blob:` URL of its bytes: left out, media falls back to `default-src 'none'` and every video and audio file is
/// refused ("Media load rejected by URL safety check") whatever its codec. `frame-src 'self'` is for a sandboxed widget's
/// pane, an `<iframe>` of a file this server serves (`/agentmux/widget-files/…`; its own policy allows no network): left
/// out, frames fall back to `default-src 'none'` and every widget pane stays blank. A browser holds a frame's own
/// navigations to it too, so it also keeps a widget's frame from going to another origin: never widen it. `connect-src … blob: data:` is for the
/// right-click Copy of a picture or video frame, which reads the bytes back from the `blob:` or `data:` URL the page
/// shows; a request to either address never leaves the page.
fn content_security_policy(shape: &Shape) -> String {
    let ws: Vec<String> = shape.origins.iter().map(|o| o.replacen("http://", "ws://", 1)).collect();
    format!(
        "default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; \
         media-src 'self' blob:; font-src 'self' data:; connect-src 'self' blob: data: {}; worker-src 'self' blob:; object-src 'none'; \
         frame-src 'self'; base-uri 'self'; form-action 'self'; frame-ancestors 'none'",
        ws.join(" ")
    )
}

fn with_ui_headers(shape: &Shape, mut r: Response) -> Response {
    let h = r.headers_mut();
    if let Ok(v) = HeaderValue::from_str(&content_security_policy(shape)) {
        h.insert(header::CONTENT_SECURITY_POLICY, v);
    }
    h.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    h.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    r
}

/// Is the UI's file asked for on an address this server serves? The files hold no secret, but a name that is not the
/// server's own (a DNS-rebinding page, a stray alias) gets nothing from it: the same rule as the sign-in and API routes.
fn ui_host_ok(shape: &Shape, headers: &HeaderMap) -> bool {
    hval(headers, "host").is_some_and(|h| shape.host_ok(h))
}

/// Middleware for the served UI's files.
pub(crate) async fn ui_headers(req: Request<Body>, next: Next) -> Response {
    if let Some(shape) = SHAPE.get() {
        if !ui_host_ok(shape, req.headers()) {
            return refusal();
        }
    }
    let response = next.run(req).await;
    match SHAPE.get() {
        Some(shape) => with_ui_headers(shape, response),
        None => response,
    }
}

const ENTER_HTML: &str = r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="referrer" content="no-referrer">
<title>Open AgentMux</title>
<link rel="stylesheet" href="/auth/enter.css">
</head>
<body>
<main>
<h1>AgentMux</h1>
<p id="msg">Opening&hellip;</p>
<p id="phrase" hidden></p>
<p id="hint" hidden>Compare this with the terminal where you ran <code>agentmux open</code>. Answer <code>y</code> there only if the two match: that keeps another user of this computer from opening your AgentMux.</p>
<form id="paste" hidden><label>Code from the terminal <input id="code" autocomplete="off" autocapitalize="off" spellcheck="false"></label> <button type="submit">Open</button></form>
</main>
<script src="/auth/enter.js"></script>
</body>
</html>
"#;

const ENTER_CSS: &str = "body{font-family:system-ui,sans-serif;background:#111;color:#eee;display:flex;justify-content:center;padding-top:15vh}\
main{max-width:34rem;padding:0 1rem;text-align:center}\
#phrase{font-family:ui-monospace,monospace;font-size:3rem;letter-spacing:.05em;margin:1.5rem 0}\
#hint{color:#bbb}code{background:#222;padding:.1rem .3rem;border-radius:.2rem}\
#paste{margin-top:1rem}#code{font-family:ui-monospace,monospace;background:#222;color:#eee;border:1px solid #444;border-radius:.2rem;padding:.3rem;width:20rem;max-width:100%}\n";

/// The code is in the fragment. The history entry loses it before anything is sent; the page then
/// waits for the person's answer in the terminal and keeps the token in `sessionStorage` only. A page
/// opened with no code (a visitor with no session, or a browser that was disconnected) says how to
/// open AgentMux and is no refusal: it is the same words for everyone and tells nothing about the server.
const ENTER_JS: &str = r#"(() => {
  const msg = document.getElementById("msg");
  const phrase = document.getElementById("phrase");
  const hint = document.getElementById("hint");
  const paste = document.getElementById("paste");
  const field = document.getElementById("code");
  // Each attempt to open is a run; a new code in the fragment (a hash-only navigation in this tab) starts a new one and ends the last.
  let run = 0;
  const begin = async () => {
    const mine = ++run;
    const current = () => mine === run;
    const fail = () => {
      if (!current()) return;
      msg.textContent = "not accepted";
      phrase.hidden = true;
      // The same words for everyone, whatever went wrong: how to try again.
      hint.textContent = "Run agentmux open in the terminal again for a new link.";
      hint.hidden = false;
    };
    msg.textContent = "Opening...";
    phrase.hidden = true;
    hint.hidden = true;
    paste.hidden = true;
    const code = location.hash.slice(1);
    history.replaceState(null, "", location.pathname);
    if (!code) {
      // Nobody tried to open it: a visitor with no session, or a browser that has just been disconnected.
      msg.textContent = "This browser is not open to AgentMux.";
      hint.textContent = "To open AgentMux here, run agentmux open (or agentmux-srv open) in a terminal on the machine where AgentMux runs, as the user that started it, and paste the code it prints below if its link will not copy.";
      hint.hidden = false;
      paste.hidden = false;
      return;
    }
    const post = (path, body) =>
      fetch(path, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify(body),
        cache: "no-store",
        credentials: "same-origin",
      });
    let entered;
    try {
      const r = await post("/auth/enter", { code });
      if (!current()) return;
      if (!r.ok) return fail();
      entered = await r.json();
    } catch {
      return fail();
    }
    if (!current()) return;
    msg.textContent = "Waiting for you to confirm in the terminal.";
    phrase.textContent = entered.phrase;
    phrase.hidden = false;
    hint.textContent = "Compare this with the terminal where you ran agentmux open. Answer y there only if the two match: that keeps another user of this computer from opening your AgentMux.";
    hint.hidden = false;
    for (;;) {
      let w;
      try {
        w = await post("/auth/wait", { handle: entered.handle });
      } catch {
        return fail();
      }
      if (!current()) return;
      if (w.status === 202) continue;
      if (!w.ok) return fail();
      const { token } = await w.json();
      if (!current()) return;
      sessionStorage.setItem("amx-session", token);
      location.replace("/");
      return;
    }
  };
  paste.addEventListener("submit", (e) => {
    e.preventDefault();
    const typed = field.value.trim();
    field.value = "";
    if (typed) location.hash = typed;
  });
  window.addEventListener("hashchange", begin);
  begin();
})();
"#;

#[cfg(test)]
#[path = "tests/local_session_route_tests.rs"]
mod tests;

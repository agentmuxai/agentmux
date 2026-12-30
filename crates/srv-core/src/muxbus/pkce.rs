// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! PKCE Authorization Code flow for Cognito desktop login.
//!
//! Flow:
//!   1. Generate code_verifier + code_challenge (S256).
//!   2. Open browser to Cognito hosted UI. It comes back to a loopback address
//!      this process listens on, or, when the browser is on another computer,
//!      to the cloud's page, which shows the person a code to paste here
//!      ([`CodeReturn`]).
//!   3. Exchange code for tokens via /oauth2/token (PKCE verifier never
//!      left this process).
//!   4. Decode email from id_token claims (no re-verification needed —
//!      we fetched the token directly from Cognito).

use base64::Engine as _;
use sha2::{Digest, Sha256};

use crate::backend::storage::muxbus::MuxBusCredentials;
use crate::identity::oauth_client::parse_callback;
use crate::util::open_browser;

pub const LOGIN_TIMEOUT_SECS: u64 = 300;

#[derive(Debug)]
pub struct PkceResult {
    pub credentials: MuxBusCredentials,
}

/// Base URL of the muxbus REST API, whose page shows a code to paste.
///
/// Single definition shared with the tier-4 outbound relay
/// (`crate::muxbus::relay::rest_base_url`) — two copies of "where is the
/// cloud" is precisely the drift the network DRYness pass set out to remove.
use crate::muxbus::relay::rest_base_url as relay_base_url;

// Only one login flow may exist per process. Two concurrent flows both bind
// the fixed callback port, and (on Windows, where SO_REUSEADDR permits binding
// a port another live socket already holds) the browser's redirect lands on
// whichever listener the OS picks — a 400 state-mismatch coin flip. The newest
// attempt is the one the user actually wants: abort the predecessor.
//
// Each flow gets a monotonic generation id (NEXT_LOGIN_ID), stored alongside
// its abort handle. A prior design tracked "was this abort a user Cancel?"
// in a single shared CANCELLED_BY_USER flag instead of per-attempt — that
// was a real bug (Codex + reagent review, PR #2661, 2026-08-19): if flow A
// is cancelled but a *different* flow B starts and is itself superseded by
// C before A's own `task.await` resumes, nothing guarantees which of A/B
// reads the shared flag first — the two flows' error messages could swap.
// Keying the cancellation record on the generation id makes that
// structurally impossible: each flow only ever looks up its OWN id.
static NEXT_LOGIN_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
static ACTIVE_LOGIN: std::sync::Mutex<Option<(u64, tokio::task::AbortHandle)>> =
    std::sync::Mutex::new(None);
static CANCELLED_IDS: std::sync::Mutex<Vec<u64>> = std::sync::Mutex::new(Vec::new());

/// Abort the in-flight login flow, if any. Returns false if there was none
/// (a harmless no-op — the UI can call this without checking state first).
pub fn cancel_active_login() -> bool {
    let mut guard = ACTIVE_LOGIN.lock().unwrap();
    match guard.take() {
        Some((id, handle)) => {
            // ACTIVE_LOGIN is only ever overwritten by the NEXT login's
            // critical section — nothing clears it when a flow resolves
            // naturally (`Ok` or a real, non-cancelled `Err`). So this can
            // find a stale entry whose task already finished on its own,
            // possibly long ago; `AbortHandle::abort()` on a finished task
            // is a documented no-op. Reporting `true` here for that case
            // would tell the caller "cancelled" for a login that actually
            // succeeded/failed by itself, and would push `id` into
            // CANCELLED_IDS, which nothing on the natural-completion path
            // in `run_pkce_login` ever pops — leaking one entry per
            // occurrence for the life of the process (reagent P1, PR
            // #2661, re-review 2026-08-19). Checking `is_finished()` first
            // closes the common case (a stale entry sitting there for any
            // length of time before this call). A narrower race remains —
            // the task can still finish in the gap between this check and
            // `abort()` below taking effect — closed instead by
            // `run_pkce_login` cleaning up its own id on every resolution
            // path, not just the cancelled one.
            if handle.is_finished() {
                return false;
            }
            CANCELLED_IDS.lock().unwrap().push(id);
            handle.abort();
            true
        }
        None => false,
    }
}

/// Where the sign-in page address goes when the flow has it.
#[derive(Debug)]
pub enum UrlSink {
    /// Opened in the browser of the machine srv runs on (the desktop).
    OpenHere,
    /// Handed back to whoever asked, who opens it where the person is: a Headless server has no screen of its own, and the
    /// person's browser is on another machine as often as not.
    Hand(tokio::sync::oneshot::Sender<String>),
}

/// How the sign-in a Headless page started stands: what `muxbus.status` says of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoginProgress {
    /// Nothing under way (never started, cancelled, or done and signed in).
    Idle,
    /// Waiting for the person to finish in the browser.
    Waiting,
    /// It did not complete; why.
    Failed(String),
}

static PROGRESS: std::sync::Mutex<LoginProgress> = std::sync::Mutex::new(LoginProgress::Idle);

/// The progress of the sign-in a page started.
pub fn login_progress() -> LoginProgress {
    PROGRESS.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// How many sign-ins a page has started: each takes the next number, and only the newest may say how it ended.
static GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Record the progress of the sign-in a page started.
pub fn set_login_progress(progress: LoginProgress) {
    *PROGRESS.lock().unwrap_or_else(|e| e.into_inner()) = progress;
}

/// A page starts a sign-in: it is waiting, and its number is the one that may say how it ended.
pub fn begin_login_progress() -> u64 {
    let mut shown = PROGRESS.lock().unwrap_or_else(|e| e.into_inner());
    *shown = LoginProgress::Waiting;
    GENERATION.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1
}

/// The sign-in numbered `generation` ended: say how, unless a newer one has begun since (its progress is not this one's to set).
pub fn end_login_progress(generation: u64, progress: LoginProgress) {
    let mut shown = PROGRESS.lock().unwrap_or_else(|e| e.into_inner());
    if GENERATION.load(std::sync::atomic::Ordering::SeqCst) == generation {
        *shown = progress;
    }
}

/// Where the browser's answer comes back to: this computer, or the person, who carries it here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodeReturn {
    /// The browser is on this computer: it is sent to an address this process listens on.
    Loopback,
    /// The browser may be anywhere: the cloud's page shows the person a code, and they paste it into this AgentMux
    /// ([`submit_pasted_code`]).
    Pasted,
}

/// Where a pasted code goes: the sign-in that is waiting for one.
static AWAITING_CODE: std::sync::Mutex<Option<tokio::sync::oneshot::Sender<String>>> = std::sync::Mutex::new(None);

/// The longest sign-in code taken.
const MAX_CODE_LEN: usize = 512;

/// The person pasted a sign-in code: hand it to the sign-in waiting for one.
pub fn submit_pasted_code(code: &str) -> Result<(), String> {
    let code = code.trim();
    if code.is_empty() || code.len() > MAX_CODE_LEN || code.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("that does not look like a sign-in code: copy it from the sign-in page again".to_string());
    }
    let waiting = AWAITING_CODE.lock().unwrap_or_else(|e| e.into_inner()).take();
    match waiting.map(|to| to.send(code.to_string())) {
        Some(Ok(())) => Ok(()),
        _ => Err("no sign-in is waiting for a code: start the sign-in again".to_string()),
    }
}

/// `identity_provider` (a Cognito provider name, already checked by the
/// caller) sends the browser straight to that provider; `None` opens
/// Cognito's own page. The browser is this computer's, and comes back to it.
pub async fn run_pkce_login(
    cognito_domain: &str,
    client_id: &str,
    identity_provider: Option<String>,
    http_client: &reqwest::Client,
) -> Result<PkceResult, String> {
    run_pkce_login_with(cognito_domain, client_id, identity_provider, http_client, UrlSink::OpenHere, CodeReturn::Loopback).await
}

/// [`run_pkce_login`], with the sign-in page address going where `sink` says and the code coming back as `answer` says.
pub async fn run_pkce_login_with(
    cognito_domain: &str,
    client_id: &str,
    identity_provider: Option<String>,
    http_client: &reqwest::Client,
    sink: UrlSink,
    answer: CodeReturn,
) -> Result<PkceResult, String> {
    let my_id = NEXT_LOGIN_ID.fetch_add(1, std::sync::atomic::Ordering::SeqCst);

    // Abort-predecessor and register-successor must be one critical section:
    // with separate lock acquisitions, two concurrent muxbus.login RPCs can
    // both take() None and neither aborts the other (reagent P1 on this PR).
    // tokio::spawn is synchronous and non-blocking, so holding the std mutex
    // across it is fine — the guard never spans an await.
    let task = {
        let mut guard = ACTIVE_LOGIN.lock().unwrap();
        if let Some((_, prev)) = guard.take() {
            prev.abort();
        }
        // In the same critical section, so a pasted code can only reach the newest sign-in.
        let pasted = {
            let mut awaiting = AWAITING_CODE.lock().unwrap_or_else(|e| e.into_inner());
            match answer {
                CodeReturn::Loopback => {
                    *awaiting = None;
                    None
                }
                CodeReturn::Pasted => {
                    let (to, from) = tokio::sync::oneshot::channel();
                    *awaiting = Some(to);
                    Some(from)
                }
            }
        };
        let task = tokio::spawn(run_pkce_login_inner(
            cognito_domain.to_string(),
            client_id.to_string(),
            identity_provider,
            http_client.clone(),
            sink,
            pasted,
        ));
        *guard = Some((my_id, task.abort_handle()));
        task
    };
    match task.await {
        Ok(r) => {
            // The flow resolved naturally. `cancel_active_login()`'s
            // `is_finished()` guard closes the common case, but a narrow
            // race remains: the task can complete in the gap between that
            // check and its `abort()` call taking effect (tokio: an abort
            // request against an already-completing task is ignored, the
            // task "will run to completion" per its own docs), which would
            // have pushed `my_id` into CANCELLED_IDS just before this arm
            // runs. Nothing else on this path ever pops it — clean it up
            // here so it can't leak.
            CANCELLED_IDS.lock().unwrap().retain(|&id| id != my_id);
            r
        }
        Err(e) if e.is_cancelled() => {
            let mut cancelled = CANCELLED_IDS.lock().unwrap();
            if let Some(pos) = cancelled.iter().position(|&id| id == my_id) {
                cancelled.remove(pos);
                Err("sign-in cancelled".to_string())
            } else {
                Err("this login attempt was superseded by a newer one".to_string())
            }
        }
        Err(e) => {
            // Same residual-race cleanup as the Ok(r) arm above, for a
            // flow that failed on its own (not via cancellation).
            CANCELLED_IDS.lock().unwrap().retain(|&id| id != my_id);
            Err(format!("login task failed: {e}"))
        }
    }
}

/// Send the sign-in page's address where `sink` says. Opening the browser is suppressed under test: the supersede test drives real
/// flows that would otherwise launch real browser windows.
fn deliver_url(sink: UrlSink, auth_url: &str) {
    match sink {
        UrlSink::OpenHere => {
            if !cfg!(any(test, feature = "test-support")) {
                open_browser(auth_url);
            }
        }
        UrlSink::Hand(to) => {
            let _ = to.send(auth_url.to_string());
        }
    }
}

/// What a flow waits on for its code: `pasted` when the person carries it, else the loopback address.
enum CodeFrom {
    Loopback(tokio::net::TcpListener),
    Pasted(tokio::sync::oneshot::Receiver<String>),
}

/// The page a browser gets at the loopback address. Fixed: nothing from the request is shown.
const SIGNED_IN_PAGE: &str = "<!doctype html><meta charset=utf-8><title>AgentMux</title><body style=\"font-family:system-ui,sans-serif;background:#16161d;color:#e8e8ed;text-align:center;padding-top:20vh\"><p>You can close this tab and return to AgentMux.</p>";

/// Where the browser is sent once this flow has its answer: an address that holds nothing of it.
const SIGNED_IN_PATH: &str = "/signed-in";

/// How long that page is still served to a browser that was sent there.
const SIGNED_IN_PAGE_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

/// The longest request read at the loopback address.
const MAX_CALLBACK_REQUEST: usize = 32 * 1024;

/// What a request to the loopback address says of this flow: `None` when it is not this flow's (another path, another or no
/// `state`), so the wait goes on.
fn callback_outcome(request: &str, state: &str) -> Option<Result<String, String>> {
    let mut first = request.lines().next()?.split_whitespace();
    if first.next()? != "GET" || first.next()?.split_once('?')?.0 != "/callback" {
        return None;
    }
    let callback = parse_callback(request);
    if callback.state.as_deref() != Some(state) {
        return None;
    }
    if let Some(error) = callback.error {
        return Some(Err(format!("Cognito returned error: {error}")));
    }
    callback.code.filter(|c| !c.is_empty()).map(Ok)
}

/// The head of one request at the loopback address.
async fn read_head(stream: &mut tokio::net::TcpStream) -> String {
    use tokio::io::AsyncReadExt;
    let mut head = Vec::new();
    let mut chunk = [0u8; 4096];
    // The whole head, not only its first line: closing with bytes unread can reset the connection before the page is shown.
    let _ = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        while head.len() < MAX_CALLBACK_REQUEST && !head.windows(4).any(|w| w == b"\r\n\r\n") {
            match stream.read(&mut chunk).await {
                Ok(0) | Err(_) => break,
                Ok(n) => head.extend_from_slice(&chunk[..n]),
            }
        }
    })
    .await;
    String::from_utf8_lossy(&head).into_owned()
}

/// Answer one request and close. `location` is a header line, or nothing.
async fn reply(mut stream: tokio::net::TcpStream, status: &str, location: &str, body: &str) {
    use tokio::io::AsyncWriteExt;
    let reply = format!(
        "HTTP/1.1 {status}\r\n{location}Content-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(reply.as_bytes()).await;
    let _ = stream.shutdown().await;
}

/// Read one request and answer it; an outcome for this flow goes to `found`.
async fn answer_browser(mut stream: tokio::net::TcpStream, state: String, found: tokio::sync::mpsc::Sender<Result<String, String>>) {
    let head = read_head(&mut stream).await;
    match callback_outcome(&head, &state) {
        Some(outcome) => {
            // Before the reply: the browser's next request must find the flow already answered.
            let _ = found.send(outcome).await;
            reply(stream, "303 See Other", &format!("Location: {SIGNED_IN_PATH}\r\n"), "").await;
        }
        None => reply(stream, "404 Not Found", "", "").await,
    }
}

/// One request after the flow has its answer: the page at its address, 404 anywhere else.
async fn answer_signed_in(mut stream: tokio::net::TcpStream, shown: tokio::sync::mpsc::Sender<()>) {
    let head = read_head(&mut stream).await;
    let mut first = head.split_whitespace();
    if first.next() == Some("GET") && first.next() == Some(SIGNED_IN_PATH) {
        reply(stream, "200 OK", "", SIGNED_IN_PAGE).await;
        let _ = shown.send(()).await;
    } else {
        reply(stream, "404 Not Found", "", "").await;
    }
}

/// Serve the signed-in page once, then stop listening.
async fn serve_signed_in_page(listener: tokio::net::TcpListener) {
    let (shown, mut done) = tokio::sync::mpsc::channel(1);
    let _ = tokio::time::timeout(SIGNED_IN_PAGE_WAIT, async {
        loop {
            tokio::select! {
                Some(()) = done.recv() => return,
                accepted = listener.accept() => match accepted {
                    Ok((stream, _)) => {
                        tokio::spawn(answer_signed_in(stream, shown.clone()));
                    }
                    Err(e) => {
                        tracing::debug!(error = %e, "muxbus: loopback accept failed");
                        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                    }
                },
            }
        }
    })
    .await;
}

/// Wait for the browser to come back to `listener` with this flow's `state`. Anything else on the port (another program, a stale
/// tab, a prefetch) is answered 404 and waited past.
async fn loopback_code(listener: tokio::net::TcpListener, state: &str) -> Result<String, String> {
    let (found, mut answers) = tokio::sync::mpsc::channel(1);
    let outcome = loop {
        tokio::select! {
            // The answer first, so the request for the signed-in page is not taken here.
            biased;
            Some(outcome) = answers.recv() => break outcome,
            accepted = listener.accept() => match accepted {
                Ok((stream, _)) => {
                    tokio::spawn(answer_browser(stream, state.to_string(), found.clone()));
                }
                Err(e) => {
                    tracing::debug!(error = %e, "muxbus: loopback accept failed");
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                }
            },
        }
    };
    // On its own task: the sign-in carries on while the browser fetches the page.
    tokio::spawn(serve_signed_in_page(listener));
    outcome
}

/// What a person reads when the sign-in service turns the code down. `invalid_grant` is its word for a code that is
/// wrong, used or expired; anything else keeps the service's own answer.
fn exchange_refusal(body: &str) -> String {
    let reason = serde_json::from_str::<serde_json::Value>(body).ok();
    if reason.as_ref().and_then(|v| v["error"].as_str()) == Some("invalid_grant") {
        return "The sign-in code was not accepted: it may be mistyped, already used or expired. Please start sign-in again.".to_string();
    }
    format!("token exchange failed: {body}")
}

async fn run_pkce_login_inner(
    cognito_domain: String,
    client_id: String,
    identity_provider: Option<String>,
    http_client: reqwest::Client,
    sink: UrlSink,
    pasted: Option<tokio::sync::oneshot::Receiver<String>>,
) -> Result<PkceResult, String> {
    // 1. Generate code_verifier (43–128 chars of URL-safe chars)
    let v1 = uuid::Uuid::new_v4();
    let v2 = uuid::Uuid::new_v4();
    let mut raw = [0u8; 32];
    raw[..16].copy_from_slice(v1.as_bytes());
    raw[16..].copy_from_slice(v2.as_bytes());
    let code_verifier = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(raw);

    // 2. code_challenge = BASE64URL(SHA-256(code_verifier))
    let mut hasher = Sha256::new();
    hasher.update(code_verifier.as_bytes());
    let digest = hasher.finalize();
    let code_challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(digest);

    // 3. Where the answer comes back, and the state (CSRF) that goes with it. A `p1.` state tells the cloud's page to show the
    //    code to the person and to send it nowhere.
    let (from, redirect_uri, state) = match pasted {
        Some(from) => {
            let relay_base = relay_base_url();
            (CodeFrom::Pasted(from), format!("{relay_base}/desktop-callback"), format!("p1.{}", uuid::Uuid::new_v4()))
        }
        None => {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.map_err(|e| format!("could not listen for the browser: {e}"))?;
            let port = listener.local_addr().map_err(|e| format!("could not listen for the browser: {e}"))?.port();
            (CodeFrom::Loopback(listener), format!("http://127.0.0.1:{port}/callback"), uuid::Uuid::new_v4().to_string())
        }
    };

    // 4. Build auth URL
    let auth_url = authorize_url(
        &cognito_domain,
        &client_id,
        &redirect_uri,
        &code_challenge,
        &state,
        identity_provider.as_deref(),
    );

    // 5. Open the browser, or hand the address to the one who asked.
    deliver_url(sink, &auth_url);

    tracing::info!(cognito_domain = cognito_domain, "muxbus: PKCE login started, awaiting the browser");

    // 6. Wait for the code (5-min overall timeout, matching the code's own life).
    let code = tokio::time::timeout(std::time::Duration::from_secs(LOGIN_TIMEOUT_SECS), async {
        match from {
            CodeFrom::Loopback(listener) => loopback_code(listener, &state).await,
            CodeFrom::Pasted(from) => from.await.map_err(|_| "this login attempt was superseded by a newer one".to_string()),
        }
    })
    .await
    .map_err(|_| "login timed out (5 min) — please try again".to_string())??;

    // 7. Exchange code for tokens
    let token_url = format!("{cognito_domain}/oauth2/token");
    let params = [
        ("grant_type", "authorization_code"),
        ("client_id", client_id.as_str()),
        ("code", &code),
        ("redirect_uri", &redirect_uri),
        ("code_verifier", &code_verifier),
    ];

    let resp = http_client
        .post(&token_url)
        .form(&params)
        .send()
        .await
        .map_err(|e| format!("token exchange request failed: {e}"))?;

    if !resp.status().is_success() {
        let body = resp.text().await.unwrap_or_default();
        return Err(exchange_refusal(&body));
    }

    let token_json: serde_json::Value = resp
        .json()
        .await
        .map_err(|e| format!("token response parse failed: {e}"))?;

    let access_token = token_json["access_token"]
        .as_str()
        .unwrap_or("")
        .to_string();
    let refresh_token = token_json["refresh_token"]
        .as_str()
        .unwrap_or("")
        .to_string();
    let id_token = token_json["id_token"].as_str().unwrap_or("").to_string();
    let expires_in = token_json["expires_in"].as_i64().unwrap_or(3600);
    let expires_at = (agentmux_common::time::now_secs())
        + expires_in;

    // 8. Extract email + sub from id_token payload (no re-verification needed)
    let (user_email, user_sub) = extract_jwt_claims(&id_token);

    tracing::info!(
        email = user_email,
        "muxbus: PKCE login succeeded"
    );

    Ok(PkceResult {
        credentials: MuxBusCredentials {
            cognito_domain: cognito_domain.to_string(),
            client_id: client_id.to_string(),
            access_token,
            refresh_token,
            id_token,
            expires_at,
            user_email,
            user_sub,
        },
    })
}

/// Typed so callers (the credential broker's registered `refresh` closure)
/// can distinguish "worth retrying" from "this refresh_token is dead, only
/// a fresh login fixes it" without string-sniffing an error message.
/// `Rejected` specifically means the token endpoint responded but rejected
/// the request (Cognito's `invalid_grant`-class 4xx for a revoked/expired
/// refresh_token) — the credential itself is the problem. `Network`/
/// `ParseFailed` mean the ATTEMPT failed, not the credential.
#[derive(Debug)]
pub enum RefreshTokenError {
    NoRefreshToken,
    Network(String),
    Rejected { status: u16, body: String },
    ParseFailed(String),
}

impl std::fmt::Display for RefreshTokenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RefreshTokenError::NoRefreshToken => write!(f, "no refresh token stored"),
            RefreshTokenError::Network(e) => write!(f, "refresh request failed: {e}"),
            RefreshTokenError::Rejected { status, body } => {
                write!(f, "token refresh failed ({status}): {body}")
            }
            RefreshTokenError::ParseFailed(e) => write!(f, "refresh response parse failed: {e}"),
        }
    }
}

/// How long a token refresh may take, the answer's body included. The shared
/// client sets no request timeout of its own, and a request that never
/// answered held the refresh (and every caller queued behind it) for hours.
pub const REFRESH_REQUEST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(20);

pub async fn refresh_token(
    creds: &MuxBusCredentials,
    http_client: &reqwest::Client,
) -> Result<MuxBusCredentials, RefreshTokenError> {
    refresh_token_within(creds, http_client, REFRESH_REQUEST_TIMEOUT).await
}

pub(crate) async fn refresh_token_within(
    creds: &MuxBusCredentials,
    http_client: &reqwest::Client,
    timeout: std::time::Duration,
) -> Result<MuxBusCredentials, RefreshTokenError> {
    if creds.refresh_token.is_empty() {
        return Err(RefreshTokenError::NoRefreshToken);
    }
    let token_url = format!("{}/oauth2/token", creds.cognito_domain);
    let params = [
        ("grant_type", "refresh_token"),
        ("client_id", creds.client_id.as_str()),
        ("refresh_token", creds.refresh_token.as_str()),
    ];
    let sent = http_client.post(&token_url).form(&params).timeout(timeout).send().await;
    crate::connectivity::report_http(crate::connectivity::Service::Muxbus, &sent);
    let resp = sent.map_err(|e| RefreshTokenError::Network(e.to_string()))?;
    if !resp.status().is_success() {
        let status = resp.status().as_u16();
        let body = resp.text().await.unwrap_or_default();
        return Err(RefreshTokenError::Rejected { status, body });
    }
    let json: serde_json::Value = resp
        .json()
        .await
        .map_err(|e| RefreshTokenError::ParseFailed(e.to_string()))?;

    let access_token = json["access_token"].as_str().unwrap_or("").to_string();
    let expires_in = json["expires_in"].as_i64().unwrap_or(3600);
    let expires_at = (agentmux_common::time::now_secs())
        + expires_in;
    // Cognito sends no refresh_token unless the pool rotates them: then the new one replaces the old.
    let refresh_token = json["refresh_token"].as_str().filter(|t| !t.is_empty()).map_or_else(|| creds.refresh_token.clone(), str::to_string);
    let new_id_token = json["id_token"]
        .as_str()
        .map(|s| s.to_string())
        .unwrap_or_else(|| creds.id_token.clone());

    Ok(MuxBusCredentials {
        cognito_domain: creds.cognito_domain.clone(),
        client_id: creds.client_id.clone(),
        access_token,
        refresh_token,
        id_token: new_id_token,
        expires_at,
        user_email: creds.user_email.clone(),
        user_sub: creds.user_sub.clone(),
    })
}

/// Cognito's `/oauth2/authorize` URL for one flow. `identity_provider` is
/// added only when given.
fn authorize_url(
    cognito_domain: &str,
    client_id: &str,
    redirect_uri: &str,
    code_challenge: &str,
    state: &str,
    identity_provider: Option<&str>,
) -> String {
    let scopes = "openid+email+profile+https%3A%2F%2Fmuxbus.agentmux.ai%2Fread+https%3A%2F%2Fmuxbus.agentmux.ai%2Fwrite";
    let mut url = format!(
        "{cognito_domain}/oauth2/authorize\
         ?response_type=code\
         &client_id={client_id}\
         &redirect_uri={redirect_uri_enc}\
         &scope={scopes}\
         &code_challenge={code_challenge}\
         &code_challenge_method=S256\
         &state={state}",
        redirect_uri_enc = percent_encode(redirect_uri),
    );
    if let Some(provider) = identity_provider {
        url.push_str("&identity_provider=");
        url.push_str(&percent_encode(provider));
    }
    url
}

fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9'
            | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => {
                out.push('%');
                out.push_str(&format!("{b:02X}"));
            }
        }
    }
    out
}

/// The `sub` claim of a Cognito token (unverified decode: this names the
/// account a token we already hold belongs to, it doesn't authenticate it).
/// Empty if the token isn't a JWT or has no `sub`.
pub fn token_sub(token: &str) -> String {
    extract_jwt_claims(token).1
}

fn extract_jwt_claims(token: &str) -> (String, String) {
    let payload = token.splitn(3, '.').nth(1).unwrap_or("");
    let decoded = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload)
        .or_else(|_| base64::engine::general_purpose::STANDARD.decode(payload))
        .unwrap_or_default();
    let json: serde_json::Value =
        serde_json::from_slice(&decoded).unwrap_or_default();
    let email = json["email"].as_str().unwrap_or("").to_string();
    let sub = json["sub"].as_str().unwrap_or("").to_string();
    (email, sub)
}


/// Serializes every test that touches process-global state: the login statics
/// above and the `AGENTMUX_MUXBUS_REST_URL` / `AGENTMUX_MUXBUS_WS_URL`
/// environment overrides (`cloud_subscriber`'s session test shares it).
#[cfg(any(test, feature = "test-support"))]
pub(crate) static TEST_SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    // ACTIVE_LOGIN / CANCELLED_IDS / AWAITING_CODE are process-global statics — by design, only one login flow may exist per
    // process. Cargo runs tests in this file on parallel threads of the same process by default, so any two tests that drive a
    // real flow through those statics race each other unless serialized here.
    use super::TEST_SERIAL;

    /// A token endpoint that answers one exchange with tokens and hands back the form it was sent.
    async fn spawn_fake_cognito() -> (String, tokio::sync::oneshot::Receiver<String>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (sent, form) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            let mut chunk = [0u8; 4096];
            // Head and form arrive in one read or two: read until the form's last field is in.
            while !String::from_utf8_lossy(&request).contains("code_verifier=") {
                let n = stream.read(&mut chunk).await.unwrap_or(0);
                if n == 0 {
                    break;
                }
                request.extend_from_slice(&chunk[..n]);
            }
            let body = r#"{"access_token":"a","refresh_token":"r","id_token":"","expires_in":3600}"#;
            let reply = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            let _ = stream.write_all(reply.as_bytes()).await;
            let _ = sent.send(String::from_utf8_lossy(&request).into_owned());
        });
        (format!("http://{addr}"), form)
    }

    /// The loopback port and `state` in a sign-in address.
    fn port_and_state(url: &str) -> (u16, String) {
        let port = url.split("redirect_uri=http%3A%2F%2F127.0.0.1%3A").nth(1).and_then(|r| r.split("%2F").next()).expect("a loopback redirect");
        let state = url.split("&state=").nth(1).and_then(|r| r.split('&').next()).expect("a state");
        (port.parse().expect("a port"), state.to_string())
    }

    /// What a browser gets back from `path` at the loopback address.
    async fn browse(port: u16, path: &str) -> String {
        let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.expect("the flow is listening");
        stream.write_all(format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").as_bytes()).await.unwrap();
        let mut answer = String::new();
        let _ = stream.read_to_string(&mut answer).await;
        answer
    }

    /// Waits until nothing listens at the loopback address any more.
    async fn closes(port: u16) {
        tokio::time::timeout(std::time::Duration::from_secs(8), async {
            while tokio::net::TcpStream::connect(("127.0.0.1", port)).await.is_ok() {
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("the loopback address should stop listening once its page is shown");
    }

    /// Start a flow whose address is handed back, and wait for that address.
    async fn start(cognito: &str, answer: CodeReturn) -> (tokio::task::JoinHandle<Result<PkceResult, String>>, String) {
        let (hand, address) = tokio::sync::oneshot::channel();
        let cognito = cognito.to_string();
        let flow = tokio::spawn(async move {
            run_pkce_login_with(&cognito, "test-client", None, &reqwest::Client::new(), UrlSink::Hand(hand), answer).await
        });
        let url = tokio::time::timeout(std::time::Duration::from_secs(2), address)
            .await
            .expect("the address should come back at once")
            .expect("the flow sends its address");
        (flow, url)
    }

    async fn ended(flow: tokio::task::JoinHandle<Result<PkceResult, String>>) -> Result<PkceResult, String> {
        tokio::time::timeout(std::time::Duration::from_secs(5), flow).await.expect("the flow should end promptly").expect("no panic")
    }

    // The browser comes back to this computer: anything else on the port is waited past, only this flow's state is taken, and
    // the page shown holds nothing from the request.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_loopback_address_takes_only_this_flows_answer() {
        let _serial = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let (cognito, form) = spawn_fake_cognito().await;
        let (flow, url) = start(&cognito, CodeReturn::Loopback).await;
        let (port, state) = port_and_state(&url);

        for path in ["/favicon.ico", "/callback?code=stranger&state=not-this-flow", "/callback?code=stranger", "/other?code=stranger&state="] {
            assert!(browse(port, path).await.starts_with("HTTP/1.1 404"), "{path}");
        }
        assert!(!flow.is_finished(), "none of those is this flow's answer");

        // The answer is in the address the browser came to, so it is sent on to one that holds nothing.
        let sent_on = browse(port, &format!("/callback?code=the-code&state={state}")).await;
        assert!(sent_on.starts_with("HTTP/1.1 303") && sent_on.contains("\r\nLocation: /signed-in\r\n"), "{sent_on}");
        assert!(!sent_on.contains("the-code") && !sent_on.contains(&state), "the answer shows nothing from the request");
        assert!(browse(port, "/favicon.ico").await.starts_with("HTTP/1.1 404"));
        let page = browse(port, "/signed-in").await;
        assert!(page.starts_with("HTTP/1.1 200") && page.contains("return to AgentMux"), "{page}");
        closes(port).await;

        ended(flow).await.expect("signed in");
        let form = form.await.unwrap();
        assert!(form.contains("code=the-code"), "{form}");
        assert!(form.contains(&format!("redirect_uri=http%3A%2F%2F127.0.0.1%3A{port}%2Fcallback")), "{form}");
    }

    // The browser is elsewhere: the person pastes the code. The flow asks the cloud's REST address nothing (the one set here
    // answers nobody, and the flow still finishes).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_pasted_code_alone_finishes_the_flow() {
        let _serial = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        std::env::set_var("AGENTMUX_MUXBUS_REST_URL", "http://127.0.0.1:1");
        let (cognito, form) = spawn_fake_cognito().await;
        let (flow, url) = start(&cognito, CodeReturn::Pasted).await;
        assert!(url.contains("redirect_uri=http%3A%2F%2F127.0.0.1%3A1%2Fdesktop-callback&"), "{url}");
        assert!(url.contains("&state=p1."), "{url}");

        for bad in ["", "   ", "two words", "line\nbreak", &"x".repeat(MAX_CODE_LEN + 1)] {
            assert!(submit_pasted_code(bad).is_err(), "{bad:?}");
        }
        submit_pasted_code("  the-code \n").expect("a sign-in is waiting");
        ended(flow).await.expect("signed in");
        assert!(form.await.unwrap().contains("code=the-code"));
        assert!(submit_pasted_code("the-code").is_err_and(|e| e.contains("no sign-in is waiting")), "a code is taken once");
        std::env::remove_var("AGENTMUX_MUXBUS_REST_URL");
    }

    // A code pasted after a loopback flow started has nowhere to go.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_pasted_code_is_refused_unless_a_flow_waits_for_one() {
        let _serial = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let (first, _) = start("https://auth.example.test", CodeReturn::Pasted).await;
        let (second, url) = start("https://auth.example.test", CodeReturn::Loopback).await;
        assert!(url.contains("code_challenge_method=S256"), "{url}");
        assert!(submit_pasted_code("the-code").is_err_and(|e| e.contains("no sign-in is waiting")));
        assert!(ended(first).await.is_err_and(|e| e.contains("superseded")));
        assert!(cancel_active_login());
        assert!(ended(second).await.is_err_and(|e| e.contains("cancelled")));
    }

    // The superseded-login guarantee: starting flow B while flow A is pending
    // must abort A rather than leaving two flows both waiting (and both able
    // to open browser tabs). Uses the real run_pkce_login entry so the
    // abort-registry path itself is exercised.
    #[tokio::test(flavor = "multi_thread")]
    async fn second_login_supersedes_first() {
        let _serial = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let http = reqwest::Client::new();
        let flow_a = tokio::spawn({
            let http = http.clone();
            async move { run_pkce_login("http://127.0.0.1:1", "test-client", None, &http).await }
        });
        // Give A time to start waiting before B supersedes it.
        tokio::time::sleep(std::time::Duration::from_millis(400)).await;

        let flow_b = tokio::spawn({
            let http = http.clone();
            async move { run_pkce_login("http://127.0.0.1:1", "test-client", None, &http).await }
        });
        tokio::time::sleep(std::time::Duration::from_millis(400)).await;

        let a = ended(flow_a).await;
        assert!(a.as_ref().is_err_and(|e| e.contains("superseded")), "flow A should report being superseded, got: {a:?}");
        assert!(!flow_b.is_finished(), "flow B should still be waiting for its browser");

        // Cleanup: abort B's inner flow via the registry.
        if let Some((_, h)) = ACTIVE_LOGIN.lock().unwrap().take() {
            h.abort();
        }
        flow_b.abort();
    }

    // A user-initiated Cancel must resolve the pending flow immediately
    // (not wait out LOGIN_TIMEOUT_SECS) and report a "cancelled" error
    // distinct from the supersede case above — otherwise the UI has no way
    // to tell "you cancelled this" from "a newer login attempt replaced
    // this", which is what the Cancel buttons (`useMuxBusStatus` in
    // frontend/app/view/accounts/AgentMuxConnectPanel.tsx, also used by
    // frontend/app/statusbar/HostPopover.tsx) need to show a quiet,
    // non-error reset instead of a scary banner.
    #[tokio::test(flavor = "multi_thread")]
    async fn manual_cancel_resolves_promptly_with_cancelled_error() {
        let _serial = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let (flow, _) = start("https://auth.example.test", CodeReturn::Loopback).await;
        assert!(cancel_active_login(), "expected an active login to cancel");
        let result = ended(flow).await;
        assert!(result.as_ref().is_err_and(|e| e.contains("cancelled")), "expected a cancellation error, got: {result:?}");
    }

    // A Headless server has no screen to open the sign-in page on: the address goes back to whoever asked, the flow keeps waiting
    // for the person to finish in their own browser, and a cancel ends it as it ends any other.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_sign_in_page_address_is_handed_back_instead_of_opened() {
        let _serial = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let (flow, url) = start("https://auth.example.test", CodeReturn::Pasted).await;
        assert!(url.starts_with("https://auth.example.test/oauth2/authorize?response_type=code&client_id=test-client&"), "{url}");
        assert!(url.contains("code_challenge_method=S256") && url.contains("&state="), "{url}");
        assert!(!flow.is_finished(), "the flow keeps waiting for the person");

        assert!(cancel_active_login());
        assert!(ended(flow).await.is_err_and(|e| e.contains("cancelled")));
    }

    // An older attempt that ends after a newer one began must not overwrite the newer one's progress (it would tell the newer
    // attempt's page that it is done while it still waits for the person).
    #[test]
    fn an_older_sign_in_ending_does_not_overwrite_a_newer_ones_progress() {
        let _serial = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let a = begin_login_progress();
        let b = begin_login_progress();
        end_login_progress(a, LoginProgress::Idle);
        assert_eq!(login_progress(), LoginProgress::Waiting, "A ended while B waits");
        end_login_progress(b, LoginProgress::Failed("cancelled by the person".into()));
        assert!(matches!(login_progress(), LoginProgress::Failed(_)), "B's own end counts");
        set_login_progress(LoginProgress::Idle);
    }

    #[test]
    fn the_progress_of_a_page_started_sign_in_is_kept_for_the_status() {
        let _serial = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        set_login_progress(LoginProgress::Waiting);
        assert_eq!(login_progress(), LoginProgress::Waiting);
        set_login_progress(LoginProgress::Failed("login timed out (5 min) - please try again".into()));
        assert!(matches!(login_progress(), LoginProgress::Failed(why) if why.contains("timed out")));
        set_login_progress(LoginProgress::Idle);
        assert_eq!(login_progress(), LoginProgress::Idle);
    }

    #[test]
    fn a_refused_code_is_said_in_words() {
        let why = exchange_refusal(r#"{"error":"invalid_grant"}"#);
        assert!(why.contains("not accepted") && !why.contains("invalid_grant"), "{why}");
        for other in [r#"{"error":"invalid_client"}"#, "not json"] {
            assert_eq!(exchange_refusal(other), format!("token exchange failed: {other}"));
        }
    }

    #[test]
    fn the_authorize_url_names_a_provider_only_when_one_was_chosen() {
        let url = |provider| {
            authorize_url("https://auth.example.test", "client", "https://relay.example.test/desktop-callback", "chal", "st", provider)
        };
        let email = url(None);
        assert!(email.starts_with("https://auth.example.test/oauth2/authorize?response_type=code&client_id=client&"));
        assert!(email.contains("&redirect_uri=https%3A%2F%2Frelay.example.test%2Fdesktop-callback&"));
        assert!(email.ends_with("&code_challenge=chal&code_challenge_method=S256&state=st"));
        assert!(!email.contains("identity_provider"));

        assert_eq!(url(Some("SignInWithApple")), format!("{email}&identity_provider=SignInWithApple"));
        assert!(url(Some("A&b=c")).ends_with("&identity_provider=A%26b%3Dc"), "the value is encoded");
    }

    // Cancelling with no active login is a harmless no-op the UI can call
    // defensively without checking state first.
    #[tokio::test]
    async fn cancel_with_no_active_login_is_a_noop() {
        let _serial = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        assert!(!cancel_active_login());
    }

    // Regression test for a real bug caught in code review (Codex + reagent,
    // 2026-08-19, PR #2661): the original fix tracked "was this abort a user
    // Cancel?" in a single process-global flag. Flow A gets cancelled by the
    // user (flag set), then — before A's own `task.await` resumes and reads
    // the flag — flow B starts and is itself superseded by flow C. Nothing
    // guarantees which task's continuation the executor resumes first, so
    // whichever of A/B checks the flag first "steals" it: the two flows'
    // error messages ("cancelled" vs "superseded") can end up swapped. Fixed
    // by keying the cancellation record on a per-attempt generation id
    // instead of a single shared flag, so each flow can only ever observe
    // its OWN cancellation record — this test asserts that invariant
    // directly rather than trying to force a specific race outcome (which
    // isn't reliably controllable from a test).
    #[tokio::test(flavor = "multi_thread")]
    async fn cancelling_one_flow_never_leaks_into_a_concurrent_unrelated_flow() {
        let _serial = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let http = reqwest::Client::new();
        let run = |http: reqwest::Client| tokio::spawn(async move { run_pkce_login("http://127.0.0.1:1", "test-client", None, &http).await });

        // Flow A: the user-cancel path.
        let flow_a = run(http.clone());
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        assert!(cancel_active_login(), "expected flow A to be active and cancellable");

        // Flow B, then C superseding B — the "superseded" path, unrelated to
        // A's cancel. Started immediately after A's cancel so A's own
        // task.await may not have resumed yet when B/C run.
        let flow_b = run(http.clone());
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        let flow_c = run(http.clone());
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;

        let a = ended(flow_a).await;
        let b = ended(flow_b).await;
        assert!(a.as_ref().is_err_and(|e| e.contains("cancelled")), "flow A was user-cancelled, got: {a:?}");
        assert!(b.as_ref().is_err_and(|e| e.contains("superseded")), "flow B was superseded by C (never cancelled), got: {b:?}");

        // Cleanup: abort C's inner flow via the registry.
        if let Some((_, h)) = ACTIVE_LOGIN.lock().unwrap().take() {
            h.abort();
        }
        flow_c.abort();
    }

    // Regression test for reagent's P1 re-review (PR #2661, 2026-08-19):
    // ACTIVE_LOGIN was never cleared when a flow resolved naturally (`Ok`
    // or a real, non-cancelled `Err`), so a `muxbus.login.cancel` call any
    // time afterward found a stale entry pointing at a finished task's
    // (harmless, no-op) AbortHandle — reporting a misleading "cancelled"
    // success for a login that had already succeeded/failed on its own,
    // and leaking one u64 into CANCELLED_IDS forever (nothing on the
    // natural-completion path ever popped it). Fixed by having
    // cancel_active_login() check AbortHandle::is_finished() before
    // treating a take() as a real cancellation, plus having run_pkce_login
    // clean up its own id from CANCELLED_IDS on every resolution path, not
    // just the cancelled one.
    #[tokio::test(flavor = "multi_thread")]
    async fn cancelling_after_natural_completion_is_a_noop_and_does_not_leak() {
        let _serial = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let (flow, url) = start("https://auth.example.test", CodeReturn::Loopback).await;
        let (port, state) = port_and_state(&url);
        browse(port, &format!("/callback?error=access_denied&state={state}")).await;
        let result = ended(flow).await;
        assert!(
            result.as_ref().is_err_and(|e| e.contains("Cognito returned error: access_denied")),
            "expected the flow to fail on its own, got: {result:?}"
        );

        // The flow already resolved naturally — a cancel call now must be a
        // no-op, not a misleading "cancelled" success.
        assert!(!cancel_active_login(), "cancelling an already-resolved login must report nothing to cancel");
        assert!(CANCELLED_IDS.lock().unwrap().is_empty(), "a naturally-resolved flow must never leave a CANCELLED_IDS entry behind");
    }
}

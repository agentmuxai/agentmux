// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! PKCE Authorization Code flow for Cognito desktop login.
//!
//! Flow (cloud-relayed callback — no loopback listener; see
//! docs/specs/SPEC_MUXBUS_CLOUD_RELAYED_LOGIN_CALLBACK_2026_08_15.md):
//!   1. Generate code_verifier + code_challenge (S256).
//!   2. Register the flow's state with the muxbus login relay.
//!   3. Open browser to Cognito hosted UI; it redirects to the hosted
//!      /desktop-callback page, which posts {state, code} to the relay.
//!   4. Poll the relay for the code (single-read on the relay side).
//!   5. Exchange code for tokens via /oauth2/token (PKCE verifier never
//!      left this process).
//!   6. Decode email from id_token claims (no re-verification needed —
//!      we fetched the token directly from Cognito).

use base64::Engine as _;
use sha2::{Digest, Sha256};

use crate::backend::storage::muxbus::MuxBusCredentials;
use crate::util::open_browser;

pub const LOGIN_TIMEOUT_SECS: u64 = 300;

#[derive(Debug)]
pub struct PkceResult {
    pub credentials: MuxBusCredentials,
}

/// Base URL of the muxbus REST API hosting the login relay.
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

/// `identity_provider` (a Cognito provider name, already checked by the
/// caller) sends the browser straight to that provider; `None` opens
/// Cognito's own page.
pub async fn run_pkce_login(
    cognito_domain: &str,
    client_id: &str,
    identity_provider: Option<String>,
    http_client: &reqwest::Client,
) -> Result<PkceResult, String> {
    run_pkce_login_with(cognito_domain, client_id, identity_provider, http_client, UrlSink::OpenHere).await
}

/// [`run_pkce_login`], with the sign-in page address going where `sink` says.
pub async fn run_pkce_login_with(
    cognito_domain: &str,
    client_id: &str,
    identity_provider: Option<String>,
    http_client: &reqwest::Client,
    sink: UrlSink,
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
        let task = tokio::spawn(run_pkce_login_inner(
            cognito_domain.to_string(),
            client_id.to_string(),
            identity_provider,
            http_client.clone(),
            sink,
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

async fn run_pkce_login_inner(
    cognito_domain: String,
    client_id: String,
    identity_provider: Option<String>,
    http_client: reqwest::Client,
    sink: UrlSink,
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

    // 3. State (CSRF)
    let state = uuid::Uuid::new_v4().to_string();

    // 4. Register the flow with the cloud relay BEFORE opening the browser.
    //    The hosted /desktop-callback page (agentmux-cloud's login-relay page)
    //    posts {state, code} there; step 7 polls it back out. No loopback
    //    listener: the browser never touches 127.0.0.1, and concurrent
    //    instances can't collide — each flow polls its own state key.
    //    See docs/specs/SPEC_MUXBUS_CLOUD_RELAYED_LOGIN_CALLBACK_2026_08_15.md.
    let relay_base = relay_base_url();
    let redirect_uri = format!("{relay_base}/desktop-callback");
    let create_resp = http_client
        .post(format!("{relay_base}/api/login-relay"))
        .json(&serde_json::json!({ "state": state }))
        .send()
        .await
        .map_err(|e| format!("could not reach the login relay: {e}"))?;
    if !create_resp.status().is_success() {
        let status = create_resp.status();
        let body = create_resp.text().await.unwrap_or_default();
        return Err(format!("login relay refused the flow ({status}): {body}"));
    }

    // 5. Build auth URL
    let auth_url = authorize_url(
        &cognito_domain,
        &client_id,
        &redirect_uri,
        &code_challenge,
        &state,
        identity_provider.as_deref(),
    );

    // 6. Open the browser, or hand the address to the one who asked.
    deliver_url(sink, &auth_url);

    tracing::info!(
        cognito_domain = cognito_domain,
        relay = relay_base,
        "muxbus: PKCE login started, awaiting relayed browser callback"
    );

    // 7. Poll the relay until the code arrives (5-min overall timeout, matching
    //    the relay record's TTL). Transient relay/network errors are tolerated
    //    and re-polled; a 404 is fatal — the flow expired or was already
    //    consumed (single-read on the relay side).
    let code = tokio::time::timeout(
        std::time::Duration::from_secs(LOGIN_TIMEOUT_SECS),
        async {
            loop {
                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                let resp = match http_client
                    .get(format!("{relay_base}/api/login-relay/{state}"))
                    .send()
                    .await
                {
                    Ok(r) => r,
                    Err(_) => continue, // transient network problem — keep polling
                };
                if resp.status() == reqwest::StatusCode::NOT_FOUND {
                    return Err(
                        "login attempt expired or was completed elsewhere — please try again"
                            .to_string(),
                    );
                }
                if !resp.status().is_success() {
                    continue; // transient server error — keep polling
                }
                let body: serde_json::Value = match resp.json().await {
                    Ok(v) => v,
                    Err(_) => continue,
                };
                match body["status"].as_str() {
                    Some("ready") => match body["code"].as_str() {
                        Some(c) => return Ok(c.to_string()),
                        None => return Err("relay returned ready without a code".to_string()),
                    },
                    // Cognito denial forwarded by the hosted page — fail fast
                    // rather than polling out the rest of the 5 minutes.
                    Some("failed") => {
                        let err = body["error"].as_str().unwrap_or("unknown");
                        return Err(format!("Cognito returned error: {err}"));
                    }
                    // "pending" or anything unrecognized — keep polling until
                    // the overall timeout says otherwise.
                    _ => continue,
                }
            }
        },
    )
    .await
    .map_err(|_| "login timed out (5 min) — please try again".to_string())??;

    // 8. Exchange code for tokens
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
        return Err(format!("token exchange failed: {body}"));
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

    // 9. Extract email + sub from id_token payload (no re-verification needed)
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
pub(crate) fn token_sub(token: &str) -> String {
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

    /// Minimal fake login relay: 201 on POST /api/login-relay, an eternally
    /// "pending" JSON body on GET polls. Keeps real flows parked at the
    /// poll stage with zero external network dependency.
    async fn spawn_fake_relay() -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else { return };
                tokio::spawn(async move {
                    let mut buf = [0u8; 2048];
                    let Ok(n) = stream.read(&mut buf).await else { return };
                    let req = std::str::from_utf8(&buf[..n]).unwrap_or("");
                    let body = if req.starts_with("POST /api/login-relay") {
                        r#"{"status":"pending","ttl_seconds":300}"#
                    } else {
                        r#"{"status":"pending"}"#
                    };
                    let resp = format!(
                        "HTTP/1.1 {}\x20
Content-Type: application/json
Content-Length: {}
Connection: close

{}",
                        if req.starts_with("POST") { "201 Created" } else { "200 OK" },
                        body.len(),
                        body
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                });
            }
        });
        format!("http://{addr}")
    }

    /// Like `spawn_fake_relay`, but GET polls report `"failed"` immediately
    /// — lets a test drive a flow to a *natural* (non-cancelled) resolution
    /// quickly, instead of waiting out the real 5-minute timeout.
    async fn spawn_fake_failing_relay() -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else { return };
                tokio::spawn(async move {
                    let mut buf = [0u8; 2048];
                    let Ok(n) = stream.read(&mut buf).await else { return };
                    let req = std::str::from_utf8(&buf[..n]).unwrap_or("");
                    let body = if req.starts_with("POST /api/login-relay") {
                        r#"{"status":"pending","ttl_seconds":300}"#
                    } else {
                        r#"{"status":"failed","error":"access_denied"}"#
                    };
                    let resp = format!(
                        "HTTP/1.1 {}
Content-Type: application/json
Content-Length: {}
Connection: close

{}",
                        if req.starts_with("POST") { "201 Created" } else { "200 OK" },
                        body.len(),
                        body
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                });
            }
        });
        format!("http://{addr}")
    }

    // ACTIVE_LOGIN / CANCELLED_IDS are process-global statics — by
    // design, only one login flow may exist per process. Cargo runs tests
    // in this file on parallel threads of the same process by default, so
    // any two tests that drive a real flow through those statics race each
    // other unless serialized here.
    use super::TEST_SERIAL;

    // The superseded-login guarantee: starting flow B while flow A is pending
    // must abort A rather than leaving two flows both polling (and both able
    // to open browser tabs). Uses the real run_pkce_login entry so the
    // abort-registry path itself is exercised; the fake relay keeps both
    // flows parked at the poll stage.
    #[tokio::test(flavor = "multi_thread")]
    async fn second_login_supersedes_first() {
        let _serial = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let relay = spawn_fake_relay().await;
        std::env::set_var("AGENTMUX_MUXBUS_REST_URL", &relay);

        let http = reqwest::Client::new();
        let flow_a = tokio::spawn({
            let http = http.clone();
            async move { run_pkce_login("http://127.0.0.1:1", "test-client", None, &http).await }
        });
        // Give A time to register + start polling before B supersedes it.
        tokio::time::sleep(std::time::Duration::from_millis(400)).await;

        let flow_b = tokio::spawn({
            let http = http.clone();
            async move { run_pkce_login("http://127.0.0.1:1", "test-client", None, &http).await }
        });
        tokio::time::sleep(std::time::Duration::from_millis(400)).await;

        let a = tokio::time::timeout(std::time::Duration::from_secs(2), flow_a)
            .await
            .expect("flow A should resolve promptly after being superseded")
            .expect("flow A task must not panic");
        assert!(
            a.as_ref().is_err_and(|e| e.contains("superseded")),
            "flow A should report being superseded, got: {a:?}"
        );
        assert!(!flow_b.is_finished(), "flow B should still be polling the relay");

        // Cleanup: abort B's inner flow via the registry.
        if let Some((_, h)) = ACTIVE_LOGIN.lock().unwrap().take() {
            h.abort();
        }
        flow_b.abort();
        std::env::remove_var("AGENTMUX_MUXBUS_REST_URL");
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
        let relay = spawn_fake_relay().await;
        std::env::set_var("AGENTMUX_MUXBUS_REST_URL", &relay);

        let http = reqwest::Client::new();
        let flow = tokio::spawn({
            let http = http.clone();
            async move { run_pkce_login("http://127.0.0.1:1", "test-client", None, &http).await }
        });
        // Give the flow time to register + start polling before cancelling.
        tokio::time::sleep(std::time::Duration::from_millis(400)).await;

        assert!(cancel_active_login(), "expected an active login to cancel");

        let result = tokio::time::timeout(std::time::Duration::from_secs(2), flow)
            .await
            .expect("cancel should resolve the flow promptly, not after the 5-min timeout")
            .expect("flow task must not panic");
        assert!(
            result.as_ref().is_err_and(|e| e.contains("cancelled")),
            "expected a cancellation error, got: {result:?}"
        );

        std::env::remove_var("AGENTMUX_MUXBUS_REST_URL");
    }

    // A Headless server has no screen to open the sign-in page on: the address goes back to whoever asked, the flow keeps waiting
    // for the person to finish in their own browser, and a cancel ends it as it ends any other.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_sign_in_page_address_is_handed_back_instead_of_opened() {
        let _serial = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let relay = spawn_fake_relay().await;
        std::env::set_var("AGENTMUX_MUXBUS_REST_URL", &relay);

        let http = reqwest::Client::new();
        let (hand, address) = tokio::sync::oneshot::channel();
        let flow = tokio::spawn({
            let http = http.clone();
            async move { run_pkce_login_with("https://auth.example.test", "test-client", None, &http, UrlSink::Hand(hand)).await }
        });
        let url = tokio::time::timeout(std::time::Duration::from_secs(2), address)
            .await
            .expect("the address should come back as soon as the flow is registered")
            .expect("the flow sends its address");
        assert!(url.starts_with("https://auth.example.test/oauth2/authorize?response_type=code&client_id=test-client&"), "{url}");
        assert!(url.contains("code_challenge_method=S256") && url.contains("&state="), "{url}");
        assert!(!flow.is_finished(), "the flow keeps waiting for the person");

        assert!(cancel_active_login());
        let result = tokio::time::timeout(std::time::Duration::from_secs(2), flow).await.expect("cancel ends it promptly").expect("no panic");
        assert!(result.is_err_and(|e| e.contains("cancelled")));
        std::env::remove_var("AGENTMUX_MUXBUS_REST_URL");
    }

    // A flow that fails before it has an address (the relay refused it) drops the sender: the one who asked sees that, not a hang.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_flow_that_cannot_start_hands_back_no_address() {
        let _serial = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        std::env::set_var("AGENTMUX_MUXBUS_REST_URL", "http://127.0.0.1:1");
        let (hand, address) = tokio::sync::oneshot::channel();
        let http = reqwest::Client::new();
        let result = run_pkce_login_with("https://auth.example.test", "test-client", None, &http, UrlSink::Hand(hand)).await;
        assert!(result.is_err_and(|e| e.contains("could not reach the login relay")));
        assert!(address.await.is_err(), "no address was sent");
        std::env::remove_var("AGENTMUX_MUXBUS_REST_URL");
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
        let relay = spawn_fake_relay().await;
        std::env::set_var("AGENTMUX_MUXBUS_REST_URL", &relay);
        let http = reqwest::Client::new();

        // Flow A: the user-cancel path.
        let flow_a = tokio::spawn({
            let http = http.clone();
            async move { run_pkce_login("http://127.0.0.1:1", "test-client", None, &http).await }
        });
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        assert!(cancel_active_login(), "expected flow A to be active and cancellable");

        // Flow B, then C superseding B — the "superseded" path, unrelated to
        // A's cancel. Started immediately after A's cancel so A's own
        // task.await may not have resumed yet when B/C run.
        let flow_b = tokio::spawn({
            let http = http.clone();
            async move { run_pkce_login("http://127.0.0.1:1", "test-client", None, &http).await }
        });
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        let flow_c = tokio::spawn({
            let http = http.clone();
            async move { run_pkce_login("http://127.0.0.1:1", "test-client", None, &http).await }
        });
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;

        let a = tokio::time::timeout(std::time::Duration::from_secs(2), flow_a)
            .await
            .expect("flow A should resolve promptly")
            .expect("flow A task must not panic");
        let b = tokio::time::timeout(std::time::Duration::from_secs(2), flow_b)
            .await
            .expect("flow B should resolve promptly after being superseded by C")
            .expect("flow B task must not panic");

        assert!(
            a.as_ref().is_err_and(|e| e.contains("cancelled")),
            "flow A was user-cancelled, got: {a:?}"
        );
        assert!(
            b.as_ref().is_err_and(|e| e.contains("superseded")),
            "flow B was superseded by C (never cancelled), got: {b:?}"
        );

        // Cleanup: abort C's inner flow via the registry.
        if let Some((_, h)) = ACTIVE_LOGIN.lock().unwrap().take() {
            h.abort();
        }
        flow_c.abort();
        std::env::remove_var("AGENTMUX_MUXBUS_REST_URL");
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
        let relay = spawn_fake_failing_relay().await;
        std::env::set_var("AGENTMUX_MUXBUS_REST_URL", &relay);

        let http = reqwest::Client::new();
        let result = run_pkce_login("http://127.0.0.1:1", "test-client", None, &http).await;
        assert!(
            result.as_ref().is_err_and(|e| e.contains("Cognito returned error")),
            "expected the flow to fail on its own via the relay's failed status, got: {result:?}"
        );

        // The flow already resolved naturally — a cancel call now must be a
        // no-op, not a misleading "cancelled" success.
        assert!(
            !cancel_active_login(),
            "cancelling an already-resolved login must report nothing to cancel"
        );
        assert!(
            CANCELLED_IDS.lock().unwrap().is_empty(),
            "a naturally-resolved flow must never leave a CANCELLED_IDS entry behind"
        );

        std::env::remove_var("AGENTMUX_MUXBUS_REST_URL");
    }
}

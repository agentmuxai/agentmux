// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The look-alike of Google's metadata server one agent is pointed at (`GCE_METADATA_HOST`): it answers the few
//! requests Google's credential libraries make, with the account's project, its email and a one-hour access token
//! AgentMux minted from the key. The agent holds the token and never the key. The same port answers the POST a credentials file made for the launch names as its token address (a random path; the file holds a throwaway key, see `mod.rs`).
//!
//! It listens on a loopback port of its own, and answers only what a metadata server does: a request must carry
//! `Metadata-Flavor: Google`, name the loopback address as its host, and not come through a proxy (the checks
//! Google's own server makes, so a web page or a forwarded request cannot read a token).

use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::Router;
use zeroize::Zeroizing;

use super::account::{ServiceAccount, SCOPE};

/// A token is minted again when less than this is left of it.
const REFRESH_BEFORE_SECONDS: u64 = 300;

/// What a minted token is.
struct Cached {
    token: Zeroizing<String>,
    /// Seconds since 1970 when it stops working.
    until: u64,
}

/// The account, and the tokens minted from it.
pub struct Minter {
    account: ServiceAccount,
    token_uri: String,
    http: reqwest::Client,
    cached: tokio::sync::Mutex<Option<Cached>>,
    stopped: AtomicBool,
    /// Random, in the address of the token endpoint the agent's credentials file names: another process on this computer that
    /// does not hold the file does not know where to ask.
    nonce: String,
}

fn now() -> u64 {
    agentmux_common::time::now_secs_u64()
}

impl Minter {
    /// A minter for `account`, exchanging its assertions at `token_uri`.
    pub fn new(account: ServiceAccount, token_uri: &str) -> Arc<Self> {
        let http = crate::http_client::client_with(|b| b.timeout(Duration::from_secs(20)));
        let mut random = [0u8; 16];
        // A failed generator leaves zeros, a path anyone could guess: no token is served on it (`handle_request`).
        let nonce: String = ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut random).map(|_| random.iter().map(|b| format!("{b:02x}")).collect()).unwrap_or_default();
        Arc::new(Self { account, token_uri: token_uri.to_string(), http, cached: tokio::sync::Mutex::new(None), stopped: AtomicBool::new(false), nonce })
    }

    pub fn account(&self) -> &ServiceAccount {
        &self.account
    }

    /// Ends the serving: no token is given after this, to a connection that is still open.
    fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
        if let Ok(mut cached) = self.cached.try_lock() {
            *cached = None;
        }
    }

    /// An access token and the seconds it has left: the one minted last when it still has time, else a new one.
    async fn token(&self) -> Result<(Zeroizing<String>, u64), String> {
        let mut cached = self.cached.lock().await;
        let at = now();
        if let Some(c) = cached.as_ref().filter(|c| c.until > at + REFRESH_BEFORE_SECONDS) {
            return Ok((c.token.clone(), c.until - at));
        }
        let (token, lives) = self.exchange(at).await?;
        *cached = Some(Cached { token: token.clone(), until: at + lives });
        Ok((token, lives))
    }

    /// Google's answer to a new assertion. The assertion and the token are never logged; a failure says only how far it got.
    async fn exchange(&self, at: u64) -> Result<(Zeroizing<String>, u64), String> {
        let assertion = Zeroizing::new(self.account.assertion(at)?);
        let form = [("grant_type", "urn:ietf:params:oauth:grant-type:jwt-bearer"), ("assertion", assertion.as_str())];
        let reply = self.http.post(&self.token_uri).form(&form).send().await.map_err(|_| "the token service could not be reached".to_string())?;
        let status = reply.status();
        let body: serde_json::Value = reply.json().await.map_err(|_| format!("the token service answered {status} with something that is not a token"))?;
        if !status.is_success() {
            return Err(format!("the token service refused the key ({status}: {})", body.get("error").and_then(|e| e.as_str()).unwrap_or("no reason given")));
        }
        let token = body.get("access_token").and_then(|t| t.as_str()).filter(|t| !t.is_empty()).ok_or("the token service gave no token")?;
        let lives = body.get("expires_in").and_then(|e| e.as_u64()).unwrap_or(3600);
        crate::backend::transcript::withhold::register(token);
        Ok((Zeroizing::new(token.to_string()), lives))
    }
}

/// A running look-alike. Dropping it ends it, and removes the files made for it.
pub struct Running {
    minter: Arc<Minter>,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    pub addr: SocketAddr,
    files: Vec<std::path::PathBuf>,
}

impl std::fmt::Debug for Running {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Running").field("addr", &self.addr).finish_non_exhaustive()
    }
}

impl Running {
    /// The address a credentials file names as its token address: where a service account's assertion is exchanged for a token.
    pub fn token_uri(&self) -> String {
        format!("http://{}/{}/token", self.addr, self.minter.nonce)
    }

    pub fn account(&self) -> &ServiceAccount {
        self.minter.account()
    }

    /// Removes `file` when this ends.
    pub fn remove_on_drop(&mut self, file: std::path::PathBuf) {
        self.files.push(file);
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.minter.stop();
        if let Some(tx) = self.stop.take() {
            let _ = tx.send(());
        }
        for file in &self.files {
            let _ = std::fs::remove_file(file);
        }
    }
}

/// Starts serving `minter` on a loopback port of its own, on the running tokio runtime.
pub fn start(minter: Arc<Minter>) -> Result<Running, String> {
    let handle = tokio::runtime::Handle::try_current().map_err(|_| "no runtime to serve on".to_string())?;
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).map_err(|e| format!("no loopback port to serve on ({e})"))?;
    listener.set_nonblocking(true).map_err(|e| format!("no loopback port to serve on ({e})"))?;
    let addr = listener.local_addr().map_err(|e| format!("no loopback port to serve on ({e})"))?;
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let app = Router::new().fallback(handle_request).with_state(minter.clone());
    handle.spawn(async move {
        let Ok(listener) = tokio::net::TcpListener::from_std(listener) else { return };
        let serve = axum::serve(listener, app).with_graceful_shutdown(async move {
            let _ = stopped.await;
        });
        if let Err(e) = serve.await {
            tracing::debug!(error = %e, "the Vertex token endpoint ended");
        }
    });
    Ok(Running { minter, stop: Some(stop), addr, files: Vec::new() })
}

type Reply = (StatusCode, [(header::HeaderName, HeaderValue); 3], String);

fn reply(status: StatusCode, content_type: &'static str, body: impl Into<String>) -> Response {
    let headers = [
        (header::HeaderName::from_static("metadata-flavor"), HeaderValue::from_static("Google")),
        (header::CONTENT_TYPE, HeaderValue::from_static(content_type)),
        (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
    ];
    let r: Reply = (status, headers, body.into());
    r.into_response()
}

fn text(status: StatusCode, body: &str) -> Response {
    reply(status, "text/plain", body)
}

/// Whether a request is the kind a metadata server answers (the flavor header, the loopback host, no proxy).
fn is_metadata_request(headers: &HeaderMap) -> bool {
    let flavor = headers.get("metadata-flavor").and_then(|v| v.to_str().ok()) == Some("Google");
    let local = headers.get(header::HOST).and_then(|v| v.to_str().ok()).is_some_and(|h| h.starts_with("127.0.0.1:") || h == "127.0.0.1");
    flavor && local && !headers.contains_key("x-forwarded-for")
}

async fn handle_request(axum::extract::State(minter): axum::extract::State<Arc<Minter>>, method: Method, uri: Uri, headers: HeaderMap) -> Response {
    let path = uri.path().trim_end_matches('/');
    // Google's token endpoint, as the agent's credentials file names it: a service account's assertion (not read: the key that
    // signed it is a throwaway) is answered with a token. Its address holds the random part and nothing else asks for it.
    if method == Method::POST && !minter.nonce.is_empty() && path == format!("/{}/token", minter.nonce) {
        let local = headers.get(header::HOST).and_then(|v| v.to_str().ok()).is_some_and(|h| h.starts_with("127.0.0.1:"));
        return if local && !minter.stopped.load(Ordering::SeqCst) { token_reply(&minter).await } else { text(StatusCode::FORBIDDEN, "") };
    }
    if !matches!(method, Method::GET | Method::HEAD) {
        return text(StatusCode::METHOD_NOT_ALLOWED, "");
    }
    // The ping a library makes to see whether it is on Google Cloud.
    if path.is_empty() {
        return text(StatusCode::OK, "ok");
    }
    let Some(rest) = path.strip_prefix("/computeMetadata/v1/") else { return text(StatusCode::NOT_FOUND, "") };
    if !is_metadata_request(&headers) || minter.stopped.load(Ordering::SeqCst) {
        return text(StatusCode::FORBIDDEN, "");
    }
    answer(&minter, rest).await
}

/// The answer for `rest`, the path after `/computeMetadata/v1/`.
async fn answer(minter: &Minter, rest: &str) -> Response {
    let account = minter.account();
    match rest {
        "project/project-id" => text(StatusCode::OK, &account.project_id),
        "instance/service-accounts" => text(StatusCode::OK, &format!("default/\n{}/\n", account.client_email)),
        _ => match service_account_path(rest, &account.client_email) {
            Some("") => reply(
                StatusCode::OK,
                "application/json",
                serde_json::json!({ "aliases": ["default"], "email": account.client_email, "scopes": [SCOPE] }).to_string(),
            ),
            Some("email") => text(StatusCode::OK, &account.client_email),
            Some("scopes") => text(StatusCode::OK, &format!("{SCOPE}\n")),
            // The scopes a client asks for are ignored: the token is for the one scope, and what it may do is the account's role.
            Some("token") => token_reply(minter).await,
            _ => text(StatusCode::NOT_FOUND, ""),
        },
    }
}

/// What follows the account in `instance/service-accounts/<default or its email>/...`, `None` for any other path.
fn service_account_path<'a>(rest: &'a str, email: &str) -> Option<&'a str> {
    let after = rest.strip_prefix("instance/service-accounts/")?;
    let (who, tail) = after.split_once('/').unwrap_or((after, ""));
    (who == "default" || who == email).then_some(tail)
}

async fn token_reply(minter: &Minter) -> Response {
    match minter.token().await {
        Ok((token, lives)) => reply(StatusCode::OK, "application/json", serde_json::json!({ "access_token": token.as_str(), "expires_in": lives, "token_type": "Bearer" }).to_string()),
        Err(why) => {
            tracing::warn!(error = %why, "the Vertex token endpoint could not mint a token");
            text(StatusCode::SERVICE_UNAVAILABLE, "AgentMux could not get a token for this agent's Vertex service account")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::account::tests::key_file;
    use super::*;
    use std::sync::atomic::AtomicUsize;

    /// A stand-in for Google's token service: counts the exchanges and hands out `tok-<n>`.
    async fn fake_google(refuse: bool) -> (String, Arc<AtomicUsize>) {
        let seen = Arc::new(AtomicUsize::new(0));
        let counter = seen.clone();
        let app = Router::new().fallback(move |body: String| {
            let counter = counter.clone();
            async move {
                assert!(body.contains("grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Ajwt-bearer") && body.contains("assertion="), "{body}");
                if refuse {
                    return (StatusCode::BAD_REQUEST, "{\"error\":\"invalid_grant\"}".to_string());
                }
                let n = counter.fetch_add(1, Ordering::SeqCst) + 1;
                (StatusCode::OK, format!("{{\"access_token\":\"tok-{n}\",\"expires_in\":3599,\"token_type\":\"Bearer\"}}"))
            }
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/token", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (url, seen)
    }

    async fn serving(refuse: bool) -> (Running, Arc<AtomicUsize>) {
        let (url, seen) = fake_google(refuse).await;
        let account = ServiceAccount::parse(&key_file("service_account", "proj-1")).unwrap();
        (start(Minter::new(account, &url)).unwrap(), seen)
    }

    async fn get(run: &Running, path: &str) -> (u16, String) {
        let r = reqwest::Client::new().get(format!("http://{}{path}", run.addr)).header("Metadata-Flavor", "Google").send().await.unwrap();
        (r.status().as_u16(), r.text().await.unwrap())
    }

    const TOKEN: &str = "/computeMetadata/v1/instance/service-accounts/default/token";

    #[tokio::test]
    async fn it_serves_the_project_the_email_and_a_token_whatever_scopes_are_asked() {
        let (run, seen) = serving(false).await;
        assert_eq!(get(&run, "/computeMetadata/v1/project/project-id").await, (200, "proj-1".to_string()));
        let email = "agy-vertex@proj-1.iam.gserviceaccount.com";
        assert_eq!(get(&run, "/computeMetadata/v1/instance/service-accounts/default/email").await.1, email);
        assert_eq!(get(&run, &format!("/computeMetadata/v1/instance/service-accounts/{email}/email")).await.1, email);
        let (status, body) = get(&run, &format!("{TOKEN}?scopes=https://www.googleapis.com/auth/userinfo.email,openid")).await;
        assert_eq!(status, 200);
        let token: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!((token["access_token"].as_str(), token["token_type"].as_str()), (Some("tok-1"), Some("Bearer")));
        assert!(token["expires_in"].as_u64().unwrap() > 3000);
        assert_eq!(seen.load(Ordering::SeqCst), 1);
        let (_, scopes) = get(&run, "/computeMetadata/v1/instance/service-accounts/default/scopes").await;
        assert_eq!(scopes.trim(), SCOPE);
    }

    #[tokio::test]
    async fn the_token_address_in_the_credentials_file_answers_a_post_and_nothing_else_does() {
        let (run, seen) = serving(false).await;
        let uri = run.token_uri();
        let post = reqwest::Client::new().post(&uri).form(&[("grant_type", "urn:ietf:params:oauth:grant-type:jwt-bearer"), ("assertion", "signed-by-a-throwaway")]).send().await.unwrap();
        assert_eq!(post.status().as_u16(), 200);
        let body: serde_json::Value = post.json().await.unwrap();
        assert_eq!((body["access_token"].as_str(), body["token_type"].as_str()), (Some("tok-1"), Some("Bearer")));
        assert_eq!(seen.load(Ordering::SeqCst), 1);
        // Another address, a GET on this one, and a stopped server get no token.
        let other = format!("http://{}/not-the-nonce/token", run.addr);
        assert_eq!(reqwest::Client::new().post(&other).send().await.unwrap().status().as_u16(), 405);
        assert_eq!(reqwest::Client::new().get(&uri).send().await.unwrap().status().as_u16(), 404);
        let (minter, addr) = (run.minter.clone(), run.addr);
        drop(run);
        assert!(minter.stopped.load(Ordering::SeqCst));
        let after = reqwest::Client::new().post(format!("http://{addr}{}", uri.trim_start_matches(&format!("http://{addr}")))).send().await;
        assert!(after.map(|r| r.status().as_u16() != 200).unwrap_or(true));
    }

    #[tokio::test]
    async fn a_token_is_reused_until_it_is_near_its_end() {
        let (run, seen) = serving(false).await;
        for _ in 0..3 {
            assert_eq!(get(&run, TOKEN).await.0, 200);
        }
        assert_eq!(seen.load(Ordering::SeqCst), 1, "one exchange served three requests");
        // Near its end it is minted again.
        *run.minter.cached.lock().await = Some(Cached { token: Zeroizing::new("old".to_string()), until: now() + 10 });
        assert!(get(&run, TOKEN).await.1.contains("tok-2"));
        assert_eq!(seen.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn a_request_that_is_not_a_metadata_request_gets_no_token() {
        let (run, _) = serving(false).await;
        let url = format!("http://{}{TOKEN}", run.addr);
        let plain = reqwest::Client::new().get(&url).send().await.unwrap();
        assert_eq!(plain.status().as_u16(), 403, "no flavor header");
        let proxied = reqwest::Client::new().get(&url).header("Metadata-Flavor", "Google").header("X-Forwarded-For", "10.0.0.1").send().await.unwrap();
        assert_eq!(proxied.status().as_u16(), 403, "through a proxy");
        let rebound = reqwest::Client::new().get(&url).header("Metadata-Flavor", "Google").header("Host", "evil.example").send().await.unwrap();
        assert_eq!(rebound.status().as_u16(), 403, "another host name");
        let post = reqwest::Client::new().post(&url).header("Metadata-Flavor", "Google").send().await.unwrap();
        assert_eq!(post.status().as_u16(), 405);
        assert_eq!(get(&run, "/computeMetadata/v1/instance/hostname").await.0, 404, "only what the libraries ask is answered");
    }

    #[tokio::test]
    async fn a_refused_key_answers_without_the_reason_google_gave_and_without_the_key() {
        let (run, _) = serving(true).await;
        let (status, body) = get(&run, TOKEN).await;
        assert_eq!(status, 503);
        assert!(!body.contains("invalid_grant") && !body.contains("BEGIN"), "{body}");
    }

    #[tokio::test]
    async fn once_stopped_it_gives_no_token() {
        let (run, _) = serving(false).await;
        let minter = run.minter.clone();
        let addr = run.addr;
        assert_eq!(get(&run, TOKEN).await.0, 200);
        drop(run);
        assert!(minter.stopped.load(Ordering::SeqCst));
        // A connection that is still open, or a new one, is told no.
        let again = reqwest::Client::new().get(format!("http://{addr}{TOKEN}")).header("Metadata-Flavor", "Google").send().await;
        assert!(again.map(|r| r.status().as_u16() != 200).unwrap_or(true));
    }
}

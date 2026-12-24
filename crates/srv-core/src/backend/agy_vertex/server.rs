// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The token endpoint one agent is pointed at: the token address of the credentials file made for its launch (`mod.rs`). A
//! Google library that signs in with that file posts its assertion there, and gets a one-hour access token AgentMux minted from
//! the account's key. The agent holds the token and never the key.
//!
//! It listens on a loopback port of its own, and answers one thing: a POST to a path that holds a random part only the
//! credentials file names. Any other request (a GET, a metadata-server path, the wrong random part, another host name) gets
//! nothing, so another process on the computer, or another agent, that has found the port but not the file gets no token.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::Router;
use zeroize::Zeroizing;

use super::account::ServiceAccount;

/// A token is minted again when less than this is left of it.
const REFRESH_BEFORE_SECONDS: u64 = 300;

/// What happened at Google when a token was asked for, for the Vault's record of the key's use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exchange {
    /// Google gave a token.
    Minted,
    /// The key could not be exchanged: Google refused it, or could not be reached.
    Refused,
    /// The Vault no longer lets the agent use the key: nothing was asked of Google, and nothing more will be.
    Revoked,
}

/// Told of every exchange with Google, and of nothing else: never of a token, an assertion or a key.
pub type Audit = Arc<dyn Fn(Exchange) + Send + Sync>;

/// What the Vault says to the gate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Grant {
    /// The agent may still use the key.
    Allowed,
    /// The Vault says no, and says why: the endpoint stops for good.
    Denied(String),
    /// The Vault could not be read right now (a busy or locked database): nothing is known, so no token is given for this request,
    /// and the next request asks again.
    CouldNotCheck(String),
}

/// Asked before every token, cached or not, and again once Google has answered: whether the Vault still lets this agent use the key.
/// Closing the Vault to the agent, archiving or deleting the entry, or tagging it for the person only all end the minting here, at
/// once; a token already given lives out its hour.
pub type Gate = Arc<dyn Fn() -> Grant + Send + Sync>;

/// Why no token was given.
enum Refusal {
    /// The Vault no longer lets the agent use the key, or the endpoint has stopped.
    Revoked,
    /// The exchange with Google failed.
    Failed(String),
}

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
    audit: Audit,
    gate: Gate,
    /// Who the transcript withholder holds a token for: the agent's name and this launch, so a restart loop of one block does not
    /// push a live token of an earlier launch out of the owner's bounded set.
    owner: String,
}

fn now() -> u64 {
    agentmux_common::time::now_secs_u64()
}

impl Minter {
    /// A minter for `account`, exchanging its assertions at `token_uri`. `audit` hears of each exchange; `owner` names the
    /// agent for the transcript withholder, which holds each token until it expires (under a name of this launch alone).
    pub fn new(account: ServiceAccount, token_uri: &str, audit: Audit, gate: Gate, owner: &str) -> Arc<Self> {
        let http = crate::http_client::client_with(|b| b.timeout(Duration::from_secs(20)));
        let mut random = [0u8; 16];
        // A failed generator leaves no path: no token is served (`handle_request`).
        let nonce: String = ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut random).map(|_| random.iter().map(|b| format!("{b:02x}")).collect()).unwrap_or_default();
        Arc::new(Self {
            account,
            token_uri: token_uri.to_string(),
            http,
            cached: tokio::sync::Mutex::new(None),
            stopped: AtomicBool::new(false),
            nonce,
            audit,
            gate,
            owner: format!("{owner}#{}", LAUNCHES.fetch_add(1, Ordering::SeqCst)),
        })
    }

    pub fn account(&self) -> &ServiceAccount {
        &self.account
    }

    fn is_stopped(&self) -> bool {
        self.stopped.load(Ordering::SeqCst)
    }

    /// Ends the serving: no token is given after this, to a connection that is still open or a request that is waiting on Google.
    fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
        if let Ok(mut cached) = self.cached.try_lock() {
            *cached = None;
        }
    }

    /// An access token and the seconds it has left: the one minted last when it still has time, else a new one. Nothing once
    /// the endpoint has stopped, however long the exchange took.
    async fn token(&self) -> Result<(Zeroizing<String>, u64), Refusal> {
        let mut cached = self.cached.lock().await;
        if self.is_stopped() {
            return Err(Refusal::Revoked);
        }
        // The grant is asked again at every request: a revoked agent gets nothing more, from the cache either.
        self.check_grant(&mut cached)?;
        let at = now();
        if let Some(c) = cached.as_ref().filter(|c| c.until > at + REFRESH_BEFORE_SECONDS) {
            return Ok((c.token.clone(), c.until - at));
        }
        let minted = self.exchange(at).await;
        (self.audit)(if minted.is_ok() { Exchange::Minted } else { Exchange::Refused });
        let (token, lives) = minted.map_err(Refusal::Failed)?;
        if self.is_stopped() {
            return Err(Refusal::Revoked);
        }
        // Google took its time: the grant may have ended while it answered, and then the new token is neither kept nor given.
        self.check_grant(&mut cached)?;
        *cached = Some(Cached { token: token.clone(), until: at + lives });
        Ok((token, lives))
    }

    /// Asks the Vault whether the agent may still use the key. A refusal ends the endpoint for good and drops what it holds; a
    /// Vault that could not be read refuses only this request, and the endpoint keeps serving.
    fn check_grant(&self, cached: &mut Option<Cached>) -> Result<(), Refusal> {
        match (self.gate)() {
            Grant::Allowed => Ok(()),
            Grant::Denied(why) => {
                tracing::info!(reason = %why, "the Vertex token endpoint stopped: the Vault no longer lets the agent use the key");
                self.stopped.store(true, Ordering::SeqCst);
                *cached = None;
                (self.audit)(Exchange::Revoked);
                Err(Refusal::Revoked)
            }
            Grant::CouldNotCheck(why) => {
                tracing::warn!(reason = %why, "the Vertex token endpoint could not ask the Vault; this request is refused and the next one asks again");
                Err(Refusal::Failed("the Vault could not be read".to_string()))
            }
        }
    }

    /// Google's answer to a new assertion. The assertion and the token are never logged; a failure says only how far it got.
    async fn exchange(&self, at: u64) -> Result<(Zeroizing<String>, u64), String> {
        let assertion = Zeroizing::new(self.account.assertion(at)?);
        let form = [("grant_type", "urn:ietf:params:oauth:grant-type:jwt-bearer"), ("assertion", assertion.as_str())];
        let reply = self.http.post(&self.token_uri).form(&form).send().await.map_err(|_| "the token service could not be reached".to_string())?;
        let status = reply.status();
        let mut body: serde_json::Value = reply.json().await.map_err(|_| format!("the token service answered {status} with something that is not a token"))?;
        if !status.is_success() {
            return Err(format!("the token service refused the key ({status}: {})", body.get("error").and_then(|e| e.as_str()).unwrap_or("no reason given")));
        }
        let lives = body.get("expires_in").and_then(|e| e.as_u64()).unwrap_or(3600);
        // Moved out of the parsed answer, so the only copy left to clear is the one returned.
        let token = match body.get_mut("access_token").map(serde_json::Value::take) {
            Some(serde_json::Value::String(t)) if !t.is_empty() => Zeroizing::new(t),
            _ => return Err("the token service gave no token".to_string()),
        };
        // Withheld from the first moment it exists, until it stops working: the set holds the hour's tokens and no more.
        crate::backend::transcript::withhold::hold_until(&self.owner, token.as_str(), agentmux_common::time::now_ms() + (lives as i64 + 60) * 1000);
        Ok((token, lives))
    }
}

/// A running endpoint. Dropping it ends it, and removes the files made for it.
pub struct Running {
    minter: Arc<Minter>,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    pub addr: SocketAddr,
    /// Which launch this is, among all of this process's: the exit of an earlier harness ends only its own.
    id: u64,
    folders: Vec<std::path::PathBuf>,
    /// The project this launch's spend is billed to, when the launch's environment overrode the service
    /// account's own (`GOOGLE_CLOUD_QUOTA_PROJECT`, else `GOOGLE_CLOUD_PROJECT`): spend is counted there,
    /// where Google bills it, not under the account's project. Set at launch, once the env is pointed.
    billing_project: Option<String>,
}

/// The launches this process has made.
static LAUNCHES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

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

    pub fn id(&self) -> u64 {
        self.id
    }

    /// Removes `folder`, and what is in it, when this ends.
    pub fn remove_on_drop(&mut self, folder: std::path::PathBuf) {
        self.folders.push(folder);
    }

    /// The project this launch's spend is billed to: the override the launch's environment carried, or
    /// the service account's own project when it carried none.
    pub fn billing_project(&self) -> &str {
        self.billing_project.as_deref().filter(|p| !p.is_empty()).unwrap_or(&self.minter.account().project_id)
    }

    /// Sets the project this launch's spend is billed to (see [`Running::billing_project`]).
    pub fn set_billing_project(&mut self, project: String) {
        self.billing_project = Some(project);
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.minter.stop();
        if let Some(tx) = self.stop.take() {
            let _ = tx.send(());
        }
        for folder in &self.folders {
            let _ = std::fs::remove_dir_all(folder);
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
    Ok(Running { minter, stop: Some(stop), addr, id: LAUNCHES.fetch_add(1, Ordering::SeqCst), folders: Vec::new(), billing_project: None })
}

fn reply(status: StatusCode, content_type: &'static str, body: impl Into<String>) -> Response {
    let headers = [(header::CONTENT_TYPE, HeaderValue::from_static(content_type)), (header::CACHE_CONTROL, HeaderValue::from_static("no-store"))];
    (status, headers, body.into()).into_response()
}

fn nothing(status: StatusCode) -> Response {
    reply(status, "text/plain", "")
}

/// Whether the request names the loopback address as its host (a page reaching this port by another name does not).
fn is_loopback_host(headers: &HeaderMap) -> bool {
    headers.get(header::HOST).and_then(|v| v.to_str().ok()).is_some_and(|h| h.starts_with("127.0.0.1:"))
}

/// The one request answered: a POST to `/<random>/token`. Everything else is a plain 404, so the port says nothing about what is
/// behind it.
async fn handle_request(axum::extract::State(minter): axum::extract::State<Arc<Minter>>, method: Method, uri: Uri, headers: HeaderMap) -> Response {
    let asked = uri.path().trim_end_matches('/') == format!("/{}/token", minter.nonce);
    if method != Method::POST || minter.nonce.is_empty() || !asked {
        return nothing(StatusCode::NOT_FOUND);
    }
    if !is_loopback_host(&headers) || minter.is_stopped() {
        return nothing(StatusCode::FORBIDDEN);
    }
    match minter.token().await {
        Ok((token, lives)) => reply(StatusCode::OK, "application/json", serde_json::json!({ "access_token": token.as_str(), "expires_in": lives, "token_type": "Bearer" }).to_string()),
        Err(Refusal::Revoked) => nothing(StatusCode::FORBIDDEN),
        Err(Refusal::Failed(why)) => {
            tracing::warn!(error = %why, "the Vertex token endpoint could not mint a token");
            reply(StatusCode::SERVICE_UNAVAILABLE, "text/plain", "AgentMux could not get a token for this agent's Vertex service account")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::account::tests::key_file;
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize};
    use std::sync::Mutex;

    /// A stand-in for Google's token service: counts the exchanges, hands out `tok-<n>` after `delay`, or refuses.
    async fn fake_google(refuse: bool, delay: Duration) -> (String, Arc<AtomicUsize>) {
        let seen = Arc::new(AtomicUsize::new(0));
        let counter = seen.clone();
        let app = Router::new().fallback(move |body: String| {
            let counter = counter.clone();
            async move {
                assert!(body.contains("grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Ajwt-bearer") && body.contains("assertion="), "{body}");
                tokio::time::sleep(delay).await;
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

    type Heard = Arc<Mutex<Vec<Exchange>>>;

    async fn serving_gated(refuse: bool, delay: Duration, allowed: Arc<AtomicBool>) -> (Running, Arc<AtomicUsize>, Heard) {
        let (url, seen) = fake_google(refuse, delay).await;
        let heard: Heard = Arc::new(Mutex::new(Vec::new()));
        let sink = heard.clone();
        let audit: Audit = Arc::new(move |e| sink.lock().unwrap().push(e));
        let gate: Gate = Arc::new(move || if allowed.load(Ordering::SeqCst) { Grant::Allowed } else { Grant::Denied("closed".to_string()) });
        let account = ServiceAccount::parse(&key_file("service_account", "proj-1")).unwrap();
        (start(Minter::new(account, &url, audit, gate, "agy-vertex:test")).unwrap(), seen, heard)
    }

    async fn serving_after(refuse: bool, delay: Duration) -> (Running, Arc<AtomicUsize>, Heard) {
        serving_gated(refuse, delay, Arc::new(AtomicBool::new(true))).await
    }

    async fn serving(refuse: bool) -> (Running, Arc<AtomicUsize>, Heard) {
        serving_after(refuse, Duration::ZERO).await
    }

    async fn ask(run: &Running) -> (u16, String) {
        let r = reqwest::Client::new().post(run.token_uri()).form(&[("grant_type", "urn:ietf:params:oauth:grant-type:jwt-bearer"), ("assertion", "signed-by-a-throwaway")]).send().await.unwrap();
        (r.status().as_u16(), r.text().await.unwrap())
    }

    #[tokio::test]
    async fn the_token_address_in_the_credentials_file_answers_a_post_with_a_token() {
        let (run, seen, heard) = serving(false).await;
        let (status, body) = ask(&run).await;
        assert_eq!(status, 200);
        let token: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!((token["access_token"].as_str(), token["token_type"].as_str()), (Some("tok-1"), Some("Bearer")));
        assert!(token["expires_in"].as_u64().unwrap() > 3000);
        assert_eq!(seen.load(Ordering::SeqCst), 1);
        assert_eq!(*heard.lock().unwrap(), vec![Exchange::Minted], "the exchange was told to the record");
    }

    #[tokio::test]
    async fn nothing_else_on_the_port_answers_so_a_process_that_only_found_it_gets_no_token() {
        let (run, seen, _) = serving(false).await;
        let client = reqwest::Client::new();
        let base = format!("http://{}", run.addr);
        // Metadata-server paths, with the header a metadata client sends.
        for path in ["/computeMetadata/v1/instance/service-accounts/default/token", "/computeMetadata/v1/project/project-id", "/", "/token"] {
            let r = client.get(format!("{base}{path}")).header("Metadata-Flavor", "Google").send().await.unwrap();
            assert_eq!(r.status().as_u16(), 404, "{path}");
            assert_eq!(r.text().await.unwrap(), "", "{path}");
        }
        // The right path with the wrong random part (another agent's, or a guess), and the right one with a GET.
        assert_eq!(client.post(format!("{base}/00000000000000000000000000000000/token")).send().await.unwrap().status().as_u16(), 404);
        assert_eq!(client.get(run.token_uri()).send().await.unwrap().status().as_u16(), 404);
        // Another host name, as a page reaching the port by a name of its own would send.
        assert_eq!(client.post(run.token_uri()).header("Host", "evil.example").send().await.unwrap().status().as_u16(), 403);
        assert_eq!(seen.load(Ordering::SeqCst), 0, "no exchange was made for any of them");
        // Two endpoints do not share a path.
        let (other, _, _) = serving(false).await;
        let part = |run: &Running| run.token_uri().rsplit('/').nth(1).unwrap().to_string();
        assert_ne!(part(&run), part(&other));
        let swapped = format!("http://{}/{}/token", run.addr, part(&other));
        assert_eq!(client.post(swapped).send().await.unwrap().status().as_u16(), 404, "another agent's path gets nothing here");
    }

    #[tokio::test]
    async fn a_token_is_reused_until_it_is_near_its_end() {
        let (run, seen, heard) = serving(false).await;
        for _ in 0..3 {
            assert_eq!(ask(&run).await.0, 200);
        }
        assert_eq!(seen.load(Ordering::SeqCst), 1, "one exchange served three requests");
        assert_eq!(heard.lock().unwrap().len(), 1, "and one line of the record");
        // Near its end it is minted again.
        *run.minter.cached.lock().await = Some(Cached { token: Zeroizing::new("old".to_string()), until: now() + 10 });
        assert!(ask(&run).await.1.contains("tok-2"));
        assert_eq!(seen.load(Ordering::SeqCst), 2);
        assert_eq!(heard.lock().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn a_revoked_agent_gets_no_token_not_even_from_the_cache_and_the_endpoint_stays_closed() {
        let allowed = Arc::new(AtomicBool::new(true));
        let (run, seen, heard) = serving_gated(false, Duration::ZERO, allowed.clone()).await;
        assert_eq!(ask(&run).await.0, 200);
        assert_eq!(ask(&run).await.0, 200, "from the cache, while the grant stands");
        // The Vault is closed to the agent, or the entry is gone or tagged for the person only.
        allowed.store(false, Ordering::SeqCst);
        assert_eq!(ask(&run).await.0, 403);
        assert!(run.minter.cached.lock().await.is_none(), "the token it had is not kept");
        // Opened again, the endpoint does not start minting for the same run: a new launch is asked for.
        allowed.store(true, Ordering::SeqCst);
        assert_eq!(ask(&run).await.0, 403);
        assert_eq!(seen.load(Ordering::SeqCst), 1, "nothing more was asked of Google");
        assert_eq!(*heard.lock().unwrap(), vec![Exchange::Minted, Exchange::Revoked]);
    }

    #[tokio::test]
    async fn a_refused_key_is_recorded_and_answers_without_the_reason_google_gave_or_the_key() {
        let (run, _, heard) = serving(true).await;
        let (status, body) = ask(&run).await;
        assert_eq!(status, 503);
        assert!(!body.contains("invalid_grant") && !body.contains("BEGIN"), "{body}");
        assert_eq!(*heard.lock().unwrap(), vec![Exchange::Refused]);
    }

    #[tokio::test]
    async fn once_stopped_it_gives_no_token_and_a_request_waiting_on_google_gets_none() {
        let (run, _, _) = serving_after(false, Duration::from_millis(400)).await;
        let (uri, minter) = (run.token_uri(), run.minter.clone());
        // A request is waiting on Google's answer when the agent stops.
        let waiting = tokio::spawn(async move { reqwest::Client::new().post(uri).send().await.map(|r| r.status().as_u16()) });
        tokio::time::sleep(Duration::from_millis(150)).await;
        drop(run);
        assert!(minter.is_stopped());
        assert_ne!(waiting.await.unwrap().ok(), Some(200), "the token that came back after the stop was not given");
        assert!(minter.cached.lock().await.is_none(), "and was not kept");
    }

    /// A minter whose gate says what `answers` lists, one answer per ask, and `Allowed` after the list.
    async fn serving_asked(delay: Duration, answers: Vec<Grant>) -> (Running, Arc<AtomicUsize>, Heard) {
        let (url, seen) = fake_google(false, delay).await;
        let heard: Heard = Arc::new(Mutex::new(Vec::new()));
        let sink = heard.clone();
        let audit: Audit = Arc::new(move |e| sink.lock().unwrap().push(e));
        let asked = Arc::new(Mutex::new(answers.into_iter()));
        let gate: Gate = Arc::new(move || asked.lock().unwrap().next().unwrap_or(Grant::Allowed));
        let account = ServiceAccount::parse(&key_file("service_account", "proj-1")).unwrap();
        (start(Minter::new(account, &url, audit, gate, "agy-vertex:test")).unwrap(), seen, heard)
    }

    #[tokio::test]
    async fn a_vault_that_could_not_be_read_refuses_one_request_and_does_not_stop_the_endpoint() {
        let (run, seen, heard) = serving_asked(Duration::ZERO, vec![Grant::CouldNotCheck("database is locked".to_string())]).await;
        let (status, body) = ask(&run).await;
        assert_eq!(status, 503, "this request is refused, as when Google cannot be reached");
        assert!(!body.contains("locked"), "{body}");
        assert!(!run.minter.is_stopped(), "the endpoint stays up");
        assert_eq!(seen.load(Ordering::SeqCst), 0, "nothing was asked of Google");
        assert!(heard.lock().unwrap().is_empty(), "and nothing was written to the record");
        // The next request asks the Vault again, and is served.
        assert_eq!(ask(&run).await.0, 200);
        assert_eq!(*heard.lock().unwrap(), vec![Exchange::Minted]);
    }

    #[tokio::test]
    async fn a_grant_that_ends_while_google_answers_gets_no_token_and_none_is_kept() {
        // Allowed before the exchange, denied once Google has answered.
        let (run, seen, heard) = serving_asked(Duration::from_millis(100), vec![Grant::Allowed, Grant::Denied("closed".to_string())]).await;
        assert_eq!(ask(&run).await.0, 403);
        assert_eq!(seen.load(Ordering::SeqCst), 1, "Google did answer");
        assert!(run.minter.cached.lock().await.is_none(), "the token it gave is not kept");
        assert!(run.minter.is_stopped());
        assert_eq!(*heard.lock().unwrap(), vec![Exchange::Minted, Exchange::Revoked]);
        assert_eq!(ask(&run).await.0, 403, "and the endpoint stays closed");
    }

    #[tokio::test]
    async fn a_vault_that_cannot_be_read_after_the_exchange_gives_no_token_and_keeps_none() {
        let (run, _, _) = serving_asked(Duration::from_millis(50), vec![Grant::Allowed, Grant::CouldNotCheck("busy".to_string())]).await;
        assert_eq!(ask(&run).await.0, 503);
        assert!(run.minter.cached.lock().await.is_none(), "a token that could not be checked is not kept");
        assert!(!run.minter.is_stopped());
        assert_eq!(ask(&run).await.0, 200, "the next request is served");
    }

    #[tokio::test]
    async fn each_launch_withholds_its_tokens_under_a_name_of_its_own() {
        let (a, _, _) = serving(false).await;
        let (b, _, _) = serving(false).await;
        assert_ne!(a.minter.owner, b.minter.owner, "two launches of one block do not share an owner");
        assert!(a.minter.owner.starts_with("agy-vertex:test#"), "{}", a.minter.owner);
    }

    #[tokio::test]
    async fn requests_queued_behind_a_slow_exchange_get_nothing_once_the_agent_stops() {
        let (run, seen, _) = serving_after(false, Duration::from_millis(400)).await;
        let (uri, minter) = (run.token_uri(), run.minter.clone());
        let ask_once = |uri: String| tokio::spawn(async move { reqwest::Client::new().post(uri).send().await.map(|r| r.status().as_u16()) });
        let (first, second) = (ask_once(uri.clone()), ask_once(uri));
        tokio::time::sleep(Duration::from_millis(150)).await;
        drop(run);
        assert!(minter.is_stopped());
        assert_ne!(first.await.unwrap().ok(), Some(200));
        assert_ne!(second.await.unwrap().ok(), Some(200), "the request that waited on the cache is refused too");
        assert!(seen.load(Ordering::SeqCst) <= 1, "no second exchange was made");
        assert!(minter.cached.lock().await.is_none());
    }
}

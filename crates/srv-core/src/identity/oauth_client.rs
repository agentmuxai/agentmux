// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Service-account OAuth 2.0 client for Connectors → Accounts.
//!
//! Distinct from the CLI-provider OAuth in `auth_session.rs` (which scrapes a
//! spawned CLI's stdout): this drives the flow itself — opens the system
//! browser, runs a transient loopback listener (or polls a device endpoint),
//! exchanges the code, and stores the resulting tokens in the OS keychain.
//!
//! Security posture follows RFC 8252 (OAuth for Native Apps), RFC 7636
//! (PKCE, S256), RFC 8628 (Device Grant), and RFC 9700 (Security BCP):
//!   - Authorization Code + PKCE(S256) over a loopback `127.0.0.1:<ephemeral>`
//!     redirect for code-flow providers (Google, Microsoft).
//!   - Device Authorization Grant for GitHub (no client secret needed).
//!   - High-entropy `state` generated and verified on the callback (CSRF).
//!   - Public clients carry no secret; secret-mandatory providers (Slack) use
//!     BYO credentials (the user supplies their own client_id/secret).
//!   - Tokens are stored in the OS keychain (never the DB, never logged).
//!
//! **Client status:** the per-provider built-in `client_id`s are not yet
//! provisioned (`client_id: None` below), so a flow runs with the user's own
//! client (BYO), which is saved in the keychain after the first successful
//! connect and reused (`oauth_tokens::SavedClient`, spec D8). With neither,
//! `start` returns a clear "not configured" error and no flow runs.
//!
//! What happens to the tokens afterwards (refresh, revoke, the ID token) is
//! `oauth_tokens`. docs/specs/SPEC_GOOGLE_CONNECTORS_GMAIL_CALENDAR_DRIVE_2026_10_14.md
//! G0; the original design is docs/specs/archive/SPEC_TRUST_CENTER_2026_06_15.md §4.2/§12.1.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use sha2::{Digest, Sha256};

use crate::identity::oauth_tokens::{
    self, ClientMode, IdTokenClaims, OAuthHttp, SavedClient, TokenBlob, TokenSecrets,
};

/// How a provider's OAuth flow is driven.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OAuthFlow {
    /// Authorization Code + PKCE over a loopback redirect (Google, Microsoft).
    AuthCodePkce,
    /// Device Authorization Grant — RFC 8628 (GitHub, headless).
    Device,
}

/// Static per-service OAuth configuration. `client_id` is `None` in the
/// shipped scaffold — supply it (or BYO) to activate the provider.
#[derive(Debug, Clone)]
pub struct ServiceOAuthConfig {
    pub provider: &'static str,
    pub flow: OAuthFlow,
    /// Public client id. `None` ⇒ provider not configured (BYO required).
    pub client_id: Option<&'static str>,
    pub auth_url: &'static str,
    pub token_url: &'static str,
    /// Device authorization endpoint (Device flow only).
    pub device_url: Option<&'static str>,
    /// The base scopes every connect asks for. A connect can add more
    /// (`StartOptions::extra_scopes`).
    pub scopes: &'static [&'static str],
    /// True for providers whose token exchange mandates a client_secret
    /// (Slack). Such providers require BYO credentials on a desktop client.
    pub requires_secret: bool,
    /// Extra query parameters on the authorization URL, after the standard
    /// ones.
    pub extra_auth_params: &'static [(&'static str, &'static str)],
    /// RFC 7009 revocation endpoint, called before the account is deleted.
    pub revoke_url: Option<&'static str>,
    /// Accepted `iss` values of the ID token. Empty ⇒ the ID token isn't read.
    pub id_token_issuers: &'static [&'static str],
}

/// Per-provider catalog. Endpoints + flow choice follow each provider's
/// native-app guidance (see SPEC §12.1). `client_id` intentionally `None`
/// until provisioned.
pub fn config_for(provider: &str) -> Option<ServiceOAuthConfig> {
    match provider {
        "google" => Some(ServiceOAuthConfig {
            provider: "google",
            flow: OAuthFlow::AuthCodePkce,
            client_id: Some(GOOGLE_CLIENT_ID),
            auth_url: "https://accounts.google.com/o/oauth2/v2/auth",
            token_url: "https://oauth2.googleapis.com/token",
            device_url: None,
            scopes: &["openid", "email", "profile"],
            // Google's token endpoint refuses a Desktop client's code exchange
            // and refresh without its secret, the built-in client's too (checked
            // against it: "client_secret is missing"). That secret isn't
            // confidential (RFC 8252 §8.5), but it stays out of the public repo:
            // the release build injects it (`builtin_client_secret`).
            requires_secret: true,
            // A refresh token is returned only with `access_type=offline`,
            // and again on a later consent only with `prompt=consent`;
            // `include_granted_scopes` makes each new token cover every scope
            // granted so far (incremental authorization). Spec §3.1.
            extra_auth_params: &[
                ("access_type", "offline"),
                ("prompt", "consent"),
                ("include_granted_scopes", "true"),
            ],
            revoke_url: Some("https://oauth2.googleapis.com/revoke"),
            id_token_issuers: &["https://accounts.google.com", "accounts.google.com"],
        }),
        "microsoft" => Some(ServiceOAuthConfig {
            provider: "microsoft",
            flow: OAuthFlow::AuthCodePkce,
            client_id: None, // TODO
            auth_url: "https://login.microsoftonline.com/common/oauth2/v2.0/authorize",
            token_url: "https://login.microsoftonline.com/common/oauth2/v2.0/token",
            device_url: None,
            scopes: &["openid", "profile", "email", "offline_access", "User.Read"],
            requires_secret: false,
            extra_auth_params: &[],
            revoke_url: None,
            // `common` issues per-tenant issuers; not read until Microsoft
            // gets its own stage.
            id_token_issuers: &[],
        }),
        "github" => Some(ServiceOAuthConfig {
            provider: "github",
            flow: OAuthFlow::Device, // no client secret needed
            client_id: None, // TODO
            auth_url: "https://github.com/login/oauth/authorize",
            token_url: "https://github.com/login/oauth/access_token",
            device_url: Some("https://github.com/login/device/code"),
            scopes: &["repo", "read:org", "user:email"],
            requires_secret: false,
            extra_auth_params: &[],
            // GitHub revokes only with the client secret (Basic auth), which
            // a device-flow client doesn't have.
            revoke_url: None,
            id_token_issuers: &[],
        }),
        "slack" => Some(ServiceOAuthConfig {
            provider: "slack",
            flow: OAuthFlow::AuthCodePkce,
            client_id: None, // BYO only
            auth_url: "https://slack.com/oauth/v2/authorize",
            token_url: "https://slack.com/api/oauth.v2.access",
            device_url: None,
            scopes: &["users:read"],
            requires_secret: true,
            extra_auth_params: &[],
            revoke_url: None,
            id_token_issuers: &[],
        }),
        _ => None,
    }
}

/// The scopes a connect asks for: the provider's base scopes, then `extra`
/// (a service being turned on), without repeats. Each must be an RFC 6749
/// §3.3 scope token.
pub fn requested_scopes(cfg: &ServiceOAuthConfig, extra: &[String]) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = cfg.scopes.iter().map(|s| s.to_string()).collect();
    for s in extra {
        let s = s.trim();
        let valid = !s.is_empty()
            && s.len() <= 256
            && s.bytes().all(|b| b == 0x21 || (0x23..=0x5B).contains(&b) || (0x5D..=0x7E).contains(&b));
        if !valid {
            return Err(format!("'{s}' is not a valid OAuth scope"));
        }
        if !out.iter().any(|o| o == s) {
            out.push(s.to_string());
        }
    }
    Ok(out)
}

/// The authorization URL for a code flow: the standard parameters, PKCE
/// (S256) and `state`, then the provider's `extra_auth_params`.
pub fn build_auth_url(
    cfg: &ServiceOAuthConfig,
    client_id: &str,
    redirect_uri: &str,
    scopes: &[String],
    state: &str,
    code_challenge: &str,
) -> String {
    let mut url = format!(
        "{}?response_type=code&client_id={}&redirect_uri={}&scope={}&state={}&code_challenge={}&code_challenge_method=S256",
        cfg.auth_url,
        enc(client_id),
        enc(redirect_uri),
        enc(&scopes.join(" ")),
        enc(state),
        enc(code_challenge),
    );
    for (k, v) in cfg.extra_auth_params {
        url.push_str(&format!("&{}={}", enc(k), enc(v)));
    }
    url
}

/// The page a code flow sends the person to: Google's file picker, or the consent screen
/// (starting on the account `login_hint` names, when the flow has one).
fn consent_url(ctx: &FlowCtx, picker: bool, redirect_uri: &str, state: &str, challenge: &str) -> String {
    if picker {
        return build_picker_url(&ctx.cfg, &ctx.client.client_id, redirect_uri, state, challenge, account_email(ctx).as_deref());
    }
    let mut url = build_auth_url(&ctx.cfg, &ctx.client.client_id, redirect_uri, &ctx.requested, state, challenge);
    if let Some(hint) = ctx.login_hint.as_deref().filter(|h| !h.is_empty()) {
        url.push_str(&format!("&login_hint={}", enc(hint)));
    }
    url
}

/// The email of the account a flow is for, when it already has one.
fn account_email(ctx: &FlowCtx) -> Option<String> {
    match &ctx.target {
        FlowTarget::Existing(a) => a.context.get("email").and_then(|v| v.as_str()).map(str::to_string),
        FlowTarget::New { .. } => None,
    }
}

/// The scope Google's desktop picker takes, and the only one it takes: the request
/// can't be combined with other scopes (spec §3.3).
pub const PICKER_SCOPE: &str = "https://www.googleapis.com/auth/drive.file";

/// The authorization URL that opens Google's file picker in the browser:
/// `drive.file` alone, `trigger_onepick` and `prompt=consent`, no refresh
/// token and no earlier scopes asked for (spec §3.3, Google's "Picker for
/// desktop and mobile apps").
pub fn build_picker_url(
    cfg: &ServiceOAuthConfig,
    client_id: &str,
    redirect_uri: &str,
    state: &str,
    code_challenge: &str,
    login_hint: Option<&str>,
) -> String {
    let mut url = format!(
        "{}?response_type=code&client_id={}&redirect_uri={}&scope={}&state={}&code_challenge={}&code_challenge_method=S256&prompt=consent&trigger_onepick=true&allow_multiple=true",
        cfg.auth_url,
        enc(client_id),
        enc(redirect_uri),
        enc(PICKER_SCOPE),
        enc(state),
        enc(code_challenge),
    );
    // The account the files are for, so Google offers that one first.
    if let Some(hint) = login_hint.map(str::trim).filter(|h| !h.is_empty()) {
        url.push_str(&format!("&login_hint={}", enc(hint)));
    }
    url
}

/// The Google user a picker's token belongs to, from Drive's `about` (answered to `drive.file`).
/// None when Google doesn't say; the check then can't run.
async fn picker_user(access_token: &str) -> Option<String> {
    let reply = http()
        .get("https://www.googleapis.com/drive/v3/about")
        .query(&[("fields", "user(emailAddress)")])
        .bearer_auth(access_token)
        .send()
        .await
        .ok()?;
    if !reply.status().is_success() {
        return None;
    }
    let body: serde_json::Value = reply.json().await.ok()?;
    body.pointer("/user/emailAddress")?.as_str().map(str::to_string)
}

/// A sentence when the picker was used as another Google user than the account's, so the
/// files are not the account's to read. Nothing when they agree or either is unknown.
fn picker_user_mismatch(expected: Option<&str>, got: Option<&str>) -> Option<String> {
    match (expected.map(str::trim).filter(|s| !s.is_empty()), got) {
        (Some(want), Some(got)) if !want.eq_ignore_ascii_case(got) => Some(format!(
            "the file picker was used as {got}, but this AgentMux account is {want}: pick again, signed in to Google as {want}"
        )),
        _ => None,
    }
}

/// The request line of an HTTP request read from `r`: everything up to the first line end,
/// at most [`MAX_REQUEST_LINE`] bytes. The picker's callback carries every picked file id in
/// its query, which a single small read can cut off.
async fn read_request_line<R: tokio::io::AsyncRead + Unpin>(r: &mut R) -> String {
    use tokio::io::AsyncReadExt;
    let mut buf: Vec<u8> = Vec::with_capacity(4096);
    let mut chunk = [0u8; 4096];
    while buf.len() < MAX_REQUEST_LINE && !buf.contains(&b'\n') {
        match r.read(&mut chunk).await {
            Ok(0) | Err(_) => break,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    }
    String::from_utf8_lossy(&buf).into_owned()
}

/// The longest callback request line read: room for [`MAX_PICKED`] file ids with the code and
/// the state.
const MAX_REQUEST_LINE: usize = 32 * 1024;

// ── PKCE + state helpers (RFC 7636 §4, RFC 8252 §8.9) ───────────────────────

/// A PKCE verifier/challenge pair. `challenge = BASE64URL(SHA256(verifier))`.
pub struct PkcePair {
    pub verifier: String,
    pub challenge: String,
}

/// Generate a PKCE pair. The verifier is 256 bits of CSPRNG entropy (two v4
/// UUIDs, as `uuid` draws from the OS RNG) base64url-encoded — well within the
/// 43–128 char range, charset-safe. Challenge uses S256 (never `plain`).
pub fn pkce_pair() -> PkcePair {
    let a = uuid::Uuid::new_v4();
    let b = uuid::Uuid::new_v4();
    let mut raw = [0u8; 32];
    raw[..16].copy_from_slice(a.as_bytes());
    raw[16..].copy_from_slice(b.as_bytes());
    let verifier = URL_SAFE_NO_PAD.encode(raw);

    let mut hasher = Sha256::new();
    hasher.update(verifier.as_bytes());
    let challenge = URL_SAFE_NO_PAD.encode(hasher.finalize());

    PkcePair { verifier, challenge }
}

/// High-entropy CSRF `state` value. Verified byte-for-byte on the callback.
pub fn random_state() -> String {
    uuid::Uuid::new_v4().to_string()
}

// ── Session manager ─────────────────────────────────────────────────────────

const SESSION_TIMEOUT: Duration = Duration::from_secs(300);

/// Terminal/transient status surfaced to the frontend poll.
#[derive(Debug, Clone)]
pub enum OAuthStatus {
    /// Seeded the instant a session is created, before the spawned task has
    /// emitted its first real status. Non-terminal so an early poll doesn't
    /// see a terminal value and abort the flow.
    Pending,
    /// Code flow: browser opened to `auth_url`; awaiting the loopback callback.
    UrlAvailable { auth_url: String },
    /// Device flow: show `user_code` + `verification_uri`; polling in progress.
    CodeEmitted { user_code: String, verification_uri: String },
    /// Done — the account row + keychain token are persisted. `granted_scopes`
    /// is what the provider granted; `missing_scopes` what was asked for and
    /// unticked on the consent screen (a partial grant).
    Success {
        account_id: String,
        granted_scopes: Vec<String>,
        missing_scopes: Vec<String>,
        email: Option<String>,
    },
    Failed { error: String },
    /// Google's file picker finished: the Drive files the person picked for this
    /// account's client (spec §3.3). The account's tokens are untouched.
    Picked { account_id: String, file_ids: Vec<String> },
    /// A brokered connect for another GitHub user than the account is connected as:
    /// the flow stopped, and the frontend asks, then starts again with `replace_user`.
    ConfirmUser { current_login: String, current_id: u64, new_login: String, new_id: u64 },
}

impl OAuthStatus {
    pub fn is_terminal(&self) -> bool {
        matches!(
            self,
            OAuthStatus::Success { .. } | OAuthStatus::Failed { .. } | OAuthStatus::ConfirmUser { .. } | OAuthStatus::Picked { .. }
        )
    }
}

struct OAuthSession {
    status: OAuthStatus,
    started_at: Instant,
    /// Set once the flow has what it needs and is about to write the account
    /// (`begin_commit`). A cancel after that is too late: the account is being
    /// written, and reporting "cancelled" would be a lie.
    committing: bool,
    /// Tells the flow's task to stop (cancel, timeout). Per flow, so one
    /// flow's cancel never reaches another.
    stop: tokio::sync::watch::Sender<bool>,
    /// A cancel that arrived before its flow was started (the panel names a session before srv has made it): the flow
    /// that asks for this id takes it, already cancelled.
    ahead: bool,
}

/// The flow task's end of its session's stop signal.
pub struct StopSignal(tokio::sync::watch::Receiver<bool>);

impl StopSignal {
    /// Resolves once the session was cancelled or timed out, or was dropped
    /// from the manager (a flow nobody can poll any more).
    async fn stopped(&mut self) {
        let _ = self.0.wait_for(|stop| *stop).await;
    }

    /// Whether the session is already cancelled or timed out.
    fn is_stopped(&self) -> bool {
        *self.0.borrow()
    }
}

#[derive(Default)]
pub struct OAuthSessionManager {
    sessions: Mutex<HashMap<String, OAuthSession>>,
}

/// How long a session entry is retained before it's pruned. Generous margin
/// over the 5-min flow timeout so a slow frontend poll still finds its result.
const SESSION_RETENTION: Duration = Duration::from_secs(900);

impl OAuthSessionManager {
    fn new_session(&self, status: OAuthStatus) -> (String, StopSignal) {
        self.new_session_as(None, status)
    }

    /// Record the flow's progress. A terminal status is final: a flow that
    /// finishes after its session was cancelled or timed out cannot turn it
    /// back into `Success`. Returns whether the status was applied.
    fn set_status(&self, id: &str, status: OAuthStatus) -> bool {
        let mut guard = self.sessions.lock().unwrap();
        match guard.get_mut(id) {
            Some(s) if !s.status.is_terminal() => {
                s.status = status;
                true
            }
            _ => false,
        }
    }

    /// The flow has its callback (or token) and is about to write the account.
    /// Returns false when the session already ended (cancelled, timed out):
    /// the flow must write nothing. When true, a later cancel is refused.
    fn begin_commit(&self, id: &str) -> bool {
        let mut guard = self.sessions.lock().unwrap();
        let Some(s) = guard.get_mut(id) else { return false };
        Self::sweep_timeout(s);
        if s.status.is_terminal() {
            return false;
        }
        s.committing = true;
        true
    }

    fn sweep_timeout(s: &mut OAuthSession) {
        if !s.status.is_terminal() && !s.committing && s.started_at.elapsed() > SESSION_TIMEOUT {
            s.status = OAuthStatus::Failed { error: "authorization timed out".into() };
            let _ = s.stop.send(true);
        }
    }

    /// Current status, sweeping the 5-minute timeout to `Failed`.
    pub fn poll(&self, id: &str) -> Option<OAuthStatus> {
        let mut guard = self.sessions.lock().unwrap();
        let s = guard.get_mut(id)?;
        Self::sweep_timeout(s);
        Some(s.status.clone())
    }

    /// Cancel a flow, finally: its status becomes `Failed("cancelled")`, its
    /// task is told to stop, and nothing it does afterwards changes the status
    /// or writes an account. Returns true when the session is now cancelled (or
    /// had already ended), false when it is unknown or already committing
    /// (too late to cancel).
    pub fn cancel(&self, id: &str) -> bool {
        let mut guard = self.sessions.lock().unwrap();
        let Some(s) = guard.get_mut(id) else { return false };
        if s.status.is_terminal() {
            return true;
        }
        if s.committing {
            return false;
        }
        s.status = OAuthStatus::Failed { error: "cancelled".into() };
        let _ = s.stop.send(true);
        true
    }
}

/// Sessions under an id the caller chose, so a cancel can reach a flow before its start has answered.
#[path = "oauth_session_ids.rs"]
mod session_ids;

/// Process-global manager. A dedicated singleton (rather than an AppState
/// field) keeps this scaffold's blast radius small; service-OAuth sessions are
/// short-lived and window-agnostic.
pub fn manager() -> &'static OAuthSessionManager {
    static M: OnceLock<OAuthSessionManager> = OnceLock::new();
    M.get_or_init(OAuthSessionManager::default)
}

/// BYO OAuth-app credentials, supplied by the user for secret-mandatory
/// providers (Slack) or to override the built-in public client.
#[derive(Clone)]
pub struct ByoCredentials {
    pub client_id: String,
    pub client_secret: Option<String>,
    /// `Byo`, or `Workspace` for a client created as an organization's
    /// "Internal" app (D8).
    pub mode: ClientMode,
}

/// The client a flow runs with, and where it came from.
#[derive(Clone)]
pub struct ResolvedClient {
    pub client_id: String,
    pub client_secret: Option<String>,
    pub mode: ClientMode,
}

impl std::fmt::Debug for ResolvedClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ResolvedClient")
            .field("client_id", &self.client_id)
            .field("client_secret", &self.client_secret.as_ref().map(|_| "<redacted>"))
            .field("mode", &self.mode)
            .finish()
    }
}

/// AgentMux's own client id for a provider: the shipped one, or (GitHub) the one a
/// developer's build was given.
fn builtin_client_id(cfg: &ServiceOAuthConfig) -> Option<String> {
    cfg.client_id.map(str::to_string).or_else(|| {
        (cfg.provider == github_connect::PROVIDER).then(github_connect::client_id_override).flatten()
    })
}

/// AgentMux's own Google client id, from the `agentmux-connectors` project. Public:
/// it is in every authorization URL.
pub const GOOGLE_CLIENT_ID: &str = "1026607634671-pvql7gvgsf1oi5uo0rdvaoqj426ik9jq.apps.googleusercontent.com";

/// The secret of AgentMux's own client for a provider. Google issues one to a Desktop
/// client and won't exchange a code or refresh without it, but it is kept out of the
/// public repo: the release build injects it as `AGENTMUX_GOOGLE_CLIENT_SECRET` at compile
/// time, and the same variable at run time overrides it (a developer's build, a test).
/// `None` in a build that has neither, which then offers no Google sign-in.
fn builtin_client_secret(cfg: &ServiceOAuthConfig) -> Option<String> {
    if cfg.provider != "google" {
        return None;
    }
    pick_secret(std::env::var("AGENTMUX_GOOGLE_CLIENT_SECRET").ok(), option_env!("AGENTMUX_GOOGLE_CLIENT_SECRET"))
}

/// The run-time value if it has one, else the compile-time one; blanks count as none.
fn pick_secret(runtime: Option<String>, compiled: Option<&str>) -> Option<String> {
    let clean = |v: &str| Some(v.trim().to_string()).filter(|v| !v.is_empty());
    runtime.as_deref().and_then(clean).or_else(|| compiled.and_then(clean))
}

/// The secret to refresh with when the account's own copy has none: AgentMux's, if the
/// account was made with AgentMux's own client. A built-in account never stores the
/// secret, so a rotated one reaches it at the next refresh.
pub(crate) fn builtin_secret_for(cfg: &ServiceOAuthConfig, client_id: &str) -> Option<String> {
    if cfg.provider == "google" && client_id == super::gmail_early::CLIENT_ID {
        return super::gmail_early::client_secret();
    }
    (cfg.client_id == Some(client_id)).then(|| builtin_client_secret(cfg)).flatten()
}

/// Whether the build has a client of its own for the provider, secret included where the
/// provider demands one.
pub fn builtin_client_available(cfg: &ServiceOAuthConfig) -> bool {
    builtin_client_id(cfg).is_some() && (!cfg.requires_secret || builtin_client_secret(cfg).is_some())
}

/// Resolve the client a flow runs with: credentials passed with the request,
/// else the user's client saved for this provider, else the built-in one.
/// Returns an error string when none is available (the "not configured"
/// gate) or when a secret-mandatory provider is missing its secret.
pub fn resolve_client(
    cfg: &ServiceOAuthConfig,
    byo: Option<&ByoCredentials>,
    saved: Option<&SavedClient>,
) -> Result<ResolvedClient, String> {
    resolve_client_with(cfg, byo, saved, builtin_client_secret(cfg))
}

/// `resolve_client` with the built-in client's secret given, so a test needn't set the environment.
fn resolve_client_with(
    cfg: &ServiceOAuthConfig,
    byo: Option<&ByoCredentials>,
    saved: Option<&SavedClient>,
    builtin_secret: Option<String>,
) -> Result<ResolvedClient, String> {
    let client = if let Some(b) = byo {
        ResolvedClient { client_id: b.client_id.clone(), client_secret: b.client_secret.clone(), mode: b.mode }
    } else if let Some(s) = saved {
        ResolvedClient { client_id: s.client_id.clone(), client_secret: s.client_secret.clone(), mode: s.mode }
    } else if let Some(id) = builtin_client_id(cfg) {
        ResolvedClient { client_id: id, client_secret: builtin_secret, mode: ClientMode::Builtin }
    } else {
        return Err(format!(
            "{} OAuth is not configured yet — no client id available. \
             Supply your own OAuth app credentials (BYO) to continue.",
            cfg.provider
        ));
    };
    if cfg.requires_secret && client.client_secret.is_none() {
        // The built-in client's secret comes with the build; the user's own brings theirs.
        return Err(if client.mode == ClientMode::Builtin {
            format!("{} sign-in isn't available in this build of AgentMux.", cfg.provider)
        } else {
            format!(
                "{} requires a client secret — register your own OAuth app and \
                 supply its client id + secret (BYO).",
                cfg.provider
            )
        });
    }
    Ok(client)
}

// ── Flow execution ──────────────────────────────────────────────────────────

use crate::backend::storage::store::{IdentityAccount, SecretRef, Store};
use crate::identity::github_connect;
use crate::util::open_browser;

pub(crate) fn http() -> &'static reqwest::Client {
    static C: OnceLock<reqwest::Client> = OnceLock::new();
    C.get_or_init(|| {
        crate::http_client::client_with(|b| b.timeout(Duration::from_secs(20)).user_agent("AgentMux"))
    })
}

/// What a flow connects: a new account, or an existing one authorized again
/// — a service turned on (more scopes) or a reconnect — whose keychain entry
/// is updated in place.
#[derive(Debug, Clone)]
pub enum FlowTarget {
    New { name: String },
    Existing(IdentityAccount),
}

/// What `start` needs besides the provider.
pub struct StartOptions {
    pub target: FlowTarget,
    /// Client credentials passed with the request.
    pub byo: Option<ByoCredentials>,
    /// The user's client saved for this provider, used when `byo` is `None`.
    pub saved: Option<SavedClient>,
    /// Scopes beyond the provider's base ones.
    pub extra_scopes: Vec<String>,
    /// Save `byo` for this provider once the flow succeeds.
    pub save_client: bool,
    /// Signed in to AgentMux Cloud. GitHub's grant is made through the broker then, and
    /// by the device flow otherwise (the broker is where the App's secret is).
    pub cloud_signed_in: bool,
    /// A brokered connect for another GitHub user than the account's, which the person
    /// agreed to (spec §6.2).
    pub replace_user: bool,
    /// Open the consent page in the system browser (the Accounts panel). An agent's connect
    /// turns it off and opens the page in a browser pane it drives instead.
    pub open_system_browser: bool,
    /// The email Google's account picker starts on (`login_hint`); none for the panel.
    pub login_hint: Option<String>,
    /// The session id the caller will know the flow by, so it can cancel it before this returns; none for srv's own.
    pub session_id: Option<String>,
}

/// Refuse to re-authorize `account` as `provider` unless it is a keychain
/// OAuth account of that provider.
pub fn check_reauth_target(account: &IdentityAccount, provider: &str) -> Result<(), String> {
    if account.provider != provider {
        return Err(format!("account {} is a {} account, not {provider}", account.id, account.provider));
    }
    if account.kind != "oauth" || !matches!(account.secret_ref, SecretRef::Keychain { .. }) {
        return Err(format!("account {} was not connected with OAuth here; connect it again instead", account.id));
    }
    Ok(())
}

/// The account's non-secret context after a successful flow: what was there
/// before, plus the granted scopes, the client it was made with (D8), and
/// the email and user id from the ID token.
pub fn oauth_context(
    existing: Option<&serde_json::Value>,
    granted: &[String],
    claims: Option<&IdTokenClaims>,
    client: &ResolvedClient,
) -> serde_json::Value {
    let mut ctx = existing.filter(|c| c.is_object()).cloned().unwrap_or_else(|| serde_json::json!({}));
    ctx["oauth"] = serde_json::json!(true);
    ctx["granted_scopes"] = serde_json::json!(granted);
    ctx["oauth_client"] = serde_json::json!({ "mode": client.mode.as_str(), "client_id": client.client_id });
    if let Some(c) = claims {
        if let Some(email) = &c.email {
            ctx["email"] = serde_json::json!(email);
            ctx["email_verified"] = serde_json::json!(c.email_verified);
        }
        if let Some(sub) = &c.subject {
            ctx["subject"] = serde_json::json!(sub);
        }
    }
    ctx
}

/// A reconnect must sign in as the same user the account already is:
/// otherwise one account would silently become another's.
fn check_same_user(existing: &serde_json::Value, claims: Option<&IdTokenClaims>) -> Result<(), String> {
    let Some(c) = claims else { return Ok(()) };
    let had = |k: &str| existing.get(k).and_then(|v| v.as_str()).filter(|s| !s.is_empty());
    if let (Some(old), Some(new)) = (had("subject"), c.subject.as_deref()) {
        if old != new {
            let who = c.email.as_deref().unwrap_or("another user");
            let was = had("email").unwrap_or("another user");
            return Err(format!(
                "you signed in as {who}, but this account is {was}. Sign in as {was}, or connect {who} as a new account."
            ));
        }
        return Ok(());
    }
    if let (Some(old), Some(new)) = (had("email"), c.email.as_deref()) {
        if !old.eq_ignore_ascii_case(new) {
            return Err(format!(
                "you signed in as {new}, but this account is {old}. Sign in as {old}, or connect {new} as a new account."
            ));
        }
    }
    Ok(())
}

/// Everything the flow's last step needs.
struct FlowCtx {
    cfg: ServiceOAuthConfig,
    client: ResolvedClient,
    target: FlowTarget,
    requested: Vec<String>,
    save_client: bool,
    mstore: Arc<Store>,
    identity_store: Arc<Store>,
    open_system_browser: bool,
    login_hint: Option<String>,
    session_id: Option<String>,
}

/// The display name after signing in again. GitHub: who the grant says is connected, and never the previous user's
/// name when it can't say. Others: a name the person gave the account stays; one that is empty, or is only the address
/// it signed in with, follows the address.
fn display_name_after_reconnect(acct: &IdentityAccount, github: bool, label: Option<&str>, email: Option<&str>) -> String {
    if github {
        return label.or(email).unwrap_or_default().to_string();
    }
    let was = acct.context.get("email").and_then(|v| v.as_str());
    match email {
        Some(email) if acct.display_name.is_empty() || Some(acct.display_name.as_str()) == was => email.to_string(),
        _ => acct.display_name.clone(),
    }
}

/// The last step of a flow: read the token response (granted scopes, the ID
/// token), write the tokens to the keychain and the account row, and answer
/// the frontend's poll. A new account's keychain entry is removed again if its
/// row can't be written.
async fn finish<S: TokenSecrets>(ctx: &FlowCtx, secrets: &S, json: &serde_json::Value) -> Result<OAuthStatus, String> {
    let now = chrono::Utc::now().timestamp();
    let granted = oauth_tokens::granted_scopes(json, &ctx.requested);
    let missing = oauth_tokens::missing_scopes(&ctx.requested, &granted);
    let claims = match (ctx.cfg.id_token_issuers.is_empty(), json.get("id_token").and_then(|v| v.as_str())) {
        (false, Some(id_token)) => Some(
            oauth_tokens::id_token_claims(id_token, ctx.cfg.id_token_issuers, &ctx.client.client_id, now)
                .map_err(|e| format!("sign-in rejected: {e}"))?,
        ),
        _ => None,
    };

    let (account_id, existing) = match &ctx.target {
        FlowTarget::New { .. } => (uuid::Uuid::new_v4().to_string(), None),
        FlowTarget::Existing(acct) => {
            check_same_user(&acct.context, claims.as_ref())?;
            (acct.id.clone(), Some(acct))
        }
    };
    // A refresh of this account may be waiting for the provider: it saves first, and the new grant goes over it.
    let lock = existing.map(|acct| oauth_tokens::refresh_lock(&acct.id));
    let _guard = match &lock {
        Some(lock) => Some(lock.lock().await),
        None => None,
    };
    // A reconnect that gets no new refresh token keeps the one it had.
    let previous = match existing {
        Some(acct) => secrets.get(&acct.id).await.ok().flatten().and_then(|raw| TokenBlob::parse(&raw)),
        None => None,
    };
    let blob = TokenBlob::from_token_response(
        json,
        now,
        previous.as_ref().and_then(|b| b.refresh_token.as_deref()),
        // AgentMux's own secret is read from the build at each refresh, never kept in the blob.
        ctx.client.client_secret.as_deref().filter(|_| ctx.client.mode != ClientMode::Builtin),
    )?;
    secrets.put(&account_id, &blob.to_json()).await?;

    let mut context = oauth_context(existing.map(|a| &a.context), &granted, claims.as_ref(), &ctx.client);
    // GitHub: who is connected, and whether the broker refreshes it.
    let github = ctx.cfg.provider == github_connect::PROVIDER;
    if github {
        github_connect::stamp_context(&mut context, json);
    }
    let label = if github { github_connect::display_name_for(json) } else { None };
    let email = claims.as_ref().and_then(|c| c.email.clone());
    let now_ms = chrono::Utc::now().timestamp_millis();
    let account = match &ctx.target {
        FlowTarget::New { name } => IdentityAccount {
            id: account_id.clone(),
            name: if name.trim().is_empty() { ctx.cfg.provider.to_string() } else { name.clone() },
            provider: ctx.cfg.provider.to_string(),
            kind: "oauth".to_string(),
            display_name: label.clone().or_else(|| email.clone()).unwrap_or_default(),
            secret_ref: SecretRef::Keychain {
                service: crate::identity::secret_store::SERVICE.to_string(),
                account: crate::identity::secret_store::account_key(&account_id),
            },
            context,
            status: "valid".to_string(),
            created_at: now_ms,
            updated_at: now_ms,
        },
        FlowTarget::Existing(acct) => IdentityAccount {
            display_name: display_name_after_reconnect(acct, github, label.as_deref(), email.as_deref()),
            context,
            status: "valid".to_string(),
            updated_at: now_ms,
            ..acct.clone()
        },
    };
    if let Err(e) = ctx.mstore.identity_upsert_with_mirror(&ctx.identity_store, &account) {
        if existing.is_none() {
            let id = account_id.clone();
            let _ = tokio::task::spawn_blocking(move || {
                // A new account that was not created keeps no token anywhere: remove the sealed row (and
                // any pending pair) as well as the OS entry.
                crate::identity::oauth_tokens::delete_sealed_connector_token(&id);
                let _ = crate::identity::secret_store::delete(&id);
            })
            .await;
        }
        return Err(format!("persist failed: {e}"));
    }
    // Signed in again, and the provider did not say as whom: an address typed for the sign-in before may be someone
    // else's. The save above keeps it, the keychain entry being the same one.
    if existing.is_some() && email.is_none() {
        if let Err(e) = ctx.mstore.identity_set_typed_address_with_mirror(&ctx.identity_store, &account_id, None) {
            tracing::warn!(target: "identity", account_id = %account_id, error = %e, "reconnect: typed address not removed");
        }
    }
    // A Gmail connection for an address that had Gmail on another sign-in takes over its agents' access.
    if ctx.cfg.provider == "google" {
        match super::gmail_early::take_over_grants(&[&ctx.mstore, &ctx.identity_store], &ctx.identity_store, &account, now_ms) {
            Ok(0) => {}
            Ok(moved) => tracing::info!(target: "google", account_id = %account_id, moved, "google: agents' Gmail access moved to the new connection"),
            Err(e) => tracing::warn!(target: "google", account_id = %account_id, error = %e, "google: agents' Gmail access not moved"),
        }
    }
    // Windows show the account at once, whoever started the connect (the panel, an agent).
    crate::identity::accounts_changed::announce();
    Ok(OAuthStatus::Success { account_id, granted_scopes: granted, missing_scopes: missing, email })
}

/// [`finish`] against the keychain, then save a BYO client passed with the
/// request (D8) so the next connect doesn't ask for it again. Saving is
/// best-effort: the account is already connected.
async fn complete(ctx: &FlowCtx, json: &serde_json::Value) -> OAuthStatus {
    // A GitHub grant the device flow made says nothing of who it is: ask GitHub, so the
    // account reads "@login". Best effort: the grant works without it.
    let mut named;
    let mut json = json;
    if ctx.cfg.provider == github_connect::PROVIDER && github_connect::identity_in(json).is_none() {
        if let Some(token) = json.get("access_token").and_then(|v| v.as_str()) {
            match github_connect::user_of_token(token).await {
                Ok((id, login)) => {
                    named = json.clone();
                    named["github_user_id"] = serde_json::json!(id);
                    named["login"] = serde_json::json!(login);
                    json = &named;
                }
                Err(e) => tracing::warn!(target: "identity", error = %e, "identity.github: couldn't tell who the new grant is"),
            }
        }
    }
    let status = match finish(ctx, &oauth_tokens::ConnectorTokens, json).await {
        Ok(s) => s,
        Err(error) => return OAuthStatus::Failed { error },
    };
    // A completed sign-in proves the account works, so its agents stop being
    // signed out (#2237).
    if let OAuthStatus::Success { account_id, .. } = &status {
        crate::identity::sign_in_hook::after_sign_in(account_id);
    }
    if ctx.save_client && ctx.client.mode != ClientMode::Builtin {
        let provider = ctx.cfg.provider;
        let saved = SavedClient {
            client_id: ctx.client.client_id.clone(),
            client_secret: ctx.client.client_secret.clone(),
            mode: ctx.client.mode,
        };
        let res = tokio::task::spawn_blocking(move || oauth_tokens::save_client(provider, &saved)).await;
        if let Err(e) = res.map_err(|e| e.to_string()).and_then(|r| r) {
            tracing::warn!(target: "identity", provider = %provider, error = %e, "identity.oauth: saving the OAuth client failed");
        }
    }
    status
}

/// URL-encode a query component (RFC 3986 unreserved kept).
fn enc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Start an OAuth flow. Resolves config + client (gating on "not configured"),
/// creates a session, and spawns the background task that drives it. Returns
/// `(session_id, initial_status)`. The frontend then polls `manager().poll`.
pub fn start(
    provider: &str,
    opts: StartOptions,
    mstore: Arc<Store>,
    identity_store: Arc<Store>,
) -> Result<(String, OAuthStatus), String> {
    let cfg = config_for(provider).ok_or_else(|| format!("unknown OAuth provider: {provider}"))?;
    if let FlowTarget::Existing(acct) = &opts.target {
        check_reauth_target(acct, provider)?;
    }
    let client = resolve_client(&cfg, opts.byo.as_ref(), opts.saved.as_ref())?;
    let requested = requested_scopes(&cfg, &opts.extra_scopes)?;
    // Gmail, whose scope Google hasn't approved for AgentMux, runs on a client of its own.
    let client = super::gmail_early::route(provider, client, &requested, &super::gmail_early::Target::of(&opts.target))?;
    let ctx = FlowCtx {
        cfg,
        client,
        target: opts.target,
        requested,
        save_client: opts.save_client && opts.byo.is_some(),
        mstore,
        identity_store,
        open_system_browser: opts.open_system_browser,
        login_hint: opts.login_hint,
        session_id: opts.session_id,
    };
    if needs_cloud_sign_in(ctx.cfg.provider, opts.cloud_signed_in, &ctx.client) {
        return Err(NEEDS_CLOUD_SIGN_IN.to_string());
    }
    if let Some(why) = scope_not_offered(ctx.cfg.provider, &ctx.requested, &ctx.client, &ctx.target) {
        return Err(why);
    }
    let brokered = runs_through_broker(ctx.cfg.provider, opts.cloud_signed_in, &ctx.client);
    match ctx.cfg.flow {
        OAuthFlow::AuthCodePkce => start_code_flow(ctx, None, false),
        OAuthFlow::Device if brokered => start_code_flow(ctx, Some(BrokerLeg { replace: opts.replace_user }), false),
        OAuthFlow::Device => start_device_flow(ctx),
    }
}

/// Open Google's file picker for `account` in the system browser, with the client the
/// account was made with (a picked file is the client's to read, so no other client
/// will do). The result is [`OAuthStatus::Picked`]; the account's tokens are not
/// changed. Needs Drive turned on for the account (`drive.file` granted).
pub fn start_picker(
    account: IdentityAccount,
    client: ResolvedClient,
    mstore: Arc<Store>,
    identity_store: Arc<Store>,
) -> Result<(String, OAuthStatus), String> {
    check_reauth_target(&account, "google")?;
    let granted = account.context.get("granted_scopes").and_then(|v| v.as_array());
    if !granted.is_some_and(|g| g.iter().any(|s| s.as_str() == Some(PICKER_SCOPE))) {
        return Err("turn Drive on for this account first: it hasn't granted the Drive permission".to_string());
    }
    let cfg = config_for("google").ok_or("unknown OAuth provider: google")?;
    let ctx = FlowCtx {
        cfg,
        client,
        target: FlowTarget::Existing(account),
        requested: vec![PICKER_SCOPE.to_string()],
        save_client: false,
        mstore,
        identity_store,
        open_system_browser: true,
        login_hint: None,
        session_id: None,
    };
    start_code_flow(ctx, None, true)
}

/// The client `account` was made with, secret included (its token blob keeps a copy, D8):
/// the picker has to run as that client.
pub async fn picker_client<S: TokenSecrets>(secrets: &S, account: &IdentityAccount) -> Result<ResolvedClient, String> {
    let (mode, client_id) = oauth_tokens::account_client(account)
        .ok_or("this account doesn't record which OAuth client it was made with: connect it again first")?;
    let mut client_secret = secrets.get(&account.id).await?.and_then(|raw| TokenBlob::parse(&raw)).and_then(|b| b.client_secret.clone());
    if client_secret.is_none() && mode == ClientMode::Builtin {
        client_secret = config_for(&account.provider).and_then(|cfg| builtin_secret_for(&cfg, &client_id));
    }
    Ok(ResolvedClient { client_id, client_secret, mode })
}

/// What a GitHub connect answers when the person isn't signed in to AgentMux Cloud: a code the UI
/// turns into "Sign in to AgentMux Cloud to connect GitHub" and a sign-in button, never a bare error
/// (`frontend/app/view/accounts/github-cloud-gate.ts` has the same string). GitHub through AgentMux's
/// own App is a Cloud feature (the Connect with GitHub design).
pub const NEEDS_CLOUD_SIGN_IN: &str = "needs-cloud-sign-in";

/// Whether a GitHub connect with AgentMux's own App has to stop because the person isn't signed
/// in to AgentMux Cloud. A client the person brought is their own App and costs us nothing.
fn needs_cloud_sign_in(provider: &str, cloud_signed_in: bool, client: &ResolvedClient) -> bool {
    provider == github_connect::PROVIDER && !cloud_signed_in && client.mode == ClientMode::Builtin
}

/// Why `requested` can't be asked on `client`, if it can't: AgentMux's own Google client asks only for the
/// services Google has approved for it in this build (`google_offered`). A client the person brought is
/// reviewed against their own project, so it is not limited. A Reconnect asks again for the scopes the account
/// already holds; that keeps a service on, it does not turn one on, so those are not checked.
fn scope_not_offered(provider: &str, requested: &[String], client: &ResolvedClient, target: &FlowTarget) -> Option<String> {
    if provider != "google" || client.mode != ClientMode::Builtin || client.client_id == super::gmail_early::CLIENT_ID {
        return None;
    }
    let held: Vec<&str> = match target {
        FlowTarget::Existing(acct) => acct
            .context
            .get("granted_scopes")
            .and_then(serde_json::Value::as_array)
            .map(|a| a.iter().filter_map(serde_json::Value::as_str).collect())
            .unwrap_or_default(),
        FlowTarget::New { .. } => Vec::new(),
    };
    let new: Vec<String> = requested.iter().filter(|s| !held.contains(&s.as_str())).cloned().collect();
    super::google_offered::first_not_offered(&new, &super::google_offered::offered())
}

/// Whether a GitHub connect goes through AgentMux Cloud's broker: the person is signed in to
/// AgentMux Cloud, and the flow runs with AgentMux's own App. The broker exchanges the code with
/// that App's secret, so a client the person brought or saved (their own app) can't be used with
/// it: that connect stays a device flow with their app.
fn runs_through_broker(provider: &str, cloud_signed_in: bool, client: &ResolvedClient) -> bool {
    provider == github_connect::PROVIDER && cloud_signed_in && client.mode == ClientMode::Builtin
}

/// A code flow whose exchange goes through the broker instead of the provider's token
/// endpoint.
struct BrokerLeg {
    replace: bool,
}

/// The broker's leg of a connect: the code and its PKCE verifier become the person's
/// grant, or the question of whether another GitHub user may replace the account's.
async fn broker_exchange(ctx: &FlowCtx, code: &str, verifier: &str, redirect_uri: &str, replace: bool) -> OAuthStatus {
    use crate::muxbus::github_broker;
    let who = match github_broker::caller(&ctx.mstore).await {
        Ok(who) => who,
        // A sign-in that lapsed since the connect began is the same question as none. The other
        // reasons ("not running yet", "the key can't be read") are not fixed by signing in.
        Err(e) if e.needs_sign_in() => return OAuthStatus::Failed { error: NEEDS_CLOUD_SIGN_IN.to_string() },
        Err(e) => return OAuthStatus::Failed { error: e.to_string() },
    };
    settle_grant(ctx, github_broker::exchange_code(http(), &who, code, verifier, redirect_uri, replace).await).await
}

/// What a code exchange's answer means for the flow: the person's grant becomes the account, or
/// another GitHub user than the account's is the question of whether they may replace it.
async fn settle_grant(
    ctx: &FlowCtx,
    answer: Result<crate::muxbus::github_broker::TokenGrant, crate::muxbus::github_broker::BrokerError>,
) -> OAuthStatus {
    use crate::muxbus::github_broker::BrokerError;
    match answer {
        Ok(grant) => complete(ctx, &github_connect::grant_json(&grant, chrono::Utc::now().timestamp_millis())).await,
        Err(BrokerError::UserMismatch { current, new }) => OAuthStatus::ConfirmUser {
            current_login: current.login,
            current_id: current.github_user_id,
            new_login: new.login,
            new_id: new.github_user_id,
        },
        Err(e) => OAuthStatus::Failed { error: e.to_string() },
    }
}

/// Whether this connect is a first one that can be done in one browser trip (spec §4.4): the broker has no
/// installation linked to the account yet, so GitHub's install page, which authorizes the person as it
/// installs, replaces the authorize page. A broker that can't be asked leaves the connect as it was.
async fn first_connect_in_one_trip(ctx: &FlowCtx) -> bool {
    use crate::muxbus::github_broker;
    let Ok(who) = github_broker::caller(&ctx.mstore).await else { return false };
    matches!(github_broker::installations(http(), &who).await, Ok(links) if links.is_empty())
}

/// How an install trip ended.
enum TripEnd {
    /// Nothing was started, so the usual authorize-page flow goes on.
    NotATrip,
    /// The person cancelled; nothing was written.
    Cancelled,
    Ended(OAuthStatus),
}

/// A first GitHub connect through the broker is one trip to GitHub's install page, not two. Whether this
/// was one, and so the whole flow: `false` leaves the usual authorize-page flow to go on.
async fn run_first_connect_trip(ctx: &FlowCtx, sid: &str, stop: &mut StopSignal, broker: Option<&BrokerLeg>) -> bool {
    if !broker.is_some_and(|leg| !leg.replace) || !first_connect_in_one_trip(ctx).await {
        return false;
    }
    match install_trip(ctx, sid, stop).await {
        TripEnd::NotATrip => false,
        TripEnd::Cancelled => true,
        TripEnd::Ended(status) => {
            manager().set_status(sid, status);
            true
        }
    }
}

/// The one-trip first connect: the install page opens instead of the authorize page, GitHub's callback
/// lands on the cloud relay (which the broker's `state` ties to this account), and the code that comes
/// back is the person's grant. The installation GitHub reports is then linked. Whatever goes wrong before
/// the browser opens (the broker or the relay can't be reached, or isn't set up for a trip) is no trip:
/// the usual flow goes on, as it did before.
async fn install_trip(ctx: &FlowCtx, sid: &str, stop: &mut StopSignal) -> TripEnd {
    use crate::identity::github_trip::{self, Polled};
    use crate::muxbus::github_broker;
    let fail = |error: String| TripEnd::Ended(OAuthStatus::Failed { error });
    let Ok(who) = github_broker::caller(&ctx.mstore).await else { return TripEnd::NotATrip };
    let issued = match github_broker::installation_state(http(), &who).await {
        // The broker says when it is set up for a trip (GitHub's callback goes to the relay): until then it
        // would be a page that never answers.
        Ok(issued) if issued.one_trip && super::github_installs::is_install_page(&issued.install_url) => issued,
        _ => return TripEnd::NotATrip,
    };
    let relay_base = crate::muxbus::relay::rest_base_url().trim_end_matches('/').to_string();
    let key = github_trip::relay_key(&issued.state);
    if let Err(e) = github_trip::register(http(), &relay_base, &key).await {
        tracing::warn!(target: "identity", error = %e, "identity.github: no one-trip connect, using the authorize page");
        return TripEnd::NotATrip;
    }
    let wanted = manager().set_status(sid, OAuthStatus::UrlAvailable { auth_url: issued.install_url.clone() });
    if wanted && ctx.open_system_browser {
        open_browser(&issued.install_url);
    }
    let (code, installation_id) = loop {
        tokio::select! {
            _ = stop.stopped() => return TripEnd::Cancelled,
            _ = tokio::time::sleep(Duration::from_secs(1)) => {}
        }
        match github_trip::poll_once(http(), &relay_base, &key).await {
            Polled::Pending => {}
            Polled::Ready { code, installation_id, .. } => break (code, installation_id),
            Polled::Failed(why) => return fail(callback_error_message(ctx.cfg.provider, &why)),
            Polled::Gone => return fail("this connection attempt expired or was completed elsewhere: connect again".to_string()),
        }
    };
    // From here the flow writes the account: a cancel that already happened wins.
    if !manager().begin_commit(sid) {
        return TripEnd::Cancelled;
    }
    let redirect_uri = github_trip::callback_uri(&relay_base);
    let grant = github_broker::exchange_trip_code(http(), &who, &code, &issued.state, &redirect_uri, false).await;
    let token = grant.as_ref().ok().map(|g| g.access_token.clone());
    let status = settle_grant(ctx, grant).await;
    if let (OAuthStatus::Success { .. }, Some(token)) = (&status, token) {
        // Best effort: the connect worked, and Settings → Accounts links it later (Check for installations).
        if let Err(e) = github_broker::link_installation(http(), &who, installation_id, &issued.state, &token).await {
            tracing::warn!(target: "identity", error = %e, installation_id, "identity.github: the one-trip connect's installation wasn't linked");
        }
    }
    TripEnd::Ended(status)
}

fn start_code_flow(ctx: FlowCtx, broker: Option<BrokerLeg>, picker: bool) -> Result<(String, OAuthStatus), String> {
    use tokio::io::AsyncWriteExt;
    use tokio::net::TcpListener;

    let pkce = pkce_pair();
    let state = random_state();

    let (session_id, mut stop) = manager().new_session_as(ctx.session_id.as_deref(), OAuthStatus::Pending);
    let sid = session_id.clone();

    tokio::spawn(async move {
        if stop.is_stopped() || run_first_connect_trip(&ctx, &sid, &mut stop, broker.as_ref()).await { return; }
        // Transient loopback listener on an OS-assigned ephemeral port. Use the
        // 127.0.0.1 literal (not "localhost") per RFC 8252 §7.3.
        let listener = match TcpListener::bind("127.0.0.1:0").await {
            Ok(l) => l,
            Err(e) => {
                manager().set_status(&sid, OAuthStatus::Failed { error: format!("bind failed: {e}") });
                return;
            }
        };
        let port = listener.local_addr().map(|a| a.port()).unwrap_or(0);
        let redirect_uri = format!("http://127.0.0.1:{port}/callback");

        let auth_url = consent_url(&ctx, picker, &redirect_uri, &state, &pkce.challenge);
        let wanted = manager().set_status(&sid, OAuthStatus::UrlAvailable { auth_url: auth_url.clone() });
        if wanted && ctx.open_system_browser { open_browser(&auth_url); }

        // Await the single inbound callback (the session timeout sweep bounds
        // total wait; this accept has its own guard too).
        // A cancel (or the timeout sweep) ends the wait and drops the listener.
        let accept = tokio::select! {
            _ = stop.stopped() => return,
            accept = tokio::time::timeout(SESSION_TIMEOUT, listener.accept()) => accept,
        };
        let mut stream = match accept {
            Ok(Ok((s, _))) => s,
            _ => {
                manager().set_status(&sid, OAuthStatus::Failed { error: "no callback received".into() });
                return;
            }
        };
        let req = read_request_line(&mut stream).await;
        let callback = parse_callback(&req);
        let _ = stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n<html><body>You can close this tab and return to AgentMux.</body></html>")
            .await;

        // CSRF: reject a callback whose state doesn't match (RFC 8252 §8.9).
        if callback.state.as_deref() != Some(state.as_str()) {
            manager().set_status(&sid, OAuthStatus::Failed { error: "state mismatch — possible CSRF, aborted".into() });
            return;
        }
        if let Some(code) = callback.error.as_deref() {
            manager().set_status(&sid, OAuthStatus::Failed { error: callback_error_message(ctx.cfg.provider, code) });
            return;
        }
        // The picker's answer is the files. A code that comes with them is exchanged only so
        // Google finishes the grant; its tokens are dropped (the account keeps its own).
        if picker {
            let file_ids = picked_ids(callback.picked_file_ids.as_deref());
            if let Some(code) = callback.code.clone() {
                let mut params = vec![
                    ("grant_type", "authorization_code".to_string()),
                    ("client_id", ctx.client.client_id.clone()),
                    ("code", code),
                    ("redirect_uri", redirect_uri.clone()),
                    ("code_verifier", pkce.verifier.clone()),
                ];
                if let Some(secret) = ctx.client.client_secret.as_ref() {
                    params.push(("client_secret", secret.clone()));
                }
                match exchange(ctx.cfg.token_url, &params).await {
                    Ok(tokens) => {
                        let user = match tokens.get("access_token").and_then(|v| v.as_str()) {
                            Some(t) => picker_user(t).await,
                            None => None,
                        };
                        if let Some(error) = picker_user_mismatch(account_email(&ctx).as_deref(), user.as_deref()) {
                            manager().set_status(&sid, OAuthStatus::Failed { error });
                            return;
                        }
                    }
                    Err(e) => {
                        tracing::warn!(target: "identity", error = %e, "identity.oauth: the picker's code wasn't exchanged; the picked files may still be usable");
                    }
                }
            }
            let account_id = match &ctx.target {
                FlowTarget::Existing(a) => a.id.clone(),
                FlowTarget::New { .. } => String::new(),
            };
            manager().set_status(&sid, OAuthStatus::Picked { account_id, file_ids });
            return;
        }
        let code = match callback.code {
            Some(c) => c,
            None => {
                manager().set_status(&sid, OAuthStatus::Failed { error: "no authorization code in callback".into() });
                return;
            }
        };

        // From here the flow writes the account: a cancel that already
        // happened wins and nothing is written; a later one is refused.
        if !manager().begin_commit(&sid) {
            return;
        }
        // Through the broker, which holds the App's client secret.
        if let Some(leg) = broker {
            let status = broker_exchange(&ctx, &code, &pkce.verifier, &redirect_uri, leg.replace).await;
            manager().set_status(&sid, status);
            return;
        }
        // Exchange the code (+ PKCE verifier) for tokens.
        let mut params = vec![
            ("grant_type", "authorization_code".to_string()),
            ("client_id", ctx.client.client_id.clone()),
            ("code", code),
            ("redirect_uri", redirect_uri),
            ("code_verifier", pkce.verifier.clone()),
        ];
        if let Some(secret) = ctx.client.client_secret.as_ref() {
            params.push(("client_secret", secret.clone()));
        }
        let status = match exchange(ctx.cfg.token_url, &params).await {
            Ok(json) => complete(&ctx, &json).await,
            Err(error) => OAuthStatus::Failed { error },
        };
        manager().set_status(&sid, status);
    });

    Ok((session_id, OAuthStatus::UrlAvailable { auth_url: String::new() }))
}

fn start_device_flow(ctx: FlowCtx) -> Result<(String, OAuthStatus), String> {
    let device_url = ctx.cfg.device_url.ok_or("provider has no device endpoint")?.to_string();
    let scopes = ctx.requested.join(" ");
    let (session_id, mut stop) = manager().new_session_as(ctx.session_id.as_deref(), OAuthStatus::Pending);
    let sid = session_id.clone();
    let client_id = ctx.client.client_id.clone();

    tokio::spawn(async move {
        if stop.is_stopped() {
            return;
        }
        // 1. Device authorization request.
        let params = [("client_id", client_id.clone()), ("scope", scopes)];
        let resp = match http().post(&device_url).header("Accept", "application/json").form(&params).send().await {
            Ok(r) => r,
            Err(e) => {
                manager().set_status(&sid, OAuthStatus::Failed { error: format!("device request failed: {e}") });
                return;
            }
        };
        let json: serde_json::Value = resp.json().await.unwrap_or_else(|_| serde_json::json!({}));
        let device_code = json.get("device_code").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let user_code = json.get("user_code").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let verification_uri = json
            .get("verification_uri")
            .and_then(|v| v.as_str())
            .unwrap_or("https://github.com/login/device")
            .to_string();
        let mut interval = json.get("interval").and_then(|v| v.as_u64()).unwrap_or(5);
        if device_code.is_empty() {
            manager().set_status(&sid, OAuthStatus::Failed { error: "no device_code in response".into() });
            return;
        }
        manager().set_status(&sid, OAuthStatus::CodeEmitted { user_code, verification_uri });

        // 2. Poll the token endpoint (RFC 8628 §3.4–3.5).
        loop {
            // A cancel (or the timeout sweep) ends the wait at once.
            tokio::select! {
                _ = stop.stopped() => return,
                _ = tokio::time::sleep(Duration::from_secs(interval)) => {}
            }
            // Stop if the session was cancelled / timed out by the manager.
            match manager().poll(&sid) {
                Some(s) if s.is_terminal() => return,
                None => return,
                _ => {}
            }
            let p = [
                ("client_id", client_id.clone()),
                ("device_code", device_code.clone()),
                ("grant_type", "urn:ietf:params:oauth:grant-type:device_code".to_string()),
            ];
            let r = match http().post(ctx.cfg.token_url).header("Accept", "application/json").form(&p).send().await {
                Ok(r) => r,
                Err(e) => {
                    manager().set_status(&sid, OAuthStatus::Failed { error: format!("poll failed: {e}") });
                    return;
                }
            };
            let j: serde_json::Value = r.json().await.unwrap_or_else(|_| serde_json::json!({}));
            if j.get("access_token").is_some() {
                // The token is in hand; a cancel that already happened wins and
                // nothing is written, a later one is refused.
                if !manager().begin_commit(&sid) {
                    return;
                }
                manager().set_status(&sid, complete(&ctx, &j).await);
                return;
            }
            match j.get("error").and_then(|v| v.as_str()) {
                Some("authorization_pending") => {}
                Some("slow_down") => interval += 5, // RFC 8628 §3.5
                Some("access_denied") => {
                    manager().set_status(&sid, OAuthStatus::Failed { error: "access denied".into() });
                    return;
                }
                Some("expired_token") | Some(_) => {
                    manager().set_status(&sid, OAuthStatus::Failed { error: "device code expired".into() });
                    return;
                }
                None => {}
            }
        }
    });

    Ok((session_id, OAuthStatus::CodeEmitted { user_code: String::new(), verification_uri: String::new() }))
}

/// The code exchange. A failure names the status and the OAuth `error` code,
/// never anything from the request.
async fn exchange(token_url: &str, params: &[(&str, String)]) -> Result<serde_json::Value, String> {
    let reply = oauth_tokens::LiveHttp
        .post_form(token_url, params)
        .await
        .map_err(|e| format!("token exchange failed: {e}"))?;
    if !(200..300).contains(&reply.status) {
        return Err(match reply.error_code() {
            Some(code) => format!("token endpoint returned {} ({code})", reply.status),
            None => format!("token endpoint returned {}", reply.status),
        });
    }
    Ok(reply.body)
}

/// What the provider sent back to the loopback listener.
#[derive(Debug, Default, PartialEq, Eq)]
struct Callback {
    code: Option<String>,
    state: Option<String>,
    /// The OAuth `error` (RFC 6749 §4.1.2.1), kept to `[a-z_]`.
    error: Option<String>,
    /// Google's picker: the ids of the files the person picked, comma separated.
    picked_file_ids: Option<String>,
}

/// The most files one pick returns.
const MAX_PICKED: usize = 100;

/// Drive file ids from the picker's `picked_file_ids`: letters, digits, `-` and `_` only.
fn picked_ids(raw: Option<&str>) -> Vec<String> {
    raw.unwrap_or("")
        .split(',')
        .map(str::trim)
        .filter(|id| !id.is_empty() && id.len() <= 128 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'))
        .take(MAX_PICKED)
        .map(str::to_string)
        .collect()
}

/// Extract `code`, `state` and `error` from a raw HTTP request line
/// `GET /callback?code=...&state=... HTTP/1.1`.
fn parse_callback(req: &str) -> Callback {
    let first = req.lines().next().unwrap_or("");
    let path = first.split_whitespace().nth(1).unwrap_or("");
    let query = path.split('?').nth(1).unwrap_or("");
    let mut out = Callback::default();
    for pair in query.split('&') {
        let mut it = pair.splitn(2, '=');
        match (it.next(), it.next()) {
            (Some("code"), Some(v)) => out.code = Some(percent_decode(v)),
            (Some("state"), Some(v)) => out.state = Some(percent_decode(v)),
            (Some("picked_file_ids"), Some(v)) => out.picked_file_ids = Some(percent_decode(v)),
            (Some("error"), Some(v)) => {
                let clean: String = percent_decode(v)
                    .chars()
                    .filter(|c| c.is_ascii_lowercase() || *c == '_')
                    .take(64)
                    .collect();
                out.error = Some(if clean.is_empty() { "unknown_error".to_string() } else { clean });
            }
            _ => {}
        }
    }
    out
}

/// The sentence a flow fails with when the provider answered with an error.
fn callback_error_message(provider: &str, code: &str) -> String {
    match code {
        "access_denied" => "access denied: the consent screen was cancelled or declined".to_string(),
        "admin_policy_enforced" => format!(
            "blocked by your organization: a {provider} Workspace administrator doesn't allow this app \
             (admin_policy_enforced). Ask the administrator to allow it, or use a Workspace internal client."
        ),
        other => format!("{provider} refused the sign-in ({other})"),
    }
}

fn percent_decode(s: &str) -> String {
    let bytes = s.replace('+', " ");
    let bytes = bytes.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(b) = u8::from_str_radix(&String::from_utf8_lossy(&bytes[i + 1..i + 3]), 16) {
                out.push(b);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

#[cfg(test)]
#[path = "oauth_client_tests.rs"]
mod tests;

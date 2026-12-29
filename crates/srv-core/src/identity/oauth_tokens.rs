// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What srv does with a service-OAuth account's tokens once it has them:
//! read the keychain blob, take the account's email from the ID token,
//! refresh near expiry, revoke on delete, and keep the user's own OAuth
//! client (BYO) in the keychain.
//! docs/specs/SPEC_GOOGLE_CONNECTORS_GMAIL_CALENDAR_DRIVE_2026_10_14.md G0
//! (§2.1's gaps, §3.1, D2, D8).
//!
//! The flow that obtains the tokens is `oauth_client`. Every network call
//! here goes through [`OAuthHttp`] and every keychain call through
//! [`TokenSecrets`], so tests stub both and never reach Google.
//!
//! No token, refresh token, client secret or ID token is ever logged, put in
//! an error string, or returned over RPC: errors carry an HTTP status and the
//! provider's `error` code, nothing from the request.

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex, OnceLock};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, Zeroizing};

use crate::backend::storage::store::{IdentityAccount, SecretRef, Store};
use crate::identity::oauth_client::ServiceOAuthConfig;

/// Refresh an access token this many seconds before it expires.
pub const REFRESH_MARGIN_SECS: i64 = 60;

/// The account status a refresh answered with `invalid_grant` leaves behind.
/// The Connectors card shows it as "Reconnect needed" (identity-manager.tsx).
pub const STATUS_NEEDS_REAUTH: &str = "needs_reauth";

/// The start of every error that means "reconnect, don't retry".
pub const RECONNECT_NEEDED: &str = "Reconnect needed";

// ── The keychain blob ───────────────────────────────────────────────────────

/// An OAuth account's keychain entry: `{access_token, refresh_token,
/// expires_at}` as JSON, plus the client secret of a BYO client that has one,
/// so a refresh uses the same client the account was made with (D8) even
/// after the saved BYO client is cleared or replaced.
#[derive(Clone, Serialize, Deserialize)]
pub struct TokenBlob {
    pub access_token: String,
    #[serde(default)]
    pub refresh_token: Option<String>,
    /// Unix seconds; 0 when the provider gave no lifetime (never refreshed).
    #[serde(default)]
    pub expires_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_secret: Option<String>,
}

impl std::fmt::Debug for TokenBlob {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TokenBlob")
            .field("refresh_token", &self.refresh_token.as_ref().map(|_| "<redacted>"))
            .field("expires_at", &self.expires_at)
            .finish_non_exhaustive()
    }
}

impl Drop for TokenBlob {
    fn drop(&mut self) {
        self.access_token.zeroize();
        if let Some(r) = self.refresh_token.as_mut() {
            r.zeroize();
        }
        if let Some(s) = self.client_secret.as_mut() {
            s.zeroize();
        }
    }
}

impl TokenBlob {
    /// The blob in a stored secret, or `None` for a plain secret (an API key
    /// or PAT), which is not JSON or has no `access_token`.
    pub fn parse(secret: &str) -> Option<TokenBlob> {
        let trimmed = secret.trim_start();
        if !trimmed.starts_with('{') {
            return None;
        }
        let blob: TokenBlob = serde_json::from_str(trimmed).ok()?;
        (!blob.access_token.is_empty()).then_some(blob)
    }

    /// The blob for a token endpoint's answer. A refresh that returns no
    /// `refresh_token` keeps `previous_refresh` (RFC 6749 §6).
    pub fn from_token_response(
        json: &serde_json::Value,
        now: i64,
        previous_refresh: Option<&str>,
        client_secret: Option<&str>,
    ) -> Result<TokenBlob, String> {
        let access_token = json
            .get("access_token")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .ok_or("the token response carried no access token")?;
        let expires_in = json.get("expires_in").and_then(|v| v.as_i64()).unwrap_or(0);
        let refresh_token = json
            .get("refresh_token")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .or(previous_refresh)
            .map(str::to_string);
        Ok(TokenBlob {
            access_token: access_token.to_string(),
            refresh_token,
            expires_at: if expires_in > 0 { now + expires_in } else { 0 },
            client_secret: client_secret.map(str::to_string),
        })
    }

    pub fn to_json(&self) -> Zeroizing<String> {
        Zeroizing::new(serde_json::to_string(self).unwrap_or_default())
    }

    /// Whether the access token expires within [`REFRESH_MARGIN_SECS`].
    pub fn needs_refresh(&self, now: i64) -> bool {
        self.expires_at > 0 && now >= self.expires_at - REFRESH_MARGIN_SECS
    }
}

/// The value to use as a token for a stored secret: the `access_token` of an
/// OAuth blob, or the secret itself when it is a plain key. An OAuth-connected
/// GitHub account used to reach agents as `GH_TOKEN='{"access_token":…}'`
/// (spec §2.3).
pub fn bearer_value(mut secret: String) -> String {
    match TokenBlob::parse(&secret) {
        Some(blob) => {
            secret.zeroize();
            blob.access_token.clone()
        }
        None => secret,
    }
}

// ── Scopes ──────────────────────────────────────────────────────────────────

/// The scopes a token response granted. Google, Microsoft and Slack separate
/// them with spaces, GitHub with commas. RFC 6749 §5.1 lets a server omit
/// `scope` when it granted exactly what was asked, so then it is `requested`.
pub fn granted_scopes(token_response: &serde_json::Value, requested: &[String]) -> Vec<String> {
    let Some(raw) = token_response.get("scope").and_then(|v| v.as_str()) else {
        return requested.to_vec();
    };
    let mut out: Vec<String> = Vec::new();
    for s in raw.split(|c: char| c.is_whitespace() || c == ',').filter(|s| !s.is_empty()) {
        if !out.iter().any(|o| o == s) {
            out.push(s.to_string());
        }
    }
    out
}

/// The full name Google answers with for a short scope it accepts.
fn canonical_scope(scope: &str) -> &str {
    match scope {
        "email" => "https://www.googleapis.com/auth/userinfo.email",
        "profile" => "https://www.googleapis.com/auth/userinfo.profile",
        other => other,
    }
}

/// What was asked for and not granted: the user can untick any scope on
/// Google's consent screen (granular consent, spec §3.1). `email` and
/// `profile` match the full names Google returns for them.
pub fn missing_scopes(requested: &[String], granted: &[String]) -> Vec<String> {
    requested
        .iter()
        .filter(|r| !granted.iter().any(|g| canonical_scope(g) == canonical_scope(r)))
        .cloned()
        .collect()
}

// ── The ID token ────────────────────────────────────────────────────────────

/// What srv keeps from an ID token. Not secret.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IdTokenClaims {
    pub email: Option<String>,
    pub email_verified: bool,
    /// The provider's stable user id (`sub`).
    pub subject: Option<String>,
}

/// Read an ID token's claims. It came straight from the token endpoint over
/// TLS, so per OIDC Core §3.1.3.7 (6) the TLS server check stands in for the
/// signature; the issuer, audience and expiry are still checked. Errors never
/// quote the token.
pub fn id_token_claims(
    id_token: &str,
    issuers: &[&str],
    client_id: &str,
    now: i64,
) -> Result<IdTokenClaims, String> {
    let mut parts = id_token.split('.');
    let (Some(_header), Some(payload), Some(_sig), None) = (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err("the ID token is not a JWT".to_string());
    };
    let bytes = URL_SAFE_NO_PAD
        .decode(payload.trim_end_matches('='))
        .map_err(|_| "the ID token's payload is not base64url".to_string())?;
    let claims: serde_json::Value =
        serde_json::from_slice(&bytes).map_err(|_| "the ID token's payload is not JSON".to_string())?;

    let iss = claims.get("iss").and_then(|v| v.as_str()).unwrap_or("");
    if !issuers.contains(&iss) {
        return Err(format!("the ID token's issuer is not one of {issuers:?}"));
    }
    let aud_ok = match claims.get("aud") {
        Some(serde_json::Value::String(a)) => a == client_id,
        Some(serde_json::Value::Array(a)) => {
            // Several audiences: ours must be one, and `azp` must name us.
            a.iter().any(|v| v.as_str() == Some(client_id))
                && claims.get("azp").and_then(|v| v.as_str()) == Some(client_id)
        }
        _ => false,
    };
    if !aud_ok {
        return Err("the ID token was issued for another client".to_string());
    }
    // Five minutes of clock skew.
    if let Some(exp) = claims.get("exp").and_then(|v| v.as_i64()) {
        if now > exp + 300 {
            return Err("the ID token has expired".to_string());
        }
    }
    let text = |k: &str| claims.get(k).and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    let email_verified = match claims.get("email_verified") {
        Some(serde_json::Value::Bool(b)) => *b,
        Some(serde_json::Value::String(s)) => s == "true",
        _ => false,
    };
    Ok(IdTokenClaims { email: text("email"), email_verified, subject: text("sub") })
}

// ── HTTP and keychain seams ─────────────────────────────────────────────────

/// A provider's HTTP answer: the status and the JSON body (`{}` when the body
/// isn't JSON). A token response's body holds tokens, so `Debug` shows only
/// the status and the OAuth error code.
#[derive(Clone)]
pub struct HttpReply {
    pub status: u16,
    pub body: serde_json::Value,
}

impl std::fmt::Debug for HttpReply {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HttpReply").field("status", &self.status).field("error", &self.error_code()).finish_non_exhaustive()
    }
}

impl HttpReply {
    fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }
    /// The OAuth `error` code (RFC 6749 §5.2), kept to `[a-z_]` so nothing
    /// else from a body reaches a message.
    pub fn error_code(&self) -> Option<String> {
        let code = self.body.get("error")?.as_str()?;
        let clean: String = code.chars().filter(|c| c.is_ascii_lowercase() || *c == '_').take(64).collect();
        (!clean.is_empty()).then_some(clean)
    }
}

/// The calls srv makes to a provider's OAuth endpoints.
pub trait OAuthHttp: Sync {
    fn post_form(&self, url: &str, params: &[(&str, String)]) -> impl Future<Output = Result<HttpReply, String>> + Send;
    fn get_bearer(&self, url: &str, token: &str) -> impl Future<Output = Result<HttpReply, String>> + Send;
}

/// [`OAuthHttp`] over the network.
pub struct LiveHttp;

impl OAuthHttp for LiveHttp {
    async fn post_form(&self, url: &str, params: &[(&str, String)]) -> Result<HttpReply, String> {
        let resp = crate::identity::oauth_client::http()
            .post(url)
            .header("Accept", "application/json")
            .form(params)
            .send()
            .await
            .map_err(|e| format!("request failed: {}", e.without_url()))?;
        let status = resp.status().as_u16();
        let body = resp.json().await.unwrap_or_else(|_| serde_json::json!({}));
        Ok(HttpReply { status, body })
    }

    async fn get_bearer(&self, url: &str, token: &str) -> Result<HttpReply, String> {
        let resp = crate::identity::oauth_client::http()
            .get(url)
            .bearer_auth(token)
            .send()
            .await
            .map_err(|e| format!("request failed: {}", e.without_url()))?;
        let status = resp.status().as_u16();
        let body = resp.json().await.unwrap_or_else(|_| serde_json::json!({}));
        Ok(HttpReply { status, body })
    }
}

/// Reads and writes of an account's connector tokens.
pub trait TokenSecrets: Sync {
    fn get(&self, account_id: &str) -> impl Future<Output = Result<Option<Zeroizing<String>>, String>> + Send;
    fn put(&self, account_id: &str, value: &str) -> impl Future<Output = Result<(), String>> + Send;
    /// Write the token after a refresh. Unlike [`put`], a pair that could only be kept in memory (no
    /// sealed row and the OS write failed) is not an error: the provider may already have rotated the
    /// refresh token, so the new access token is used and the write is retried on the next read.
    fn put_for_refresh(&self, account_id: &str, value: &str) -> impl Future<Output = Result<(), String>> + Send {
        self.put(account_id, value)
    }
}

/// The identity store (`shared/identity-store.db`) holding sealed connector tokens, attached once at
/// startup. `None` in a test or a process with no store: the `secret_store` path is used as before.
static CONNECTOR_STORE: OnceLock<Arc<Store>> = OnceLock::new();

/// Attach the identity store the sealed connector tokens live in. Called once at startup, before any
/// connector reads a token.
pub fn attach_store(store: Arc<Store>) {
    let _ = CONNECTOR_STORE.set(store);
}

fn connector_store() -> Option<&'static Arc<Store>> {
    CONNECTOR_STORE.get()
}

/// The providers `oauth_client::config_for` serves: their saved BYO clients are the rows the boot
/// pass looks for. A provider added there must be added here too.
const SERVICE_PROVIDERS: [&str; 4] = ["google", "microsoft", "github", "slack"];

async fn os_get(account_id: String) -> Result<Option<Zeroizing<String>>, String> {
    tokio::task::spawn_blocking(move || crate::identity::secret_store::get_optional(&account_id))
        .await
        .map_err(|e| format!("keychain task: {e}"))?
}

async fn os_delete(account_id: String) {
    let _ = tokio::task::spawn_blocking(move || crate::identity::secret_store::delete(&account_id)).await;
}

async fn os_put(account_id: &str, value: &str) -> Result<(), String> {
    let (id, secret) = (account_id.to_string(), Zeroizing::new(value.to_string()));
    tokio::task::spawn_blocking(move || crate::identity::secret_store::put(&id, &secret))
        .await
        .map_err(|e| format!("keychain task: {e}"))?
}

async fn sealed_token_load(store: Arc<Store>, account_id: String) -> Result<Option<String>, String> {
    tokio::task::spawn_blocking(move || store.connector_token_load(&account_id))
        .await
        .map_err(|e| format!("connector secret task: {e}"))?
        .map_err(|e| e.to_string())
}

async fn sealed_token_save(store: Arc<Store>, account_id: String, value: String) -> Result<bool, String> {
    tokio::task::spawn_blocking(move || store.connector_token_save(&account_id, &value))
        .await
        .map_err(|e| format!("connector secret task: {e}"))?
        .map_err(|e| e.to_string())
}

async fn sealed_token_exists(store: Arc<Store>, account_id: String) -> Result<bool, String> {
    tokio::task::spawn_blocking(move || store.connector_token_exists(&account_id))
        .await
        .map_err(|e| format!("connector secret task: {e}"))?
        .map_err(|e| e.to_string())
}

async fn sealed_token_insert(store: Arc<Store>, account_id: String, value: String) -> Result<bool, String> {
    tokio::task::spawn_blocking(move || store.connector_token_insert(&account_id, &value))
        .await
        .map_err(|e| format!("connector secret task: {e}"))?
        .map_err(|e| e.to_string())
}

/// A token pair a refresh (or a connect) produced but could not persist, kept for the process so the
/// new short-lived token is used and the pair (whose refresh token the provider may already have
/// rotated) is retried instead of being dropped. Never a fallback to the previous refresh token.
static PENDING: std::sync::LazyLock<Mutex<HashMap<String, Zeroizing<String>>>> =
    std::sync::LazyLock::new(|| Mutex::new(HashMap::new()));

/// Serializes token writes (a strict or refresh save, and a pending retry) so a delayed retry of an
/// older pending pair cannot overwrite a newer pair a refresh saved meanwhile. Lock order, when both
/// are held: a refresh holds its per-account refresh lock and then takes this one; nothing holding
/// this lock waits for a refresh lock.
static TOKEN_WRITE_LOCK: std::sync::LazyLock<tokio::sync::Mutex<()>> =
    std::sync::LazyLock::new(|| tokio::sync::Mutex::new(()));

/// Drops the token pairs kept only in memory because they could not be sealed (a restore of a Vault key
/// starts again from the sealed rows).
pub fn clear_pending() {
    PENDING.lock().unwrap_or_else(|e| e.into_inner()).clear();
}

/// Register a token blob's secrets individually, so a transcript holding just one of them (not the
/// whole JSON string) is still withheld.
fn withhold_blob(raw: &str) {
    if let Some(blob) = TokenBlob::parse(raw) {
        crate::backend::transcript::withhold::register(&blob.access_token);
        if let Some(refresh) = blob.refresh_token.as_deref() {
            crate::backend::transcript::withhold::register(refresh);
        }
        if let Some(secret) = blob.client_secret.as_deref() {
            crate::backend::transcript::withhold::register(secret);
        }
    }
}

/// Delete an account's sealed connector token, when the identity store is attached. Blocking and
/// best effort: account deletion must never be blocked by a token row. The `secret_store` copy is
/// deleted by the caller, as before.
pub fn delete_sealed_connector_token(account_id: &str) {
    PENDING.lock().unwrap_or_else(|e| e.into_inner()).remove(account_id);
    let Some(store) = connector_store() else { return };
    if let Err(e) = store.connector_token_delete(account_id) {
        tracing::warn!(account_id, error = %e, "identity.delete: the sealed connector token could not be removed");
    }
}

/// Move every connector secret out of `secret_store` into a sealed row, at startup, where the store
/// it lives in may be read at boot at all (no locked Secret Service, no macOS build other than the
/// installed one; [`crate::backend::storage::may_run_boot_pass`]). A secret nobody reads still moves,
/// and the same verified order as a read applies (seal, read back, then delete the OS entry). The
/// Vault key is asked for by the boot rule the other passes use, with the pending OS entries counted
/// as plaintext. Best effort: a failure leaves that OS entry where it was and the next read tries
/// again. Returns how many moved.
pub fn migrate_legacy_connector_tokens(id_store: &Store, identity_store: &Store) -> usize {
    if !crate::backend::storage::may_run_boot_pass() {
        return 0;
    }
    // The account list is read from the primary store: the identity store's mirror is not guaranteed
    // complete. The sealed rows themselves live in the identity store.
    let Ok(accounts) = id_store.identity_list(None) else { return 0 };
    let mut account_values: Vec<(String, Zeroizing<String>)> = Vec::new();
    for account in accounts {
        if account.kind != "oauth" || !matches!(account.secret_ref, SecretRef::Keychain { .. }) {
            continue;
        }
        // A sealed row written by this build is the newer value. A sealed row that does not open is
        // fail-closed: never overwrite it with the OS copy, and leave the OS entry alone. An OS entry
        // beside a sealed row that opens is a leftover (a delete that failed): remove it.
        match identity_store.connector_token_load(&account.id) {
            Ok(Some(_)) => {
                let _ = crate::identity::secret_store::delete(&account.id);
                continue;
            }
            Ok(None) => {}
            Err(_) => continue,
        }
        if let Ok(Some(value)) = crate::identity::secret_store::get_optional(&account.id) {
            account_values.push((account.id, value));
        }
    }
    let mut client_values: Vec<(&'static str, Zeroizing<String>)> = Vec::new();
    for provider in SERVICE_PROVIDERS {
        match identity_store.connector_client_load(provider) {
            Ok(Some(_)) => {
                let _ = crate::identity::secret_store::delete(&saved_client_key(provider));
                continue;
            }
            Ok(None) => {}
            Err(_) => continue,
        }
        if let Ok(Some(value)) = crate::identity::secret_store::get_optional(&saved_client_key(provider)) {
            client_values.push((provider, value));
        }
    }
    // The key may be made only by the same rule as every other boot pass, and only when there is
    // plaintext to seal: a tokens-only machine gets the key here where that is allowed.
    let pending = (account_values.len() + client_values.len()) as i64;
    let _ = crate::backend::storage::boot_key(identity_store, pending, identity_store.sealed_connector_secret_count(), "connector secrets");
    let mut moved = 0usize;
    for (id, value) in account_values {
        match identity_store.connector_token_insert(&id, &value) {
            Ok(true) => {
                let _ = crate::identity::secret_store::delete(&id);
                moved += 1;
            }
            Ok(false) => {}
            Err(e) => {
                tracing::warn!(account_id = %id, error = %e, "connector secrets: the boot migration write failed; the OS entry stays")
            }
        }
    }
    for (provider, value) in client_values {
        match identity_store.connector_client_insert(provider, &value) {
            Ok(true) => {
                let _ = crate::identity::secret_store::delete(&saved_client_key(provider));
                moved += 1;
            }
            Ok(false) => {}
            Err(e) => {
                tracing::warn!(provider, error = %e, "connector clients: the boot migration write failed; the OS entry stays")
            }
        }
    }
    moved
}

/// [`TokenSecrets`] over the sealed connector tokens in the identity store. A sealed row written by
/// this build wins over an OS entry beside it (that entry is a leftover from a delete that failed, or
/// an older build's write: the read removes it and the next read retries if that fails); a sealed row
/// that does not open is an error and the OS entry is never touched. An OS entry with no sealed row is
/// moved on the read (seal, read back, then delete it). Off the async workers, because the store and
/// the keychain both block.
pub struct ConnectorTokens;

/// What [`save_token`] managed to do with a token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SaveOutcome {
    /// Sealed in the identity store, or in the OS secret store.
    Persisted,
    /// Neither store took it: the pair is only in memory (`PENDING`), retried on the next read.
    Pending,
}

/// Keep a pair that could not be stored in the process pending map (checked first by the next read).
fn keep_pending(account_id: &str, value: &str) {
    PENDING
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(account_id.to_string(), Zeroizing::new(value.to_string()));
}

async fn save_token(account_id: &str, value: &str) -> SaveOutcome {
    // The new secrets must be withheld even before the next read (a refresh returns the access token
    // right away; an agent's output could carry it).
    withhold_blob(value);
    let _write = TOKEN_WRITE_LOCK.lock().await;
    if let Some(store) = connector_store() {
        match sealed_token_save(store.clone(), account_id.to_string(), value.to_string()).await {
            Ok(true) => {
                // The OS copy is stale now; a failed delete is retried by the next read, which prefers
                // the sealed row.
                os_delete(account_id.to_string()).await;
                PENDING.lock().unwrap_or_else(|e| e.into_inner()).remove(account_id);
                return SaveOutcome::Persisted;
            }
            Ok(false) => {
                // No sealed row was written. The OS store is a fallback only for an account with no
                // sealed row at all: a sealed row that stays behind is what a later read trusts, and
                // a newer OS copy beside it would be ignored and removed.
                match sealed_token_exists(store.clone(), account_id.to_string()).await {
                    Ok(false) => {}
                    _ => {
                        keep_pending(account_id, value);
                        return SaveOutcome::Pending;
                    }
                }
            }
            Err(e) => {
                // The database refused the write (busy, full): the old sealed row, if any, is still
                // there. Writing the OS store instead would put the new pair under a row a read
                // prefers; keeping it pending makes the next read answer with it and retry.
                tracing::warn!(account_id, error = %e, "connector secrets: the sealed save failed; keeping the new token pending");
                keep_pending(account_id, value);
                return SaveOutcome::Pending;
            }
        }
    }
    let outcome = os_put(account_id, value).await;
    match outcome {
        Ok(()) => {
            PENDING.lock().unwrap_or_else(|e| e.into_inner()).remove(account_id);
            SaveOutcome::Persisted
        }
        Err(e) => {
            keep_pending(account_id, value);
            tracing::warn!(account_id, error = %e, "connector secrets: the new token could not be persisted; kept in memory for a retry");
            SaveOutcome::Pending
        }
    }
}

impl TokenSecrets for ConnectorTokens {
    async fn get(&self, account_id: &str) -> Result<Option<Zeroizing<String>>, String> {
        let store = connector_store().cloned();
        // A pair that could not be persisted is the newest: answer with it and retry the write first.
        // Under the token write lock, re-read the pending map: this request may have waited while another
        // persisted the pair or saved a newer refresh result; the newest pending value is the one to retry.
        if PENDING.lock().unwrap_or_else(|e| e.into_inner()).contains_key(account_id) {
            let _write = TOKEN_WRITE_LOCK.lock().await;
            let current = PENDING.lock().unwrap_or_else(|e| e.into_inner()).get(account_id).cloned();
            if let Some(current) = current {
                let mut persisted = false;
                if let Some(store) = store.clone() {
                    if sealed_token_save(store.clone(), account_id.to_string(), current.to_string()).await.unwrap_or(false) {
                        os_delete(account_id.to_string()).await;
                        persisted = true;
                    } else if sealed_token_exists(store, account_id.to_string()).await == Ok(false)
                        && os_put(account_id, &current).await.is_ok()
                    {
                        // No Vault key is readable and there is no sealed row to shadow: retry the OS store.
                        persisted = true;
                    }
                } else if os_put(account_id, &current).await.is_ok() {
                    persisted = true;
                }
                if persisted {
                    PENDING.lock().unwrap_or_else(|e| e.into_inner()).remove(account_id);
                }
                withhold_blob(&current);
                return Ok(Some(current));
            }
            // Persisted or replaced while we waited: read the stored row below.
        }
        if let Some(store) = store {
            // The sealed row is the authority. A sealed row that does not open is an error: the OS
            // entry (which may be a stale copy) is never consulted in that case.
            match sealed_token_load(store, account_id.to_string()).await {
                Ok(Some(value)) => {
                    // An OS entry beside a sealed row is a leftover: remove it (the next read retries).
                    os_delete(account_id.to_string()).await;
                    withhold_blob(&value);
                    return Ok(Some(Zeroizing::new(value)));
                }
                Ok(None) => {}
                Err(e) => return Err(e),
            }
        }
        // No sealed row: an OS entry is the older copy, moved into the sealed store on this read. The
        // write is insert-if-absent: two concurrent first reads must not let the slower one overwrite
        // a newer pair the other wrote (and maybe refreshed) in between.
        if let Some(value) = os_get(account_id.to_string()).await? {
            if let Some(store) = connector_store() {
                match sealed_token_insert(store.clone(), account_id.to_string(), value.to_string()).await {
                    Ok(true) => os_delete(account_id.to_string()).await,
                    Ok(false) => match sealed_token_load(store.clone(), account_id.to_string()).await {
                        // Another reader wrote the sealed row first: it is the authority, never this
                        // older OS copy.
                        Ok(Some(sealed)) => {
                            os_delete(account_id.to_string()).await;
                            withhold_blob(&sealed);
                            return Ok(Some(Zeroizing::new(sealed)));
                        }
                        // No key was readable and nothing was written: still unmigrated.
                        Ok(None) => {}
                        // A row exists and does not open: fail-closed.
                        Err(e) => return Err(e),
                    },
                    Err(e) => {
                        tracing::warn!(account_id, error = %e, "connector secrets: the migration write failed; the OS entry stays")
                    }
                }
            }
            withhold_blob(&value);
            return Ok(Some(value));
        }
        Ok(None)
    }

    async fn put(&self, account_id: &str, value: &str) -> Result<(), String> {
        match save_token(account_id, value).await {
            SaveOutcome::Persisted => Ok(()),
            // The caller is a connect, not a refresh: the pair is only in memory, so report the
            // failure instead of a connected account that is lost at restart.
            SaveOutcome::Pending => Err(format!(
                "the token for account {account_id} could not be saved on this machine; it is kept in memory until the next read, so connect the account again if it is lost"
            )),
        }
    }

    async fn put_for_refresh(&self, account_id: &str, value: &str) -> Result<(), String> {
        let _ = save_token(account_id, value).await;
        Ok(())
    }
}

// ── Which client an account was made with (D8) ──────────────────────────────

/// Where an account's OAuth client came from: AgentMux's own, the user's own,
/// or the user's own created as an "Internal" Workspace app.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ClientMode {
    #[default]
    Builtin,
    Byo,
    Workspace,
}

impl ClientMode {
    pub fn as_str(self) -> &'static str {
        match self {
            ClientMode::Builtin => "builtin",
            ClientMode::Byo => "byo",
            ClientMode::Workspace => "workspace",
        }
    }

    /// A user-supplied client's mode from the RPC's `clientMode`.
    pub fn parse_user(s: Option<&str>) -> Result<ClientMode, String> {
        match s.unwrap_or("byo") {
            "" | "byo" => Ok(ClientMode::Byo),
            "workspace" => Ok(ClientMode::Workspace),
            other => Err(format!("unknown client mode '{other}' (byo or workspace)")),
        }
    }
}

/// The client an account was made with, as recorded in its context
/// (`context.oauth_client`). The client id isn't secret.
pub fn account_client(account: &IdentityAccount) -> Option<(ClientMode, String)> {
    let c = account.context.get("oauth_client")?;
    let id = c.get("client_id")?.as_str().filter(|s| !s.is_empty())?;
    let mode = c
        .get("mode")
        .and_then(|m| serde_json::from_value(m.clone()).ok())
        .unwrap_or_default();
    Some((mode, id.to_string()))
}

// ── The user's own client, saved in the keychain (D8) ───────────────────────

/// A BYO OAuth client saved for a provider, reused by later connects.
#[derive(Clone, Serialize, Deserialize)]
pub struct SavedClient {
    pub client_id: String,
    #[serde(default)]
    pub client_secret: Option<String>,
    #[serde(default)]
    pub mode: ClientMode,
}

impl std::fmt::Debug for SavedClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SavedClient")
            .field("client_id", &self.client_id)
            .field("client_secret", &self.client_secret.as_ref().map(|_| "<redacted>"))
            .field("mode", &self.mode)
            .finish()
    }
}

impl Drop for SavedClient {
    fn drop(&mut self) {
        if let Some(s) = self.client_secret.as_mut() {
            s.zeroize();
        }
    }
}

/// The keychain entry a provider's saved client lives in.
pub fn saved_client_key(provider: &str) -> String {
    format!("oauth-client:{provider}")
}

/// The client saved for `provider`, if any. Blocking (keychain or the sealed store). A sealed row
/// wins; a leftover OS entry beside it is removed, and with no sealed row an OS entry is moved into
/// the sealed store on the read (insert-if-absent, so a concurrent save is never overwritten).
pub fn load_saved_client(provider: &str) -> Result<Option<SavedClient>, String> {
    if let Some(store) = connector_store() {
        if let Some(raw) = store.connector_client_load(provider).map_err(|e| e.to_string())? {
            let _ = crate::identity::secret_store::delete(&saved_client_key(provider));
            let client = parse_saved_client(&raw);
            withhold_client(&client);
            return Ok(client);
        }
    }
    let Some(raw) = crate::identity::secret_store::get_optional(&saved_client_key(provider))? else {
        return Ok(None);
    };
    if let Some(store) = connector_store() {
        match store.connector_client_insert(provider, &raw) {
            Ok(true) => {
                let _ = crate::identity::secret_store::delete(&saved_client_key(provider));
            }
            Ok(false) => {
                // Another writer saved a sealed row first: it is the authority, never this older OS
                // copy. A row that does not open is an error.
                if let Some(sealed) = store.connector_client_load(provider).map_err(|e| e.to_string())? {
                    let _ = crate::identity::secret_store::delete(&saved_client_key(provider));
                    let client = parse_saved_client(&sealed);
                    withhold_client(&client);
                    return Ok(client);
                }
            }
            Err(e) => tracing::warn!(provider, error = %e, "connector clients: the migration write failed; the OS entry stays"),
        }
    }
    let client = parse_saved_client(&raw);
    withhold_client(&client);
    Ok(client)
}

/// Register a saved client's secret alone, so a transcript holding just that value is withheld too.
fn withhold_client(client: &Option<SavedClient>) {
    if let Some(secret) = client.as_ref().and_then(|c| c.client_secret.as_deref()) {
        crate::backend::transcript::withhold::register(secret);
    }
}

fn parse_saved_client(raw: &str) -> Option<SavedClient> {
    serde_json::from_str::<SavedClient>(raw).ok().filter(|c| !c.client_id.is_empty())
}

/// Save `client` for `provider`, replacing any saved before. Blocking.
pub fn save_client(provider: &str, client: &SavedClient) -> Result<(), String> {
    let json = Zeroizing::new(serde_json::to_string(client).map_err(|e| e.to_string())?);
    if let Some(secret) = client.client_secret.as_deref() {
        crate::backend::transcript::withhold::register(secret);
    }
    if let Some(store) = connector_store() {
        match store.connector_client_save(provider, &json) {
            Ok(true) => {
                let _ = crate::identity::secret_store::delete(&saved_client_key(provider));
                return Ok(());
            }
            Ok(false) => {
                // The OS store is a fallback only with no sealed row: a sealed row that stays behind is
                // what a later load trusts.
                match store.connector_client_load(provider) {
                    Ok(None) => {}
                    Ok(Some(_)) => {
                        return Err(format!(
                            "the OAuth client for {provider} could not be saved in the sealed store; try again"
                        ))
                    }
                    Err(e) => return Err(format!("the OAuth client for {provider} could not be saved: {e}")),
                }
            }
            Err(e) => return Err(format!("the OAuth client for {provider} could not be saved: {e}")),
        }
    }
    crate::identity::secret_store::put(&saved_client_key(provider), &json)
}

/// Forget the client saved for `provider`. Accounts made with it keep working:
/// each keeps its own copy of what a refresh needs. Returns whether one was
/// saved. Blocking.
pub fn clear_saved_client(provider: &str) -> Result<bool, String> {
    // Before anything goes: a locked keyring would keep an older copy, which the next read would take up again.
    crate::identity::linux_keyring::refuse_call_while_locked("delete")?;
    let mut existed = false;
    if let Some(store) = connector_store() {
        existed = store.connector_client_load(provider).ok().flatten().is_some();
        store.connector_client_delete(provider).map_err(|e| e.to_string())?;
    }
    existed |= crate::identity::secret_store::get_optional(&saved_client_key(provider))?.is_some();
    crate::identity::secret_store::delete(&saved_client_key(provider))?;
    Ok(existed)
}

// ── Refresh ─────────────────────────────────────────────────────────────────

/// Why a refresh produced no token.
#[derive(Debug, PartialEq, Eq)]
pub enum RefreshError {
    /// The grant is gone (`invalid_grant`, or no refresh token): the user has
    /// to reconnect. Never retried.
    Reauth(String),
    /// Anything else (offline, a 5xx, a misconfigured client).
    Failed(String),
}

/// Exchange `blob`'s refresh token for a new access token with the client the
/// account was made with. Pure apart from `http`.
pub async fn refresh_blob<H: OAuthHttp>(
    http: &H,
    cfg: &ServiceOAuthConfig,
    client_id: &str,
    blob: &TokenBlob,
    now: i64,
) -> Result<TokenBlob, RefreshError> {
    let Some(refresh) = blob.refresh_token.as_deref().filter(|r| !r.is_empty()) else {
        return Err(RefreshError::Reauth("the access token expired and there is no refresh token".to_string()));
    };
    let mut params = vec![
        ("grant_type", "refresh_token".to_string()),
        ("refresh_token", refresh.to_string()),
        ("client_id", client_id.to_string()),
    ];
    // An account made with AgentMux's own client keeps no secret: the build has it.
    let secret = blob.client_secret.clone().or_else(|| crate::identity::oauth_client::builtin_secret_for(cfg, client_id));
    if let Some(secret) = secret {
        params.push(("client_secret", secret));
    }
    let reply = http
        .post_form(cfg.token_url, &params)
        .await
        .map_err(|e| RefreshError::Failed(format!("token refresh failed: {e}")))?;
    for (_, v) in params.iter_mut() {
        v.zeroize();
    }
    if reply.ok() {
        return TokenBlob::from_token_response(&reply.body, now, Some(refresh), blob.client_secret.as_deref())
            .map_err(RefreshError::Failed);
    }
    match reply.error_code().as_deref() {
        Some("invalid_grant") => Err(RefreshError::Reauth(
            "the provider no longer accepts this account's grant (invalid_grant)".to_string(),
        )),
        Some(code) => Err(RefreshError::Failed(format!("the token endpoint returned {} ({code})", reply.status))),
        None => Err(RefreshError::Failed(format!("the token endpoint returned {}", reply.status))),
    }
}

/// One lock per account, so two callers needing a token at once make one
/// refresh, not two. A reconnect takes it too, so a refresh in progress never
/// saves over the new grant.
pub(super) fn refresh_lock(account_id: &str) -> Arc<tokio::sync::Mutex<()>> {
    static LOCKS: OnceLock<Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>> = OnceLock::new();
    let mut map = LOCKS.get_or_init(Default::default).lock().unwrap_or_else(|p| p.into_inner());
    map.entry(account_id.to_string()).or_default().clone()
}

/// Set an account's status in the account store and its global mirror.
pub(crate) fn set_status(id_store: &Store, identity_store: &Store, account_id: &str, status: &str) {
    for store in [id_store, identity_store] {
        if let Err(e) = store.identity_set_status(account_id, status) {
            tracing::warn!(target: "identity", account_id = %account_id, error = %e, "identity.oauth: status write failed");
        }
    }
    // A refresh the provider refused (needs_reauth) or a reconnect (valid) shows on the card now.
    crate::identity::accounts_changed::announce();
}

/// A valid access token for `account`: the stored one, or a refreshed one
/// when it expires within [`REFRESH_MARGIN_SECS`] (written back to the
/// keychain). A plain (non-OAuth) secret is returned as it is. A grant the
/// provider no longer accepts marks the account [`STATUS_NEEDS_REAUTH`] and
/// fails with [`RECONNECT_NEEDED`]; it is never retried.
///
/// `broker` is the store behind AgentMux Cloud's sign-in and this install's key: the
/// way a GitHub grant made through the broker is refreshed (spec §4.1 item 4).
pub async fn access_token_for<H: OAuthHttp, S: TokenSecrets>(
    http: &H,
    secrets: &S,
    id_store: &Store,
    identity_store: &Store,
    account: &IdentityAccount,
    broker: Option<&Arc<Store>>,
) -> Result<Zeroizing<String>, String> {
    if !matches!(account.secret_ref, SecretRef::Keychain { .. }) {
        return Err("this account keeps no token in the keychain".to_string());
    }
    let read = || async {
        secrets
            .get(&account.id)
            .await?
            .ok_or_else(|| "no stored token for this account".to_string())
    };
    let raw = read().await?;
    let Some(blob) = TokenBlob::parse(&raw) else {
        return Ok(raw);
    };
    let now = chrono::Utc::now().timestamp();
    if !blob.needs_refresh(now) {
        return Ok(Zeroizing::new(blob.access_token.clone()));
    }

    let lock = refresh_lock(&account.id);
    let _guard = lock.lock().await;
    // Another caller may have refreshed while this one waited.
    let raw = read().await?;
    let blob = TokenBlob::parse(&raw).ok_or("the stored token is no longer an OAuth token")?;
    let now = chrono::Utc::now().timestamp();
    if !blob.needs_refresh(now) {
        return Ok(Zeroizing::new(blob.access_token.clone()));
    }

    let reauth = |why: String| {
        tracing::warn!(
            target: "identity",
            account_id = %account.id,
            provider = %account.provider,
            reason = %why,
            "identity.oauth: refresh refused, account needs reconnecting"
        );
        set_status(id_store, identity_store, &account.id, STATUS_NEEDS_REAUTH);
        format!("{RECONNECT_NEEDED}: {why}. Connect the {} account again in Connectors.", account.provider)
    };
    let cfg = crate::identity::oauth_client::config_for(&account.provider)
        .ok_or_else(|| format!("unknown OAuth provider: {}", account.provider))?;
    // The refresh token is single use at GitHub: what the broker returns is stored below
    // before anything else can fail.
    let refreshed = if crate::identity::github_connect::is_brokered(account) {
        match broker {
            Some(mstore) => crate::identity::github_connect::refresh_blob(mstore, &blob, now).await,
            None => Err(RefreshError::Failed("no AgentMux Cloud connection to refresh the GitHub grant through".to_string())),
        }
    } else {
        let Some((_, client_id)) = account_client(account) else {
            return Err(reauth("the account doesn't record the OAuth client it was made with".to_string()));
        };
        refresh_blob(http, &cfg, &client_id, &blob, now).await
    };
    // The grant may have been replaced while the provider was answering, by something the lock doesn't reach (another
    // process): the newer one stays, and this answer about the old one is dropped.
    if let Some(newer) = read().await.ok().and_then(|raw| TokenBlob::parse(&raw)) {
        if newer.refresh_token != blob.refresh_token {
            return Ok(Zeroizing::new(newer.access_token.clone()));
        }
    }
    match refreshed {
        Ok(fresh) => {
            // A refresh that cannot persist the pair keeps it in memory and goes on: the provider may
            // already have rotated the refresh token, so the new access token must be used.
            secrets.put_for_refresh(&account.id, &fresh.to_json()).await?;
            if account.status != "valid" {
                set_status(id_store, identity_store, &account.id, "valid");
            }
            tracing::info!(target: "identity", account_id = %account.id, provider = %account.provider, "identity.oauth: access token refreshed");
            Ok(Zeroizing::new(fresh.access_token.clone()))
        }
        Err(RefreshError::Reauth(why)) => Err(reauth(why)),
        Err(RefreshError::Failed(why)) => Err(why),
    }
}

// ── Revoke ──────────────────────────────────────────────────────────────────

/// Revoke `blob`'s grant at `revoke_url` (RFC 7009). The refresh token is
/// sent when there is one: revoking it ends the whole grant, where an
/// access token may already have expired.
pub async fn revoke_blob<H: OAuthHttp>(http: &H, revoke_url: &str, blob: &TokenBlob) -> Result<(), String> {
    let (token, is_refresh) = match blob.refresh_token.as_deref().filter(|r| !r.is_empty()) {
        Some(r) => (r, true),
        None => (blob.access_token.as_str(), false),
    };
    let mut params = [("token", token.to_string())];
    let reply = http.post_form(revoke_url, &params).await;
    params[0].1.zeroize();
    let reply = reply.map_err(|e| format!("couldn't reach the revoke endpoint: {e}"))?;
    if reply.ok() {
        return Ok(());
    }
    // A refresh token the provider no longer knows means the grant is
    // already gone (revoked by the user, or expired).
    if is_refresh && reply.error_code().as_deref() == Some("invalid_token") {
        return Ok(());
    }
    Err(match reply.error_code() {
        Some(code) => format!("the revoke endpoint returned {} ({code})", reply.status),
        None => format!("the revoke endpoint returned {}", reply.status),
    })
}

/// Before an OAuth account is deleted, revoke its grant at the provider, so
/// it doesn't live on there (spec §7 "Disconnect"). `None` when there's
/// nothing to revoke: not an OAuth account, a provider with no revoke
/// endpoint, or no stored token. Otherwise
/// `{ outcome: "revoked" | "failed", detail? }`, for the delete's result.
pub async fn revoke_before_delete<H: OAuthHttp, S: TokenSecrets>(
    http: &H,
    secrets: &S,
    account: &IdentityAccount,
) -> Option<serde_json::Value> {
    if account.kind != "oauth" || !matches!(account.secret_ref, SecretRef::Keychain { .. }) {
        return None;
    }
    let revoke_url = crate::identity::oauth_client::config_for(&account.provider)?.revoke_url?;
    let raw = match secrets.get(&account.id).await {
        Ok(Some(raw)) => raw,
        Ok(None) => return None,
        Err(e) => return Some(revoke_failed(account, format!("couldn't read the stored token: {e}"))),
    };
    let blob = TokenBlob::parse(&raw)?;
    match revoke_blob(http, revoke_url, &blob).await {
        Ok(()) => {
            // The grant is gone: the sealed row is dead, and an orphan would keep the secret.
            delete_sealed_connector_token(&account.id);
            tracing::info!(target: "identity", account_id = %account.id, provider = %account.provider, "identity.delete: grant revoked at the provider");
            Some(serde_json::json!({ "outcome": "revoked" }))
        }
        Err(e) => Some(revoke_failed(account, e)),
    }
}

fn revoke_failed(account: &IdentityAccount, detail: String) -> serde_json::Value {
    tracing::warn!(target: "identity", account_id = %account.id, provider = %account.provider, error = %detail, "identity.delete: revoking the grant failed");
    serde_json::json!({ "outcome": "failed", "detail": detail })
}

#[cfg(any(test, feature = "test-support"))]
#[path = "oauth_tokens_tests.rs"]
pub mod tests;

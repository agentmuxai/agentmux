// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! MuxBus cloud connectivity RPC handlers.
//!
//! Eight commands:
//!   * `muxbus.login`        — PKCE browser flow (blocks until complete or timeout)
//!   * `muxbus.login.cancel` — abort an in-flight `muxbus.login` (e.g. user closed the browser)
//!   * `muxbus.login.begin`  — start a sign-in and answer with its page's address
//!   * `muxbus.login.code`   — the code the person copied from that page, when their browser is elsewhere
//!   * `muxbus.status`       — current credential status
//!   * `muxbus.disconnect`   — sign out: clear stored credentials and end them at the sign-in service
//!   * `muxbus.cloudconfig`  — the cloud settings srv resolved, and where they came from
//!   * `muxbus.unlock_keyring` — ask the system to unlock the keyring that holds the sign-in (Linux)

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::backend::rpc::engine::WshRpcEngine;

use super::AppState;

pub const COMMAND_MUXBUS_LOGIN: &str = "muxbus.login";
pub const COMMAND_MUXBUS_LOGIN_CANCEL: &str = "muxbus.login.cancel";
pub const COMMAND_MUXBUS_LOGIN_BEGIN: &str = "muxbus.login.begin";
pub const COMMAND_MUXBUS_LOGIN_CODE: &str = "muxbus.login.code";
pub const COMMAND_MUXBUS_STATUS: &str = "muxbus.status";
pub const COMMAND_MUXBUS_DISCONNECT: &str = "muxbus.disconnect";
pub const COMMAND_MUXBUS_UNLOCK_KEYRING: &str = "muxbus.unlock_keyring";
pub const COMMAND_MUXBUS_CLOUDCONFIG: &str = "muxbus.cloudconfig";

#[derive(Debug, Deserialize, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "camelCase")]
pub struct MuxBusLoginReq {
    pub cognito_domain: String,
    pub client_id: String,
    /// `Google` or `SignInWithApple` to go straight to that provider; absent
    /// for email (Cognito's own page). Anything else is refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub identity_provider: Option<String>,
    /// `muxbus.login.begin` only: the browser is not on this computer, so the sign-in page shows a code to paste
    /// (`muxbus.login.code`) instead of coming back here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub paste_code: Option<bool>,
}

/// `muxbus.login.code`: the code the person copied from the sign-in page.
#[derive(Debug, Deserialize, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct MuxBusLoginCodeReq {
    pub code: String,
}

/// Whether a sign-in took the code. How the sign-in then ends is for `muxbus.status`.
#[derive(Debug, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct MuxBusLoginCodeResp {
    pub accepted: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub error: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "camelCase")]
pub struct MuxBusLoginResp {
    pub success: bool,
    pub email: String,
    /// skip_serializing_if, so the key is OMITTED on success rather than
    /// carrying null -- `error?: string`, which is what the hand-written
    /// inline type already said.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub error: Option<String>,
}

/// Result of `muxbus.login.begin`: the sign-in page's address, for the page to open where the person is. The sign-in goes on in
/// srv; `muxbus.status` says how it stands.
#[derive(Debug, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "camelCase")]
pub struct MuxBusLoginBeginResp {
    /// Empty when the sign-in could not start; `error` says why.
    pub url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub error: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "camelCase")]
pub struct MuxBusLoginCancelResp {
    /// False when there was no in-flight login to cancel (already resolved,
    /// or never started) — not an error, just nothing to do.
    pub cancelled: bool,
}

#[derive(Debug, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "camelCase")]
pub struct MuxBusStatusResp {
    pub connected: bool,
    pub email: String,
    pub cognito_domain: String,
    #[ts(type = "number")]
    pub expires_at: i64,
    pub valid: bool,
    /// The stored sign-in can't work anymore and only a new sign-in helps:
    /// the refresh was refused, or it was issued by a client the cloud no
    /// longer publishes (SPEC_CLOUD_SETTINGS_DISCOVERY_2026_09_27.md §3.3).
    /// The UI shows "Sign in again" with `email`.
    pub needs_reauth: bool,
    /// When this sign-in ends and only a new one carries on (unix seconds). Absent when not signed in, or its token does not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number")]
    pub sign_in_ends_at: Option<i64>,
    /// Whether cloud messages are reaching this channel's agents
    /// (`muxbus::delivery_status`); live changes arrive as the
    /// `muxbus:status` event. Always present from this srv.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub delivery: Option<crate::backend::rpc_types::MuxBusDeliveryStatus>,
    /// How a sign-in a page started stands: `idle`, `waiting` (for the person to finish in their browser) or `failed`.
    #[serde(default)]
    pub login_state: String,
    /// Why the sign-in a page started did not complete, with `login_state: "failed"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub login_error: Option<String>,
    /// Which AgentMux Cloud gateway this srv uses and what is pending (`cloud:gateway`). Always present from this srv.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub gateway: Option<MuxBusGatewayStatus>,
}

/// The AgentMux Cloud gateway in use (`cloud:gateway`, `muxbus::gateway`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "camelCase")]
pub struct MuxBusGatewayStatus {
    /// `production`, `staging` or the gateway's host name.
    pub label: String,
    /// The relay REST base in use.
    pub base: String,
    /// Where the gateway came from: `environment variable`, `setting` or `default`.
    pub source: String,
    /// The setting names another gateway than the one in use; it applies when AgentMux starts again.
    pub pending_restart: bool,
    /// Why the setting's text is not a gateway (production is used).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub refused: Option<String>,
}

/// `login_state` of a channel that is signed out because its cloud state belongs to another gateway; `login_error` says why.
pub(crate) const OTHER_GATEWAY: &str = "other_gateway";

/// `muxbus.status` for a channel with no sign-in to report: not connected, with the delivery state and the gateway.
fn not_connected(login_state: &str, login_error: Option<String>) -> MuxBusStatusResp {
    MuxBusStatusResp {
        connected: false,
        email: String::new(),
        cognito_domain: String::new(),
        expires_at: 0,
        valid: false,
        needs_reauth: false,
        sign_in_ends_at: None,
        delivery: Some(crate::muxbus::delivery_status::status()),
        login_state: login_state.to_string(),
        login_error,
        gateway: gateway_status(),
    }
}

/// The gateway as `muxbus.status` reports it.
fn gateway_status() -> Option<MuxBusGatewayStatus> {
    let s = crate::muxbus::gateway::status();
    Some(MuxBusGatewayStatus { label: s.label, base: s.base, source: s.source.as_str().to_string(), pending_restart: s.pending_restart, refused: s.refused })
}

/// Empty request shapes for `muxbus.login.cancel`, `muxbus.status` and
/// `muxbus.disconnect`. The handlers ignore their payload, but these must be
/// structs rather than `()`: the stub calls all three with `{}`, and serde
/// deserializes `()` only from JSON `null`, so a unit Req would reject every
/// real call at runtime while compiling and passing every CI gate -- the
/// `bookmarks.list` bug.
#[derive(Debug, Default, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct MuxBusLoginCancelReq {}

#[derive(Debug, Default, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct MuxBusStatusReq {}

#[derive(Debug, Default, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct MuxBusDisconnectReq {}

/// Result of `muxbus.disconnect`: what is left for the caller to do, and to know.
#[derive(Debug, Default, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "camelCase")]
pub struct MuxBusDisconnectResp {
    /// The sign-in service's page that ends the browser's session, for the caller to open where the person is. Absent
    /// when there was no sign-in to end.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub sign_out_url: Option<String>,
    /// Why the sign-in was not revoked. This computer is signed out either way.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub not_revoked: Option<String>,
}

#[derive(Debug, Default, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct MuxBusUnlockKeyringReq {}

/// Result of `muxbus.unlock_keyring`. The system's dialog is answered in its own time: `muxbus:status` says how it went.
#[derive(Debug, Default, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct MuxBusUnlockKeyringResp {
    /// False while a dialog asked for earlier is still open: no second one is opened.
    pub asked: bool,
}

/// Empty request for `muxbus.cloudconfig`: a struct rather than `()` so the
/// stub's `{}` deserializes, like the request shapes above.
#[derive(Debug, Default, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct MuxBusCloudConfigReq {}

/// Where `muxbus.cloudconfig`'s settings came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "lowercase")]
pub enum MuxBusCloudConfigSource {
    /// The relay's `/.well-known/agentmux-cloud.json` (the last good copy
    /// when a later fetch failed).
    Discovered,
    /// No document: srv's compiled relay URLs, and no sign-in settings.
    Default,
}

/// Result of `muxbus.cloudconfig`: the AgentMux Cloud settings srv resolved
/// (SPEC_CLOUD_SETTINGS_DISCOVERY_2026_09_27.md §3.2). A build compiled
/// without a Cognito client id asks this whether sign-in is possible anyway.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "camelCase")]
pub struct MuxBusCloudConfigResp {
    pub source: MuxBusCloudConfigSource,
    /// The relay REST base srv uses. Always `relay::rest_base_url()`, the
    /// root of trust the document is fetched from, whatever the document says.
    pub api: String,
    /// The relay WebSocket URL the cloud subscriber connects to.
    pub ws: String,
    /// The Cloud Console URL; empty when none is published.
    pub console: String,
    /// The Cognito hosted-UI domain and desktop client id `muxbus.login`
    /// prefers over the ones in its request. Empty with `source: "default"`:
    /// srv has no compiled sign-in settings, only the frontend build does.
    pub cognito_domain: String,
    pub client_id: String,
    pub region: String,
    pub user_pool_id: String,
    /// The social sign-ins the cloud publishes (`Google`, `SignInWithApple`),
    /// which the sign-in offers as buttons. Empty when it publishes none.
    pub identity_providers: Vec<String>,
}

/// What `muxbus.cloudconfig` reports for a discovery result.
fn cloud_config(discovered: Option<crate::muxbus::discovery::CloudSettings>, rest_base: String) -> MuxBusCloudConfigResp {
    match discovered {
        Some(s) => MuxBusCloudConfigResp {
            source: MuxBusCloudConfigSource::Discovered,
            api: rest_base,
            ws: s.ws,
            console: s.console,
            cognito_domain: s.cognito.domain,
            client_id: s.cognito.client_id,
            region: s.cognito.region,
            user_pool_id: s.cognito.user_pool_id,
            identity_providers: s.cognito.identity_providers,
        },
        None => MuxBusCloudConfigResp {
            source: MuxBusCloudConfigSource::Default,
            api: rest_base,
            ws: crate::muxbus::discovery::fallback_ws_url(),
            console: String::new(),
            cognito_domain: String::new(),
            client_id: String::new(),
            region: String::new(),
            user_pool_id: String::new(),
            identity_providers: Vec::new(),
        },
    }
}

/// How long a finished sign-in waits for the keychain to take the credential
/// before it answers anyway. `secret_store`'s own keychain reads give up after
/// 15 s; a write has no cancellation at all (a blocking platform call), and a
/// locked Linux Secret Service can hold one for hours. The person gets an
/// answer inside this bound, the write is left to finish, and the cloud
/// subscriber adopts the sign-in when it lands.
const SIGN_IN_SAVE_WAIT: std::time::Duration = std::time::Duration::from_secs(15);

/// The window between "the browser flow finished" and "the keychain has the
/// credential", which `muxbus.login.cancel` can end. Cancelling cannot stop the
/// platform write; it stops *waiting* for it, which is what the person's Cancel
/// means. The sign-in is still adopted if the write lands later, so the status
/// bar corrects itself rather than showing a stuck "signing in".
struct SignInSave {
    cancelled: std::sync::atomic::AtomicBool,
    notify: tokio::sync::Notify,
}

static ACTIVE_SAVE: std::sync::Mutex<Option<std::sync::Arc<SignInSave>>> = std::sync::Mutex::new(None);

fn begin_sign_in_save() -> std::sync::Arc<SignInSave> {
    let save = std::sync::Arc::new(SignInSave {
        cancelled: std::sync::atomic::AtomicBool::new(false),
        notify: tokio::sync::Notify::new(),
    });
    *ACTIVE_SAVE.lock().unwrap_or_else(|e| e.into_inner()) = Some(save.clone());
    save
}

fn end_sign_in_save(save: &std::sync::Arc<SignInSave>) {
    let mut active = ACTIVE_SAVE.lock().unwrap_or_else(|e| e.into_inner());
    if active.as_ref().is_some_and(|a| std::sync::Arc::ptr_eq(a, save)) {
        *active = None;
    }
}

/// Stop waiting for a finished sign-in's keychain write. True when one was
/// waiting: `muxbus.login.cancel` reports that as a cancellation, and answers
/// at once.
fn cancel_active_sign_in_save() -> bool {
    let save = ACTIVE_SAVE.lock().unwrap_or_else(|e| e.into_inner()).clone();
    match save {
        Some(save) => {
            save.cancelled.store(true, std::sync::atomic::Ordering::SeqCst);
            // `notify_one`, not `notify_waiters`: a permit must survive the
            // moment between the person clicking Cancel and the waiter
            // polling, or the cancel would be lost and the wait run its course.
            save.notify.notify_one();
            true
        }
        None => false,
    }
}

/// Where waiting for a finished sign-in's keychain write ended.
enum SignInSaveWait {
    /// The write answered (whatever it said).
    Answered(Result<Result<(), crate::backend::storage::error::StoreError>, tokio::task::JoinError>),
    /// The person cancelled; the write keeps going in the background.
    Cancelled,
    /// The keychain hasn't answered within the bound.
    StillWaiting,
}

/// Wait for `task`, the person's Cancel, or the bound, whichever comes first.
/// The handle stays the caller's: on cancel/timeout the blocking write keeps
/// running on its own thread, and the caller follows it to the end (see
/// [`follow_late_save`]) instead of dropping it.
async fn wait_for_sign_in_save(
    save: &SignInSave,
    task: &mut tokio::task::JoinHandle<Result<(), crate::backend::storage::error::StoreError>>,
    wait: std::time::Duration,
) -> SignInSaveWait {
    if save.cancelled.load(std::sync::atomic::Ordering::SeqCst) {
        return SignInSaveWait::Cancelled;
    }
    tokio::select! {
        joined = &mut *task => SignInSaveWait::Answered(joined),
        _ = save.notify.notified() => SignInSaveWait::Cancelled,
        _ = tokio::time::sleep(wait) => SignInSaveWait::StillWaiting,
    }
}

/// Make the rest of AgentMux agree with a sign-in the store now holds: kick
/// the cloud subscriber (a successful login is also what lazily brings it up
/// on an isolated channel), forget peer records fetched under the old account,
/// and republish this install's keys and presence.
fn adopt_sign_in(store: std::sync::Arc<crate::backend::storage::store::Store>, email: &str) {
    match crate::muxbus::cloud_subscriber::get_global_subscriber() {
        Some(sub) => sub.reload_token(),
        None => crate::muxbus::cloud_subscriber::CloudSubscriber::init_global(store),
    }
    crate::muxbus::delivery_status::fresh_sign_in(Some(email.to_string()));
    clear_wan_peer_cache();
    crate::muxbus::wan_publish::nudge();
    crate::muxbus::wan_presence::sign_in_changed();
}

/// A finished sign-in's write is still running after the call answered
/// (Cancel, or [`SIGN_IN_SAVE_WAIT`] passing). The platform write cannot be
/// stopped, so follow it: when it lands, adopt the sign-in fully rather than
/// leaving the store, the status bar and the WAN layers disagreeing until the
/// subscriber's next recheck.
fn follow_late_save(
    task: tokio::task::JoinHandle<Result<(), crate::backend::storage::error::StoreError>>,
    store: std::sync::Arc<crate::backend::storage::store::Store>,
    email: String,
) {
    tokio::spawn(async move {
        match task.await {
            Ok(Ok(())) => adopt_sign_in(store, &email),
            Ok(Err(e)) => tracing::warn!(error = %e, "muxbus.login: the late sign-in save failed"),
            Err(e) => tracing::warn!(error = %e, "muxbus.login: the late sign-in save task ended"),
        }
    });
}

/// What a successful PKCE login does next: save the credentials, wake the
/// cloud subscriber, and tell the WAN layers the sign-in changed.
async fn finish_login(
    state: &AppState,
    result: crate::muxbus::pkce::PkceResult,
) -> Result<MuxBusLoginResp, String> {
    if !crate::muxbus::account_sign_in_offered() {
        return Ok(login_failed("signing in to an AgentMux account is not offered here".to_string()));
    }
    let mstore = &state.id_store;
    // reagent P1: previously this only logged a warning on a
    // save failure and still reported success — now that
    // MuxBus tokens live in the OS keychain (which can
    // genuinely fail: locked, no Secret Service daemon on
    // headless Linux, permission denied), that meant the UI
    // could show "logged in" for a credential that was never
    // actually persisted anywhere. Report the real outcome.
    // spawn_blocking — reagent P1 on #2260: muxbus_save
    // does a synchronous OS-keychain write, which can
    // hang on a slow/unresponsive Secret Service D-Bus
    // daemon (headless Linux) and must not stall this
    // tokio worker thread.
    let email = result.credentials.user_email.clone();
    let save_store = mstore.clone();
    let save = begin_sign_in_save();
    // A sign-out from here on wins over this save, however late the keychain takes it.
    let mark = save_store.muxbus_sign_out_mark();
    let mut task = tokio::task::spawn_blocking(move || {
        let saved = save_store.muxbus_save_unless_signed_out(&result.credentials, mark).and_then(|kept| {
            kept.then_some(()).ok_or_else(|| crate::backend::storage::error::StoreError::Other("you signed out while the sign-in was being stored".to_string()))
        });
        // The sign-in is cloud state: this channel belongs to the gateway it was made on.
        if saved.is_ok() {
            crate::muxbus::gateway::bind_if_unbound();
        }
        saved
    });
    let waited = wait_for_sign_in_save(&save, &mut task, SIGN_IN_SAVE_WAIT).await;
    end_sign_in_save(&save);
    let save_result = match waited {
        // The person pressed Cancel while the keychain was still taking it.
        // Answer as a cancellation: the panel quietly goes back to "signed
        // out". The write itself cannot be stopped; follow it, and if it
        // lands, adopt the sign-in rather than leave the store and the UI
        // disagreeing until the next check.
        SignInSaveWait::Cancelled => {
            tracing::info!("muxbus.login: cancelled while the keychain was still taking the sign-in");
            follow_late_save(task, mstore.clone(), email);
            return Ok(login_failed("sign-in cancelled".to_string()));
        }
        // The write is not cancellable and may still land: say so plainly,
        // with the person's fix, and adopt it when it does.
        SignInSaveWait::StillWaiting => {
            tracing::warn!(waited = ?SIGN_IN_SAVE_WAIT, "muxbus.login: the keychain did not take the sign-in in time");
            follow_late_save(task, mstore.clone(), email.clone());
            return Ok(login_failed(format!(
                "the sign-in finished, but your keychain hasn't stored it yet: {}",
                crate::backend::storage::muxbus::KEYRING_BUSY
            )));
        }
        SignInSaveWait::Answered(joined) => joined,
    };
    let save_result = save_result.map_err(|e| format!("muxbus.login: save task: {e}"))?;
    if let Err(e) = save_result {
        tracing::warn!(error = %e, "muxbus.login: failed to save credentials");
        let resp = MuxBusLoginResp {
            success: false,
            email: String::new(),
            error: Some(format!("login succeeded but credentials couldn't be saved: {e}")),
        };
        return Ok(resp);
    }
    adopt_sign_in(mstore.clone(), &email);
    let resp = MuxBusLoginResp {
        success: true,
        email,
        error: None,
    };
    Ok(resp)
}

/// The cloud's sign-in settings for a login request: the domain and client, and the provider to go straight to (the cloud's
/// published settings win over the build's compiled ones in the request, so a new user pool reaches installed builds,
/// SPEC_CLOUD_SETTINGS_DISCOVERY_2026_09_27.md section 3.2).
async fn resolve_login_request(state: &AppState, req: &MuxBusLoginReq) -> Result<(String, String, Option<String>), String> {
    let discovered = crate::muxbus::discovery::cloud_settings(&state.http_client).await;
    let (cognito_domain, client_id) = crate::muxbus::discovery::resolve_login(discovered.as_ref(), &req.cognito_domain, &req.client_id)?;
    let identity_provider = crate::muxbus::discovery::check_identity_provider(discovered.as_ref(), req.identity_provider.as_deref())?;
    Ok((cognito_domain, client_id, identity_provider))
}

fn login_failed(error: String) -> MuxBusLoginResp {
    MuxBusLoginResp { success: false, email: String::new(), error: Some(error) }
}

/// `muxbus.login` — PKCE browser flow, returns when browser login completes.
pub(crate) async fn muxbus_login(state: &AppState, req: MuxBusLoginReq) -> Result<MuxBusLoginResp, String> {
    if !crate::muxbus::account_sign_in_offered() {
        return Ok(login_failed("signing in to an AgentMux account is not offered here".to_string()));
    }
    if let Some(reason) = crate::muxbus::gateway::signed_out_reason() {
        return Ok(login_failed(reason));
    }
    // A failure to resolve has the shape of a failed PKCE flow, so the UI shows it the same way.
    let (cognito_domain, client_id, identity_provider) = match resolve_login_request(state, &req).await {
        Ok(resolved) => resolved,
        Err(e) => return Ok(login_failed(e)),
    };
    said_to_status(async {
        match crate::muxbus::pkce::run_pkce_login(&cognito_domain, &client_id, identity_provider, &state.http_client).await {
            Ok(result) => finish_login(state, result).await,
            Err(e) => {
                tracing::warn!(error = %e, "muxbus.login: PKCE flow failed");
                Ok(login_failed(e))
            }
        }
    })
    .await
}

/// Tell `muxbus.status` how a `muxbus.login` stands, as for a page-started sign-in: it may replace one recorded as waiting,
/// whose page would otherwise read "waiting" for good.
async fn said_to_status<F>(sign_in: F) -> Result<MuxBusLoginResp, String>
where
    F: std::future::Future<Output = Result<MuxBusLoginResp, String>>,
{
    use crate::muxbus::pkce::{begin_login_progress, end_login_progress, LoginProgress};
    let generation = begin_login_progress();
    let done = sign_in.await;
    let progress = match &done {
        Ok(resp) if resp.success => LoginProgress::Idle,
        Ok(resp) => match resp.error.as_deref() {
            Some("sign-in cancelled") => LoginProgress::Idle,
            why => LoginProgress::Failed(why.unwrap_or_default().to_string()),
        },
        Err(e) => LoginProgress::Failed(e.clone()),
    };
    end_login_progress(generation, progress);
    done
}

/// What the sign-in `muxbus.login.begin` started comes to once it ends.
async fn end_begun_login(state: &AppState, generation: u64, outcome: Result<crate::muxbus::pkce::PkceResult, String>) {
    use crate::muxbus::pkce::{end_login_progress, LoginProgress};
    let progress = match outcome {
        Ok(result) => match finish_login(state, result).await {
            Ok(done) if done.success => LoginProgress::Idle,
            Ok(done) => LoginProgress::Failed(done.error.unwrap_or_default()),
            Err(e) => LoginProgress::Failed(e),
        },
        Err(e) if e == "sign-in cancelled" => LoginProgress::Idle,
        // A newer sign-in took its place and says how it stands itself.
        Err(e) if e.starts_with("this login attempt was superseded") => return,
        Err(e) => {
            tracing::warn!(error = %e, "muxbus.login.begin: PKCE flow failed");
            LoginProgress::Failed(e)
        }
    };
    end_login_progress(generation, progress);
}

/// `muxbus.login.begin` — start the PKCE flow and answer with the sign-in page's address, which the page opens where the person is
/// (a Headless server has no browser of its own to open it in). The flow goes on in srv: `muxbus.status` says how it stands and
/// `muxbus.login.cancel` ends it. With `paste_code` the page shows the person a code, given to `muxbus.login.code`; without it
/// the browser is this computer's and comes back to it.
pub(crate) async fn muxbus_login_begin(state: &AppState, req: MuxBusLoginReq) -> Result<MuxBusLoginBeginResp, String> {
    use crate::muxbus::pkce::{begin_login_progress, login_progress, run_pkce_login_with, CodeReturn, LoginProgress, UrlSink};
    let refused = |error: String| Ok(MuxBusLoginBeginResp { url: String::new(), error: Some(error) });
    if let Some(reason) = crate::muxbus::gateway::signed_out_reason() {
        return refused(reason);
    }
    if !crate::muxbus::account_sign_in_offered() {
        return refused("signing in to an AgentMux account is not offered here".to_string());
    }
    let (cognito_domain, client_id, identity_provider) = match resolve_login_request(state, &req).await {
        Ok(resolved) => resolved,
        Err(e) => return refused(e),
    };
    let answer = if req.paste_code == Some(true) { CodeReturn::Pasted } else { CodeReturn::Loopback };
    let (hand, address) = tokio::sync::oneshot::channel();
    let generation = begin_login_progress();
    let (state, http) = (state.clone(), state.http_client.clone());
    tokio::spawn(async move {
        let outcome = run_pkce_login_with(&cognito_domain, &client_id, identity_provider, &http, UrlSink::Hand(hand), answer).await;
        end_begun_login(&state, generation, outcome).await;
    });
    match tokio::time::timeout(std::time::Duration::from_secs(30), address).await {
        Ok(Ok(url)) => Ok(MuxBusLoginBeginResp { url, error: None }),
        _ => {
            // The flow ended before it had an address: its own words say why, once it has recorded them.
            for _ in 0..20 {
                if login_progress() != LoginProgress::Waiting {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
            match login_progress() {
                LoginProgress::Failed(why) => refused(why),
                _ => refused("the sign-in page did not come back in time; try again".to_string()),
            }
        }
    }
}

/// `muxbus.login.code` — the code the person copied from the sign-in page, for the sign-in waiting for one.
pub(crate) fn muxbus_login_code(req: MuxBusLoginCodeReq) -> Result<MuxBusLoginCodeResp, String> {
    Ok(match crate::muxbus::pkce::submit_pasted_code(&req.code) {
        Ok(()) => MuxBusLoginCodeResp { accepted: true, error: None },
        Err(e) => MuxBusLoginCodeResp { accepted: false, error: Some(e) },
    })
}

/// `muxbus.login.cancel` — abort an in-flight muxbus.login. The aborted
/// flow's own task.await (in run_pkce_login) is what actually resolves
/// the original muxbus.login RPC call with a "sign-in cancelled" error —
/// this handler just fires the abort and returns immediately, it does
/// not wait for that resolution.
pub(crate) fn muxbus_login_cancel() -> Result<MuxBusLoginCancelResp, String> {
    // Both phases of a sign-in: the browser flow, and — once that has
    // finished — the wait for the keychain to take the credential. `|`, not
    // `||`: the second must run even when the first says there was no flow.
    let cancelled = crate::muxbus::pkce::cancel_active_login() | cancel_active_sign_in_save();
    let resp = MuxBusLoginCancelResp { cancelled };
    Ok(resp)
}

/// `muxbus.status` — return current credential state, and how a sign-in a page started stands.
pub(crate) async fn muxbus_status(state: &AppState) -> Result<MuxBusStatusResp, String> {
    let mut status = with_login_progress(credential_status(state).await?, login_progress_fields());
    let unreadable = state.id_store.muxbus_unreadable();
    status.delivery = status.delivery.map(|d| crate::muxbus::delivery_status::with_sign_in(d, unreadable));
    Ok(status)
}

/// The page-started sign-in's progress joins the status, except when the channel is signed out because it belongs to another
/// gateway: that state and its reason are the answer, whatever a sign-in did before.
fn with_login_progress(mut status: MuxBusStatusResp, (login_state, login_error): (String, Option<String>)) -> MuxBusStatusResp {
    if status.login_state != OTHER_GATEWAY {
        status.login_state = login_state;
        status.login_error = login_error;
    }
    status
}

fn login_progress_fields() -> (String, Option<String>) {
    use crate::muxbus::pkce::LoginProgress;
    match crate::muxbus::pkce::login_progress() {
        LoginProgress::Idle => ("idle".to_string(), None),
        LoginProgress::Waiting => ("waiting".to_string(), None),
        LoginProgress::Failed(why) => ("failed".to_string(), Some(why)),
    }
}

async fn credential_status(state: &AppState) -> Result<MuxBusStatusResp, String> {
    credential_status_when(state, crate::muxbus::person_account_relay_allowed()).await
}

/// `credential_status`, told whether the person's account may supply the relay credential on this server. When it may
/// not (a Web workspace), the answer is "not connected" with no look at the stored sign-in, the other-gateway check or
/// the subscriber.
async fn credential_status_when(state: &AppState, relay_allowed: bool) -> Result<MuxBusStatusResp, String> {
    if !relay_allowed {
        return Ok(not_connected("", None));
    }
    let mstore = &state.id_store;
    let http = &state.http_client;
    // reagentx P0 on PR #3248, round 2: `frontend/app/statusbar/
    // HostPopover.tsx` mounts globally and polls this handler on
    // mount + every 60s, unconditionally — so an unguarded
    // `muxbus_load()` here hit Keychain within a minute of launch
    // on a fresh local build regardless of the boot-time and
    // agent-spawn fixes elsewhere in this PR, defeating the whole
    // point of it. Gated on subscriber presence, not the static
    // channel flag: on an isolated channel the subscriber only
    // starts at an explicit `muxbus.login`, so presence is what
    // says a session exists. Before any MuxBus session has ever been
    // established on this process, report "not connected"
    // without touching the keychain at all — identical to the
    // real Ok(None) response below, just without the read.
    // A channel whose cloud state belongs to another gateway is signed out, and says why.
    if let Some(reason) = crate::muxbus::gateway::signed_out_reason() {
        return Ok(not_connected(OTHER_GATEWAY, Some(reason)));
    }
    if crate::muxbus::cloud_subscriber::get_global_subscriber().is_none() {
        return Ok(not_connected("", None));
    }
    // spawn_blocking — reagent P1 on #2260: same
    // synchronous-keychain-read concern as muxbus.login's save.
    let load_store = mstore.clone();
    let load_result = tokio::task::spawn_blocking(move || load_store.muxbus_load())
        .await
        .map_err(|e| format!("muxbus.status: load task: {e}"))?;
    match load_result {
        Ok(Some(creds)) => {
            let valid = creds.is_valid();
            let needs_reauth = crate::muxbus::stale_sign_in(&creds, http).await.is_some();
            let sign_in_ends_at = crate::muxbus::sign_in_ends::sign_in_ends_at(&creds);
            let resp = MuxBusStatusResp {
                connected: !creds.access_token.is_empty(),
                email: creds.user_email,
                cognito_domain: creds.cognito_domain,
                expires_at: creds.expires_at,
                valid,
                needs_reauth,
                sign_in_ends_at,
                delivery: Some(crate::muxbus::delivery_status::status()),
                login_state: String::new(),
                login_error: None,
                gateway: gateway_status(),
            };
            Ok(resp)
        }
        Ok(None) => {
            Ok(not_connected("", None))
        }
        // The UI already reads a failed status as disconnected;
        // answering that shape keeps it so, and still carries
        // `delivery`, which is what says the sign-in is unreadable.
        Err(e) => {
            // Said once, by the store, when the sign-in stops being readable.
            tracing::debug!(error = %e, "muxbus.status: stored sign-in unreadable");
            Ok(not_connected("", None))
        }
    }
}

/// How long a sign-out waits for a busy keychain to give up the sign-in it is about to end.
const SIGN_OUT_LOAD_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

/// `muxbus.disconnect` — sign out. What is stored here is cleared, the refresh token is revoked, and the answer names the
/// sign-out page. srv opens no page itself: only a caller a person is driving does.
pub(crate) async fn muxbus_disconnect(state: &AppState) -> Result<MuxBusDisconnectResp, String> {
    let mstore = state.id_store.clone();
    // The only path that deletes the stored sign-in: say so, and in
    // what state delivery was when it happened.
    tracing::info!(
        delivery = ?crate::muxbus::delivery_status::status().state,
        "muxbus.disconnect: signing out, clearing the stored sign-in"
    );
    // Before anything is told or ended: a locked keyring would keep the sign-in, so it stays signed in.
    if crate::identity::linux_keyring::refuse_while_locked().is_err() {
        crate::muxbus::delivery_status::keyring_refused_a_call();
        return Err(crate::backend::storage::muxbus_clear::SIGN_OUT_LOCKED.to_string());
    }
    // The presence goodbye goes first: it needs the sign-in
    // being cleared. At most 2 s; nothing is published after it
    // until `signed_out`, which runs whether or not the clear
    // below works.
    let said_goodbye = crate::muxbus::wan_presence::goodbye_before_sign_out().await;
    // The sign-ins as they stand, the recorded gateway's too, to end them at their sign-in services once they are gone from here.
    let load_store = mstore.clone();
    let signed_in = tokio::task::spawn_blocking(move || load_store.muxbus_sign_ins_to_end(SIGN_OUT_LOAD_WAIT)).await;
    // spawn_blocking — reagent P1 on #2260: muxbus_clear does a
    // synchronous OS-keychain delete, same concern as every
    // other muxbus call site in this module. The recorded gateway's
    // sign-in goes too, while the binding still names it: clearing
    // only the gateway in use would leave it to reconnect on a
    // later start there.
    let cleared = tokio::task::spawn_blocking(move || {
        mstore.muxbus_clear()?;
        mstore.muxbus_clear_bound()
    })
    .await;
    crate::muxbus::wan_presence::signed_out(said_goodbye);
    cleared
        .map_err(|e| format!("muxbus.disconnect: task: {e}"))?
        .map_err(|e| match e.to_string() {
            // The lock's refusal is for the person to read as it is.
            why if why.ends_with(crate::backend::storage::muxbus_clear::SIGN_OUT_LOCKED) => crate::backend::storage::muxbus_clear::SIGN_OUT_LOCKED.to_string(),
            why => format!("muxbus.disconnect: {why}"),
        })?;
    // Signing out here is also how a channel that belongs to another gateway starts fresh on the one in use.
    crate::muxbus::gateway::clear_binding();
    clear_wan_peer_cache();
    // A deliberate sign-out, not a lost sign-in: no notification,
    // no agent notes. And close the relay connection, which would
    // otherwise keep delivering on the old token until it ends.
    crate::muxbus::delivery_status::signed_out();
    if let Some(sub) = crate::muxbus::cloud_subscriber::get_global_subscriber() {
        sub.reload_token();
    }
    // Last, so that a slow sign-in service delays nothing that is done here.
    Ok(end_sign_ins(state, signed_in).await)
}

/// Ends the sign-ins that were stored, at their sign-in services.
async fn end_sign_ins(state: &AppState, signed_in: Result<Vec<crate::backend::storage::muxbus_clear::SignInToEnd>, tokio::task::JoinError>) -> MuxBusDisconnectResp {
    let Ok(found) = signed_in else {
        return MuxBusDisconnectResp { sign_out_url: None, not_revoked: Some("the stored sign-in could not be read".to_string()) };
    };
    if found.is_empty() {
        return MuxBusDisconnectResp::default();
    }
    let console = crate::muxbus::discovery::cloud_settings(&state.http_client).await.map(|s| s.console).unwrap_or_default();
    let ended = crate::muxbus::sign_out::end_all(&state.http_client, found, &console).await;
    if let Some(why) = &ended.not_revoked {
        tracing::warn!(why = %why, "muxbus.disconnect: the sign-in was not revoked");
    }
    MuxBusDisconnectResp { sign_out_url: ended.page, not_revoked: ended.not_revoked }
}

/// `muxbus.cloudconfig` — the resolved cloud settings. No credential or
/// keychain access; discovery itself is cached (`discovery::cloud_settings`).
pub(crate) async fn muxbus_cloudconfig(state: &AppState) -> Result<MuxBusCloudConfigResp, String> {
    let discovered = crate::muxbus::discovery::cloud_settings(&state.http_client).await;
    Ok(cloud_config(discovered, crate::muxbus::relay::rest_base_url()))
}

pub fn register_muxbus_handlers(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let s = state.clone();
    engine.register_typed(COMMAND_MUXBUS_LOGIN, move |req: MuxBusLoginReq, _ctx| {
        let s = s.clone();
        async move { muxbus_login(&s, req).await }
    });

    engine.register_typed(COMMAND_MUXBUS_LOGIN_CANCEL, move |_req: MuxBusLoginCancelReq, _ctx| async move {
        muxbus_login_cancel()
    });

    engine.register_typed(COMMAND_MUXBUS_LOGIN_CODE, move |req: MuxBusLoginCodeReq, _ctx| async move { muxbus_login_code(req) });

    let s = state.clone();
    engine.register_typed(COMMAND_MUXBUS_LOGIN_BEGIN, move |req: MuxBusLoginReq, _ctx| {
        let s = s.clone();
        async move { muxbus_login_begin(&s, req).await }
    });

    let s = state.clone();
    engine.register_typed(COMMAND_MUXBUS_STATUS, move |_req: MuxBusStatusReq, _ctx| {
        let s = s.clone();
        async move { muxbus_status(&s).await }
    });

    let s = state.clone();
    engine.register_typed(COMMAND_MUXBUS_DISCONNECT, move |_req: MuxBusDisconnectReq, _ctx| {
        let s = s.clone();
        async move { muxbus_disconnect(&s).await }
    });

    engine.register_typed(COMMAND_MUXBUS_UNLOCK_KEYRING, move |_req: MuxBusUnlockKeyringReq, _ctx| async move {
        let asked = crate::identity::linux_keyring::ask_unlock(|unlocked| {
            if unlocked {
                crate::muxbus::delivery_status::keyring_unlocked();
            }
        });
        Ok::<_, String>(MuxBusUnlockKeyringResp { asked })
    });

    let s = state.clone();
    engine.register_typed(COMMAND_MUXBUS_CLOUDCONFIG, move |_req: MuxBusCloudConfigReq, _ctx| {
        let s = s.clone();
        async move { muxbus_cloudconfig(&s).await }
    });
}

/// W3-S (`SPEC_WAN_JEKT_VERIFICATION_2026_09_24.md` §2.3): cached peer
/// records belong to the account they were fetched under. Best-effort — the
/// records are self-certifying, so a stale one can't verify a forgery; this
/// only keeps one account's directory from answering for another's.
fn clear_wan_peer_cache() {
    if let Some(wan) = crate::backend::storage::wan_identity::global() {
        if let Err(e) = wan.peer_cache_clear() {
            tracing::warn!(error = %e, "wan identity: could not clear the peer-record cache");
        }
    }
}

// Request-shape tests for the `muxbus.*` commands.
//
// These types were private to this file until now, so the frontend's inline
// copies were hand-maintained against nothing.
#[cfg(test)]
mod req_shape_tests {
    use super::*;
    use serde_json::json;

    // The stub sends camelCase keys; the Rust fields are snake_case and rely
    // on `rename_all = "camelCase"`. If that attribute were ever dropped the
    // struct would still compile and the binding would still generate -- it
    // would just silently stop parsing real payloads. Pin it.
    #[test]
    fn login_accepts_the_camel_case_payload_the_stub_sends() {
        let r: MuxBusLoginReq =
            serde_json::from_value(json!({"cognitoDomain": "d", "clientId": "c"}))
                .expect("muxbus.login must accept camelCase keys");
        assert_eq!((r.cognito_domain.as_str(), r.client_id.as_str()), ("d", "c"));
        assert_eq!(r.identity_provider, None, "email sign-in sends no provider");
        assert_eq!(r.paste_code, None, "the browser is this computer's unless the request says otherwise");

        let r: MuxBusLoginReq = serde_json::from_value(json!({"cognitoDomain": "d", "clientId": "c", "pasteCode": true})).expect("a browser elsewhere");
        assert_eq!(r.paste_code, Some(true));

        let r: MuxBusLoginReq =
            serde_json::from_value(json!({"cognitoDomain": "d", "clientId": "c", "identityProvider": "Google"}))
                .expect("a chosen provider");
        assert_eq!(r.identity_provider.as_deref(), Some("Google"));

        assert!(
            serde_json::from_value::<MuxBusLoginReq>(json!({"cognito_domain": "d", "client_id": "c"}))
                .is_err(),
            "snake_case keys are NOT the wire format here"
        );
    }

    // All three payload-ignoring commands are called with `{}`. A unit Req
    // would reject that (serde deserializes `()` only from null).
    #[test]
    fn the_payload_ignoring_commands_accept_the_empty_object() {
        serde_json::from_value::<MuxBusLoginCancelReq>(json!({})).expect("login.cancel");
        serde_json::from_value::<MuxBusStatusReq>(json!({})).expect("status");
        serde_json::from_value::<MuxBusDisconnectReq>(json!({})).expect("disconnect");
        serde_json::from_value::<MuxBusCloudConfigReq>(json!({})).expect("cloudconfig");
        assert!(serde_json::from_value::<()>(json!({})).is_err());
    }

    // `error` is skip_serializing_if, so a successful login OMITS the key
    // rather than sending null -- which is why the binding says `error?`.
    #[test]
    fn login_response_omits_error_on_success() {
        let ok = serde_json::to_value(MuxBusLoginResp {
            success: true,
            email: "a@b.c".to_string(),
            error: None,
        })
        .expect("serializable");
        assert_eq!(ok, json!({"success": true, "email": "a@b.c"}));
    }

    // With no sign-in to end, the answer carries nothing; otherwise the keys are camelCase.
    #[test]
    fn disconnect_response_names_only_what_is_left_to_do() {
        assert_eq!(serde_json::to_value(MuxBusDisconnectResp::default()).unwrap(), json!({}));
        let left = MuxBusDisconnectResp { sign_out_url: Some("u".into()), not_revoked: Some("w".into()) };
        assert_eq!(serde_json::to_value(left).unwrap(), json!({"signOutUrl": "u", "notRevoked": "w"}));
    }

    fn published() -> crate::muxbus::discovery::CloudSettings {
        crate::muxbus::discovery::parse(
            r#"{"version":1,"api":"https://api.example.test","ws":"wss://ws.example.test","console":"https://console.example.test",
                "cognito":{"domain":"https://auth.example.test","clientId":"abc123","region":"us-east-1","userPoolId":"us-east-1_X",
                "identityProviders":["Google","SignInWithApple"]}}"#,
            // A local relay's document may name any host.
            "http://localhost:3100",
        )
        .unwrap()
    }

    // SPEC_CLOUD_SETTINGS_DISCOVERY_2026_09_27.md §3.2: a published document
    // supplies the sign-in settings and the WebSocket URL; REST stays srv's.
    #[test]
    fn cloudconfig_reports_a_published_document_as_discovered() {
        let r = cloud_config(Some(published()), "https://relay.example.test".to_string());
        assert_eq!(r.source, MuxBusCloudConfigSource::Discovered);
        assert_eq!(r.api, "https://relay.example.test", "REST is never taken from the document");
        assert_eq!(r.ws, "wss://ws.example.test");
        assert_eq!(r.console, "https://console.example.test");
        assert_eq!(r.cognito_domain, "https://auth.example.test");
        assert_eq!(r.client_id, "abc123");
        assert_eq!(r.region, "us-east-1");
        assert_eq!(r.user_pool_id, "us-east-1_X");
        assert_eq!(r.identity_providers, vec!["Google", "SignInWithApple"]);
    }

    // No document (an older relay, or discovery failed with no earlier copy):
    // srv's compiled relay URLs, and no client id, so a build without its
    // own can't offer sign-in.
    #[test]
    fn cloudconfig_without_a_document_reports_the_defaults() {
        let r = cloud_config(None, "https://relay.example.test".to_string());
        assert_eq!(r.source, MuxBusCloudConfigSource::Default);
        assert_eq!(r.api, "https://relay.example.test");
        assert_eq!(r.ws, crate::muxbus::cloud_subscriber::MUXBUS_WS_URL);
        assert!(r.client_id.is_empty() && r.cognito_domain.is_empty() && r.console.is_empty());
        assert!(r.identity_providers.is_empty(), "no buttons: the plain Sign in");
    }

    // The wire shape the frontend reads: camelCase keys, lowercase source.
    #[test]
    fn cloudconfig_serializes_camel_case_with_a_lowercase_source() {
        let v = serde_json::to_value(cloud_config(Some(published()), "https://relay.example.test".to_string())).unwrap();
        assert_eq!(v["source"], "discovered");
        assert_eq!(v["clientId"], "abc123");
        assert_eq!(v["cognitoDomain"], "https://auth.example.test");
        assert_eq!(v["userPoolId"], "us-east-1_X");
        assert_eq!(v["identityProviders"], json!(["Google", "SignInWithApple"]));
        let v = serde_json::to_value(cloud_config(None, String::new())).unwrap();
        assert_eq!(v["source"], "default");
    }

    // The handlers run without the engine. `muxbus.login`, `.disconnect` and
    // `.cloudconfig` are not called here: they reach the network, the OS
    // keychain or the presence publisher, which a unit test must not touch.
    // Before any sign-in has started a cloud subscriber on this process,
    // `muxbus.status` answers "not connected" without reading the keychain.
    #[tokio::test]
    async fn status_before_any_sign_in_is_not_connected_and_skips_the_keychain() {
        let state = crate::server::tests::test_state();
        let status = muxbus_status(&state).await.unwrap();
        assert!(!status.connected && !status.valid && !status.needs_reauth);
        assert!(status.email.is_empty() && status.cognito_domain.is_empty());
        assert_eq!(status.expires_at, 0);
        assert!(status.delivery.is_some(), "delivery is always present from this srv");
    }

    // A Web workspace is given its account by its host: the status never reads a stored personal sign-in, never
    // reports another gateway's state, and carries the delivery state like any other "not connected".
    #[tokio::test]
    async fn status_on_a_web_workspace_is_not_connected_without_reading_the_stored_sign_in() {
        use agentmux_common::server_kind::ServerKind;
        let state = crate::server::tests::test_state();
        let allowed = crate::muxbus::person_account_relay_allowed_for(ServerKind::Web);
        assert!(!allowed, "Web does not take the person's account for the relay");
        let status = credential_status_when(&state, allowed).await.unwrap();
        assert!(!status.connected && !status.valid && !status.needs_reauth);
        assert!(status.email.is_empty() && status.cognito_domain.is_empty());
        assert_eq!((status.login_state.as_str(), status.login_error.as_deref()), ("", None));
        assert!(status.delivery.is_some());
        for kind in [ServerKind::Desktop, ServerKind::Headless] {
            assert!(crate::muxbus::person_account_relay_allowed_for(kind), "{kind:?} keeps the status read");
        }
    }

    // With no login in flight there is nothing to cancel, and that is not an error.
    #[test]
    fn cancel_with_no_login_in_flight_reports_nothing_cancelled() {
        let _turn = super::SIGN_IN_SAVE_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        assert!(!muxbus_login_cancel().unwrap().cancelled);
    }

    // What a page that started a sign-in is told of it: waiting, or why it did not complete, and nothing once it is over.
    #[test]
    fn the_status_says_how_a_page_started_sign_in_stands() {
        use crate::muxbus::pkce::{set_login_progress, LoginProgress};
        let _turn = super::SIGN_IN_SAVE_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        set_login_progress(LoginProgress::Waiting);
        assert_eq!(login_progress_fields(), ("waiting".to_string(), None));
        set_login_progress(LoginProgress::Failed("Cognito returned error: access_denied".into()));
        assert_eq!(login_progress_fields(), ("failed".to_string(), Some("Cognito returned error: access_denied".to_string())));
        set_login_progress(LoginProgress::Idle);
        assert_eq!(login_progress_fields(), ("idle".to_string(), None));
    }

    // A page's sign-in is waiting and a `muxbus.login` replaces it: the page must not read "waiting" once that has ended.
    #[tokio::test]
    async fn a_login_that_replaces_a_waiting_sign_in_says_how_it_ended() {
        use crate::muxbus::pkce::begin_login_progress;
        let _turn = super::SIGN_IN_SAVE_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        begin_login_progress();
        let done = said_to_status(async { Ok(MuxBusLoginResp { success: true, email: "a@b.c".to_string(), error: None }) }).await;
        assert!(done.unwrap().success);
        assert_eq!(login_progress_fields(), ("idle".to_string(), None));
    }

    #[test]
    fn a_channel_on_another_gateway_keeps_its_state_and_reason_in_the_status() {
        let signed_out = not_connected(OTHER_GATEWAY, Some("signed in on another gateway".to_string()));
        let status = with_login_progress(signed_out, ("idle".to_string(), None));
        assert_eq!((status.login_state.as_str(), status.login_error.as_deref()), (OTHER_GATEWAY, Some("signed in on another gateway")));
        let plain = with_login_progress(not_connected("", None), ("waiting".to_string(), None));
        assert_eq!(plain.login_state, "waiting");
    }
}

/// The save-phase statics are process-wide; the tests that use them take turns.
#[cfg(test)]
static SIGN_IN_SAVE_TESTS: std::sync::Mutex<()> = std::sync::Mutex::new(());

// The window between the browser flow finishing and the keychain taking the
// sign-in: the person's Cancel must end it at once, and a keychain that never
// answers must not hold the sign-in call.
#[cfg(test)]
mod save_cancel_tests {
    use super::*;
    use std::sync::atomic::Ordering;

    fn turn() -> std::sync::MutexGuard<'static, ()> {
        SIGN_IN_SAVE_TESTS.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn never_answering() -> tokio::task::JoinHandle<Result<(), crate::backend::storage::error::StoreError>> {
        tokio::spawn(async {
            tokio::time::sleep(std::time::Duration::from_secs(60)).await;
            Ok(())
        })
    }

    #[tokio::test]
    async fn cancel_answers_at_once_while_the_keychain_is_still_storing_the_sign_in() {
        let _turn = turn();
        let save = begin_sign_in_save();
        let waiter = {
            let save = save.clone();
            tokio::spawn(async move {
                let mut task = never_answering();
                wait_for_sign_in_save(&save, &mut task, std::time::Duration::from_secs(60)).await
            })
        };
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        assert!(cancel_active_sign_in_save(), "the registered save must be cancellable");
        let waited = tokio::time::timeout(std::time::Duration::from_secs(5), waiter)
            .await
            .expect("Cancel answers at once, not at the bound")
            .unwrap();
        end_sign_in_save(&save);
        assert!(matches!(waited, SignInSaveWait::Cancelled));
    }

    #[tokio::test]
    async fn a_keychain_that_never_answers_reports_still_waiting_not_cancelled() {
        let _turn = turn();
        let save = begin_sign_in_save();
        let mut task = never_answering();
        let waited = wait_for_sign_in_save(&save, &mut task, std::time::Duration::from_millis(50)).await;
        end_sign_in_save(&save);
        assert!(matches!(waited, SignInSaveWait::StillWaiting));
        assert!(!save.cancelled.load(Ordering::SeqCst), "waiting out the bound is not a cancellation");
    }

    #[tokio::test]
    async fn a_save_that_answers_is_its_own_answer() {
        let _turn = turn();
        let save = begin_sign_in_save();
        let mut task = tokio::spawn(async { Ok(()) });
        let waited = wait_for_sign_in_save(&save, &mut task, std::time::Duration::from_secs(1)).await;
        end_sign_in_save(&save);
        assert!(matches!(waited, SignInSaveWait::Answered(Ok(Ok(())))));
    }

    #[test]
    fn cancelling_after_the_wait_has_ended_is_a_noop() {
        let _turn = turn();
        let save = begin_sign_in_save();
        end_sign_in_save(&save);
        assert!(!cancel_active_sign_in_save(), "a finished save has nothing to cancel");
    }
}

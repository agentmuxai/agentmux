// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What the subscriber's loop asks of the stored sign-in: whether it can be used
//! or refreshed, the refresh itself and its save, and a wait for a new sign-in.

use std::sync::Arc;
use std::time::Duration;

use tokio::sync::mpsc;

use super::supervisor::beat;
use super::CtrlMsg;
use crate::backend::storage::store::Store;
use crate::broker::RefreshErrorKind;
use crate::muxbus::discovery::CloudSettings;
use crate::muxbus::MuxBusCredentials;

/// [`super::load_valid_token`] for the subscriber's own loop, which stamps its progress once the
/// call returns. Only code that runs in the loop may stamp: the helper is shared with callers
/// elsewhere, and a stamp from them would hide a stalled loop.
pub(super) async fn token_for_loop(shared_store: &Arc<Store>, scheduler: &Arc<crate::broker::RefreshScheduler>) -> Option<String> {
    let token = super::load_valid_token(shared_store, scheduler).await;
    beat();
    token
}

/// Says that a refresh is tried again after `delay_secs`. A sign-in that can't be read has been said once already, by
/// the store, so that is only for debugging.
pub(super) fn say_retry(unreadable: bool, delay_secs: impl std::fmt::Display) {
    if unreadable {
        tracing::debug!("cloud_subscriber: the sign-in can't be read, retrying in {}s", delay_secs);
    } else {
        tracing::warn!("cloud_subscriber: token refresh failed, retrying in {}s", delay_secs);
    }
}

/// Classify a `pkce::refresh_token` failure for the broker's `RefreshErrorKind`. Only a missing refresh token, or a refusal in
/// the token server's own words, means the credential itself is the problem (only a fresh `muxbus.login` fixes it). A 4xx with
/// any other body is someone else's answer (a company network's own page, say), and 408/429 mean the request was throttled or
/// timed out (#2275): both are tried again. No response at all is `Unreachable` (never counts toward needs-reauth).
pub(super) fn classify_refresh_token_error(e: crate::muxbus::pkce::RefreshTokenError) -> RefreshErrorKind {
    use crate::muxbus::pkce::RefreshTokenError;
    match &e {
        RefreshTokenError::NoRefreshToken => RefreshErrorKind::PermanentAuthFailure(e.to_string()),
        RefreshTokenError::Rejected { status, body }
            if (400..500).contains(status) && !matches!(status, 408 | 429) && is_token_server_refusal(body) =>
        {
            RefreshErrorKind::PermanentAuthFailure(e.to_string())
        }
        RefreshTokenError::Network(_) => RefreshErrorKind::Unreachable(e.to_string()),
        RefreshTokenError::Rejected { .. } | RefreshTokenError::ParseFailed(_) => RefreshErrorKind::Transient(e.to_string()),
    }
}

/// Whether `body` is an OAuth token server's error answer (RFC 6749, section 5.2).
fn is_token_server_refusal(body: &str) -> bool {
    let error = serde_json::from_str::<serde_json::Value>(body).ok().and_then(|v| v.get("error").and_then(|e| e.as_str()).map(str::to_string));
    matches!(
        error.as_deref(),
        Some("invalid_grant" | "invalid_client" | "invalid_request" | "unauthorized_client" | "unsupported_grant_type" | "invalid_scope")
    )
}

/// Refresh the sign-in if it is stale, in a task of its own: a caller that stops waiting (a request's time limit, a
/// client that left) must not cancel a refresh part-way, when the request may already be with the server.
pub(super) async fn refresh_to_its_end(scheduler: &Arc<crate::broker::RefreshScheduler>) {
    let refreshing = scheduler.clone();
    let outcome = tokio::spawn(async move { refreshing.ensure_fresh(crate::muxbus::CREDENTIAL_ID).await })
        .await
        .unwrap_or_else(|e| Err(format!("the refresh task failed: {e}")));
    note_refresh(outcome);
}

/// What the last refresh failure said, while it still stands: the one the log has already shown.
static SHOWN_REFRESH_FAILURE: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// Whether a refresh outcome should be logged as a warning: a failure, the first time and each time its words change. The same
/// failure again (a server with no sign-in finds none every minute) is not new, and a success lets the next failure be new.
fn is_news(shown: &std::sync::Mutex<Option<String>>, failure: Option<String>) -> bool {
    let mut shown = shown.lock().unwrap_or_else(|e| e.into_inner());
    let news = failure.is_some() && *shown != failure;
    *shown = failure;
    news
}

/// Log how a refresh went: a failure at warn when it is news, at debug when it only repeats the last one.
fn note_refresh<T, E: std::fmt::Display>(outcome: Result<T, E>) {
    let failure = outcome.err().map(|e| e.to_string());
    let words = failure.clone().unwrap_or_default();
    if is_news(&SHOWN_REFRESH_FAILURE, failure) {
        tracing::warn!(error = %words, "cloud_subscriber: token refresh failed");
    } else if !words.is_empty() {
        tracing::debug!(error = %words, "cloud_subscriber: token refresh failed again");
    }
}

/// A loaded sign-in that can be used now or refreshed: a valid access token,
/// or a refresh token (all a torn sign-in keeps, see `storage::muxbus`).
pub(super) fn usable_or_refreshable(c: &crate::muxbus::MuxBusCredentials) -> bool {
    c.is_valid() || !c.refresh_token.is_empty()
}

/// Whether a refresh came back for the account the saved sign-in names. A
/// torn set could pair a refresh token with another account's row; a row
/// with no account recorded (an older sign-in) can't be checked.
pub(super) fn refreshed_same_account(current: &crate::muxbus::MuxBusCredentials, refreshed: &crate::muxbus::MuxBusCredentials) -> bool {
    if current.user_sub.is_empty() {
        return true;
    }
    let sub = crate::muxbus::pkce::token_sub(&refreshed.id_token);
    let sub = if sub.is_empty() { crate::muxbus::pkce::token_sub(&refreshed.access_token) } else { sub };
    sub == current.user_sub
}

/// The end of one refresh: ask for a new set for `current` and store it, unless the stored sign-in changed meanwhile.
/// An error leaves the last good sign-in in the store.
pub(crate) async fn refresh_and_save(shared_store: &Arc<Store>, current: MuxBusCredentials, discovered: Option<CloudSettings>, http: &reqwest::Client) -> Result<(), RefreshErrorKind> {
    let refreshed = crate::muxbus::host_adopt::refresh(&current, discovered.as_ref(), http).await.map_err(super::classify_refresh_token_error)?;
    if !refreshed_same_account(&current, &refreshed) {
        return Err(RefreshErrorKind::PermanentAuthFailure("the refreshed sign-in belongs to another account".to_string()));
    }
    let save_store = shared_store.clone();
    tokio::task::spawn_blocking(move || save_store.muxbus_save_refreshed(&current, &refreshed).map(drop))
        .await
        .map_err(|e| RefreshErrorKind::Transient(format!("muxbus_save task: {e}")))?
        .map_err(|e| RefreshErrorKind::Transient(e.to_string()))
}

/// Park until a sign-in (`ReloadToken`) or `recheck` elapses, whichever comes
/// first. AddAgent/RemoveAgent drain without waking it: they already updated
/// the `agents` set the next connection subscribes from.
pub(super) async fn wait_for_sign_in(ctrl_rx: &mut mpsc::UnboundedReceiver<CtrlMsg>, recheck: Duration) {
    beat();
    let sleep = tokio::time::sleep(recheck);
    tokio::pin!(sleep);
    loop {
        tokio::select! {
            _ = &mut sleep => return,
            msg = ctrl_rx.recv() => match msg {
                Some(CtrlMsg::ReloadToken) => return,
                Some(CtrlMsg::AddAgent(_) | CtrlMsg::RemoveAgent(_)) => {}
                // Closed: nothing can wake us early; wait out the recheck.
                None => {
                    (&mut sleep).await;
                    return;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    #[test]
    fn a_4xx_page_that_is_not_the_token_servers_is_tried_again() {
        use crate::muxbus::pkce::RefreshTokenError;
        let rejected = |status, body: &str| classify_refresh_token_error(RefreshTokenError::Rejected { status, body: body.into() });
        for body in ["<html><body>Blocked by your network</body></html>", "", r#"{"error":"forbidden_by_policy"}"#] {
            assert!(matches!(rejected(403, body), RefreshErrorKind::Transient(_)), "{body}");
        }
        for body in [r#"{"error":"invalid_grant"}"#, r#"{"error":"invalid_client","error_description":"x"}"#] {
            assert!(matches!(rejected(400, body), RefreshErrorKind::PermanentAuthFailure(_)), "{body}");
        }
    }

    #[test]
    fn a_failure_is_news_once_and_again_only_when_it_changes() {
        let shown = Mutex::new(None);
        let said = |m: &str| Some(m.to_string());
        assert!(is_news(&shown, said("no muxbus credentials stored")), "the first time");
        for _ in 0..5 {
            assert!(!is_news(&shown, said("no muxbus credentials stored")), "the same failure every minute is not new");
        }
        assert!(is_news(&shown, said("the refresh token was refused")), "a different failure is");
        assert!(!is_news(&shown, said("the refresh token was refused")));
    }

    #[test]
    fn a_success_makes_the_next_failure_news_again() {
        let shown = Mutex::new(None);
        assert!(is_news(&shown, Some("down".to_string())));
        assert!(!is_news(&shown, None), "a success is never news");
        assert!(is_news(&shown, Some("down".to_string())), "the sign-in came back and went again");
    }
}

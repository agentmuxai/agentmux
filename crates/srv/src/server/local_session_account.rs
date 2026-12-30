// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `POST /auth/account`: what `agentmux account` asks of a running Headless server (the AgentMux account sign-in, task #2811).
//!
//! The request proves the key the way `open` does, so a program that is not this server's own gets nothing. Starting a sign-in,
//! cancelling one and signing out are the person's own acts, only from a run that is the person's (the check the browser's confirm
//! uses, `confirm_peer`): an agent's run, one that nothing shows to be the person's and a request that came through a proxy start
//! nothing and change nothing. Looking at how the account stands is open to any of them, but the account's email goes only to the
//! person's own run.

use axum::body::Bytes;
use axum::extract::{ConnectInfo, State};
use axum::http::HeaderMap;
use axum::response::Response;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::confirm_peer::{classify, is_forwarded, Conn};
use super::local_session::ConfirmHow;
use super::local_session_routes::{channel_gate, proved, refuse, Reason};
use super::muxbus_handlers::{muxbus_disconnect, muxbus_login_begin, muxbus_login_cancel, muxbus_login_code, muxbus_status, MuxBusLoginCodeReq, MuxBusLoginReq};
use super::AppState;

const ROUTE: &str = "/auth/account";

#[derive(Deserialize)]
struct AccountBody {
    /// `status`, `begin`, `code`, `cancel` or `disconnect`.
    action: String,
    /// `code`: the code the person copied from the sign-in page.
    #[serde(default)]
    code: Option<String>,
    /// `begin`: `Google` or `SignInWithApple` to go straight to that provider; absent for email.
    #[serde(default)]
    provider: Option<String>,
}

/// What an ask of the account came to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub(crate) enum AccountAnswer {
    /// How the account stands. `email` is only for the person's own run.
    Status {
        /// Whether this server offers the sign-in at all.
        offered: bool,
        connected: bool,
        email: Option<String>,
        needs_reauth: bool,
        /// A sign-in under way: `idle`, `waiting` or `failed`.
        login_state: String,
        login_error: Option<String>,
    },
    /// The sign-in page's address, for the person to open in a browser. The sign-in goes on in the server.
    Begun { url: String },
    /// The sign-in took the pasted code; how it ends is for `status`.
    CodeTaken,
    /// `waiting` says whether a sign-in was under way to cancel.
    Cancelled { waiting: bool },
    /// What is left for the person: the sign-out page's address, and why the sign-in was not revoked if it was not.
    SignedOut {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sign_out_url: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        not_revoked: Option<String>,
    },
    /// Nothing happened, and why.
    Unavailable { message: String },
    /// The caller is not the person's own run: nothing was changed.
    NotPerson { message: String },
}

const NOT_PERSON_TEXT: &str = concat!(
    "this could not be tied to the person's own terminal on this machine, so nothing was changed: the person runs `agentmux account` in ",
    super::confirm_peer::persons_terminal!(),
    ", or signs in from the page",
    super::confirm_peer::on_this_mac!()
);

pub(super) async fn handle_account(State(state): State<AppState>, conn: Option<ConnectInfo<Conn>>, headers: HeaderMap, body: Bytes) -> Response {
    let admitted = match channel_gate(&headers, ROUTE, &body).await {
        Ok(a) => a,
        Err(r) => return r,
    };
    let Ok(req) = serde_json::from_slice::<AccountBody>(&body) else { return refuse(ROUTE, Reason::Code).await };
    if !matches!(req.action.as_str(), "status" | "begin" | "code" | "cancel" | "disconnect") {
        return refuse(ROUTE, Reason::Code).await;
    }
    let how = match conn {
        Some(ConnectInfo(conn)) => classify(&state, conn, is_forwarded(&headers)).await,
        None => ConfirmHow::Unknown,
    };
    proved(&admitted, json!({ "answer": answer(&state, &how, &req).await }))
}

async fn answer(state: &AppState, how: &ConfirmHow, req: &AccountBody) -> AccountAnswer {
    if req.action == "status" {
        return status(state, how.is_taken()).await;
    }
    if !how.is_taken() {
        tracing::warn!(how = %how.label(), action = %req.action, "account: a run that is not the person's own changed nothing");
        let message = match how {
            ConfirmHow::SshFromHere => super::confirm_peer::SSH_FROM_HERE_TEXT,
            _ => NOT_PERSON_TEXT,
        };
        return AccountAnswer::NotPerson { message: message.into() };
    }
    match req.action.as_str() {
        "begin" => begin(state, req.provider.clone()).await,
        "code" => take_code(req.code.clone().unwrap_or_default()),
        "cancel" => AccountAnswer::Cancelled { waiting: muxbus_login_cancel().is_ok_and(|r| r.cancelled) },
        _ => match muxbus_disconnect(state).await {
            Ok(done) => AccountAnswer::SignedOut { sign_out_url: done.sign_out_url, not_revoked: done.not_revoked },
            Err(message) => AccountAnswer::Unavailable { message },
        },
    }
}

async fn status(state: &AppState, with_email: bool) -> AccountAnswer {
    match muxbus_status(state).await {
        Ok(s) => AccountAnswer::Status {
            offered: crate::muxbus::account_sign_in_offered(),
            connected: s.connected,
            email: Some(s.email).filter(|e| with_email && !e.is_empty()),
            needs_reauth: s.needs_reauth,
            login_state: s.login_state,
            login_error: s.login_error,
        },
        Err(message) => AccountAnswer::Unavailable { message },
    }
}

/// The code the person copied from the sign-in page, for the sign-in `begin` started.
fn take_code(code: String) -> AccountAnswer {
    match muxbus_login_code(MuxBusLoginCodeReq { code }) {
        Ok(r) if r.accepted => AccountAnswer::CodeTaken,
        Ok(r) => AccountAnswer::Unavailable { message: r.error.unwrap_or_else(|| "the code was not taken".into()) },
        Err(message) => AccountAnswer::Unavailable { message },
    }
}

/// The server resolves the cloud's sign-in settings itself: the request names none. The person's browser may be on any computer,
/// so they paste the code from the page back.
async fn begin(state: &AppState, provider: Option<String>) -> AccountAnswer {
    let req = MuxBusLoginReq { cognito_domain: String::new(), client_id: String::new(), identity_provider: provider, paste_code: Some(true) };
    match muxbus_login_begin(state, req).await {
        Ok(r) if r.error.is_none() && !r.url.is_empty() => AccountAnswer::Begun { url: r.url },
        Ok(r) => AccountAnswer::Unavailable { message: r.error.unwrap_or_else(|| "the sign-in page could not be started".into()) },
        Err(message) => AccountAnswer::Unavailable { message },
    }
}

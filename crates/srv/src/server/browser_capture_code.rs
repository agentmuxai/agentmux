// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `Browser` `capture` of a login's one-time code key: the key a site shows when it sets up an authenticator goes straight
//! into the login's `totp` part (docs/specs/SPEC_VAULT_AUTHENTICATOR_CODES_AND_PASSKEYS_2026_12_16.md §3.2).
//!
//! Two ways to read it, both by the host, neither of which returns anything to the agent:
//! - the text: the element that shows the key (or the copy button beside it), which must have the `base32` shape;
//! - the picture (`qr`): the pixels of the image or canvas that shows the QR code. The host sends them to srv, srv reads the
//!   code out of them ([`crate::backend::vault::qr_read`]) and keeps only the key. The picture is never stored and never
//!   shown to the agent.
//!
//! The login (`entry`) must be saved for the page's own site, as for every use of a login: the host says which site the
//! frame is, never the page. The key is added as [`crate::backend::vault::code_add`] adds one from a file: a login the person
//! flagged `person-only` or `master` takes none from an agent, the same key again changes nothing, a different one replaces
//! the old (kept 7 days), and the history line is the agent's, with its reason. Nobody is asked; the agent's pace bounds how
//! many it does in an hour. The answer says the key was kept, never what it is.

use std::time::Duration;

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use base64::Engine;
use serde_json::{json, Value};
use zeroize::Zeroizing;

use agentmux_common::capture_shape::CaptureShape;

use super::browser_actions::{note, How, Kind};
use super::browser_attention::Waiting;
use super::browser_capture::{take_read, CaptureRequest, HOST_WAIT};
use super::browser_capture_read::{begin, check_shape, counted, read_page, what_to_read};
use super::ui_handlers::{err_response, proxy_value, target_block_id};
use super::AppState;
use crate::backend::vault::code_add::{self, Ask};
use crate::backend::vault::code_import::Parsed;
use crate::backend::vault::{history, pace, qr_read};

/// The longest a picture may take to read.
const READ_CAP: Duration = Duration::from_secs(15);

/// What the request asks to read.
#[derive(Debug)]
struct Wanted {
    /// The login that takes the key.
    entry: String,
    /// The element that shows the key, or the picture (empty when `near` names the text).
    ref_: String,
    /// For text: the shape the key must have. A picture has none.
    shape: Option<CaptureShape>,
}

fn wanted(req: &CaptureRequest) -> Result<Wanted, String> {
    if req.part.as_deref().map(str::trim).is_some_and(|p| p != "totp") {
        return Err("part is totp, a login's one-time code key: it is the one part a capture fills".into());
    }
    if req.into.is_some() || req.download {
        return Err("a one-time code key goes into a login that exists (entry): leave as and download out".into());
    }
    let entry = req.entry.as_deref().map(str::trim).filter(|e| !e.is_empty()).ok_or("name the login that takes the key (entry): Vault list shows the logins you may use")?.to_string();
    if req.qr {
        let ref_ = req.ref_.as_deref().map(str::trim).filter(|r| !r.is_empty()).ok_or("qr needs the ref of the picture or canvas that shows the code (from snapshot or find)")?.to_string();
        if req.near.is_some() || req.copy || req.shape.is_some() || req.prefix.is_some() || req.min_length.is_some() || req.max_length.is_some() {
            return Err("qr reads a picture: leave near, copy, shape, prefix, min_length and max_length out".into());
        }
        return Ok(Wanted { entry, ref_, shape: None });
    }
    if req.shape.as_deref().map(str::trim).is_some_and(|s| !s.is_empty() && s != "base32") {
        return Err("a one-time code key is read as the base32 shape: leave shape out".into());
    }
    let (ref_, _) = what_to_read(req)?;
    let shape = CaptureShape::new(req.prefix.as_deref(), Some("base32"), req.min_length, req.max_length)?;
    Ok(Wanted { entry, ref_, shape })
}

/// What was read off the page: the account (never shown), the origin of the frame it was in, the reference of the element, and
/// the wait that holds a click the person approved until the host has made it.
type Read = (Parsed, String, String, Option<Waiting>);

/// Reads the key as the text the element shows.
async fn read_text(state: &AppState, req: &CaptureRequest, block_id: &str, agent: &str, want: &Wanted) -> Result<Read, Response> {
    let (read, held) = read_page(state, req, block_id, agent, (want.ref_.as_str(), want.shape.as_ref())).await.map_err(|refused| counted(refused, want.shape.as_ref(), agent))?;
    let ref_ = read.get("ref").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| want.ref_.clone());
    let (value, origin) = take_read(read).map_err(|e| err_response(StatusCode::BAD_GATEWAY, e))?;
    check_shape(want.shape.as_ref(), &value, agent).map_err(|e| err_response(StatusCode::UNPROCESSABLE_ENTITY, e))?;
    let account = code_add::one_account(&value).map_err(|e| err_response(StatusCode::UNPROCESSABLE_ENTITY, format!("nothing was saved: {e}")))?;
    Ok((account, origin, ref_, held))
}

/// Reads the key out of the picture of a QR code: the host takes the pixels, srv reads the code in them off the async workers,
/// within [`READ_CAP`], and the picture is dropped.
async fn read_picture(state: &AppState, block_id: &str, want: &Wanted) -> Result<Read, Response> {
    let read = proxy_value(state, "capture_qr", json!({ "block_id": block_id, "ref": want.ref_ }), HOST_WAIT).await.map_err(|(code, e)| err_response(code, e))?;
    let (png, origin) = take_read(read).map_err(|e| err_response(StatusCode::BAD_GATEWAY, e))?;
    let bytes = Zeroizing::new(base64::engine::general_purpose::STANDARD.decode(png.as_bytes()).map_err(|_| err_response(StatusCode::BAD_GATEWAY, "the browser sent a picture that can't be read".into()))?);
    drop(png);
    let refused = |why: &str| err_response(StatusCode::UNPROCESSABLE_ENTITY, format!("nothing was saved: {why}"));
    let found = match tokio::time::timeout(READ_CAP, tokio::task::spawn_blocking(move || qr_read::read(&bytes))).await {
        Ok(Ok(Ok(found))) => found,
        Ok(Ok(Err(why))) => return Err(refused(&why)),
        _ => return Err(refused(qr_read::COULDNT)),
    };
    let [text] = found.as_slice() else {
        return Err(refused(&format!("that picture holds {} codes: name the element that shows only the one you want", found.len())));
    };
    let account = code_add::one_account(text).map_err(|e| refused(&e))?;
    Ok((account, origin, want.ref_.clone(), None))
}

/// What the agent is told once the key is kept.
fn kept_note(from_picture: bool, marked: bool) -> String {
    let how = if from_picture { " The picture was read inside AgentMux and not kept." } else { "" };
    let page = if marked { " While it shows on the page, screenshots black it out and eval is refused on this tab." } else { " Don't read the element again, and navigate away when you're done." };
    format!("Kept in the Vault as the login's one-time code key; you never see the key or a code.{how}{page} Browser signin types the code for you, and <login id>.totp gives it to a command.")
}

/// `POST /api/v1/ui/browser/capture` with `part: totp` or `qr`.
pub(super) async fn capture_code(state: AppState, caller: Option<axum::Extension<crate::server::caller::Caller>>, req: CaptureRequest) -> Response {
    let want = match wanted(&req) {
        Ok(w) => w,
        Err(e) => return err_response(StatusCode::BAD_REQUEST, e),
    };
    let reason = match history::require_reason(req.reason.as_deref()) {
        Ok(r) => r,
        Err(e) => return err_response(StatusCode::BAD_REQUEST, e),
    };
    let block_id = match target_block_id(&state, caller.as_deref(), &req.auth, req.pane.as_deref()) {
        Ok(b) => b,
        Err((code, e)) => return err_response(code, e),
    };
    let agent: String = req.auth.agent_id.chars().take(64).collect();
    if let Err(e) = begin(want.shape.as_ref(), &agent) {
        return err_response(StatusCode::TOO_MANY_REQUESTS, e);
    }
    let read = if req.qr { read_picture(&state, &block_id, &want).await } else { read_text(&state, &req, &block_id, &agent, &want).await };
    // Held until the approved click is made, if one waited for the person.
    let (account, origin, ref_, _held) = match read {
        Ok(r) => r,
        Err(refused) => return refused,
    };
    if origin.is_empty() {
        return err_response(StatusCode::BAD_REQUEST, "AgentMux can't tell which site this page is, so nothing was saved".into());
    }

    let ask = Ask { agent: agent.clone(), reason: reason.clone(), entry: Some(want.entry.clone()), page: Some(origin.clone()), ..Ask::default() };
    let (store, who) = (state.identity_store.clone(), agent.clone());
    let outcome = tokio::task::spawn_blocking(move || {
        let mut spent: Vec<pace::Act> = Vec::new();
        let mut spend = |act: pace::Act| {
            pace::admit(&who, std::slice::from_ref(&act))?;
            spent.push(act);
            Ok(())
        };
        let outcome = code_add::run(&store, Some(vec![account]), &ask, &mut spend);
        // A call that failed as a whole made nothing: what it spent is given back.
        if outcome.is_err() {
            pace::refund(&who, &spent);
        }
        outcome
    })
    .await
    .unwrap_or_else(|e| Err(e.to_string()));
    let log = note(&block_id, &agent, Kind::Capture).target(&ref_);
    let outcome = match outcome {
        Ok(o) => o,
        Err(e) => {
            log.how(How::Refused(e.chars().take(160).collect())).record(&state);
            return err_response(StatusCode::BAD_REQUEST, format!("nothing was saved: {e}"));
        }
    };
    if outcome.changed() {
        super::vault_handlers::publish(&state);
    }
    let Some(item) = outcome.items.first() else {
        return err_response(StatusCode::INTERNAL_SERVER_ERROR, "nothing was saved".into());
    };
    match item.outcome {
        "added" | "replaced" | "already there" => {}
        "duplicate" => {
            let why = format!("nothing was saved: this key is already on another login ({}): capture it into that one", item.label);
            log.how(How::Refused(why.chars().take(160).collect())).record(&state);
            return err_response(StatusCode::BAD_REQUEST, why);
        }
        _ => {
            let why = format!("nothing was saved: {}", item.why);
            log.how(How::Refused(why.chars().take(160).collect())).record(&state);
            return err_response(StatusCode::BAD_REQUEST, why);
        }
    }
    // Only now that the key is in the Vault is the element marked: a refused capture leaves no mark.
    let marked = proxy_value(&state, "capture_mark", json!({ "block_id": block_id, "ref": ref_ }), HOST_WAIT).await.map_err(|(_, e)| tracing::warn!(error = %e, "[vault] a captured key's element couldn't be marked")).is_ok();
    log.detail(&format!("{}'s one-time code key, captured from {origin}", item.label)).how(How::Allowed).record(&state);
    let out = json!({ "ok": true, "id": item.entry, "label": item.label, "outcome": item.outcome, "captured_from": origin, "marked": marked, "note": kept_note(req.qr, marked) });
    (StatusCode::OK, Json(out)).into_response()
}

#[cfg(test)]
#[path = "browser_capture_code_tests.rs"]
mod tests;

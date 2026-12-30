// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Reading a secret a page shows once, for the Vault
//! (docs/specs/SPEC_VAULT_GENERATE_CAPTURE_AND_BROWSER_SIGNINS_2026_10_28.md §15.1).
//!
//! Two routes, for srv only:
//! - `/agentmux/browser/capture_value` reads the element a reference names (an
//!   input's value, otherwise its text's one secret), or the value beside a label
//!   (`near`, `capture_near.rs`), and answers with the value and the origin of the
//!   frame it is in, taken from the host's own frame map, never from the page. srv
//!   stores it; the agent never sees it.
//! - `/agentmux/browser/capture_mark`, once srv has stored it, marks the element as
//!   holding a Vault value (`data-agentmux-vault`, on the element or a text node's
//!   parent). A capture srv refused leaves no mark.

use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::act::{call_on, fail, isolated_context, resolve};
use super::types::ApiResponse;
use super::vault_fill::{locate, TAINT_ATTR};
use crate::state::AppState;

/// The longest value a capture takes: a key or a token, not a page.
pub const MAX_VALUE: usize = 16 * 1024;

#[derive(Debug, Deserialize)]
pub struct CaptureReq {
    pub block_id: String,
    #[serde(rename = "ref", default)]
    pub ref_: String,
    /// Text with no reference of its own: the value beside the text that reads this (instead of `ref`).
    #[serde(default)]
    pub near: Option<String>,
    /// What the value must be, to choose it among the text around it (srv checks the value again before saving it).
    #[serde(default)]
    pub shape: Option<agentmux_common::capture_shape::CaptureShape>,
    /// A card's part: the element's whole text or value, as one short line, not a secret picked out of the text
    /// around it (a card number shows as "4242 4242 4242 4242", an expiry as "03/30").
    #[serde(default)]
    pub whole: bool,
}

#[derive(Debug, Serialize)]
pub struct Captured {
    pub value: String,
    /// The origin of the frame the element is in.
    pub origin: String,
    /// The page's URL.
    pub page: String,
    /// The reference the value was read by: the one asked for, or the one a label's value was given.
    #[serde(rename = "ref")]
    pub ref_: String,
}

/// The element's value or text, trimmed, whether it is a field (whose whole
/// value is the secret), and whether the Vault filled it: it has a fill's mark, or it is edited text inside or
/// around an element that has one. An element a capture marked ([`MARK`]) may be read again. A text node is read whole.
const READ: &str = include_str!("scripts/capture_read.js");

/// Marks the element (a text node's parent) as holding a Vault value: only once
/// the value is known to be saved, so a refused capture leaves no mark. Its value tells it apart from a fill's "1",
/// which it never replaces: a key the page makes again in the same element can be captured again.
const MARK: &str = r#"function (attr) {
  const el = this.nodeType === 1 ? this : this.parentElement;
  if (el && !el.hasAttribute(attr)) el.setAttribute(attr, "captured");
  return true;
}"#;

/// `POST /agentmux/browser/capture_value`.
pub async fn capture_value_route(
    State(state): State<Arc<AppState>>,
    Json(req): Json<CaptureReq>,
) -> (StatusCode, Json<ApiResponse<Captured>>) {
    let mut cdp = match super::routes::open_dedicated_pane(&state, &req.block_id, "vault-capture").await {
        Ok(c) => c,
        Err(e) => return fail(e),
    };
    let result = capture(&state, &mut cdp, &req).await;
    match result {
        Ok(data) => (StatusCode::OK, Json(ApiResponse::ok(data))),
        Err(e) => fail(e),
    }
}

async fn capture(state: &Arc<AppState>, root: &mut super::cdp::CdpSession, req: &CaptureReq) -> Result<Captured, String> {
    let ref_ = match req.near.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
        Some(label) => super::capture_near::resolve(state, root, &req.block_id, label, req.shape.as_ref()).await?,
        None => req.ref_.clone(),
    };
    let (located, backend, frame) = locate(state, &req.block_id, &ref_, root).await?;
    let mut in_frame = root.in_session(frame.as_ref().and_then(|f| f.session.as_deref()));
    let cdp = &mut in_frame;
    let ctx = isolated_context(cdp, frame.as_ref().map(|f| f.frame_id.as_str())).await?;
    let obj = resolve(cdp, backend, ctx, &ref_).await?;
    let read = call_on(cdp, &obj, READ, vec![json!(TAINT_ATTR)]).await?;
    refuse_marked(&read, &ref_)?;
    let Some(text) = read.get("value").and_then(Value::as_str) else {
        return Err(format!("{ref_} has no text to save"));
    };
    let field = read.get("field").and_then(Value::as_bool).unwrap_or(false);
    let value = if req.whole { whole(text, &ref_)? } else { pick(text, field, &ref_, req.shape.as_ref())? };
    Ok(Captured { value, origin: located.origin, page: located.page, ref_ })
}

/// `POST /agentmux/browser/capture_mark`: the element's value is in the Vault now.
pub async fn capture_mark_route(
    State(state): State<Arc<AppState>>,
    Json(req): Json<CaptureReq>,
) -> (StatusCode, Json<ApiResponse<Value>>) {
    let mut cdp = match super::routes::open_dedicated_pane(&state, &req.block_id, "vault-capture-mark").await {
        Ok(c) => c,
        Err(e) => return fail(e),
    };
    let result = mark(&state, &mut cdp, &req).await;
    match result {
        Ok(()) => (StatusCode::OK, Json(ApiResponse::ok(json!({ "marked": true })))),
        Err(e) => fail(e),
    }
}

async fn mark(state: &Arc<AppState>, root: &mut super::cdp::CdpSession, req: &CaptureReq) -> Result<(), String> {
    let (_, backend, frame) = locate(state, &req.block_id, &req.ref_, root).await?;
    let mut in_frame = root.in_session(frame.as_ref().and_then(|f| f.session.as_deref()));
    let cdp = &mut in_frame;
    let ctx = isolated_context(cdp, frame.as_ref().map(|f| f.frame_id.as_str())).await?;
    let obj = resolve(cdp, backend, ctx, &req.ref_).await?;
    call_on(cdp, &obj, MARK, vec![json!(TAINT_ATTR)]).await?;
    Ok(())
}

/// Refuses an element that holds a value from the Vault: a page may show it in another form (a card number in groups
/// of four), and saved as a new entry it could be used where the person is asked for the one it came from.
fn refuse_marked(read: &Value, ref_: &str) -> Result<(), String> {
    match read.get("marked").and_then(Value::as_bool) {
        Some(false) => Ok(()),
        _ => Err(format!("{ref_} holds a value the Vault filled in: it is in the Vault already, so nothing was saved")),
    }
}

/// The secret in what was read: a field's whole value; in text, its one token with
/// a one-time secret's shape, or the shape the agent gave (text like "Value: <secret>" is
/// more than the secret).
fn pick(text: &str, field: bool, ref_: &str, shape: Option<&agentmux_common::capture_shape::CaptureShape>) -> Result<String, String> {
    check(text, ref_)?;
    if field || !text.chars().any(char::is_whitespace) {
        return Ok(text.to_string());
    }
    let tokens: Vec<&str> = text.split_whitespace().filter(|t| super::capture_near::is_value_token(t, shape, false)).collect();
    match tokens.as_slice() {
        [one] => Ok(one.to_string()),
        [] => Err(format!("{ref_} holds text, not one secret: capture the element that holds only the value (its own line in a scoped snapshot)")),
        _ => Err(format!("{ref_} holds {} secrets: capture the element that holds only the one you want", tokens.len())),
    }
}

/// The longest a card's part is: a name on a card is the longest.
const MAX_PART: usize = 120;

/// What a card's part element shows, whole: one line, not empty, not a page's worth of text.
fn whole(text: &str, ref_: &str) -> Result<String, String> {
    check(text, ref_)?;
    if text.chars().count() > MAX_PART || text.contains('\n') {
        return Err(format!("{ref_} holds more than one card part: name the element that holds only this one (its own line in a scoped snapshot)"));
    }
    Ok(text.to_string())
}

/// A value worth saving: not empty, and not a page's worth of text.
fn check(value: &str, ref_: &str) -> Result<(), String> {
    if value.is_empty() {
        return Err(format!("{ref_} is empty: there is nothing to save"));
    }
    if value.len() > MAX_VALUE {
        return Err(format!("{ref_} holds more than {} KB, more than a key or token: name the element that holds only the value", MAX_VALUE / 1024));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_around_a_secret_is_left_out_and_a_fields_value_is_kept_whole() {
        let secret = "Xy8Q~abcDEF1234ghijKLmnoPQRstu.vwxYZ0123";
        assert_eq!(pick(&format!("Value {secret}"), false, "e5", None).unwrap(), secret);
        assert_eq!(pick(secret, false, "e5", None).unwrap(), secret);
        let codes = "recovery codes:\nabcd-1234 efgh-5678\nijkl-9012";
        assert_eq!(pick(codes, true, "e8", None).unwrap(), codes, "a field's value is the secret, spaces, lines and all");
        let none = pick("Copy this value now please", false, "e5", None).unwrap_err();
        assert!(none.contains("not one secret"), "{none}");
        let two = pick(&format!("{secret} and {secret}"), false, "e5", None).unwrap_err();
        assert!(two.contains("holds 2 secrets") && !two.contains(secret), "{two}");
    }

    #[test]
    fn a_field_the_vault_filled_is_not_read_into_the_vault() {
        assert!(refuse_marked(&json!({ "value": "4242 4242 4242 4242", "marked": false }), "e1").is_ok());
        let err = refuse_marked(&json!({ "value": "4242 4242 4242 4242", "marked": true }), "e1").unwrap_err();
        assert!(err.contains("in the Vault already") && !err.contains("4242"), "{err}");
        assert!(MARK.contains("!el.hasAttribute(attr)") && MARK.contains(r#""captured""#), "a capture's own mark is not a fill's");
        assert!(refuse_marked(&json!({ "value": "x" }), "e1").is_err(), "a read that can't tell is refused");
    }

    #[test]
    fn a_card_part_is_the_elements_whole_text_on_one_short_line() {
        assert_eq!(whole("4242 4242 4242 4242", "e1").unwrap(), "4242 4242 4242 4242");
        assert_eq!(whole("Alex Doe", "e2").unwrap(), "Alex Doe");
        assert!(pick("4242 4242 4242 4242", false, "e1", None).is_err(), "picked as a secret, a spaced number would not be taken");
        let two = whole("03/30\n123", "e3").unwrap_err();
        assert!(two.contains("more than one card part") && !two.contains("123"), "{two}");
        assert!(whole(&"x".repeat(121), "e4").is_err());
        assert!(whole("", "e5").unwrap_err().contains("nothing to save"));
    }

    #[test]
    fn an_empty_or_page_sized_element_is_refused_without_quoting_it() {
        assert!(check("Xy8Q~abcDEF1234ghijKLmnoPQRstu.vwxYZ0123", "e3").is_ok());
        assert!(check("", "e3").unwrap_err().contains("nothing to save"));
        let page = "word ".repeat(5000);
        let err = check(&page, "e3").unwrap_err();
        assert!(err.contains("more than 16 KB") && !err.contains("word"), "{err}");
    }
}

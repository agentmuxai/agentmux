// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Typing a one-time code into the code field of a sign-in the agent is doing
//! (docs/specs/SPEC_AGENT_SIGN_IN_AUTONOMY_2026_12_12.md §4.1).
//!
//! `/agentmux/browser/totp_fill`, for srv only: srv has made the login's current code and says which exact origin the
//! login is saved for. The host looks for one visible code field in the page's own (top) frame, and only if that frame is
//! of exactly that origin and shows no password field: a field the page marks `autocomplete="one-time-code"`, or else the
//! only visible text, phone or number field whose name, id, label or placeholder reads as a code. It types the code there
//! with the same checks as a password ([`type_into_top`]: origin, kind, visible, on top, not in a frame) and marks the
//! field as holding a Vault value, so every snapshot, read-back and screenshot treats it as secret. The answer never holds
//! the code. A page with no such field yet is looked at again for a few seconds (the code page follows the password page).

use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::act::fail;
use super::cdp::CdpSession;
use super::signin_fill::{frames_for, object, type_into_top, VISIBLE};
use super::types::ApiResponse;
use crate::state::AppState;

#[derive(Deserialize)]
pub struct TotpFillReq {
    pub block_id: String,
    /// The exact origin the login is saved for: only the page's own frame, and only if it is of this origin, is typed into.
    pub origin: String,
    /// Held only for the length of this request.
    pub code: String,
}

#[derive(Debug, Serialize)]
pub struct TotpFillData {
    pub filled: bool,
    /// The page had the code (also when it then refused it): the time step is used.
    pub typed: bool,
    /// Why a typed code was not kept; empty otherwise.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub note: String,
}

/// How long a code field has to show, and how often the page is looked at.
const WAIT: Duration = Duration::from_secs(8);
const POLL: Duration = Duration::from_millis(400);

/// The one visible code field of a page with no visible password field: marked as a one-time code by the page, or the only
/// visible text, phone or number field named like one (by its name, id, aria-label, placeholder or the text of its label). More than one candidate is not a code step, and nothing is typed.
fn find_code() -> String {
    format!(
        r#"(() => {{
  const visible = {VISIBLE};
  if ([...document.querySelectorAll("input[type=password]")].some(visible)) return null;
  const fields = [...document.querySelectorAll("input")].filter((i) => ["text", "tel", "number", ""].includes(i.type) && visible(i));
  const marked = fields.filter((i) => (i.getAttribute("autocomplete") || "").toLowerCase().includes("one-time-code"));
  if (marked.length) return marked.length === 1 ? marked[0] : null;
  const hint = /(otp|one.?time|verification|security.?code|authenticator|totp|2fa|mfa|passcode|\bcode\b|\btoken\b)/i;
  const named = fields.filter((i) => hint.test([i.name, i.id, i.getAttribute("aria-label"), i.placeholder, ...(i.labels ? [...i.labels].map((l) => l.textContent) : [])].join(" ")));
  return named.length === 1 ? named[0] : null;
}})()"#
    )
}

/// `POST /agentmux/browser/totp_fill`.
pub async fn totp_fill_route(State(state): State<Arc<AppState>>, Json(req): Json<TotpFillReq>) -> (StatusCode, Json<ApiResponse<TotpFillData>>) {
    let mut cdp = match super::routes::open_dedicated_pane(&state, &req.block_id, "totp-fill").await {
        Ok(c) => c,
        Err(e) => return fail(e),
    };
    let mut typed = false;
    let result = fill(&mut cdp, &req, &mut typed).await;
    // The code counts once the page has had it, also when the page then refused it.
    if typed {
        super::typed_value::note_typed(&state, &mut cdp, &req.block_id, &req.code).await;
    }
    match result {
        Ok(data) => (StatusCode::OK, Json(ApiResponse::ok(data))),
        // The page had the code, so this is not "nothing was typed": srv keeps the step used.
        Err(note) if typed => (StatusCode::OK, Json(ApiResponse::ok(TotpFillData { filled: false, typed: true, note }))),
        Err(e) => fail(e),
    }
}

async fn fill(root: &mut CdpSession, req: &TotpFillReq, typed: &mut bool) -> Result<TotpFillData, String> {
    let deadline = Instant::now() + WAIT;
    let mut last_look: Option<String> = None;
    loop {
        // A look that fails (a frame or context gone mid-navigation) is "not yet"; only a refusal of the typing ends it.
        match look(root, req, typed).await {
            Ok(Some(typed_result)) => return typed_result.map(|()| TotpFillData { filled: true, typed: true, note: String::new() }),
            Ok(None) => {}
            Err(e) => last_look = Some(e),
        }
        if Instant::now() >= deadline {
            let seen = last_look.map(|e| format!(" (the last look at the page failed: {e})")).unwrap_or_default();
            return Err(format!("no code field of {} showed in the page's own frame within {} seconds, so nothing was typed{seen}", req.origin, WAIT.as_secs()));
        }
        tokio::time::sleep(POLL).await;
    }
}

/// One look at the page's own frame: `None` when it is not of the origin or shows no code field, else what typing the code
/// into the field did.
async fn look(root: &mut CdpSession, req: &TotpFillReq, typed: &mut bool) -> Result<Option<Result<(), String>>, String> {
    let tree = root.call("Page.getFrameTree", json!({})).await?;
    let top = tree.pointer("/frameTree/frame/id").and_then(Value::as_str).ok_or("the page has no frame to look at")?.to_string();
    for (session, frames) in frames_for(root, &req.origin).await? {
        let mut cdp = root.in_session(session.as_deref());
        for frame in frames.into_iter().filter(|f| *f == top) {
            let ctx = super::act::isolated_context(&mut cdp, Some(&frame)).await?;
            let Some(field) = object(&mut cdp, ctx, &find_code()).await? else { continue };
            return Ok(Some(type_into_top(&mut cdp, &field, &req.code, &req.origin, "code", typed).await));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_script_takes_one_visible_code_field_and_never_a_password_page() {
        let find = find_code();
        for needle in ["input[type=password]", ".some(visible)", "one-time-code", "marked.length === 1", "named.length === 1", "visible", "i.labels"] {
            assert!(find.contains(needle), "{needle}");
        }
        // Only a plain text, phone or number field; never an email or a hidden or password one.
        assert!(find.contains(r#"["text", "tel", "number", ""]"#) && !find.contains("email"));
    }

    #[test]
    fn the_code_goes_only_through_the_checked_typing_into_the_pages_own_frame_of_the_origin() {
        let code = include_str!("totp_fill.rs").split("#[cfg(test)]").next().unwrap().to_string();
        assert!(code.contains(r#"type_into_top(&mut cdp, &field, &req.code, &req.origin, "code", typed)"#));
        assert!(code.contains("filter(|f| *f == top)"), "only the top frame");
        assert!(code.contains("frames_for(root, &req.origin)"), "only frames of exactly the origin");
        assert!(!code.contains("insert_text") && !code.contains("Input.dispatchKeyEvent"), "nothing is typed where the focus is");
    }

    #[test]
    fn a_request_names_the_pane_the_origin_and_the_code() {
        let req: TotpFillReq = serde_json::from_value(json!({ "block_id": "b", "origin": "https://a.example.com", "code": "123456" })).unwrap();
        assert_eq!((req.block_id.as_str(), req.origin.as_str(), req.code.as_str()), ("b", "https://a.example.com", "123456"));
    }
}

// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Filling a strong password into a sign-up form
//! (docs/specs/SPEC_VAULT_GENERATE_CAPTURE_AND_BROWSER_SIGNINS_2026_10_28.md §6.2).
//!
//! `/agentmux/browser/signup_fill`, for srv only: srv sends the password it
//! made and already keeps in the Vault, once the person chose "Use a strong
//! password" from the pane's operator-only menu, and the frame origin it is
//! for. The host finds the field for a new password in a frame of exactly that
//! origin, by the rules `signin_notice.js` offered it by, and its confirm field
//! if the form has one, and sets the password into both with the sign-in
//! fill's checks ([`super::signin_fill::type_into`]): still a visible password
//! field of that origin, on top, marked as holding a Vault value. The answer
//! never holds the value.

use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;
use serde::{Deserialize, Serialize};

use agentmux_common::browser_control_types::NOTHING_TYPED;

use super::act::fail;
use super::cdp::CdpSession;
use super::signin_fill::{call_on_object, focused_element, frames_for, give_back_focus, object, type_into, VISIBLE};
use super::types::ApiResponse;
use crate::state::AppState;

#[derive(Deserialize)]
pub struct SignupFillReq {
    pub block_id: String,
    /// The exact origin the password was made for: only a frame of this origin is filled.
    pub origin: String,
    /// The token the listener put on the field it offered (`data-agentmux-signup`):
    /// only that field is filled.
    pub field: String,
    /// Held only for the length of this request.
    pub password: String,
    /// The pick was made with Tab (or Shift+Tab), which moved focus on before this ran: give focus back to where
    /// it went once the fields are filled.
    #[serde(default)]
    pub keep_focus: bool,
}

#[derive(Debug, Serialize)]
pub struct SignupFillData {
    /// How many fields took it: the new password, and its confirm fields.
    pub fields: u8,
}

/// Which password fields count when telling a sign-up form's shape: those the
/// page renders, as `signin_notice.js` counts them (`shown`), so the field it
/// offered is the field found here. The one filled must also be [`VISIBLE`].
pub(super) const SHOWN: &str = r#"(el) => el.isConnected && el.getClientRects().length > 0 && getComputedStyle(el).visibility !== "hidden""#;

/// Which of a form's shown password fields is the current one, which makes the form a password change (§7.3):
/// the one marked `current-password`; else one called current or old; else the first of a form that marks nothing,
/// when the second is called new or there are three, and the second is not a confirmation of the first. `null` for
/// a sign-up. The listener (`signin_notice.js`), the probe and the filler use this one rule.
pub(super) const CURRENT_OF: &str = r#"(passwords) => {
  const ac = (i) => (i.getAttribute("autocomplete") || "").toLowerCase();
  const described = (el) => [...(el.labels || [])].map((l) => l.textContent).join(" ") + ` ${el.name} ${el.id} ${el.placeholder || ""} ${el.getAttribute("aria-label") || ""}`;
  const marked = passwords.find((i) => ac(i).includes("current-password"));
  if (marked || passwords.length < 2) return marked || null;
  const again = /confirm|repeat|retype|again|verify|re-?enter|password2|passwd2|pwd2/i;
  const isNew = (i) => ac(i).includes("new-password") || /new/i.test(described(i));
  const old = passwords.find((i) => !isNew(i) && !again.test(described(i)) && /current|existing|(^|[^a-z])old([^a-z]|pass|pw|$)/i.test(described(i)));
  if (old) return old;
  const [first, second] = passwords;
  if (isNew(first) || again.test(described(second))) return null;
  const notAPassword = /(^|[^a-z])(pin|otp|cvv|cvc|2fa|mfa|passcode|code)([^a-z]|$)/i;
  return isNew(second) || passwords.filter((i) => !notAPassword.test(described(i))).length >= 3 ? first : null;
}"#;

/// A password change's field for the new password (§7.3), given the form's visible `passwords`, its
/// `current` one and the `others`: the one marked `new-password`, else the first after the current one.
/// The listener (`signin_notice.js`) and the probe say the same.
pub(super) const CHANGE_NEW_RULE: &str =
    r#"others.find((i) => ac(i).includes("new-password")) || others.find((i) => passwords.indexOf(i) > passwords.indexOf(current))"#;

/// The field the listener offered, by its token, if it is still a visible
/// field for a new password: marked `new-password`, the first of two password
/// fields whose second says confirm, or a form's one password field with a
/// button like "Create account". In a form with a `current-password` field (a
/// password change, §7.3) only that form's field for the new password, never
/// the current one.
fn find_new_password(token: &str) -> String {
    let token = serde_json::to_string(token).unwrap_or_default();
    format!(
        r#"(() => {{
  const token = {token};
  const visible = {VISIBLE};
  const shown = {SHOWN};
  const ac = (i) => (i.getAttribute("autocomplete") || "").toLowerCase();
  const confirmWords = /confirm|repeat|retype|again|verify/i;
  const signupWords = /create (an |your )?account|sign ?up|register|join/i;
  const described = (el) => [...(el.labels || [])].map((l) => l.textContent).join(" ") + ` ${{el.name}} ${{el.id}} ${{ac(el)}} ${{el.placeholder || ""}}`;
  for (const p of [...document.querySelectorAll("input[type=password]")].filter(visible)) {{
    if (p.getAttribute("data-agentmux-signup") !== token) continue;
    const group = p.form || p.closest("form");
    const passwords = [...(group || document).querySelectorAll("input[type=password]")].filter(shown);
    const current = ({CURRENT_OF})(passwords);
    if (current) {{
      const others = passwords.filter((i) => i !== current && !ac(i).includes("current-password"));
      if (p === ({CHANGE_NEW_RULE})) return p;
      continue;
    }}
    if (ac(p).includes("new-password")) return p;
    if (passwords.length === 2 && p === passwords[0] && confirmWords.test(described(passwords[1]))) return p;
    if (passwords.length === 1 && group && [...group.querySelectorAll("button, input[type=submit]")].some((b) => signupWords.test(b.textContent || b.value || ""))) return p;
  }}
  return null;
}})()"#
    )
}

/// The fields that take the same new password as `this`, the field that was offered: the `index`-th of them, or
/// null. A password field the page renders, in the same form (or the page, with no form), that is never a
/// current password and never a PIN or a code, and that is any of: the other of exactly two (whichever of the
/// two was offered), marked `new-password`, named like a confirmation, or (inside a form) after `this`. So the
/// new password and its confirmation always get the same value, whatever the form calls them and however many
/// there are. With no form the fields are the whole page's, so a current password told only by its place is no ground to
/// take the two others as a pair. Each is filled only if it is [`VISIBLE`] too (`type_into` checks). `__SHOWN__` and `__INDEX__` are put in.
pub(super) const CONFIRM_FIELDS: &str = r#"function () {
  const shown = __SHOWN__;
  const index = __INDEX__;
  const ac = (i) => (i.getAttribute("autocomplete") || "").toLowerCase();
  const described = (el) => [...(el.labels || [])].map((l) => l.textContent).join(" ") + ` ${el.name} ${el.id} ${ac(el)} ${el.placeholder || ""} ${el.getAttribute("aria-label") || ""}`;
  const confirmWords = /confirm|repeat|retype|again|verify|re-?enter|password2|passwd2|pwd2/i;
  const notAPassword = /(^|[^a-z])(pin|otp|cvv|cvc|2fa|mfa|passcode|code)([^a-z]|$)/i;
  const shortNumber = (el) => (el.getAttribute("inputmode") || "").toLowerCase() === "numeric" && el.maxLength > 0 && el.maxLength <= 8;
  const form = this.form || this.closest("form");
  const passwords = [...(form || document).querySelectorAll("input[type=password]")].filter(shown);
  const current = (__CURRENT_OF__)(passwords);
  const settable = passwords.filter((p) => p !== current && !ac(p).includes("current-password"));
  const guessed = !!current && !ac(current).includes("current-password");
  const pair = settable.length === 2 && settable.includes(this) && (!!form || !guessed);
  const after = (p) => !!(this.compareDocumentPosition(p) & Node.DOCUMENT_POSITION_FOLLOWING);
  const wanted = settable.filter((p) => p !== this && !notAPassword.test(described(p)) && !shortNumber(p) && (pair || ac(p).includes("new-password") || confirmWords.test(described(p)) || (!!form && after(p))));
  return wanted[index] || null;
}"#;

/// Most fields filled with the new password besides the first: a confirmation, and what a form adds to it.
const MAX_CONFIRM: usize = 3;

fn confirm_field(index: usize) -> String {
    CONFIRM_FIELDS.replace("__CURRENT_OF__", CURRENT_OF).replace("__SHOWN__", SHOWN).replace("__INDEX__", &index.to_string())
}

/// The fields that take the same password as `field`, found before the first value goes in (setting it runs the page's handlers).
async fn confirm_fields(cdp: &mut CdpSession, field: &str) -> Result<Vec<String>, String> {
    let mut found = Vec::new();
    for index in 0..MAX_CONFIRM {
        match call_on_object(cdp, field, &confirm_field(index)).await? {
            Some(confirm) => found.push(confirm),
            None => break,
        }
    }
    Ok(found)
}

/// `POST /agentmux/browser/signup_fill`.
pub async fn signup_fill_route(State(state): State<Arc<AppState>>, Json(req): Json<SignupFillReq>) -> (StatusCode, Json<ApiResponse<SignupFillData>>) {
    let mut cdp = match super::routes::open_dedicated_pane(&state, &req.block_id, "signup-fill").await {
        Ok(c) => c,
        Err(e) => return fail(format!("{e} {NOTHING_TYPED}")),
    };
    // srv closed the list as it started this: the page's listener is told, so its keys are the page's again.
    if let Some(id) = cdp.browser_id() {
        crate::browser_pane::signin_list::clear(id).await;
    }
    let mut typed = false;
    let result = fill(&mut cdp, &req, &mut typed).await;
    if typed {
        super::typed_value::note_typed(&state, &mut cdp, &req.block_id, &req.password).await;
    }
    match result {
        Ok(data) => (StatusCode::OK, Json(ApiResponse::ok(data))),
        Err(e) if !typed => fail(format!("{e} {NOTHING_TYPED}")),
        Err(e) => fail(e),
    }
}

/// `typed` is set once the page has had the password.
async fn fill(root: &mut CdpSession, req: &SignupFillReq, typed: &mut bool) -> Result<SignupFillData, String> {
    if req.field.is_empty() || req.field.len() > 64 || !req.field.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Err("no field was offered for this password, so nothing was filled".to_string());
    }
    for (session, frames) in frames_for(root, &req.origin).await? {
        let mut cdp = root.in_session(session.as_deref());
        for frame in frames {
            let ctx = super::act::isolated_context(&mut cdp, Some(&frame)).await?;
            let Some(field) = object(&mut cdp, ctx, &find_new_password(&req.field)).await? else { continue };
            let mut confirms = confirm_fields(&mut cdp, &field).await?;
            let focused = if req.keep_focus { focused_element(&mut cdp, ctx).await } else { None };
            type_into(&mut cdp, &field, &req.password, &req.origin, "password", typed).await?;
            // A form may show its confirm field only once the first has a value.
            if confirms.is_empty() {
                confirms = confirm_fields(&mut cdp, &field).await?;
            }
            let mut fields = 1;
            for confirm in &confirms {
                type_into(&mut cdp, confirm, &req.password, &req.origin, "password", typed).await?;
                fields += 1;
            }
            if let Some(focused) = focused {
                give_back_focus(&mut cdp, &focused).await;
            }
            return Ok(SignupFillData { fields });
        }
    }
    Err(format!("the field for a new password the offer was for isn't on {} now, so nothing was filled", req.origin))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_field_for_a_new_password_is_filled_never_a_password_change() {
        let find = find_new_password("t-1");
        for needle in ["input[type=password]", "visible", "current-password", "continue", "new-password", "passwords.length === 2", "confirmWords", "signupWords"] {
            assert!(find.contains(needle), "{needle}");
        }
        let at = |needle: &str| find.find(needle).unwrap_or_else(|| panic!("{needle}"));
        assert!(at(r#"ac(i).includes("current-password")"#) < at(r#"ac(p).includes("new-password")"#), "a password change is handled first");
        assert!(find.contains(&format!("if (p === ({CHANGE_NEW_RULE})) return p;")), "in a password change only its field for the new password");
        let confirm = confirm_field(0);
        assert!(confirm.contains("settable.length === 2 && settable.includes(this)"), "either field of the pair fills the other");
        assert!(confirm.contains(r#"includes("current-password")"#), "the current password is never the confirmation");
        assert!(!confirm.contains("__SHOWN__") && !confirm.contains("__INDEX__") && confirm.contains("const index = 0;"), "both are put in");
    }

    #[test]
    fn only_the_field_the_offer_was_for_is_filled() {
        let find = find_new_password("t-1");
        assert!(find.contains(r#"const token = "t-1";"#));
        let at = |needle: &str| find.find(needle).unwrap_or_else(|| panic!("{needle}"));
        assert!(at(r#"p.getAttribute("data-agentmux-signup") !== token"#) < at(r#"ac(p).includes("new-password")"#), "the token is checked before anything else");
        assert!(crate::browser_pane::signin_notice::SCRIPT.contains(r#"const SIGNUP_ATTR = "data-agentmux-signup";"#));
        // A token is written into the script as a JSON string: never code.
        assert!(find_new_password(r#"x"; alert(1); ""#).contains(r#"const token = "x\"; alert(1); \"";"#));
    }

    #[test]
    fn the_rules_match_the_listener_that_offered_the_field() {
        let script = crate::browser_pane::signin_notice::SCRIPT;
        // The same fields counted: the listener's `shown`, word for word.
        let body = SHOWN.trim_start_matches("(el) => ");
        assert!(script.contains(&format!("const shown = (el) => {body};")), "signin_notice.js counts fields with: {body}");
        assert!(find_new_password("t-1").contains(".filter(shown)") && confirm_field(0).contains(".filter(shown)"));
        for words in ["/confirm|repeat|retype|again|verify/i", "/create (an |your )?account|sign ?up|register|join/i"] {
            assert!(script.contains(words), "signin_notice.js: {words}");
            assert!(find_new_password("t-1").contains(words), "signup_fill.rs: {words}");
        }
    }
}

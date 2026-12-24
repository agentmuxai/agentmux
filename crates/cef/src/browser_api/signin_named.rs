// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A saved password into the field an agent names
//! (docs/specs/SPEC_VAULT_GENERATE_CAPTURE_AND_BROWSER_SIGNINS_2026_10_28.md §7.3).
//!
//! [`super::signin_fill`] looks for a form with one password field. A password change shows several, so there the
//! agent names the one for the current password by its ref. Only that field takes the saved password, with the
//! same origin, visibility and frame checks as any sign-in; a field for a new password never does.

use std::sync::Arc;

use super::act::{call_on, isolated_context, resolve};
use super::cdp::CdpSession;
use super::signin_fill::{type_into, SigninFillData, SigninFillReq, VISIBLE};
use super::signup_fill::{CURRENT_OF, SHOWN};
use super::vault_fill::locate;
use crate::state::AppState;

/// On the named element: whether it is the visible field for the current password, which is the form's one password
/// field, or the one [`CURRENT_OF`] takes for current. Never one marked `new-password`.
fn current_password_js() -> String {
    format!(
        r#"function () {{
  const visible = {VISIBLE};
  const shown = {SHOWN};
  if (!(this instanceof HTMLInputElement) || this.type !== "password" || !visible(this)) return false;
  if ((this.getAttribute("autocomplete") || "").toLowerCase().includes("new-password")) return false;
  const group = this.form || this.closest("form");
  const passwords = [...(group || document).querySelectorAll("input[type=password]")].filter(shown);
  return passwords.length === 1 ? passwords[0] === this : ({CURRENT_OF})(passwords) === this;
}}"#
    )
}

/// Types the password into `ref_`, if it is the current-password field of a page of the sign-in's origin. No user
/// name is typed.
pub(super) async fn fill_named(state: &Arc<AppState>, root: &mut CdpSession, req: &SigninFillReq, ref_: &str, typed: &mut bool) -> Result<SigninFillData, String> {
    let (located, backend, frame) = locate(state, &req.block_id, ref_, root).await?;
    if located.origin != req.origin {
        return Err(format!("{ref_} isn't on {}, so nothing was typed", req.origin));
    }
    let mut cdp = root.in_session(frame.as_ref().and_then(|f| f.session.as_deref()));
    let ctx = isolated_context(&mut cdp, frame.as_ref().map(|f| f.frame_id.as_str())).await?;
    let field = resolve(&mut cdp, backend, ctx, ref_).await?;
    if call_on(&mut cdp, &field, &current_password_js(), vec![]).await?.as_bool() != Some(true) {
        return Err(format!("{ref_} isn't a field for the current password: name the visible field that asks for it, so nothing was typed"));
    }
    type_into(&mut cdp, &field, &req.password, &req.origin, "password", typed).await?;
    Ok(SigninFillData { filled: true, username_filled: false, typed: true, note: String::new(), page_accounts: Vec::new() })
}

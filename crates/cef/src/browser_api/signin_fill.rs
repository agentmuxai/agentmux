// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Filling a saved sign-in the person chose
//! (docs/specs/SPEC_VAULT_GENERATE_CAPTURE_AND_BROWSER_SIGNINS_2026_10_28.md §5.3).
//!
//! `/agentmux/browser/signin_fill`, for srv only: srv sends the user name and
//! password of the `login` entry the person picked from the pane's "Sign in as"
//! menu (operator-only, so no agent's `UI` click reaches it), and the frame
//! origin it is saved for. The host finds a sign-in
//! form in a frame of exactly that origin (one visible `type=password` field in
//! its form or field group, and its user name field), types the user name, finds
//! the password field again (a page can swap it meanwhile), types the password,
//! and marks both fields (`data-agentmux-vault`) so every snapshot, read-back
//! and screenshot treats them as secret. The answer never holds a value.
//!
//! An identifier-first sign-in (Google, Microsoft, AWS) has two pages: a user name page with no password field,
//! then a password page. Where the page shows only a user name field, the host types the user name into it, presses
//! Enter, and waits for the password page on the page's own frame and the same exact origin; it types the password
//! there and nowhere else. It stops, with nothing more typed, when no password page comes (a captcha, a passkey, a
//! code), or when the page goes to another origin than the one the sign-in is saved for.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;
use cef::ImplBrowser;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::act::{call_on, fail, PREPARE_FILL, SET_VALUE};
use super::cdp::CdpSession;
use super::types::ApiResponse;
use super::vault_fill::TAINT_ATTR;
use crate::state::AppState;

#[derive(Deserialize)]
pub struct SigninFillReq {
    pub block_id: String,
    /// The exact origin the sign-in is saved for: only a frame of this origin is filled.
    pub origin: String,
    pub username: String,
    /// Held only for the length of this request.
    pub password: String,
    /// The pick was made with Tab (or Shift+Tab), which moved focus on before this ran: give focus back to where
    /// it went once the fields are typed, since typing focuses each one.
    #[serde(default)]
    pub keep_focus: bool,
    /// The ref of the one field to type the password into ([`super::signin_named`]): a form with several.
    #[serde(default)]
    pub field: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct SigninFillData {
    pub filled: bool,
    /// The form had a user name field and it was filled.
    pub username_filled: bool,
    /// The page had the password, also when it then refused it: srv counts such a sign-in as used.
    pub typed: bool,
    /// Why a typed password was not kept; empty otherwise.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub note: String,
    /// Account addresses the page itself shows (a chooser tile, an account
    /// heading), at most four, when it shows any: the answer names them, so an
    /// agent can see when the page is about to sign in as another account
    /// than the Vault entry's. Empty when the page shows none it can tell.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub page_accounts: Vec<String>,
}

/// A field a person can see and type into: shown, not hidden by style,
/// `aria-hidden` or a clip, not transparent, not disabled or read-only. A
/// sign-in is never typed into a field the person can't see (§10.2); that it
/// is on screen and on top is checked once it is scrolled to ([`ON_TOP`]).
pub(super) const VISIBLE: &str = r#"(el) => {
  if (!el || !el.isConnected || el.disabled || el.readOnly) return false;
  const r = el.getBoundingClientRect();
  if (r.width < 2 || r.height < 2) return false;
  for (let n = el; n && n.nodeType === 1; n = n.parentElement) {
    const s = getComputedStyle(n);
    if (s.visibility === "hidden" || s.display === "none" || Number(s.opacity) === 0) return false;
    if (n.getAttribute("aria-hidden") === "true") return false;
    if (s.clip && s.clip !== "auto") return false;
  }
  const own = getComputedStyle(el).clipPath;
  return !own || own === "none";
}"#;

/// Whether `this`, scrolled to, is on screen and is what a click at its centre
/// would reach: nothing of the page's is drawn over it.
const ON_TOP: &str = r#"function () {
  const r = this.getBoundingClientRect();
  const x = r.left + r.width / 2, y = r.top + r.height / 2;
  const w = this.ownerDocument.defaultView;
  if (!w || x < 0 || y < 0 || x > w.innerWidth || y > w.innerHeight) return false;
  const root = this.getRootNode();
  const at = (root && typeof root.elementFromPoint === "function" ? root : this.ownerDocument).elementFromPoint(x, y);
  return at === this;
}"#;

/// The sign-in form's password field: one visible `type=password` field in its
/// form or, outside a form, in the page, and not one for a new password.
fn find_password() -> String {
    format!(
        r#"(() => {{
  const visible = {VISIBLE};
  const shown = (root) => [...root.querySelectorAll("input[type=password]")].filter(visible);
  for (const p of shown(document)) {{
    if ((p.getAttribute("autocomplete") || "").toLowerCase().includes("new-password")) continue;
    if (shown(p.form || document).length === 1) return p;
  }}
  return null;
}})()"#
    )
}

/// The user name field that goes with this password field: the one marked as
/// such, else the last visible text or email field before it.
fn user_for() -> String {
    format!(
        r#"function () {{
  const visible = {VISIBLE};
  const inputs = [...(this.form || document).querySelectorAll("input")].filter(visible);
  const typed = (i) => ["text", "email", "tel", ""].includes(i.type);
  const marked = inputs.find((i) => i !== this && /\b(username|email)\b/.test((i.getAttribute("autocomplete") || "").toLowerCase()));
  if (marked) return marked;
  return inputs.slice(0, inputs.indexOf(this)).reverse().find(typed) || null;
}}"#
    )
}

/// Whether `this` is still a visible password field of a sign-in form.
fn still_password() -> String {
    format!(r#"function () {{ return this.type === "password" && ({VISIBLE})(this); }}"#)
}

/// Checks `this` is still in a document of the origin, still the kind of field
/// it was found as (`password`, or a text, email or phone field for the user
/// name), visible, editable and on top, marks it as holding a Vault value, and
/// sets its value, in one synchronous call on the field itself. The page gets
/// no turn between the checks and the value: focusing ran its handlers, which
/// could have made the field plain text, read-only or transparent, or moved the
/// focus (even into another site's frame), so nothing is typed where the focus is.
fn check_and_set() -> String {
    format!(
        r#"function (origin, v, attr, kind, top) {{
  if (!({IN_ORIGIN}).call(this, origin)) return "origin";
  if (top) {{
    const w = this.ownerDocument.defaultView;
    if (w.top !== w) return "framed";
  }}
  const fits = kind === "password" ? this.type === "password" : (kind === "code" ? ["text", "tel", "number", ""] : ["text", "email", "tel", ""]).includes(this.type);
  if (!fits || !({VISIBLE})(this)) return "changed";
  if (!({ON_TOP}).call(this)) return "covered";
  this.setAttribute(attr, "1");
  ({SET_VALUE}).call(this, v);
  return this.value === v ? "ok" : "refused";
}}"#
    )
}

/// Whether `this` is still in a document of `origin`. The frame tree was read
/// before the awaited calls: a frame that navigated since holds another site's
/// document, and the old one's fields are gone from it.
const IN_ORIGIN: &str = r#"function (origin) {
  const w = this.ownerDocument && this.ownerDocument.defaultView;
  return this.isConnected && !!w && w.origin === origin;
}"#;

/// `POST /agentmux/browser/signin_fill`.
pub async fn signin_fill_route(State(state): State<Arc<AppState>>, Json(req): Json<SigninFillReq>) -> (StatusCode, Json<ApiResponse<SigninFillData>>) {
    let mut cdp = match super::routes::open_dedicated_pane(&state, &req.block_id, "signin-fill").await {
        Ok(c) => c,
        Err(e) => return fail(e),
    };
    // srv closed the list as it started this: the page's listener is told, so its keys are the page's again.
    if let Some(id) = cdp.browser_id() {
        crate::browser_pane::signin_list::clear(id).await;
    }
    let mut typed = false;
    let result = match req.field.as_deref() {
        Some(ref_) => super::signin_named::fill_named(&state, &mut cdp, &req, ref_, &mut typed).await,
        None => fill(&mut cdp, &req, &mut typed).await,
    };
    // The password counts once the page has had it, also when the page then refused it; the user name is not a secret.
    if typed {
        super::typed_value::note_typed(&state, &mut cdp, &req.block_id, &req.password).await;
    }
    match result {
        Ok(data) => (StatusCode::OK, Json(ApiResponse::ok(data))),
        // The page had the password, so this is not "nothing was typed": srv keeps the sign-in counted.
        Err(note) if typed => (StatusCode::OK, Json(ApiResponse::ok(SigninFillData { filled: false, username_filled: false, typed: true, note, page_accounts: Vec::new() }))),
        Err(e) => fail(e),
    }
}

#[derive(Deserialize)]
pub struct SigninListClearReq {
    pub block_id: String,
}

/// `POST /agentmux/browser/signin_list_clear`, for srv only: the person pressed in the app's own UI while
/// the pane's list of saved sign-ins showed, and srv closed it. The page saw no press, so the listener is
/// told here that no list shows, and its keys are the page's again.
pub async fn signin_list_clear_route(State(state): State<Arc<AppState>>, Json(req): Json<SigninListClearReq>) -> (StatusCode, Json<ApiResponse<Value>>) {
    let resolved = match state.browser_api.target_cache.resolve(&state, &req.block_id).await {
        Ok(r) => r,
        Err(e) => return fail(e),
    };
    if let Some(browser) = state.get_browser(&resolved.label) {
        crate::browser_pane::signin_list::clear(browser.identifier()).await;
    }
    (StatusCode::OK, Json(ApiResponse::ok(json!({}))))
}

/// The frames of `tree` whose origin is exactly `origin`.
fn frames_of_origin(tree: &Value, origin: &str) -> Vec<String> {
    fn walk(node: &Value, origin: &str, out: &mut Vec<String>) {
        let frame = node.get("frame");
        let text = |k: &str| frame.and_then(|f| f.get(k)).and_then(Value::as_str);
        if let (Some(id), Some(o)) = (text("id"), text("securityOrigin")) {
            if o == origin {
                out.push(id.to_string());
            }
        }
        for child in node.get("childFrames").and_then(Value::as_array).into_iter().flatten() {
            walk(child, origin, out);
        }
    }
    let mut out = Vec::new();
    if let Some(root) = tree.get("frameTree") {
        walk(root, origin, &mut out);
    }
    out
}

/// The frames of `frames` a session can reach: those no attached target owns,
/// and, for a target's own session (`me`), its own frame.
fn own_frames(frames: Vec<String>, me: Option<&str>, owned: &HashSet<String>) -> Vec<String> {
    frames.into_iter().filter(|f| Some(f.as_str()) == me || !owned.contains(f)).collect()
}

/// The page's frames of exactly `origin`, by the session that reaches them: the
/// page's own frames first, then each cross-site iframe through its own
/// session. A frame in its own process shows in its parent's tree too, but only
/// its session can make a world in it, as `side_button_cdp` does.
pub(super) async fn frames_for(root: &mut CdpSession, origin: &str) -> Result<Vec<(Option<String>, Vec<String>)>, String> {
    let tree = root.call("Page.getFrameTree", json!({})).await?;
    let targets = root.attach_frames().await;
    let owned: HashSet<String> = targets.iter().map(|t| t.target_id.clone()).collect();
    let mut sessions: Vec<(Option<String>, Vec<String>)> = vec![(None, own_frames(frames_of_origin(&tree, origin), None, &owned))];
    for t in &targets {
        let mut on = root.in_session(Some(&t.session_id));
        let Ok(tree) = on.call("Page.getFrameTree", json!({})).await else { continue };
        sessions.push((Some(t.session_id.clone()), own_frames(frames_of_origin(&tree, origin), Some(&t.target_id), &owned)));
    }
    Ok(sessions)
}

/// How long the password page has to show after the user name was sent, and how often the page is looked at.
const NEXT_STEP: Duration = Duration::from_secs(25);
const POLL: Duration = Duration::from_millis(400);

/// What one pass over the page's frames did.
enum Step {
    /// The password was typed (and the user name, where the page had a field for it).
    Password(SigninFillData),
    /// A page with only a user name field: it was typed and sent, and the password page is still to come.
    Identifier,
    /// The password page was found and the typing refused it (the field changed, was covered, or the page left the
    /// origin): the sign-in ends there, with this said.
    Refused(String),
}

async fn fill(root: &mut CdpSession, req: &SigninFillReq, typed: &mut bool) -> Result<SigninFillData, String> {
    match pass(root, req, typed, true).await? {
        Some(Step::Password(done)) => return Ok(done),
        Some(Step::Identifier) => {}
        Some(Step::Refused(why)) => return Err(why),
        None => return Err(format!("no sign-in form for {} is on the page now, so nothing was typed", req.origin)),
    }
    // The user name was sent. The password goes into the password page of the same origin, in the page's own frame,
    // and nowhere else: a page on another origin, or none, ends it with nothing more typed.
    let deadline = Instant::now() + NEXT_STEP;
    // The page is navigating while this looks: a look that fails (a frame or context gone mid-swap) is "not yet", and the
    // next look is made, until the deadline. Only a refusal of the typing itself, or another origin, ends it earlier.
    let mut last_look: Option<String> = None;
    loop {
        tokio::time::sleep(POLL).await;
        match top_frame(root).await {
            Ok((_, top_origin)) if moved_elsewhere(&top_origin, &req.origin) => {
                return Err(format!(
                    "after the user name was sent, the page went to {top_origin}, which this sign-in is not saved for ({}), so no password was typed. If {top_origin} is the same site, propose it with Vault update (field also_sites, an exact https origin) and the person decides",
                    req.origin
                ));
            }
            Ok(_) => {}
            Err(e) => last_look = Some(e),
        }
        match pass(root, req, typed, false).await {
            Ok(Some(Step::Password(mut done))) => {
                done.username_filled = true;
                return Ok(done);
            }
            Ok(Some(Step::Refused(why))) => return Err(why),
            Ok(_) => {}
            Err(e) => last_look = Some(e),
        }
        if Instant::now() >= deadline {
            let seen = last_look.map(|e| format!(" (the last look at the page failed: {e})")).unwrap_or_default();
            return Err(format!(
                "the user name was typed and sent on {}, but no password page for it showed within {} seconds, so no password was typed: a captcha, a passkey, a code or another step may be waiting for the person{seen}",
                req.origin,
                NEXT_STEP.as_secs()
            ));
        }
    }
}

/// Whether the page's top frame is on a real origin other than `origin`: one still loading (`about:blank`, a sandboxed
/// or empty origin) is not, and is looked at again.
fn moved_elsewhere(top_origin: &str, origin: &str) -> bool {
    let loading = top_origin.is_empty() || top_origin == "null" || top_origin == "://" || top_origin.starts_with("about:");
    !loading && top_origin != origin
}

/// The page's top frame: its id and origin.
async fn top_frame(root: &mut CdpSession) -> Result<(String, String), String> {
    let tree = root.call("Page.getFrameTree", json!({})).await?;
    let text = |k: &str| tree.pointer(&format!("/frameTree/frame/{k}")).and_then(Value::as_str).map(str::to_string);
    let id = text("id").ok_or("the page has no frame to look at")?;
    Ok((id, text("securityOrigin").unwrap_or_default()))
}

/// One look at every frame of exactly the sign-in's origin. `first`: the first look, which may meet a user name page; the
/// look after it (`false`) takes only a password page in the page's own frame and types only the password.
async fn pass(root: &mut CdpSession, req: &SigninFillReq, typed: &mut bool, first: bool) -> Result<Option<Step>, String> {
    let (top, _) = top_frame(root).await?;
    for (session, frames) in frames_for(root, &req.origin).await? {
        let mut cdp = root.in_session(session.as_deref());
        for frame in frames_to_look_at(frames, &top, first) {
            if let Some(done) = fill_frame(&mut cdp, &frame, req, typed, first.then_some(top.as_str())).await? {
                return Ok(Some(done));
            }
        }
    }
    Ok(None)
}

/// The frames a look takes: every frame of the origin on the first look; after a user name page, only the page's own
/// (top) frame, so a password field in an iframe, of whatever origin, is never typed into.
fn frames_to_look_at(frames: Vec<String>, top: &str, first: bool) -> Vec<String> {
    if first {
        frames
    } else {
        frames.into_iter().filter(|f| f == top).collect()
    }
}

/// The one visible user name field of a page with no visible password field: marked as a user name or email
/// (`autocomplete`, or `type=email`) and the only visible text field there is. A page with more than that is not a user
/// name step, and nothing is typed into it.
fn find_identifier() -> String {
    format!(
        r#"(() => {{
  const visible = {VISIBLE};
  if ([...document.querySelectorAll("input[type=password]")].some(visible)) return null;
  const text = [...document.querySelectorAll("input")].filter((i) => ["text", "email", "tel", ""].includes(i.type) && visible(i));
  if (text.length !== 1) return null;
  const f = text[0];
  const marked = /\b(username|email)\b/.test((f.getAttribute("autocomplete") || "").toLowerCase()) || f.type === "email";
  return marked ? f : null;
}})()"#
    )
}

/// Whether `this` is still the focused field of a document of `origin`: Enter goes where the focus is.
const FOCUSED_HERE: &str = r#"function (origin) {
  const d = this.ownerDocument;
  return this.isConnected && d.activeElement === this && !!d.defaultView && d.defaultView.origin === origin;
}"#;

/// Press Enter where the focus is, as a person would to send a form.
async fn press_enter(cdp: &mut CdpSession) -> Result<(), String> {
    for (kind, text) in [("keyDown", Some("\r")), ("keyUp", None)] {
        let mut event = json!({ "type": kind, "key": "Enter", "code": "Enter", "windowsVirtualKeyCode": 13, "nativeVirtualKeyCode": 13 });
        if let Some(text) = text {
            event["text"] = json!(text);
            event["unmodifiedText"] = json!(text);
        }
        cdp.call("Input.dispatchKeyEvent", event).await.map_err(|e| format!("CDP Input.dispatchKeyEvent: {e}"))?;
    }
    Ok(())
}

/// A page with only a user name field, in the page's own frame: type the user name and send it. `None` when `frame` has
/// no such field.
async fn identifier_step(cdp: &mut CdpSession, ctx: i64, req: &SigninFillReq) -> Result<Option<Step>, String> {
    let Some(field) = object(cdp, ctx, &find_identifier()).await? else { return Ok(None) };
    type_into_top(cdp, &field, &req.username, &req.origin, "user", &mut false).await?;
    let here = call_on(cdp, &field, FOCUSED_HERE, vec![json!(req.origin)]).await?;
    if here.as_bool() != Some(true) {
        return Err("the focus left the user name field after it was typed, so it was not sent".to_string());
    }
    press_enter(cdp).await?;
    Ok(Some(Step::Identifier))
}

/// Fill the sign-in form in `frame`, if it has one: `None` when it has none. `first_in` is the id of the page's top
/// frame on the first look, when a user name page may be met (only in that frame); `None` on the look after it, which
/// types the password alone.
async fn fill_frame(cdp: &mut CdpSession, frame: &str, req: &SigninFillReq, typed: &mut bool, first_in: Option<&str>) -> Result<Option<Step>, String> {
    let ctx = super::act::isolated_context(cdp, Some(frame)).await?;
    let Some(password) = object(cdp, ctx, &find_password()).await? else {
        if first_in == Some(frame) && !req.username.is_empty() {
            return identifier_step(cdp, ctx, req).await;
        }
        return Ok(None);
    };
    let focused = if req.keep_focus { focused_element(cdp, ctx).await } else { None };
    // After a user name page the user name is already sent: only the password is typed.
    let user = if first_in.is_some() { call_on_object(cdp, &password, &user_for()).await? } else { None };
    let username_filled = match &user {
        Some(user) if !req.username.is_empty() => {
            type_into(cdp, user, &req.username, &req.origin, "user", &mut false).await?;
            true
        }
        _ => false,
    };
    // Typing the user name ran the page's handlers: the password field must
    // still be there and still a password field, or it is found again.
    let password = if call_on(cdp, &password, &still_password(), vec![]).await?.as_bool() == Some(true) {
        password
    } else {
        object(cdp, ctx, &find_password()).await?.ok_or("the password field left the page after the user name was typed, so the password wasn't")?
    };
    // The password after a user name page goes only into a field of the page's own frame.
    if first_in.is_some() {
        type_into(cdp, &password, &req.password, &req.origin, "password", typed).await?;
    } else if let Err(why) = type_into_top(cdp, &password, &req.password, &req.origin, "password", typed).await {
        return Ok(Some(Step::Refused(why)));
    }
    if let Some(focused) = focused {
        give_back_focus(cdp, &focused).await;
    }
    let shown_accounts = page_accounts(cdp, ctx).await;
    Ok(Some(Step::Password(SigninFillData { filled: true, username_filled, typed: true, note: String::new(), page_accounts: shown_accounts })))
}

/// The account addresses this frame's document shows: `data-email` /
/// `data-identifier` attributes (an account chooser's tiles, which name the
/// address in the attribute itself), an `aria-label` or title that is exactly
/// an address on a shown element, a visible leaf element whose whole text is
/// an address, and a heading that is exactly an address. Bounded and
/// best-effort: a page that shows none answers empty, which the answer says
/// outright rather than guessing. A mere mention (a heading's or footer's
/// support address) is not an account: outside the tiles' own attributes,
/// only a whole, shown address counts.
const PAGE_ACCOUNTS: &str = r#"function () {
  const re = /[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}/g;
  const whole = /^[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}$/;
  const out = [];
  const add = (v) => {
    if (!v) return;
    for (const m of String(v).match(re) || []) {
      const e = m.toLowerCase();
      if (!out.includes(e) && out.length < 4) out.push(e);
    }
  };
  const shown = (el) => {
    const s = getComputedStyle(el); const r = el.getBoundingClientRect();
    return s.display !== "none" && s.visibility !== "hidden" && r.width !== 0 && r.height !== 0;
  };
  const addWhole = (el, v) => {
    const t = String(v || "").trim();
    if (!whole.test(t) || !shown(el)) return;
    add(t);
  };
  document.querySelectorAll("[data-email],[data-identifier]").forEach((el) => {
    add(el.getAttribute("data-email")); add(el.getAttribute("data-identifier")); add(el.textContent);
  });
  document.querySelectorAll("[aria-label],[title]").forEach((el) => { addWhole(el, el.getAttribute("aria-label")); addWhole(el, el.getAttribute("title")); });
  document.querySelectorAll("div,span").forEach((el) => {
    if (el.children.length !== 0) return;
    addWhole(el, el.textContent);
  });
  document.querySelectorAll("h1,h2").forEach((el) => addWhole(el, el.textContent));
  return out;
}"#;

/// The accounts `ctx`'s document shows (see [`PAGE_ACCOUNTS`]); empty when it
/// shows none or the look fails.
async fn page_accounts(cdp: &mut CdpSession, ctx: i64) -> Vec<String> {
    let Some(doc) = object(cdp, ctx, "document").await.ok().flatten() else { return Vec::new() };
    let found = call_on(cdp, &doc, PAGE_ACCOUNTS, vec![]).await.ok();
    found
        .and_then(|v| v.as_array().cloned())
        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).take(4).collect())
        .unwrap_or_default()
}

/// Gives focus back to the element that had it when a fill started, if it is still in the page and is a
/// real element (not the page itself).
const RESTORE_FOCUS: &str = r#"function () {
  const d = this.ownerDocument;
  if (this.isConnected && this !== d.body && this !== d.documentElement && typeof this.focus === "function") this.focus({ preventScroll: true });
}"#;

/// The element `ctx`'s document has focused now: where a Tab pick's Tab sent focus, before typing moves it.
pub(super) async fn focused_element(cdp: &mut CdpSession, ctx: i64) -> Option<String> {
    object(cdp, ctx, "document.activeElement").await.ok().flatten()
}

/// Put focus back on `element` ([`focused_element`]) once the fields are typed.
pub(super) async fn give_back_focus(cdp: &mut CdpSession, element: &str) {
    let _ = call_on(cdp, element, RESTORE_FOCUS, vec![]).await;
}

/// Evaluate `expression` in context `ctx` and return the element it gives, if any.
pub(super) async fn object(cdp: &mut CdpSession, ctx: i64, expression: &str) -> Result<Option<String>, String> {
    let v = cdp.call("Runtime.evaluate", json!({ "expression": expression, "contextId": ctx, "returnByValue": false })).await?;
    Ok(v.pointer("/result/objectId").and_then(Value::as_str).map(str::to_string))
}

/// Call `func` on element `obj` and return the element it gives, if any.
pub(super) async fn call_on_object(cdp: &mut CdpSession, obj: &str, func: &str) -> Result<Option<String>, String> {
    let v = cdp.call("Runtime.callFunctionOn", json!({ "objectId": obj, "functionDeclaration": func, "returnByValue": false })).await?;
    Ok(v.pointer("/result/objectId").and_then(Value::as_str).map(str::to_string))
}

/// Focus `obj` and scroll it into view (as the person would), then check it and
/// set `text` as its value in one call ([`check_and_set`]). `kind` is the field
/// it was found as: `password`, `user` or `code` (a one-time code's field). Checked to be in a document of
/// `origin` before focusing too.
pub(super) async fn type_into(cdp: &mut CdpSession, obj: &str, text: &str, origin: &str, kind: &str, set: &mut bool) -> Result<(), String> {
    type_into_in(cdp, obj, text, origin, kind, set, false).await
}

/// [`type_into`] for a field that must be in the page's own (top) frame, not in an iframe, whatever the iframe's origin.
pub(super) async fn type_into_top(cdp: &mut CdpSession, obj: &str, text: &str, origin: &str, kind: &str, set: &mut bool) -> Result<(), String> {
    type_into_in(cdp, obj, text, origin, kind, set, true).await
}

async fn type_into_in(cdp: &mut CdpSession, obj: &str, text: &str, origin: &str, kind: &str, set: &mut bool, top: bool) -> Result<(), String> {
    let left = || format!("the page left {origin}, so nothing more was typed");
    if call_on(cdp, obj, IN_ORIGIN, vec![json!(origin)]).await?.as_bool() != Some(true) {
        return Err(left());
    }
    let prepared = call_on(cdp, obj, PREPARE_FILL, vec![]).await?;
    if let Some(e) = prepared.get("error").and_then(Value::as_str) {
        return Err(e.to_string());
    }
    let seen = call_on(cdp, obj, &check_and_set(), vec![json!(origin), json!(text), json!(TAINT_ATTR), json!(kind), json!(top)]).await;
    // The page has had the value unless a check refused before it was set: a page that then changed it still had it, and so
    // may one whose call failed or timed out (an input handler that blocks, as an alert does).
    *set |= !matches!(&seen, Ok(v) if matches!(v.as_str(), Some("origin" | "changed" | "covered" | "framed")));
    let seen = seen?;
    match seen.as_str() {
        Some("ok") => Ok(()),
        Some("origin") => Err(left()),
        Some("changed") => Err("the field changed when it took the focus (hidden, read-only or no longer that kind of field), so nothing more was typed".to_string()),
        Some("covered") => Err("the field is off screen or something is drawn over it, so nothing more was typed".to_string()),
        Some("framed") => Err("the field is in a frame inside the page, not in the page itself, so nothing more was typed".to_string()),
        _ => Err("the field didn't take the value, so nothing more was typed".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_frames_of_the_exact_origin_are_filled() {
        let tree = json!({ "frameTree": {
            "frame": { "id": "main", "securityOrigin": "https://accounts.example.com" },
            "childFrames": [
                { "frame": { "id": "sub", "securityOrigin": "https://login.accounts.example.com" } },
                { "frame": { "id": "plain", "securityOrigin": "http://accounts.example.com" } },
                { "frame": { "id": "again", "securityOrigin": "https://accounts.example.com" } }
            ]
        }});
        assert_eq!(frames_of_origin(&tree, "https://accounts.example.com"), ["main", "again"]);
        assert!(frames_of_origin(&tree, "https://other.example.com").is_empty());
    }

    #[test]
    fn a_tab_pick_gives_focus_back_only_to_a_real_element_still_in_the_page() {
        for needle in ["this.isConnected", "this !== d.body", "this !== d.documentElement", "this.focus({ preventScroll: true })"] {
            assert!(RESTORE_FOCUS.contains(needle), "{needle}");
        }
        // Absent from the request, no focus is kept: a click, Enter and an agent's sign-in behave as before.
        let req: SigninFillReq = serde_json::from_value(json!({ "block_id": "b", "origin": "https://a.example.com", "username": "u", "password": "p" })).unwrap();
        assert!(!req.keep_focus);
    }

    #[test]
    fn the_account_probe_reads_the_places_a_page_names_its_account() {
        for needle in ["data-email", "data-identifier", "aria-label", "h1,h2", "out.length < 4", "getComputedStyle", "getBoundingClientRect", "$/"] {
            assert!(PAGE_ACCOUNTS.contains(needle), "{needle}");
        }
        // Outside an account tile's own attributes, only a whole, shown address counts: a heading or label that
        // merely mentions an address (a support line) is not the shown account.
        for needle in ["addWhole(el, el.getAttribute(\"aria-label\"))", "addWhole(el, el.getAttribute(\"title\"))", "addWhole(el, el.textContent)", "whole.test(t)"] {
            assert!(PAGE_ACCOUNTS.contains(needle), "{needle}");
        }
        let none = SigninFillData { filled: true, username_filled: true, typed: true, note: String::new(), page_accounts: Vec::new() };
        let out = serde_json::to_value(&none).unwrap();
        assert!(out.get("page_accounts").is_none(), "no account shown, no field: {out}");
    }

    #[test]
    fn the_scripts_type_only_into_visible_sign_in_fields() {
        let find = find_password();
        for needle in ["input[type=password]", "new-password", "=== 1", "visible"] {
            assert!(find.contains(needle), "{needle}");
        }
        for needle in ["opacity", "visibility", "readOnly", "disabled", "getBoundingClientRect", "aria-hidden", "s.clip", "clipPath"] {
            assert!(VISIBLE.contains(needle), "{needle}");
        }
        for needle in ["innerWidth", "innerHeight", "elementFromPoint(x, y)", "at === this"] {
            assert!(ON_TOP.contains(needle), "{needle}");
        }
        assert!(user_for().contains("username|email"));
        assert!(still_password().contains(r#"this.type === "password""#));
        for needle in ["isConnected", "defaultView", "w.origin === origin"] {
            assert!(IN_ORIGIN.contains(needle), "{needle}");
        }
    }

    #[test]
    fn a_frame_in_its_own_process_is_filled_through_its_own_session() {
        let owned: HashSet<String> = ["OOPIF".to_string()].into();
        let frames = || vec!["MAIN".to_string(), "SAME-PROCESS".to_string(), "OOPIF".to_string()];
        assert_eq!(own_frames(frames(), None, &owned), ["MAIN", "SAME-PROCESS"], "the root session skips a frame another session owns");
        assert_eq!(own_frames(vec!["OOPIF".to_string()], Some("OOPIF"), &owned), ["OOPIF"], "a target's session takes its own frame");
    }

    /// The checks that gate a password (`w.origin === origin`, `w.top !== w`, visible, on top) read `window.origin` and
    /// `window.top` of the field's document. A page can replace `window.origin` in its own (main) world, so they must
    /// run in the isolated world, whose wrappers the page's scripts never touch: every element here is found by an
    /// evaluation in a context made by `isolated_context`, and every later call is made on that element, so it runs in
    /// that world. A call that evaluates by expression without a context, or in the page's world, would not.
    #[test]
    fn every_check_that_gates_a_password_runs_in_the_isolated_world() {
        let source = include_str!("signin_fill.rs");
        let code = source.split("#[cfg(test)]").next().unwrap();
        // The one place a frame's context is made, and the one place an expression is evaluated, which names that context.
        assert_eq!(code.matches("isolated_context(").count(), 1);
        assert_eq!(code.matches("\"Runtime.evaluate\"").count(), 1);
        assert!(code.contains(r#""contextId": ctx"#));
        // Every field handed to the typing was found by `object(cdp, ctx, ..)` or on such an element.
        for call in ["object(cdp, ctx, &find_password())", "object(cdp, ctx, &find_identifier())", "call_on_object(cdp, &password, &user_for())"] {
            assert!(code.contains(call), "{call}");
        }
        // The origin and top-frame checks are the field's own document's, in the one function the typing goes through.
        let set = check_and_set();
        assert!(set.contains("this.ownerDocument.defaultView") && IN_ORIGIN.contains("this.ownerDocument.defaultView"));
        assert!(!set.contains("globalThis") && !set.contains("self.origin") && !set.contains("location.origin"));
    }

    #[test]
    fn after_a_user_name_page_the_password_goes_only_into_the_top_frame() {
        let frames = || vec!["TOP".to_string(), "IFRAME-SAME-ORIGIN".to_string()];
        assert_eq!(frames_to_look_at(frames(), "TOP", true), ["TOP", "IFRAME-SAME-ORIGIN"], "the first look is as it always was");
        assert_eq!(frames_to_look_at(frames(), "TOP", false), ["TOP"], "a password field in an iframe is not looked at");
        assert!(frames_to_look_at(vec!["IFRAME".to_string()], "TOP", false).is_empty());
        // And the typing itself refuses a field that is in a frame, whatever the frame's origin, before it sets a value.
        let set = check_and_set();
        let at = |needle: &str| set.find(needle).unwrap_or_else(|| panic!("{needle}"));
        assert!(at("w.origin === origin") < at("w.top !== w"));
        assert!(at("w.top !== w") < at("this.setAttribute(attr"));
        assert!(set.contains(r#"return "framed""#));
    }

    #[test]
    fn a_page_on_another_origin_after_the_user_name_ends_the_sign_in() {
        let origin = "https://signin.example.com";
        assert!(!moved_elsewhere(origin, origin), "the same origin is the password page to wait for");
        for loading in ["", "null", "://", "about:blank"] {
            assert!(!moved_elsewhere(loading, origin), "{loading:?} is a page still loading: look again");
        }
        for elsewhere in ["https://evil.example.net", "https://us-east-2.signin.example.com", "http://signin.example.com", "https://signin.example.com:8443"] {
            assert!(moved_elsewhere(elsewhere, origin), "{elsewhere}");
        }
    }

    #[test]
    fn a_user_name_step_is_one_marked_field_and_no_visible_password() {
        let find = find_identifier();
        for needle in ["input[type=password]", ".some(visible)", "text.length !== 1", "username|email", r#"f.type === "email""#] {
            assert!(find.contains(needle), "{needle}");
        }
        // Enter goes only where the focus is: the field the user name was typed into, in a document of the origin.
        for needle in ["d.activeElement === this", "d.defaultView.origin === origin"] {
            assert!(FOCUSED_HERE.contains(needle), "{needle}");
        }
    }

    #[test]
    fn the_value_is_set_on_the_checked_field_not_typed_where_the_focus_is() {
        let set = check_and_set();
        // In the order: origin, the field's kind, visible and editable, on top,
        // marked, then the value, all on `this`.
        let at = |needle: &str| set.find(needle).unwrap_or_else(|| panic!("{needle}"));
        assert!(at("w.origin === origin") < at(r#"this.type === "password""#));
        assert!(!set.contains("location.origin"), "the document's origin, not its URL's");
        assert!(at(r#"this.type === "password""#) < at("el.readOnly"));
        assert!(at("Number(s.opacity) === 0") < at("elementFromPoint(x, y)"));
        assert!(at("elementFromPoint(x, y)") < at("this.setAttribute(attr"));
        assert!(at("this.setAttribute(attr") < at("d.set.call(this, v)"));
        assert!(!set.contains("activeElement"), "where the focus is doesn't decide where the value goes");
    }
}
